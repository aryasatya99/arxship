"""Byte-range reads. SQLite and an in-memory provider. No cloud credentials."""

import test_guard as _guard  # first: refuses any database but the test one

import hashlib
import tempfile
from pathlib import Path

from fastapi.testclient import TestClient
from sqlalchemy import create_engine
from sqlalchemy.orm import sessionmaker
from sqlalchemy.pool import StaticPool

from app.db.database import get_db
from app.main import app
from app.models.remote_drive import REMOTE_TABLES, RemoteDrive
from app.services.remote_drive import MAX_RANGE_BYTES
from app.services.storage_provider import (
    LocalBlobProvider,
    MemoryObjectTransport,
    ProviderRegistry,
    S3CompatibleProvider,
)

passed = 0


def test(name, fn):
    global passed
    fn()
    passed += 1
    print("ok", name)


def test_provider_ranges_do_not_read_the_whole_object():
    root = Path(tempfile.mkdtemp(prefix="arxship-range-local-"))
    payload = b"abcdefghijklmnopqrstuvwxyz"
    digest = hashlib.sha256(payload).hexdigest()
    local = LocalBlobProvider(root)
    local.put(digest, payload)
    assert local.get_range(digest, 0, 0) == b"a"
    assert local.get_range(digest, 4, 7) == b"efgh"
    assert local.get_range(digest, 23, 25) == b"xyz"
    assert local.get_range(digest, 25, 25) == b"z"
    assert local.get(digest) == payload

    transport = MemoryObjectTransport()
    remote = S3CompatibleProvider(
        transport,
        bucket="range-bucket",
        prefix="keys",
        endpoint="https://s3.internal.example",
        access_key="AKIA_TEST",
        secret_key="super-secret-value",
    )
    remote.put(digest, payload)
    assert remote.get_range(digest, 0, 3) == b"abcd"
    assert transport.full_reads == 0
    assert transport.range_reads == [(0, 3)]
    assert "super-secret-value" not in str(remote)


def test_http_ranges():
    engine = create_engine("sqlite://", connect_args={"check_same_thread": False}, poolclass=StaticPool)
    for table in REMOTE_TABLES:
        table.create(engine)
    Session = sessionmaker(bind=engine)
    root = Path(tempfile.mkdtemp(prefix="arxship-range-api-"))
    transport = MemoryObjectTransport()
    registry = ProviderRegistry.local_only(root)
    registry.install(
        "prv_s3",
        S3CompatibleProvider(
            transport,
            bucket="range-bucket",
            prefix="keys",
            endpoint="https://s3.internal.example",
            access_key="AKIA_TEST",
            secret_key="super-secret-value",
        ),
    )
    app.state.remote_blob_root = root
    app.state.storage_providers = registry

    def override_db():
        db = Session()
        try:
            yield db
        finally:
            db.close()

    app.dependency_overrides[get_db] = override_db
    client = TestClient(app)
    assert client.post("/api/v1/auth/register", json={"username": "range-user", "password": "correct-horse"}).status_code == 200
    assert client.post("/api/v1/auth/register", json={"username": "range-other", "password": "other-password"}).status_code == 200
    owner = {"Authorization": f"Bearer {client.post('/api/v1/auth/login', json={'username': 'range-user', 'password': 'correct-horse'}).json()['session_id']}"}
    stranger = {"Authorization": f"Bearer {client.post('/api/v1/auth/login', json={'username': 'range-other', 'password': 'other-password'}).json()['session_id']}"}
    created = client.post("/api/v1/drives", headers={**owner, "Idempotency-Key": "op_" + "ab" * 16}, json={"name": "Ranges"})
    assert created.status_code == 200, created.text
    drive_id = created.json()["drive_id"]
    generation = created.json()["generation"]
    payload = b"abcdefghijklmnopqrstuvwxyz"
    written = client.put(
        f"/api/v1/drives/{drive_id}/content",
        headers={
            **owner,
            "Idempotency-Key": "op_" + "cd" * 16,
            "X-Arxship-Path": "a.txt",
            "X-Arxship-Expected-Generation": generation,
        },
        content=payload,
    )
    assert written.status_code == 200, written.text

    full = client.get(f"/api/v1/drives/{drive_id}/content", headers=owner, params={"path": "a.txt"})
    assert full.status_code == 200
    assert full.content == payload
    assert full.headers["accept-ranges"] == "bytes"
    assert "content-range" not in full.headers

    def ranged(header):
        return client.get(
            f"/api/v1/drives/{drive_id}/content",
            headers={**owner, "Range": header},
            params={"path": "a.txt"},
        )

    first = ranged("bytes=0-0")
    assert first.status_code == 206
    assert first.content == b"a"
    assert first.headers["content-range"] == "bytes 0-0/26"
    assert first.headers["content-length"] == "1"
    assert first.headers["accept-ranges"] == "bytes"
    middle = ranged("bytes=4-7")
    assert middle.status_code == 206 and middle.content == b"efgh"
    final = ranged("bytes=23-25")
    assert final.status_code == 206 and final.content == b"xyz"
    boundary = ranged("bytes=25-25")
    assert boundary.status_code == 206 and boundary.content == b"z"
    for header in ("bytes=0-26", "bytes=5-4", "bytes=0-", "bytes=-1", "bytes=0-1,2-3"):
        rejected = ranged(header)
        assert rejected.status_code == 416, header
        assert rejected.json()["error"]["code"] == "invalid_request"
        assert "super-secret-value" not in rejected.text
        assert "/etc" not in rejected.text

    empty = client.put(
        f"/api/v1/drives/{drive_id}/content",
        headers={
            **owner,
            "Idempotency-Key": "op_" + "ef" * 16,
            "X-Arxship-Path": "empty.txt",
            "X-Arxship-Expected-Generation": written.json()["generation"],
        },
        content=b"",
    )
    assert empty.status_code == 200, empty.text
    empty_full = client.get(f"/api/v1/drives/{drive_id}/content", headers=owner, params={"path": "empty.txt"})
    assert empty_full.status_code == 200 and empty_full.content == b""
    empty_range = client.get(
        f"/api/v1/drives/{drive_id}/content",
        headers={**owner, "Range": "bytes=0-0"},
        params={"path": "empty.txt"},
    )
    assert empty_range.status_code == 416

    hidden = client.get(
        f"/api/v1/drives/{drive_id}/content",
        headers={**stranger, "Range": "bytes=0-3"},
        params={"path": "a.txt"},
    )
    assert hidden.status_code == 403
    assert hidden.json()["error"]["code"] == "forbidden"
    missing = client.get(
        f"/api/v1/drives/{drive_id}/content",
        headers={**owner, "Range": "bytes=0-1"},
        params={"path": "missing.txt"},
    )
    assert missing.status_code == 404

    wide = b"x" * (MAX_RANGE_BYTES + 2)
    wide_write = client.put(
        f"/api/v1/drives/{drive_id}/content",
        headers={
            **owner,
            "Idempotency-Key": "op_" + "11" * 16,
            "X-Arxship-Path": "wide.bin",
            "X-Arxship-Expected-Generation": empty.json()["generation"],
        },
        content=wide,
    )
    assert wide_write.status_code == 200, wide_write.text
    too_wide = client.get(
        f"/api/v1/drives/{drive_id}/content",
        headers={**owner, "Range": f"bytes=0-{MAX_RANGE_BYTES}"},
        params={"path": "wide.bin"},
    )
    assert too_wide.status_code == 416
    allowed = client.get(
        f"/api/v1/drives/{drive_id}/content",
        headers={**owner, "Range": f"bytes=0-{MAX_RANGE_BYTES - 1}"},
        params={"path": "wide.bin"},
    )
    assert allowed.status_code == 206
    assert len(allowed.content) == MAX_RANGE_BYTES
    assert allowed.content == b"x" * MAX_RANGE_BYTES

    with Session() as db:
        row = db.get(RemoteDrive, drive_id)
        row.provider_id = "prv_s3"
        db.commit()
    transport.failure = "timeout"
    failed = ranged("bytes=0-3")
    assert failed.status_code == 500
    assert failed.json()["error"]["code"] == "server_error"
    assert "super-secret-value" not in failed.text
    assert "s3.internal" not in failed.text


test("provider ranges do not read the whole object", test_provider_ranges_do_not_read_the_whole_object)
test("http ranges", test_http_ranges)
print(f"{passed} passed")
