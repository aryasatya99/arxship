"""Public /api/v1 contract tests. SQLite only. They do not touch RAG tables."""

import test_guard as _guard  # first: refuses any database but the test one

import json
import tempfile
from pathlib import Path

from fastapi.testclient import TestClient
from sqlalchemy import create_engine
from sqlalchemy.orm import sessionmaker
from sqlalchemy.pool import StaticPool

from app.db.database import get_db
from app.main import MAX_PUBLIC_FILE_BYTES, MAX_PUBLIC_JSON_BYTES, app
from app.models.remote_drive import REMOTE_TABLES, RemoteAuditEvent, RemoteSession
from app.services.remote_drive import logical_path, RemoteError

engine = create_engine(
    "sqlite://",
    connect_args={"check_same_thread": False},
    poolclass=StaticPool,
)
for table in REMOTE_TABLES:
    table.create(engine)
Session = sessionmaker(bind=engine)
app.state.remote_blob_root = Path(tempfile.mkdtemp(prefix="arxship-public-"))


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


def register(username, password):
    response = client.post("/api/v1/auth/register", json={"username": username, "password": password})
    assert response.status_code == 200, response.text
    assert response.json()["user_id"].startswith("usr_")
    return response.json()


def login(username, password):
    response = client.post("/api/v1/auth/login", json={"username": username, "password": password})
    assert response.status_code == 200, response.text
    body = response.json()
    assert body["session_id"].startswith("ses_")
    return body


def auth(username, password):
    return {"Authorization": f"Bearer {login(username, password)['session_id']}"}


def create_drive(headers, name="Project Drive"):
    response = client.post(
        "/api/v1/drives",
        headers={**headers, "Idempotency-Key": operation_id()},
        json={"name": name},
    )
    assert response.status_code == 200, response.text
    body = response.json()
    assert body["drive_id"].startswith("drv_")
    assert "var/" not in response.text
    assert "postgres" not in response.text.lower()
    return body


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


def error(response):
    body = response.json()
    assert set(body) == {"error"}
    assert {"code", "message", "request_id"} <= set(body["error"])
    assert set(body["error"]) <= {"code", "message", "request_id", "conflict"}
    assert body["error"]["request_id"].startswith("req_")
    assert len(body["error"]["request_id"]) == 20
    return body["error"]


def assert_safe(text):
    lowered = text.lower()
    for forbidden in ("traceback", "sqlalchemy", "postgres", "password", "remote-blobs", "/users/", "argon2"):
        assert forbidden not in lowered, forbidden


def test_authentication_boundary():
    missing = client.get("/api/v1/drives")
    assert missing.status_code == 401
    assert error(missing)["code"] == "authentication_required"

    malformed = client.get("/api/v1/drives", headers={"Authorization": "Bearer not-a-session"})
    assert malformed.status_code == 401
    assert error(malformed)["code"] == "authentication_required"

    register("api-owner", "correct-horse")
    session = login("api-owner", "correct-horse")
    with Session() as db:
        row = db.get(RemoteSession, session["session_id"])
        row.expires_unix = 1
        db.commit()
    expired = client.get("/api/v1/drives", headers={"Authorization": f"Bearer {session['session_id']}"})
    assert expired.status_code == 401
    assert error(expired)["code"] == "authentication_required"

    failed = client.post("/api/v1/auth/login", json={"username": "api-owner", "password": "wrong-password-1"})
    unknown = client.post("/api/v1/auth/login", json={"username": "missing-user", "password": "correct-horse"})
    assert error(failed)["code"] == "authentication_failed"
    assert failed.json()["error"]["message"] == unknown.json()["error"]["message"]
    assert_safe(failed.text)
    assert_safe(unknown.text)

    spoofed = client.post(
        "/api/v1/drives",
        headers=auth("api-owner", "correct-horse"),
        json={"name": "Spoofed", "owner_user_id": "usr_0000000000000000", "user_id": "usr_0000000000000000"},
    )
    assert spoofed.status_code == 400
    assert error(spoofed)["code"] == "invalid_request"


def test_authorization_and_versions():
    owner = auth("api-owner", "correct-horse")
    register("api-other", "other-password")
    stranger = auth("api-other", "other-password")
    drive = create_drive(owner, "Owner Drive")
    other_drive = create_drive(stranger, "Other Drive")
    drive_id = drive["drive_id"]
    generation = drive["generation"]

    hidden = client.get(f"/api/v1/drives/{drive_id}", headers=stranger)
    missing = client.get("/api/v1/drives/drv_0123456789abcdef", headers=stranger)
    assert hidden.status_code == 403
    assert missing.status_code == 403
    assert error(hidden)["message"] == error(missing)["message"] == "Drive is not available"
    assert drive_id not in client.get("/api/v1/drives", headers=stranger).text

    folder = client.post(
        f"/api/v1/drives/{drive_id}/folders",
        headers={**owner, "Idempotency-Key": operation_id()},
        json={"relative_path": "notes", "expected_generation": generation},
    )
    assert folder.status_code == 200, folder.text
    generation = folder.json()["generation"]
    created = write_file(owner, drive_id, "notes/a.txt", b"alpha", generation)
    assert created.status_code == 200, created.text
    body = created.json()
    generation = body["generation"]
    version_id = body["version_id"]
    assert version_id.startswith("ver_")
    assert body["file_id"].startswith("fil_")
    assert "content_hash" not in created.text

    for path in (
        f"/api/v1/drives/{drive_id}/content?path=notes/a.txt",
        f"/api/v1/drives/{drive_id}/stat?path=notes/a.txt",
        f"/api/v1/drives/{drive_id}/versions?path=notes/a.txt",
        f"/api/v1/drives/{drive_id}/versions/{version_id}",
    ):
        denied = client.get(path, headers=stranger)
        assert denied.status_code == 403, path
        assert error(denied)["code"] == "forbidden"

    denied_write = write_file(stranger, drive_id, "notes/a.txt", b"nope", generation, version_id)
    assert denied_write.status_code == 403
    denied_restore = client.post(
        f"/api/v1/drives/{drive_id}/restore",
        headers={**stranger, "Idempotency-Key": operation_id()},
        json={"relative_path": "notes/a.txt", "version_id": version_id, "expected_generation": generation},
    )
    assert denied_restore.status_code == 403

    folder = client.post(
        f"/api/v1/drives/{drive_id}/folders",
        headers={**owner, "Idempotency-Key": operation_id()},
        json={"relative_path": "notes/nested", "expected_generation": generation},
    )
    assert folder.status_code == 200, folder.text
    generation = folder.json()["generation"]
    assert folder.json()["file_id"].startswith("fld_")
    denied_folder = client.get(f"/api/v1/drives/{drive_id}/stat", headers=stranger, params={"path": "notes/nested"})
    assert denied_folder.status_code == 403

    changed = write_file(owner, drive_id, "notes/a.txt", b"beta", generation, version_id)
    assert changed.status_code == 200, changed.text
    generation = changed.json()["generation"]
    second = changed.json()["version_id"]
    stale = write_file(owner, drive_id, "notes/a.txt", b"gamma", drive["generation"], version_id)
    assert stale.status_code == 409
    assert error(stale)["code"] == "conflict"
    current = client.get(f"/api/v1/drives/{drive_id}/content", headers=owner, params={"path": "notes/a.txt"})
    assert current.status_code == 200
    assert current.content == b"beta"

    stale_version = write_file(owner, drive_id, "notes/a.txt", b"gamma", generation, version_id)
    assert stale_version.status_code == 409
    assert client.get(f"/api/v1/drives/{drive_id}/content", headers=owner, params={"path": "notes/a.txt"}).content == b"beta"

    old = client.get(f"/api/v1/drives/{drive_id}/versions/{version_id}", headers=owner)
    assert old.status_code == 200
    assert old.content == b"alpha"
    restored = client.post(
        f"/api/v1/drives/{drive_id}/restore",
        headers={**owner, "Idempotency-Key": operation_id()},
        json={"relative_path": "notes/a.txt", "version_id": version_id, "expected_generation": generation},
    )
    assert restored.status_code == 200, restored.text
    generation = restored.json()["generation"]
    assert restored.json()["version_id"] not in {version_id, second}
    assert client.get(f"/api/v1/drives/{drive_id}/versions/{version_id}", headers=owner).content == b"alpha"
    removed = client.delete(f"/api/v1/drives/{drive_id}/versions/{version_id}", headers=owner)
    assert removed.status_code == 405

    listed = client.get("/api/v1/drives", headers=owner)
    assert drive_id in listed.text
    assert other_drive["drive_id"] not in listed.text
    one = client.get(f"/api/v1/drives/{drive_id}", headers=owner)
    assert one.status_code == 200
    assert one.json()["owner_id"].startswith("usr_")
    assert one.json()["name"] == "Owner Drive"
    assert "created_at" in one.json() and "updated_at" in one.json()


def test_paths_pagination_idempotency_and_limits():
    owner = auth("api-owner", "correct-horse")
    drive = create_drive(owner, "Paged Drive")
    drive_id = drive["drive_id"]
    generation = drive["generation"]

    for value in ("../secret", "/etc/passwd", "a\\b", "a\0b", "a/%2e%2e/b", "~/vault", "C:/secret", "a//b", ".", ".."):
        response = client.get(f"/api/v1/drives/{drive_id}/items", headers=owner, params={"path": value})
        assert response.status_code == 400, value
        assert error(response)["code"] == "invalid_path"
        assert_safe(response.text)

    nested = write_file(owner, drive_id, "notes/nested/a.txt", b"one", generation)
    assert nested.status_code == 404
    parent = client.post(
        f"/api/v1/drives/{drive_id}/folders",
        headers={**owner, "Idempotency-Key": operation_id()},
        json={"relative_path": "notes", "expected_generation": generation},
    )
    assert parent.status_code == 200, parent.text
    generation = parent.json()["generation"]
    nested = write_file(owner, drive_id, "notes/a.txt", b"one", generation)
    assert nested.status_code == 200, nested.text
    generation = nested.json()["generation"]

    long_path = "a" * 1025
    too_long = client.get(f"/api/v1/drives/{drive_id}/items", headers=owner, params={"path": long_path})
    assert too_long.status_code == 400
    assert error(too_long)["code"] == "invalid_path"

    names = []
    for index, payload in enumerate((b"one", b"two", b"three")):
        written = write_file(owner, drive_id, f"file-{index}.txt", payload, generation)
        assert written.status_code == 200, written.text
        generation = written.json()["generation"]
        names.append(f"file-{index}.txt")
    page = client.get(f"/api/v1/drives/{drive_id}/items", headers=owner, params={"limit": 1})
    assert page.status_code == 200, page.text
    assert len(page.json()["items"]) == 1
    cursor = page.json()["next_cursor"]
    assert cursor
    second = client.get(f"/api/v1/drives/{drive_id}/items", headers=owner, params={"limit": 1, "cursor": cursor})
    assert len(second.json()["items"]) == 1
    assert second.json()["items"][0]["relative_path"] != page.json()["items"][0]["relative_path"]
    bad_cursor = client.get(f"/api/v1/drives/{drive_id}/items", headers=owner, params={"cursor": "%%%"})
    assert bad_cursor.status_code == 400
    assert error(bad_cursor)["code"] == "invalid_request"
    huge_page = client.get(f"/api/v1/drives/{drive_id}/items", headers=owner, params={"limit": 1000})
    assert huge_page.status_code == 400
    assert error(huge_page)["code"] == "invalid_request"

    versions = client.get(
        f"/api/v1/drives/{drive_id}/versions",
        headers=owner,
        params={"path": "file-0.txt", "limit": 1},
    )
    assert versions.status_code == 200
    assert len(versions.json()["versions"]) == 1

    key = operation_id()
    current_version = nested_version(owner, drive_id, "file-0.txt")
    first = write_file(owner, drive_id, "file-0.txt", b"same", generation, current_version, key)
    assert first.status_code == 200, first.text
    replay = write_file(owner, drive_id, "file-0.txt", b"same", generation, current_version, key)
    assert replay.status_code == 200, replay.text
    assert replay.json()["version_id"] == first.json()["version_id"]
    clash = write_file(owner, drive_id, "file-0.txt", b"different", generation, current_version, key)
    assert clash.status_code == 409
    assert error(clash)["code"] == "conflict"
    assert "different" not in clash.text
    assert client.get(f"/api/v1/drives/{drive_id}/content", headers=owner, params={"path": "file-0.txt"}).content == b"same"

    stranger = auth("api-other", "other-password")
    other = create_drive(stranger, "Key Drive")
    stolen = write_file(stranger, other["drive_id"], "other.txt", b"same", other["generation"], "", key)
    assert stolen.status_code == 409
    assert drive_id not in stolen.text
    assert_safe(stolen.text)

    oversized = client.post(
        "/api/v1/drives",
        headers={**owner, "Idempotency-Key": operation_id()},
        content=b'{"name":"' + (b"a" * (MAX_PUBLIC_JSON_BYTES + 8)),
    )
    assert oversized.status_code == 400
    assert error(oversized)["code"] == "invalid_request"
    assert_safe(oversized.text)

    huge = write_file(owner, drive_id, "huge.bin", b"a" * (MAX_PUBLIC_FILE_BYTES + 1), generation)
    assert huge.status_code == 400
    assert error(huge)["code"] == "invalid_request"


def nested_version(headers, drive_id, path):
    listed = client.get(f"/api/v1/drives/{drive_id}/versions", headers=headers, params={"path": path})
    assert listed.status_code == 200, listed.text
    return listed.json()["versions"][-1]["version_id"]


def test_audit_openapi_and_internal_boundary():
    owner = auth("api-owner", "correct-horse")
    created = client.post(
        "/api/v1/drives",
        headers={**owner, "Idempotency-Key": operation_id()},
        json={"name": "Audit Drive"},
    )
    request_id = created.headers["x-request-id"]
    assert request_id.startswith("req_")
    with Session() as db:
        rows = db.query(RemoteAuditEvent).all()
        dumped = json.dumps(
            [
                {
                    "event": row.event,
                    "user_id": row.user_id,
                    "request_id": row.request_id,
                    "resource": row.resource,
                }
                for row in rows
            ]
        )
    assert "drive_created" in dumped
    assert request_id in dumped
    assert "correct-horse" not in dumped
    assert "ses_" not in dumped
    assert_safe(dumped)

    schema = client.get("/openapi.json")
    assert schema.status_code == 200
    paths = schema.json()["paths"]
    for path in (
        "/api/v1/auth/register",
        "/api/v1/auth/login",
        "/api/v1/auth/logout",
        "/api/v1/drives",
        "/api/v1/drives/{drive_id}",
        "/api/v1/drives/{drive_id}/items",
        "/api/v1/drives/{drive_id}/stat",
        "/api/v1/drives/{drive_id}/content",
        "/api/v1/drives/{drive_id}/folders",
        "/api/v1/drives/{drive_id}/rename",
        "/api/v1/drives/{drive_id}/move",
        "/api/v1/drives/{drive_id}/delete",
        "/api/v1/drives/{drive_id}/versions",
        "/api/v1/drives/{drive_id}/versions/{version_id}",
        "/api/v1/drives/{drive_id}/restore",
        "/api/v1/drives/{drive_id}/changes",
    ):
        assert path in paths, path
    assert "/remote/drives" not in paths
    assert "/chat" not in paths
    assert "/documents/upload" not in paths
    description = schema.json()["info"]["description"]
    assert "Idempotency-Key" in description
    assert "409" in description

    internal = client.post("/remote/login", json={"username": "api-owner", "password": "wrong-password-1"})
    assert internal.status_code == 401
    assert internal.json()["error"]["code"] == "unauthenticated"
    assert "request_id" not in internal.json()["error"]

    try:
        logical_path("a\0b")
    except RemoteError as failure:
        assert failure.status == 400
    else:
        raise AssertionError("null path was accepted")


test("authentication boundary", test_authentication_boundary)
test("authorization and versions", test_authorization_and_versions)
test("paths pagination idempotency and limits", test_paths_pagination_idempotency_and_limits)
test("audit openapi and internal boundary", test_audit_openapi_and_internal_boundary)
print(f"{passed} passed")
