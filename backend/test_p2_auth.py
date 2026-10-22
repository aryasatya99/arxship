"""P2 hardening: session identity for AI/upload routes and runtime DB privileges.

Every check inspects application state: status codes, which DB user's rows
changed, what the provider received, and what the runtime role may do.
Uses a scratch vault (never ~/ARXSHIP-Vault), the dev database, and local
Ollama embeddings; rows created here are removed at the end.
"""

import test_guard as _guard  # first: refuses any database but the test one
_guard.require_ollama("nomic-embed-text")

import asyncio
import json
import secrets
import shutil

from fastapi.testclient import TestClient
from sqlalchemy import text
from sqlalchemy.exc import DBAPIError

from app.db.database import SessionLocal, engine
from app.main import app
from app.services import ai_providers
from app.services.ai_providers import AIProvider, Availability
from app.services.ai_providers.base import CHAT, STRUCTURED
from app.services.arxship_session import SIGN_IN, authenticate
from app.services.rag_scope import AskContext
from app.services.rag_service import search_documents
from session_fixture import ScratchVault, bearer

RUN = secrets.token_hex(4)
VAULT = ScratchVault()
A = VAULT.account(f"p2-a-{RUN}")
B = VAULT.account(f"p2-b-{RUN}")
TOKEN_A = VAULT.session(A)
TOKEN_B = VAULT.session(B)
EMAIL_A = f"{A['principal_id']}@principal.arxship"
EMAIL_B = f"{B['principal_id']}@principal.arxship"
MARK = f"P2MARK{RUN}"
client = TestClient(app)


class RecordingModel(AIProvider):
    id = "ollama"
    name = "Ollama Local"
    capabilities = frozenset({CHAT, STRUCTURED})

    def __init__(self):
        self.calls = []

    def model(self):
        return "recording"

    async def availability(self):
        return Availability(True, "Available")

    async def _complete(self, system, prompt, structured, max_tokens):
        self.calls.append(prompt)
        return '{"action_type":"rename"}' if structured else "Answer from the scoped file."


def with_model(run):
    model = RecordingModel()
    original = ai_providers.PROVIDERS["ollama"]
    ai_providers.PROVIDERS["ollama"] = model
    try:
        return run(), model
    finally:
        ai_providers.PROVIDERS["ollama"] = original


def chat_body(path="Notes/a.txt", body=None, email=None):
    payload = {
        "prompt": "What does it say?",
        "use_rag": True,
        "provider": "ollama",
        "context": {"scope": "file", "location": "drive", "relative_path": path},
        "sources": [{
            "location": "drive", "relative_path": path, "filename": path.split("/")[-1],
            "file_type": "txt", "source_type": "plain_text", "text": body or f"{MARK} notes",
        }],
    }
    if email is not None:
        payload["email"] = email
    return payload


PROPOSAL = {"prompt": "Rename this file to b.txt", "action_type": "rename", "resource_id": "Notes/a.txt", "provider": "ollama"}

BAD_HEADERS = [
    {},
    {"Authorization": ""},
    {"Authorization": "Bearer"},
    {"Authorization": f"Basic {TOKEN_A}"},
    {"Authorization": "Bearer ses_" + "0" * 64},
    {"Authorization": "Bearer " + TOKEN_A.upper()},
    {"Authorization": "Bearer ../../ses_x"},
    {"Authorization": "Bearer " + A["principal_id"]},
    {"X-Arxship-Email": EMAIL_A},
]


def db_user_id(email):
    with engine.connect() as connection:
        return connection.execute(text("SELECT id FROM users WHERE email = :e"), {"e": email}).scalar()


def test_unauthenticated_chat_is_401_and_reaches_no_provider():
    for headers in BAD_HEADERS:
        (response), model = with_model(lambda: client.post("/chat", json=chat_body(email=EMAIL_A), headers=headers))
        assert response.status_code == 401, headers
        assert response.json() == {"detail": SIGN_IN}, "no internal auth detail"
        assert model.calls == [], "the provider was not called"
    # Even without a context or a body, auth comes first.
    assert client.post("/chat", json={}).status_code == 401


def test_authenticated_chat_uses_the_session_identity():
    response, model = with_model(lambda: client.post("/chat", json=chat_body(), headers=bearer(TOKEN_A)))
    assert response.status_code == 200, response.text
    assert MARK in model.calls[0]
    assert response.json()["user_id"] == db_user_id(EMAIL_A)


def test_forged_email_cannot_impersonate_another_user():
    # B indexes a private file through their own session.
    secret = f"BSECRET{RUN}"
    response, _ = with_model(lambda: client.post("/chat", json=chat_body("Private/b.txt", secret), headers=bearer(TOKEN_B)))
    assert response.status_code == 200
    rows_b = row_count(EMAIL_B)
    # A sends B's email (and unrelated ones); the session still says A.
    forged_users = forged_user_count()
    for forged in (EMAIL_B, "test@vfs.ai", "admin@arxship"):
        response, model = with_model(lambda: client.post(
            "/chat", json=chat_body("Private/b.txt", "A's own text", email=forged), headers=bearer(TOKEN_A)))
        assert response.status_code == 200
        assert response.json()["user_id"] == db_user_id(EMAIL_A) != db_user_id(EMAIL_B)
        assert secret not in json.dumps(response.json()) and all(secret not in call for call in model.calls)
    assert row_count(EMAIL_B) == rows_b, "B's index was not touched"
    assert forged_user_count() == forged_users, "a body email never creates or selects a DB user"


def forged_user_count():
    with engine.connect() as connection:
        return connection.execute(text("SELECT count(*) FROM users WHERE email IN ('test@vfs.ai', 'admin@arxship')")).scalar()


def test_action_proposal_requires_a_session():
    for headers in BAD_HEADERS:
        response, model = with_model(lambda: client.post("/chat/action-proposal", json=PROPOSAL, headers=headers))
        assert response.status_code == 401 and response.json() == {"detail": SIGN_IN}
        assert model.calls == []
    response, model = with_model(lambda: client.post("/chat/action-proposal", json=PROPOSAL, headers=bearer(TOKEN_A)))
    assert response.status_code == 200 and response.json()["model_output"]
    assert len(model.calls) == 1


def upload(headers, name="Notes/up.txt", data=b"", content_type="text/plain", location="drive"):
    return client.post(
        "/documents/upload",
        headers=headers,
        data={"location": location, "relative_path": name},
        files={"file": (name.split("/")[-1], data, content_type)},
    )


def test_upload_requires_a_session():
    for headers in BAD_HEADERS:
        response = upload(headers, data=f"{MARK} injected".encode())
        assert response.status_code == 401 and response.json() == {"detail": SIGN_IN}
    # The old email query parameter is not identity either.
    response = client.post(f"/documents/upload?email={EMAIL_B}", files={"file": ("x.txt", b"x", "text/plain")})
    assert response.status_code == 401
    assert row_count(EMAIL_B, "Notes/up.txt") == 0


def test_upload_is_scoped_typed_limited_and_redacted():
    body = f"{MARK} upload\nPOSTGRES_PASSWORD=hunter2\nkey sk-ant-api03-{'Z' * 40}".encode()
    response = upload(bearer(TOKEN_A), data=body)
    assert response.status_code == 200, response.text
    assert response.json()["relative_path"] == "Notes/up.txt"
    stored = chunks(EMAIL_A, "Notes/up.txt")
    assert MARK in stored and "hunter2" not in stored and "ZZZZZZZZ" not in stored, "redacted before indexing"
    assert row_count(EMAIL_B, "Notes/up.txt") == 0, "only the uploader's index changed"

    # Another principal cannot retrieve it, even naming the exact path.
    db = SessionLocal()
    try:
        context = AskContext(scope="file", location="drive", relative_path="Notes/up.txt")
        hits = asyncio.run(search_documents(db, db_user_id(EMAIL_B) or -1, "upload", context=context, allowed={("drive", "Notes/up.txt")}))
        assert hits == []
    finally:
        db.close()

    for name, location in [
        ("/etc/passwd.txt", "drive"), ("../escape.txt", "drive"), ("~/x.txt", "drive"),
        ("Notes/up.txt", "trash"), ("Notes/up.txt", "recents"), ("Notes/up.txt", "drv_ffffffff"),
        ("C:\\x.txt", "drive"), ("", "drive"),
    ]:
        # An empty path is a missing form field (422); every other case is 400.
        assert upload(bearer(TOKEN_A), name, b"x", location=location).status_code in ((422,) if not name else (400,)), (name, location)
    for name, content_type in [("a.exe", "application/octet-stream"), ("a.txt", "application/pdf"), ("a.pdf", "text/plain"), ("a", "text/plain")]:
        assert upload(bearer(TOKEN_A), f"Notes/{name}", b"x", content_type).status_code == 400, name
    assert upload(bearer(TOKEN_A), "Notes/big.txt", b"x" * (10 * 1024 * 1024 + 1)).status_code == 413
    assert upload(bearer(TOKEN_A), "Notes/empty.txt", b"   ").status_code == 400


def test_copied_invalid_expired_and_logged_out_sessions_are_refused():
    account = VAULT.account(f"p2-c-{RUN}")
    live = VAULT.session(account)
    assert authenticate(live) is not None
    record = VAULT.record_path(live)
    good = record.read_text()

    # The record's name is a hash. Presenting it, or copying the record under
    # a token-shaped name, does not authenticate.
    key = record.stem
    assert authenticate("ses_" + key) is None and authenticate(key) is None
    shutil.copy(record, record.with_name(f"ses_{'1' * 64}.json"))
    assert authenticate("ses_" + "1" * 64) is None

    for tampered in ("{", "[]", "", json.dumps({**json.loads(good), "session_hash": "0" * 64}),
                     json.dumps({**json.loads(good), "principal_id": B["principal_id"]}),
                     json.dumps({**json.loads(good), "expires_unix": "9999999999"}),
                     json.dumps({**json.loads(good), "expires_unix": True})):
        record.write_text(tampered)
        assert authenticate(live) is None, tampered
        assert client.post("/chat", json=chat_body(), headers=bearer(live)).status_code == 401
    record.write_text(good)
    assert authenticate(live) is not None

    expired = VAULT.session(account, ttl=-1)
    assert client.post("/chat", json=chat_body(), headers=bearer(expired)).status_code == 401

    VAULT.logout(live)
    response, model = with_model(lambda: client.post("/chat", json=chat_body(), headers=bearer(live)))
    assert response.status_code == 401 and model.calls == []
    # A symlinked record is not followed.
    other = VAULT.session(account)
    target = VAULT.record_path(other)
    moved = target.with_name("elsewhere.json")
    target.rename(moved)
    target.symlink_to(moved)
    assert authenticate(other) is None


def test_sessions_from_before_a_credential_reset_are_refused():
    account = VAULT.account(f"p2-epoch-{RUN}")
    token = VAULT.session(account)
    assert authenticate(token) is not None
    user_path = VAULT.identity / "users" / f"{account['user_id']}.json"
    user = json.loads(user_path.read_text())
    # Account rescue raises the epoch: the earlier session no longer works.
    user_path.write_text(json.dumps({**user, "credential_epoch": 1}))
    assert authenticate(token) is None
    response, model = with_model(lambda: client.post("/chat", json=chat_body(), headers=bearer(token)))
    assert response.status_code == 401 and model.calls == []
    # A session issued under the new epoch works; malformed epochs never do.
    record_path = VAULT.record_path(token)
    record = json.loads(record_path.read_text())
    record_path.write_text(json.dumps({**record, "credential_epoch": 1}))
    assert authenticate(token) is not None
    for bad in ("1", True, None, 1.0, -1):
        record_path.write_text(json.dumps({**record, "credential_epoch": bad}))
        assert authenticate(token) is None, bad


PRIVILEGE_PROBES = [
    ("DELETE audit records", "DELETE FROM remote_audit_events"),
    ("UPDATE audit records", "UPDATE remote_audit_events SET event = 'x'"),
    ("TRUNCATE audit records", "TRUNCATE remote_audit_events"),
    ("ALTER schema", "ALTER TABLE users ADD COLUMN p2_probe integer"),
    ("DROP table", "DROP TABLE documents"),
    ("CREATE table", "CREATE TABLE p2_probe (id integer)"),
    ("CREATE role", "CREATE ROLE p2_probe"),
    ("CREATE database", "CREATE DATABASE p2_probe"),
    ("CREATE extension", "CREATE EXTENSION IF NOT EXISTS pg_trgm"),
    ("modify migration state", "UPDATE alembic_version SET version_num = 'x'"),
    ("delete migration state", "DELETE FROM alembic_version"),
]


def test_runtime_role_is_least_privilege_and_audit_is_append_only():
    with engine.connect() as connection:
        role = connection.execute(text("SELECT current_user")).scalar()
        flags = connection.execute(text(
            "SELECT rolsuper, rolcreaterole, rolcreatedb, rolbypassrls FROM pg_roles WHERE rolname = current_user")).one()
        assert not any(flags), f"{role} has role-level privileges"
    for what, statement in PRIVILEGE_PROBES:
        # CREATE DATABASE cannot run in a transaction; every other probe runs
        # in one that is rolled back, so a wrongly granted privilege changes nothing.
        options = {"isolation_level": "AUTOCOMMIT"} if statement.startswith("CREATE DATABASE") else {}
        with engine.connect().execution_options(**options) as connection:
            try:
                connection.execute(text(statement))
            except DBAPIError as error:
                assert "permission denied" in str(error.orig).lower() or "must be owner" in str(error.orig).lower(), what
            else:
                raise AssertionError(f"runtime role could {what}")
            finally:
                connection.rollback()
    # Legitimate runtime behavior: audit rows can still be written and read.
    with engine.connect() as connection:
        connection.execute(text(
            "INSERT INTO remote_audit_events (created_unix, event, user_id, request_id, resource) "
            "VALUES (1, 'p2_probe', 'unknown', '', '')"))
        assert connection.execute(text("SELECT count(*) FROM remote_audit_events WHERE event = 'p2_probe'")).scalar() == 1
        connection.rollback()
        assert connection.execute(text("SELECT version_num FROM alembic_version")).scalar()


def row_count(email, path=None):
    with engine.connect() as connection:
        query = "SELECT count(*) FROM documents d JOIN users u ON u.id = d.user_id WHERE u.email = :e"
        params = {"e": email}
        if path:
            query += " AND d.relative_path = :p"
            params["p"] = path
        return connection.execute(text(query), params).scalar()


def chunks(email, path):
    with engine.connect() as connection:
        return "\n".join(row[0] for row in connection.execute(text(
            "SELECT c.content FROM document_chunks c JOIN documents d ON d.id = c.document_id "
            "JOIN users u ON u.id = d.user_id WHERE u.email = :e AND d.relative_path = :p"), {"e": email, "p": path}))


def cleanup():
    emails = [f"{account['principal_id']}@principal.arxship" for account in VAULT.accounts]
    with engine.begin() as connection:
        ids = [row[0] for row in connection.execute(text("SELECT id FROM users WHERE email = ANY(:e)"), {"e": emails})]
        if ids:
            connection.execute(text(
                "DELETE FROM document_chunks WHERE document_id IN (SELECT id FROM documents WHERE user_id = ANY(:ids))"), {"ids": ids})
            connection.execute(text("DELETE FROM documents WHERE user_id = ANY(:ids)"), {"ids": ids})
            connection.execute(text("DELETE FROM users WHERE id = ANY(:ids)"), {"ids": ids})


TESTS = [value for name, value in globals().items() if name.startswith("test_")]
try:
    for test in TESTS:
        test()
        print(f"ok {test.__name__}")
finally:
    cleanup()
    VAULT.close()
print(f"{len(TESTS)} passed")
