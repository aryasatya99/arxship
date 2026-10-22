"""Storage provider tests. SQLite and an in-memory S3 stand-in. No cloud credentials."""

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
from app.services.remote_drive import RemoteDriveService, RemoteError, call
from app.services.storage_provider import (
    LocalBlobProvider,
    MemoryObjectTransport,
    ProviderFailure,
    ProviderRegistry,
    S3CompatibleProvider,
    provider_from_mapping,
    registry_for,
)

SECRET = "super-secret-value"
ENDPOINT = "https://s3.internal.example"


def assert_safe(text: str) -> None:
    lowered = text.lower()
    for forbidden in (SECRET, "akia", ENDPOINT, "postgres://", "traceback", "remote-blobs"):
        assert forbidden not in lowered, forbidden


passed = 0


def test(name, fn):
    global passed
    fn()
    passed += 1
    print("ok", name)


def test_local_provider_is_content_addressed():
    root = Path(tempfile.mkdtemp(prefix="arxship-local-blob-"))
    provider = LocalBlobProvider(root)
    digest = hashlib.sha256(b"alpha").hexdigest()
    provider.put(digest, b"alpha")
    assert provider.get(digest) == b"alpha"
    assert provider.exists(digest)
    assert provider.head(digest) == {"size_bytes": 5}
    provider.delete(digest)
    assert provider.exists(digest) is False
    try:
        provider.put("../" + digest, b"nope")
    except ProviderFailure as error:
        assert error.kind == "configuration"
    else:
        raise AssertionError("escaped digest was stored")
    assert list(root.glob("*")) == [] or all(item.name.startswith(".") for item in root.iterdir())


def test_s3_key_is_server_digest_and_secrets_stay_hidden():
    transport = MemoryObjectTransport()
    provider = S3CompatibleProvider(
        transport,
        bucket="drive-bucket",
        prefix="objects",
        endpoint=ENDPOINT,
        region="us-east-1",
        access_key="AKIA_TEST",
        secret_key=SECRET,
    )
    digest = "cd" * 32
    provider.put(digest, b"beta")
    assert transport.objects[("drive-bucket", f"objects/{digest}")] == b"beta"
    assert provider.get(digest) == b"beta"
    assert "notes/a.txt" not in next(iter(transport.objects))[1]
    assert str(provider) == "S3CompatibleProvider(configured)"
    assert SECRET not in str(provider)
    redacted = str(provider.redacted())
    assert_safe(redacted)
    try:
        provider.put("notes/a.txt", b"nope")
    except ProviderFailure as error:
        assert error.kind == "configuration"
        assert_safe(str(error))
    else:
        raise AssertionError("client path became an object key")


def test_providers_do_not_read_each_other():
    root = Path(tempfile.mkdtemp(prefix="arxship-provider-a-"))
    local = LocalBlobProvider(root)
    transport = MemoryObjectTransport()
    remote = S3CompatibleProvider(transport, bucket="other-bucket", prefix="b", secret_key=SECRET, endpoint=ENDPOINT, access_key="AKIA_TEST")
    digest = "ef" * 32
    local.put(digest, b"local-only")
    try:
        remote.get(digest)
    except ProviderFailure as error:
        assert error.kind == "not_found"
    else:
        raise AssertionError("provider B read provider A")
    assert not any(root.iterdir()) or digest in {item.name for item in root.iterdir()}
    assert ("other-bucket", f"b/{digest}") not in transport.objects


def test_configuration_rejects_partial_and_unsafe_prefix():
    assert provider_from_mapping({"bucket": "only-bucket"}) is None
    try:
        S3CompatibleProvider(MemoryObjectTransport(), bucket="bucket", prefix="../escape", secret_key=SECRET)
    except ProviderFailure as error:
        assert error.kind == "configuration"
        assert_safe(str(error))
    else:
        raise AssertionError("unsafe prefix was accepted")
    registry = registry_for(Path(tempfile.mkdtemp(prefix="arxship-reg-")), {})
    assert registry.get("prv_s3") is None
    assert registry.default_id == "prv_local"


def test_drive_uses_its_provider_and_hides_infrastructure():
    engine = create_engine("sqlite://", connect_args={"check_same_thread": False}, poolclass=StaticPool)
    for table in REMOTE_TABLES:
        table.create(engine)
    Session = sessionmaker(bind=engine)
    root = Path(tempfile.mkdtemp(prefix="arxship-drive-local-"))
    transport = MemoryObjectTransport()
    registry = ProviderRegistry.local_only(root)
    registry.install(
        "prv_s3",
        S3CompatibleProvider(
            transport,
            bucket="isolated-bucket",
            prefix="keys",
            endpoint=ENDPOINT,
            access_key="AKIA_TEST",
            secret_key=SECRET,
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
    created = client.post("/api/v1/auth/register", json={"username": "store-user", "password": "correct-horse"})
    assert created.status_code == 200, created.text
    logged = client.post("/api/v1/auth/login", json={"username": "store-user", "password": "correct-horse"})
    token = logged.json()["session_id"]
    headers = {"Authorization": f"Bearer {token}", "Idempotency-Key": "op_" + "ab" * 16}
    drive = client.post("/api/v1/drives", headers=headers, json={"name": "Stored"})
    assert drive.status_code == 200, drive.text
    body = drive.json()
    assert_safe(drive.text)
    assert "provider" not in body
    assert "bucket" not in body
    drive_id = body["drive_id"]
    generation = body["generation"]

    with Session() as db:
        row = db.get(RemoteDrive, drive_id)
        assert row.provider_id == "prv_local"
        row.provider_id = "prv_s3"
        db.commit()

    written = client.put(
        f"/api/v1/drives/{drive_id}/content",
        headers={
            **headers,
            "Idempotency-Key": "op_" + "cd" * 16,
            "X-Arxship-Path": "notes/a.txt",
            "X-Arxship-Expected-Generation": generation,
        },
        content=b"from-s3",
    )
    assert written.status_code == 404 or written.status_code == 200, written.text
    if written.status_code == 404:
        folder = client.post(
            f"/api/v1/drives/{drive_id}/folders",
            headers={**headers, "Idempotency-Key": "op_" + "ef" * 16},
            json={"relative_path": "notes", "expected_generation": generation},
        )
        assert folder.status_code == 200, folder.text
        generation = folder.json()["generation"]
        written = client.put(
            f"/api/v1/drives/{drive_id}/content",
            headers={
                **headers,
                "Idempotency-Key": "op_" + "cd" * 16,
                "X-Arxship-Path": "notes/a.txt",
                "X-Arxship-Expected-Generation": generation,
            },
            content=b"from-s3",
        )
    assert written.status_code == 200, written.text
    assert_safe(written.text)
    assert transport.objects
    assert all(key[0] == "isolated-bucket" and key[1].startswith("keys/") for key in transport.objects)
    assert not any(item.name == "notes" for item in root.rglob("*"))

    transport.failure = "timeout"
    failed = client.put(
        f"/api/v1/drives/{drive_id}/content",
        headers={
            **headers,
            "Idempotency-Key": "op_" + "11" * 16,
            "X-Arxship-Path": "other.txt",
            "X-Arxship-Expected-Generation": written.json()["generation"],
        },
        content=b"nope",
    )
    assert failed.status_code == 500
    assert failed.json()["error"]["code"] == "server_error"
    assert_safe(failed.text)

    spoiled = client.post(
        "/api/v1/drives",
        headers={**headers, "Idempotency-Key": "op_" + "22" * 16},
        json={"name": "Nope", "bucket": "other-bucket", "endpoint": ENDPOINT, "secret_key": SECRET},
    )
    assert spoiled.status_code == 400
    assert_safe(spoiled.text)


def test_metadata_commit_failure_does_not_publish_the_file():
    engine = create_engine("sqlite://", connect_args={"check_same_thread": False}, poolclass=StaticPool)
    for table in REMOTE_TABLES:
        table.create(engine)
    Session = sessionmaker(bind=engine)
    db = Session()
    root = Path(tempfile.mkdtemp(prefix="arxship-orphan-"))
    service = RemoteDriveService(db, root)
    service.register("commit-user", "correct-horse")
    session = service.login("commit-user", "correct-horse")
    drive = service.create_drive(session["session_id"], "op_" + "33" * 16, "Commit")

    def explode():
        raise RuntimeError("postgresql://vfs:secret@localhost/vfs")

    db.commit = explode
    error = None
    try:
        call(
            lambda: service.write_file(
                session["session_id"],
                drive["drive_id"],
                "a.txt",
                b"orphan",
                drive["generation"],
                "",
                "op_" + "44" * 16,
            )
        )
    except RemoteError as failure:
        error = failure
    assert error is not None
    assert error.status == 500
    assert_safe(error.message)
    db.rollback()
    listed = service.list_items(session["session_id"], drive["drive_id"], "")
    assert listed["items"] == []


test("local provider is content addressed", test_local_provider_is_content_addressed)
test("s3 key is a server digest and secrets stay hidden", test_s3_key_is_server_digest_and_secrets_stay_hidden)
test("providers do not read each other", test_providers_do_not_read_each_other)
test("configuration rejects partial and unsafe prefix", test_configuration_rejects_partial_and_unsafe_prefix)
test("drive uses its provider and hides infrastructure", test_drive_uses_its_provider_and_hides_infrastructure)
test("metadata commit failure does not publish the file", test_metadata_commit_failure_does_not_publish_the_file)
print(f"{passed} passed")
