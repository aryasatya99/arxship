"""Ask stability fixes: configurable Ollama address and answer timeout (Ask
answers themselves unchanged), 503 (not 500) when the embedder is down during
upload, and a server log line for every 5xx that never contains a token,
document text, or URL.

Ollama is unreachable for this whole file: OLLAMA_BASE_URL points at a port
nothing listens on, set before the app is imported. Uses a scratch vault
(never ~/ARXSHIP-Vault) and the dev database; rows created here are removed.
"""

import test_guard as _guard  # first: refuses any database but the test one

import os

os.environ["OLLAMA_BASE_URL"] = "http://127.0.0.1:9"

import asyncio  # noqa: E402
import logging  # noqa: E402
import secrets  # noqa: E402

from fastapi.testclient import TestClient  # noqa: E402
from sqlalchemy import text  # noqa: E402
from starlette.requests import Request  # noqa: E402

from app import main  # noqa: E402
from app.db.database import engine  # noqa: E402
from app.routes import documents as documents_route  # noqa: E402
from app.services import embedding_service  # noqa: E402
from app.services.ai_providers import ollama  # noqa: E402
from app.services.document_service import IndexLimits  # noqa: E402
from app.services.remote_drive import RemoteError  # noqa: E402
from session_fixture import ScratchVault, bearer  # noqa: E402

RUN = secrets.token_hex(4)
VAULT = ScratchVault()
ACCOUNT = VAULT.account(f"stability-{RUN}")
TOKEN = VAULT.session(ACCOUNT)
EMAIL = f"{ACCOUNT['principal_id']}@principal.arxship"
MARK = f"STABILITYMARK{RUN}"
SECRET_URL = "postgresql+psycopg://someone:hunter2@db.example:5432/vfs"
client = TestClient(main.app)
TAURI_PROXY_WAIT_SECONDS = 300  # src-tauri/src/ask_stream.rs Limits::DEFAULT.total


class Capture(logging.Handler):
    def __init__(self):
        super().__init__(logging.DEBUG)
        self.lines = []

    def emit(self, record):
        self.lines.append(record.getMessage())


CAPTURE = Capture()
logging.getLogger("arxship.api").addHandler(CAPTURE)


def assert_clean(line: str):
    for forbidden in (TOKEN, MARK, "hunter2", "postgresql", "http://", "Bearer"):
        assert forbidden not in line, f"log leaked {forbidden[:12]!r}: {line}"


def documents_at(path: str) -> int:
    with engine.connect() as connection:
        return connection.execute(text(
            "SELECT count(*) FROM documents d JOIN users u ON u.id = d.user_id WHERE u.email = :e AND d.relative_path = :p"),
            {"e": EMAIL, "p": path}).scalar()


def test_ask_answer_request_is_unchanged():
    # Ask answers keep the model's default thinking: disabling it made qwen3:4b
    # write its reasoning into the answer (see BUG-1 investigation).
    provider = ollama.OllamaProvider()
    body = provider.request_body("system", "prompt", structured=False, max_tokens=2048)
    assert body == {"model": ollama.OLLAMA_MODEL, "system": "system", "prompt": "prompt", "stream": False}, body
    structured = provider.request_body("system", "prompt", structured=True, max_tokens=512)
    assert structured["think"] is False and structured["format"] == "json", structured
    assert structured["options"] == {"num_predict": 512}, structured


def test_ollama_address_comes_from_the_environment():
    assert ollama.OLLAMA_URL == "http://127.0.0.1:9", ollama.OLLAMA_URL
    for url in (embedding_service.OLLAMA_EMBED_URL, embedding_service.OLLAMA_EMBED_BATCH_URL, embedding_service.OLLAMA_TAGS_URL):
        assert url.startswith("http://127.0.0.1:9/api/"), url
    os.environ["OLLAMA_BASE_URL"] = "http://127.0.0.1:9/"
    try:
        assert ollama.ollama_base_url() == "http://127.0.0.1:9", "trailing slash is dropped"
    finally:
        os.environ["OLLAMA_BASE_URL"] = "http://127.0.0.1:9"


def test_ollama_timeout_setting_is_bounded_below_the_desktop_proxy():
    previous = os.environ.get("OLLAMA_TIMEOUT_SECONDS")
    try:
        for raw, expected in (("30", 30.0), ("999", ollama.MAX_TIMEOUT_SECONDS), ("abc", 120.0),
                              ("-5", 120.0), ("0", 120.0), ("nan", 120.0), ("inf", 120.0)):
            os.environ["OLLAMA_TIMEOUT_SECONDS"] = raw
            assert ollama.ollama_timeout_seconds() == expected, (raw, ollama.ollama_timeout_seconds())
    finally:
        if previous is None:
            os.environ.pop("OLLAMA_TIMEOUT_SECONDS", None)
        else:
            os.environ["OLLAMA_TIMEOUT_SECONDS"] = previous
    assert ollama.DEFAULT_TIMEOUT_SECONDS == 120.0
    worst_case = IndexLimits().hard_seconds + embedding_service.QUERY_EMBED_TIMEOUT_SECONDS + ollama.MAX_TIMEOUT_SECONDS
    assert worst_case < TAURI_PROXY_WAIT_SECONDS, worst_case


def test_upload_is_503_when_ollama_is_down_and_stores_nothing():
    CAPTURE.lines.clear()
    path = f"stability-{RUN}/down.txt"
    response = client.post("/documents/upload", headers=bearer(TOKEN), data={"location": "drive", "relative_path": path},
                           files={"file": ("down.txt", f"{MARK} text that cannot be embedded".encode(), "text/plain")})
    assert response.status_code == 503, (response.status_code, response.text)
    assert response.json()["detail"] == embedding_service.SEARCH_UNAVAILABLE, response.text
    assert documents_at(path) == 0, "no document row (not even a partial one)"
    logged = [line for line in CAPTURE.lines if line.startswith("POST /documents/upload failed with 503")]
    assert len(logged) == 1 and "ProviderUnavailable" in logged[0], CAPTURE.lines
    assert_clean(logged[0])


def test_ask_is_503_when_ollama_is_down_and_the_cause_is_logged():
    CAPTURE.lines.clear()
    path = f"stability-{RUN}/ask-down.txt"
    response = client.post("/chat", headers=bearer(TOKEN), json={
        "prompt": f"What does {MARK} say?",
        "context": {"scope": "file", "location": "drive", "relative_path": path},
        "sources": [{"location": "drive", "relative_path": path, "filename": "ask-down.txt",
                     "file_type": "txt", "source_type": "plain_text", "text": f"{MARK} body"}]})
    assert response.status_code == 503, (response.status_code, response.text)
    assert response.json()["detail"] == embedding_service.SEARCH_UNAVAILABLE, response.text
    assert documents_at(path) == 0
    logged = [line for line in CAPTURE.lines if line.startswith("POST /chat failed with 503")]
    assert len(logged) == 1 and "ProviderUnavailable" in logged[0], CAPTURE.lines
    assert_clean(logged[0])


def test_unexpected_failures_are_logged_without_their_message():
    CAPTURE.lines.clear()
    leak = RuntimeError(f"{MARK} {TOKEN} {SECRET_URL} Bearer x")

    async def broken_index(*_args, **_kwargs):
        raise leak

    original_chat, original_upload = main.index_sources, documents_route.index_logical_sources
    main.index_sources = broken_index
    documents_route.index_logical_sources = broken_index
    try:
        path = f"stability-{RUN}/broken.txt"
        chat = client.post("/chat", headers=bearer(TOKEN), json={
            "prompt": "q", "context": {"scope": "file", "location": "drive", "relative_path": path},
            "sources": [{"location": "drive", "relative_path": path, "filename": "broken.txt",
                         "file_type": "txt", "source_type": "plain_text", "text": "body"}]})
        upload = client.post("/documents/upload", headers=bearer(TOKEN), data={"location": "drive", "relative_path": path},
                             files={"file": ("broken.txt", b"body", "text/plain")})
    finally:
        main.index_sources, documents_route.index_logical_sources = original_chat, original_upload
    assert chat.status_code == 500 and chat.json()["detail"] == "ARXSHIP AI request failed.", chat.text
    assert upload.status_code == 500 and upload.json()["detail"] == "The document could not be indexed.", upload.text
    for route in ("POST /chat failed with 500", "POST /documents/upload failed with 500"):
        logged = [line for line in CAPTURE.lines if line.startswith(route)]
        assert len(logged) == 1, (route, CAPTURE.lines)
        assert "RuntimeError" in logged[0] and "test_ask_stability.py" not in logged[0], logged[0]
        assert_clean(logged[0])


def test_remote_server_errors_are_logged():
    CAPTURE.lines.clear()
    try:
        try:
            raise ValueError(f"{MARK} {SECRET_URL}")
        except ValueError:
            raise RemoteError(500, "server_error", "Remote drive request failed")
    except RemoteError as error:
        failure = error
    request = Request({"type": "http", "method": "GET", "path": "/remote/drives", "headers": [], "query_string": b"token=abc"})
    response = asyncio.run(main.handle_remote_error(request, failure))
    assert response.status_code == 500
    assert CAPTURE.lines == ["GET /remote/drives failed with 500: RemoteError <- ValueError"], CAPTURE.lines
    not_logged = RemoteError(404, "not_found", "Item is not available")
    asyncio.run(main.handle_remote_error(request, not_logged))
    assert len(CAPTURE.lines) == 1, "4xx is not logged as a failure"


def cleanup():
    with engine.begin() as connection:
        ids = [row[0] for row in connection.execute(text("SELECT id FROM users WHERE email = :e"), {"e": EMAIL})]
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
