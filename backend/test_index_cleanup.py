"""Cleanup of Ask index rows whose account the vault no longer has.

Only principal users missing from the vault lose their users, documents,
and document_chunks rows; active accounts, other users, conversations, and
remote_* stay. A vault that cannot be read refuses. Needs no Ollama.
"""

import test_guard as _guard  # first: refuses any database but the test one

import json
import secrets

from fastapi.testclient import TestClient
from sqlalchemy import text

from app.db.database import SessionLocal, engine
from app.main import app
from app.models import Document, DocumentChunk, User
from app.models.conversation import Conversation
from app.services.arxship_session import Principal
from app.services.index_cleanup import VaultUnreadable, clean_orphans, count_orphans, vault_principals
from session_fixture import ScratchVault, bearer

RUN = secrets.token_hex(4)
VAULT = ScratchVault()
ACTIVE = VAULT.account(f"active-{RUN}")
GONE = VAULT.account(f"gone-{RUN}")
TALKED = VAULT.account(f"talked-{RUN}")
TOKEN = VAULT.session(ACTIVE)
CALLER = Principal(principal_id=ACTIVE["principal_id"], user_id=ACTIVE["user_id"])
LEGACY_EMAIL = f"legacy-{RUN}@vfs.ai"
REMOTE_TABLES = [
    "remote_users", "remote_sessions", "remote_drives", "remote_entries", "remote_versions", "remote_operations",
    "remote_auth_attempts", "remote_storage_providers", "remote_audit_events", "remote_sync_changes",
]


def email(account):
    return f"{account['principal_id']}@principal.arxship"


def user_with_index(address, chunks):
    db = SessionLocal()
    try:
        user = User(email=address)
        db.add(user)
        db.flush()
        document = Document(
            user_id=user.id, filename="n.txt", content_type="txt", file_path=f"logical://drive/{RUN}/n.txt",
            location="drive", relative_path=f"{RUN}/n.txt", file_type="txt", source_type="plain_text",
        )
        db.add(document)
        db.flush()
        for index in range(chunks):
            db.add(DocumentChunk(document_id=document.id, chunk_index=index, content=f"{address} text {index}", embedding=[0.0] * 768))
        db.commit()
        return user.id
    finally:
        db.close()


def rows(address):
    with engine.connect() as connection:
        return connection.execute(text(
            "SELECT count(DISTINCT u.id), count(DISTINCT d.id), count(ch.id) FROM users u "
            "LEFT JOIN documents d ON d.user_id = u.id LEFT JOIN document_chunks ch ON ch.document_id = d.id "
            "WHERE u.email = :e"), {"e": address}).one()


def remote_counts():
    with engine.connect() as connection:
        return {table: connection.execute(text(f"SELECT count(*) FROM {table}")).scalar() for table in REMOTE_TABLES}


def forget(account):
    """What a restore of an older backup does to an account made after it."""
    (VAULT.identity / "principals" / f"{account['principal_id']}.json").unlink()
    (VAULT.identity / "users" / f"{account['user_id']}.json").unlink()


def setup():
    user_with_index(email(ACTIVE), 2)
    user_with_index(email(GONE), 3)
    talked = user_with_index(email(TALKED), 1)
    user_with_index(LEGACY_EMAIL, 1)
    with engine.begin() as connection:
        connection.execute(text(
            "INSERT INTO remote_users (user_id, username, password_hash, created_unix) "
            "VALUES (:u, :n, 'x', 0)"), {"u": f"ru_{RUN}", "n": f"remote-{RUN}"})
    db = SessionLocal()
    db.add(Conversation(user_id=talked, title="kept"))
    db.commit()
    db.close()
    forget(GONE)
    forget(TALKED)


EXPECTED = {"users": 1, "documents": 1, "chunks": 3}


def test_the_dry_run_counts_only_accounts_the_vault_no_longer_has():
    with TestClient(app) as client:
        assert client.post("/index/orphans/count").status_code == 401, "needs a session"
        reply = client.post("/index/orphans/count", headers=bearer(TOKEN))
    assert reply.status_code == 200, reply.text
    found = reply.json()
    # Earlier test runs may have left orphans of their own in the test DB.
    assert found["users"] >= 1 and found["chunks"] >= 3, found
    db = SessionLocal()
    try:
        assert count_orphans(db, CALLER) == found
    finally:
        db.close()
    assert rows(email(GONE)) == (1, 1, 3), "a dry run deleted something"


def test_a_cleanup_with_stale_counts_deletes_nothing():
    with TestClient(app) as client:
        reply = client.post("/index/orphans/cleanup", headers=bearer(TOKEN), json={"users": 0, "documents": 0, "chunks": 0})
    assert reply.status_code == 409 and "Count again" in reply.json()["detail"], reply.text
    assert rows(email(GONE)) == (1, 1, 3)


def test_an_unreadable_vault_refuses_and_deletes_nothing():
    principals = VAULT.identity / "principals"
    db = SessionLocal()
    try:
        # A corrupt record: refused, never "everyone is orphaned".
        bad = principals / "pr_0000000000000000.json"
        bad.write_text("{not json")
        with TestClient(app) as client:
            reply = client.post("/index/orphans/count", headers=bearer(TOKEN))
        assert reply.status_code == 409, reply.text
        for call in (lambda: count_orphans(db, CALLER), lambda: clean_orphans(db, CALLER, EXPECTED)):
            try:
                call()
            except VaultUnreadable:
                pass
            else:
                raise AssertionError("a corrupt account record was ignored")
        bad.unlink()

        # A record naming another principal than its file.
        (principals / "pr_1111111111111111.json").write_text(json.dumps({"principal_id": "pr_2222222222222222"}))
        try:
            vault_principals()
        except VaultUnreadable:
            pass
        else:
            raise AssertionError("a mismatched record was accepted")
        (principals / "pr_1111111111111111.json").unlink()

        # No folder, an empty folder, a vault without the caller.
        empty = VAULT.root / "empty-vault"
        (empty / "metadata" / "identity" / "principals").mkdir(parents=True)
        for root in (VAULT.root / "missing-vault", empty):
            for call in (lambda: count_orphans(db, CALLER, root), lambda: clean_orphans(db, CALLER, EXPECTED, root)):
                try:
                    call()
                except VaultUnreadable:
                    pass
                else:
                    raise AssertionError(f"{root.name} was not refused")
    finally:
        db.rollback()
        db.close()
    assert rows(email(GONE)) == (1, 1, 3), "a refused cleanup deleted rows"
    assert rows(email(ACTIVE)) == (1, 1, 2)


def test_the_cleanup_deletes_only_orphans_and_never_remote_rows():
    remote_before = remote_counts()
    with TestClient(app) as client:
        counted = client.post("/index/orphans/count", headers=bearer(TOKEN)).json()
        reply = client.post("/index/orphans/cleanup", headers=bearer(TOKEN), json=counted)
    assert reply.status_code == 200, reply.text
    assert reply.json()["deleted"] == counted
    assert rows(email(GONE)) == (0, 0, 0), "the orphan's rows are still there"
    assert rows(email(ACTIVE)) == (1, 1, 2), "an active account lost rows"
    assert rows(email(TALKED)) == (1, 1, 1), "a user with conversations was deleted"
    assert rows(LEGACY_EMAIL) == (1, 1, 1), "a non-principal user was deleted"
    assert remote_counts() == remote_before, "remote_* changed"
    with TestClient(app) as client:
        again = client.post("/index/orphans/count", headers=bearer(TOKEN)).json()
    assert again == {"users": 0, "documents": 0, "chunks": 0}, again


def cleanup():
    addresses = [email(ACTIVE), email(GONE), email(TALKED), LEGACY_EMAIL]
    with engine.begin() as connection:
        ids = [row[0] for row in connection.execute(text("SELECT id FROM users WHERE email = ANY(:e)"), {"e": addresses})]
        if ids:
            connection.execute(text("DELETE FROM conversations WHERE user_id = ANY(:i)"), {"i": ids})
            connection.execute(text(
                "DELETE FROM document_chunks WHERE document_id IN (SELECT id FROM documents WHERE user_id = ANY(:i))"), {"i": ids})
            connection.execute(text("DELETE FROM documents WHERE user_id = ANY(:i)"), {"i": ids})
            connection.execute(text("DELETE FROM users WHERE id = ANY(:i)"), {"i": ids})
        connection.execute(text("DELETE FROM remote_users WHERE user_id = :u"), {"u": f"ru_{RUN}"})


TESTS = [value for name, value in globals().items() if name.startswith("test_")]
try:
    setup()
    for test in TESTS:
        test()
        print(f"ok {test.__name__}")
finally:
    cleanup()
    VAULT.close()
print(f"{len(TESTS)} passed")
