"""Drive sync feed. SQLite only. File bytes stay in the provider, not in the change row."""

import test_guard as _guard  # first: refuses any database but the test one

import tempfile
from pathlib import Path

from fastapi.testclient import TestClient
from sqlalchemy import create_engine
from sqlalchemy.orm import sessionmaker
from sqlalchemy.pool import StaticPool

from app.db.database import get_db
from app.main import app
from app.models.remote_drive import REMOTE_TABLES, RemoteAuditEvent, RemoteSyncChange, RemoteVersion

engine = create_engine(
    "sqlite://",
    connect_args={"check_same_thread": False},
    poolclass=StaticPool,
)
for table in REMOTE_TABLES:
    table.create(engine)
Session = sessionmaker(bind=engine)
app.state.remote_blob_root = Path(tempfile.mkdtemp(prefix="arxship-sync-"))


def override_db():
    db = Session()
    try:
        yield db
    finally:
        db.close()


app.dependency_overrides[get_db] = override_db
client = TestClient(app)
operation = 0
passed = 0


def operation_id():
    global operation
    operation += 1
    return f"op_{operation:032x}"


def test(name, fn):
    global passed
    fn()
    passed += 1
    print("ok", name)


def auth(username):
    assert client.post("/api/v1/auth/register", json={"username": username, "password": "correct-horse"}).status_code == 200
    logged = client.post("/api/v1/auth/login", json={"username": username, "password": "correct-horse"})
    assert logged.status_code == 200
    return {"Authorization": f"Bearer {logged.json()['session_id']}"}


def create_drive(headers):
    created = client.post(
        "/api/v1/drives",
        headers={**headers, "Idempotency-Key": operation_id()},
        json={"name": "Sync Drive"},
    )
    assert created.status_code == 200, created.text
    return created.json()


def write_file(headers, drive_id, path, data, generation, version="", key=None):
    return client.put(
        f"/api/v1/drives/{drive_id}/content",
        headers={
            **headers,
            "Idempotency-Key": key or operation_id(),
            "X-Arxship-Path": path,
            "X-Arxship-Expected-Generation": generation,
            "X-Arxship-Expected-Version": version,
        },
        content=data,
    )


def changes(headers, drive_id, **params):
    return client.get(f"/api/v1/drives/{drive_id}/changes", headers=headers, params=params)


def test_sync_authorization_conflicts_and_feed():
    owner = auth("sync-owner")
    stranger = auth("sync-other")
    drive = create_drive(owner)
    drive_id = drive["drive_id"]
    generation = drive["generation"]

    missing = changes({}, drive_id)
    assert missing.status_code == 401
    assert missing.json()["error"]["code"] == "authentication_required"

    hidden = changes(stranger, drive_id)
    assert hidden.status_code == 403
    assert hidden.json()["error"]["code"] == "forbidden"
    stolen = write_file(stranger, drive_id, "notes.txt", b"nope", generation)
    assert stolen.status_code == 403

    absolute = changes(owner, drive_id, path="/etc/passwd")
    assert absolute.status_code == 400
    assert absolute.json()["error"]["code"] == "invalid_path"
    invalid = changes(owner, drive_id, path="../secret")
    assert invalid.status_code == 400
    assert invalid.json()["error"]["code"] == "invalid_path"
    host_write = write_file(owner, drive_id, "/tmp/arxship-secret", b"no", generation)
    assert host_write.status_code == 400

    agent = write_file(
        {**owner, "X-Arxship-Actor": "agent"},
        drive_id,
        "notes.txt",
        b"agent",
        generation,
    )
    assert agent.status_code == 403
    assert agent.json()["error"]["code"] == "forbidden"

    created = write_file(owner, drive_id, "notes.txt", b"alpha", generation)
    assert created.status_code == 200, created.text
    created_body = created.json()
    generation = created_body["generation"]
    version_id = created_body["version_id"]
    file_id = created_body["file_id"]

    key = operation_id()
    replay_generation = generation
    modified = write_file(owner, drive_id, "notes.txt", b"beta", generation, version_id, key)
    assert modified.status_code == 200, modified.text
    generation = modified.json()["generation"]
    version_id = modified.json()["version_id"]
    replay = write_file(owner, drive_id, "notes.txt", b"beta", replay_generation, created_body["version_id"], key)
    assert replay.status_code == 200
    assert replay.json()["generation"] == generation
    assert replay.json()["version_id"] == version_id

    stale_generation = write_file(owner, drive_id, "notes.txt", b"gamma", drive["generation"], version_id)
    assert stale_generation.status_code == 409
    stale_body = stale_generation.json()["error"]
    assert stale_body["code"] == "conflict"
    assert stale_body["conflict"]["reason"] == "stale_generation"
    assert stale_body["conflict"]["current_generation"] == generation
    assert stale_body["conflict"]["requested_generation"] == drive["generation"]
    assert stale_body["conflict"]["file_id"] == file_id
    assert stale_body["conflict"]["actor"].startswith("usr_")
    assert stale_body["conflict"]["operation_id"].startswith("op_")

    stale_version = write_file(owner, drive_id, "notes.txt", b"gamma", generation, created_body["version_id"])
    assert stale_version.status_code == 409
    version_conflict = stale_version.json()["error"]["conflict"]
    assert version_conflict["reason"] == "stale_version"
    assert version_conflict["current_version"] == version_id
    assert version_conflict["requested_version"] == created_body["version_id"]
    kept = client.get(
        f"/api/v1/drives/{drive_id}/content",
        headers=owner,
        params={"path": "notes.txt"},
    )
    assert kept.status_code == 200
    assert kept.content == b"beta"

    folder = client.post(
        f"/api/v1/drives/{drive_id}/folders",
        headers={**owner, "Idempotency-Key": operation_id()},
        json={"relative_path": "Plans", "expected_generation": generation},
    )
    assert folder.status_code == 200, folder.text
    generation = folder.json()["generation"]

    removed = client.post(
        f"/api/v1/drives/{drive_id}/delete",
        headers={**owner, "Idempotency-Key": operation_id()},
        json={
            "relative_path": "notes.txt",
            "expected_generation": generation,
            "expected_version_id": version_id,
        },
    )
    assert removed.status_code == 200, removed.text
    generation = removed.json()["generation"]
    history = client.get(
        f"/api/v1/drives/{drive_id}/versions",
        headers=owner,
        params={"path": "notes.txt"},
    )
    assert history.status_code == 200
    assert len(history.json()["versions"]) >= 2

    feed = changes(owner, drive_id)
    assert feed.status_code == 200, feed.text
    body = feed.json()
    assert body["generation"] == generation
    mutations = [item["mutation"] for item in body["changes"]]
    assert mutations == ["file_created", "file_modified", "folder_created", "deleted"]
    assert all(item["actor_kind"] == "user" for item in body["changes"])
    assert all(item["file_id"] for item in body["changes"])
    assert b"beta" not in feed.content
    assert "remote-blobs" not in feed.text
    folder_change = next(item for item in body["changes"] if item["mutation"] == "folder_created")
    assert folder_change["kind"] == "folder"
    assert folder_change["relative_path"] == "Plans"
    deleted = next(item for item in body["changes"] if item["mutation"] == "deleted")
    assert deleted["file_id"] == file_id
    assert deleted["version_id"] == version_id

    with Session() as db:
        rows = db.query(RemoteSyncChange).filter(RemoteSyncChange.drive_id == drive_id).all()
        assert len(rows) == 4
        assert all(row.actor_kind == "user" for row in rows)
        versions = db.query(RemoteVersion).filter(RemoteVersion.file_id == file_id).count()
        assert versions >= 2
        audits = db.query(RemoteAuditEvent).all()
        events = {row.event for row in audits}
        assert {"file_created", "file_modified", "folder_created", "file_deleted"} <= events
        assert all(row.user_id.startswith("usr_") for row in audits if row.event == "file_deleted")


test("sync authorization conflicts and feed", test_sync_authorization_conflicts_and_feed)
print(f"{passed} passed")
