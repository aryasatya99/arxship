"""BUG-5: an unexpected ValueError inside Ask is a server failure, not "not found".

It must be the logged 500 with the fixed message, like every other unexpected
failure, and the log line must not carry the exception's message. Uses a
scratch vault (never ~/ARXSHIP-Vault) and the dev database; rows created here
are removed.
"""

import test_guard as _guard  # first: refuses any database but the test one

import logging
import secrets

from fastapi.testclient import TestClient
from sqlalchemy import text

from app import main
from app.db.database import engine
from session_fixture import ScratchVault, bearer

RUN = secrets.token_hex(4)
VAULT = ScratchVault()
ACCOUNT = VAULT.account(f"chat-errors-{RUN}")
TOKEN = VAULT.session(ACCOUNT)
EMAIL = f"{ACCOUNT['principal_id']}@principal.arxship"
MARK = f"VALUEERRORMARK{RUN}"
client = TestClient(main.app)


class Capture(logging.Handler):
    def __init__(self):
        super().__init__(logging.DEBUG)
        self.lines = []

    def emit(self, record):
        self.lines.append(record.getMessage())


CAPTURE = Capture()
logging.getLogger("arxship.api").addHandler(CAPTURE)


def ask(path: str):
    return client.post("/chat", headers=bearer(TOKEN), json={
        "prompt": "q", "context": {"scope": "file", "location": "drive", "relative_path": path},
        "sources": [{"location": "drive", "relative_path": path, "filename": "f.txt",
                     "file_type": "txt", "source_type": "plain_text", "text": "body"}]})


def test_internal_value_error_is_a_logged_500_not_a_404():
    CAPTURE.lines.clear()

    async def broken_index(*_args, **_kwargs):
        raise ValueError(f"{MARK} malformed vector from somewhere internal")

    original = main.index_sources
    main.index_sources = broken_index
    try:
        response = ask(f"chat-errors-{RUN}/f.txt")
    finally:
        main.index_sources = original
    assert response.status_code == 500, (response.status_code, response.text)
    assert response.json()["detail"] == "ARXSHIP AI request failed.", response.text
    logged = [line for line in CAPTURE.lines if line.startswith("POST /chat failed with 500")]
    assert len(logged) == 1 and "ValueError" in logged[0], CAPTURE.lines
    assert MARK not in logged[0] and MARK not in response.text, logged[0]


def test_scope_errors_stay_400():
    response = client.post("/chat", headers=bearer(TOKEN), json={
        "prompt": "q", "context": {"scope": "everything", "location": "drive", "relative_path": "x.txt"}, "sources": []})
    assert response.status_code == 400, (response.status_code, response.text)


def cleanup():
    with engine.begin() as connection:
        connection.execute(text("DELETE FROM users WHERE email = :e"), {"e": EMAIL})


TESTS = [value for name, value in globals().items() if name.startswith("test_")]
try:
    for test in TESTS:
        test()
        print(f"ok {test.__name__}")
finally:
    cleanup()
    VAULT.close()
print(f"{len(TESTS)} passed")
