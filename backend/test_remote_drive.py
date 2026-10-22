"""Remote Drive API tests. They use SQLite and do not touch RAG tables."""

import test_guard as _guard  # first: refuses any database but the test one

import json
import tempfile
from pathlib import Path

from fastapi.testclient import TestClient
from sqlalchemy import create_engine
from sqlalchemy.orm import sessionmaker
from sqlalchemy.pool import StaticPool

from app.db.database import get_db
from app.main import app
from app.models.remote_drive import REMOTE_TABLES, RemoteAuditEvent, RemoteDrive, RemoteUser
from app.services.remote_drive import (
    RemoteError,
    RequestLimiter,
    call,
    logical_path,
)


def assert_raises(status, action):
    try:
        action()
    except RemoteError as error:
        assert error.status == status, error.message
        return error
    raise AssertionError("expected RemoteError")


passed = 0


def test(name, fn):
    global passed
    fn()
    passed += 1
    print("ok", name)


def test_paths_fail_closed():
    for value in ["/etc/passwd", "../secret", "a/../../x", "a/%2e%2e/b", "a/%2f/b", "~/vault", "C:/secret", "a\\b"]:
        assert_raises(400, lambda value=value: logical_path(value))
    assert logical_path("") == ""
    assert logical_path("Notes/a.txt") == "Notes/a.txt"


def test_request_limiter_is_bounded():
    limiter = RequestLimiter(limit=2, window_secs=60)
    assert limiter.allow("k", now=1)
    assert limiter.allow("k", now=2)
    assert limiter.allow("k", now=3) is False
    assert limiter.allow("k", now=70)


def test_server_errors_hide_infrastructure():
    error = assert_raises(500, lambda: call(lambda: (_ for _ in ()).throw(RuntimeError("postgresql://vfs:secret@localhost/vfs /var/lib/postgres"))))
    assert "secret" not in error.message
    assert "postgres" not in error.message
    assert "/var" not in error.message


engine = create_engine(
    "sqlite://",
    connect_args={"check_same_thread": False},
    poolclass=StaticPool,
)
for table in REMOTE_TABLES:
    table.create(engine)
Session = sessionmaker(bind=engine)
blob_dir = Path(tempfile.mkdtemp(prefix="arxship-remote-"))
app.state.remote_blob_root = blob_dir


def override_db():
    db = Session()
    try:
        yield db
    finally:
        db.close()


app.dependency_overrides[get_db] = override_db
client = TestClient(app)
operation = 0


def operation_id():
    global operation
    operation += 1
    return f"op_{operation:032x}"


def auth(username, password):
    return {"Authorization": f"Bearer {login(username, password)['session_id']}"}


def login(username, password):
    response = client.post("/remote/login", json={"username": username, "password": password})
    assert response.status_code == 200, response.text
    return response.json()


def error_code(response):
    body = response.json()
    assert "error" in body
    return body["error"]["code"], body["error"]["message"], response.text


def test_accounts_and_drive_isolation():
    created = client.post("/remote/register", json={"username": "Mallard", "password": "correct-horse"})
    assert created.status_code == 200, created.text
    user_id = created.json()["user_id"]
    assert user_id.startswith("usr_")
    assert "correct-horse" not in created.text
    assert "$argon2" not in created.text

    bad = client.post("/remote/login", json={"username": "Mallard", "password": "wrong-password-1"})
    unknown = client.post("/remote/login", json={"username": "nobody-user", "password": "correct-horse"})
    assert bad.status_code == 401
    assert unknown.status_code == 401
    assert bad.json()["error"]["message"] == unknown.json()["error"]["message"]
    assert "nobody-user" not in unknown.text
    assert "wrong-password-1" not in bad.text

    other = client.post("/remote/register", json={"username": "other-user", "password": "other-password"})
    assert other.status_code == 200
    owner = auth("mallard", "correct-horse")
    stranger = auth("other-user", "other-password")
    drive = client.post("/remote/drives", headers=owner, json={"operation_id": operation_id(), "owner_user_id": other.json()["user_id"]})
    assert drive.status_code == 200, drive.text
    drive_id = drive.json()["drive_id"]
    generation = drive.json()["generation"]
    assert drive_id.startswith("drv_")
    assert generation.startswith("gen_")

    with Session() as db:
        record = db.get(RemoteDrive, drive_id)
        assert record.owner_user_id == user_id

    denied = client.get(f"/remote/drives/{drive_id}/items", headers=stranger)
    code, message, text = error_code(denied)
    assert denied.status_code == 403
    assert code == "unauthorized"
    assert message == "Drive is not available"
    assert "secret-notes" not in text

    missing = client.get("/remote/drives/drv_0123456789abcdef/items", headers=owner)
    assert missing.status_code == 403
    assert error_code(missing)[1] == "Drive is not available"

    bogus = client.get(f"/remote/drives/{drive_id}/items", headers={"Authorization": "Bearer ses_" + ("ab" * 32)})
    assert bogus.status_code == 401
    assert error_code(bogus)[0] == "unauthenticated"

    listed = client.get("/remote/drives", headers=stranger)
    assert drive_id not in listed.text
    own = client.get("/remote/drives", headers=owner)
    assert drive_id in own.text

    for path in ["/etc/passwd", "../secret", "a/%2e%2e/b", "a/%2f/b"]:
        response = client.get(f"/remote/drives/{drive_id}/items", headers=owner, params={"path": path})
        assert response.status_code == 400, response.text
        assert error_code(response)[0] == "validation"

    first = operation_id()
    first_generation = generation
    written = client.put(
        f"/remote/drives/{drive_id}/content",
        headers={
            **owner,
            "x-arxship-path": "secret-notes.txt",
            "x-arxship-expected-generation": generation,
            "x-arxship-expected-version": "",
            "x-arxship-operation-id": first,
        },
        content=b"alpha",
    )
    assert written.status_code == 200, written.text
    body = written.json()
    assert body["created"] is True
    version_id = body["version_id"]
    generation = body["generation"]
    assert version_id.startswith("ver_")
    assert blob_dir.name not in written.text
    assert "ARXSHIP-Vault" not in written.text

    replay = client.put(
        f"/remote/drives/{drive_id}/content",
        headers={
            **owner,
            "x-arxship-path": "secret-notes.txt",
            "x-arxship-expected-generation": first_generation,
            "x-arxship-expected-version": "",
            "x-arxship-operation-id": first,
        },
        content=b"alpha",
    )
    assert replay.status_code == 200, replay.text
    assert replay.json()["version_id"] == version_id

    same = client.put(
        f"/remote/drives/{drive_id}/content",
        headers={
            **owner,
            "x-arxship-path": "secret-notes.txt",
            "x-arxship-expected-generation": generation,
            "x-arxship-expected-version": version_id,
            "x-arxship-operation-id": operation_id(),
        },
        content=b"alpha",
    )
    assert same.status_code == 200, same.text
    assert same.json()["created"] is False
    assert same.json()["version_id"] == version_id
    assert same.json()["generation"] == generation

    stale = client.put(
        f"/remote/drives/{drive_id}/content",
        headers={
            **owner,
            "x-arxship-path": "secret-notes.txt",
            "x-arxship-expected-generation": generation,
            "x-arxship-expected-version": "ver_0123456789abcdef",
            "x-arxship-operation-id": operation_id(),
        },
        content=b"beta",
    )
    assert stale.status_code == 409
    assert error_code(stale)[0] == "conflict"

    changed = client.put(
        f"/remote/drives/{drive_id}/content",
        headers={
            **owner,
            "x-arxship-path": "secret-notes.txt",
            "x-arxship-expected-generation": generation,
            "x-arxship-expected-version": version_id,
            "x-arxship-operation-id": operation_id(),
        },
        content=b"beta",
    )
    assert changed.status_code == 200, changed.text
    assert changed.json()["version_id"] != version_id
    generation = changed.json()["generation"]
    second_version = changed.json()["version_id"]

    content = client.get(
        f"/remote/drives/{drive_id}/content",
        headers=owner,
        params={"path": "secret-notes.txt"},
    )
    assert content.status_code == 200
    assert content.content == b"beta"
    old = client.get(f"/remote/drives/{drive_id}/versions/{version_id}", headers=owner)
    assert old.status_code == 200
    assert old.content == b"alpha"
    hidden = client.get(f"/remote/drives/{drive_id}/versions/{version_id}", headers=stranger)
    assert hidden.status_code == 403
    assert "alpha" not in hidden.text

    folder = client.post(
        f"/remote/drives/{drive_id}/folders",
        headers=owner,
        json={
            "relative_path": "Notes",
            "expected_generation": generation,
            "operation_id": operation_id(),
        },
    )
    assert folder.status_code == 200, folder.text
    generation = folder.json()["generation"]
    moved = client.post(
        f"/remote/drives/{drive_id}/move",
        headers=owner,
        json={
            "relative_path": "secret-notes.txt",
            "destination_directory": "Notes",
            "expected_generation": generation,
            "expected_version_id": second_version,
            "operation_id": operation_id(),
        },
    )
    assert moved.status_code == 200, moved.text
    generation = moved.json()["generation"]
    renamed = client.post(
        f"/remote/drives/{drive_id}/rename",
        headers=owner,
        json={
            "relative_path": "Notes/secret-notes.txt",
            "new_name": "kept.txt",
            "expected_generation": generation,
            "expected_version_id": second_version,
            "operation_id": operation_id(),
        },
    )
    assert renamed.status_code == 200, renamed.text
    generation = renamed.json()["generation"]
    history = client.get(
        f"/remote/drives/{drive_id}/versions",
        headers=owner,
        params={"path": "Notes/kept.txt"},
    )
    assert history.status_code == 200, history.text
    ids = [item["version_id"] for item in history.json()["versions"]]
    assert version_id in ids
    assert second_version in ids

    restored = client.post(
        f"/remote/drives/{drive_id}/restore",
        headers=owner,
        json={
            "relative_path": "Notes/kept.txt",
            "version_id": version_id,
            "expected_generation": generation,
            "operation_id": operation_id(),
        },
    )
    assert restored.status_code == 200, restored.text
    assert restored.json()["version_id"] not in {version_id, second_version}
    generation = restored.json()["generation"]
    current = client.get(
        f"/remote/drives/{drive_id}/content",
        headers=owner,
        params={"path": "Notes/kept.txt"},
    )
    assert current.content == b"alpha"
    still = client.get(f"/remote/drives/{drive_id}/versions/{second_version}", headers=owner)
    assert still.content == b"beta"

    removed = client.post(
        f"/remote/drives/{drive_id}/delete",
        headers=owner,
        json={
            "relative_path": "Notes/kept.txt",
            "expected_generation": generation,
            "expected_version_id": restored.json()["version_id"],
            "operation_id": operation_id(),
        },
    )
    assert removed.status_code == 200, removed.text
    generation = removed.json()["generation"]
    gone = client.get(
        f"/remote/drives/{drive_id}/stat",
        headers=owner,
        params={"path": "Notes/kept.txt"},
    )
    assert gone.status_code == 404
    assert error_code(gone)[0] == "not_found"
    readable = client.get(f"/remote/drives/{drive_id}/versions/{version_id}", headers=owner)
    assert readable.content == b"alpha"

    occupied = client.post(
        f"/remote/drives/{drive_id}/delete",
        headers=owner,
        json={
            "relative_path": "Notes",
            "expected_generation": generation,
            "expected_version_id": "",
            "operation_id": operation_id(),
        },
    )
    assert occupied.status_code == 200, occupied.text

    with Session() as db:
        user = db.get(RemoteUser, user_id)
        original = user.password_hash
        user.password_hash = original[:-1] + ("A" if original[-1] != "A" else "B")
        db.commit()
        tampered = user.password_hash
    failed = client.post("/remote/login", json={"username": "mallard", "password": "correct-horse"})
    assert failed.status_code == 401
    with Session() as db:
        assert db.get(RemoteUser, user_id).password_hash == tampered
        db.get(RemoteUser, user_id).password_hash = original
        db.commit()
        rows = db.query(RemoteAuditEvent).all()
        text = json.dumps([{"event": row.event, "user_id": row.user_id} for row in rows])
    assert "correct-horse" not in text
    assert "login_success" in text
    assert "login_failure" in text

    fresh = login("mallard", "correct-horse")
    with Session() as db:
        from app.models.remote_drive import RemoteSession

        row = db.get(RemoteSession, fresh["session_id"])
        row.expires_unix = 1
        db.commit()
    expired = client.get("/remote/drives", headers={"Authorization": f"Bearer {fresh['session_id']}"})
    assert expired.status_code == 401
    assert error_code(expired)[0] == "unauthenticated"


test("logical paths reject traversal and host paths", test_paths_fail_closed)
test("request limiter resets instead of locking out", test_request_limiter_is_bounded)
test("server errors hide infrastructure details", test_server_errors_hide_infrastructure)
test("remote drive isolates users and versions", test_accounts_and_drive_isolation)

print(f"\n{passed} remote drive tests passed")
