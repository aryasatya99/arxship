"""Ask end to end, quick start steps 4-7: folder -> import .txt -> text -> Ask,
and again after a backup is restored on a new Mac (the index is rebuilt).

The Rust half runs in a scratch vault (drive.rs test
`ask_e2e_sources_come_from_a_scratch_vault`): it creates a folder, imports a
.txt, and collects the logical sources the Finder sends. A .txt is read
directly; extraction is for PDF and DOCX. The backend half posts those
sources to /chat with a session from a scratch vault, against the test
database and local Ollama, and checks the answer names the fact in the file.
Never touches ~/ARXSHIP-Vault or the development database. Local only: it
needs Ollama and cargo, and is SKIPPED without Ollama (CI).

ARXSHIP_E2E_SOURCES=<file> reuses sources written earlier instead of cargo.
"""

import test_guard as _guard  # first: refuses any database but the test one
_guard.require_ollama("nomic-embed-text", "qwen3:4b")

import json
import os
import subprocess
import tempfile
from pathlib import Path

from fastapi.testclient import TestClient
from sqlalchemy import text

from app.db.database import engine
from app.main import app
from session_fixture import ScratchVault, bearer

RUST = Path(__file__).resolve().parents[1] / "src-tauri"
RUST_TEST = "drive::tests::ask_e2e_sources_come_from_a_scratch_vault"
RESTORED_TEST = "storage::backup::tests::a_restored_vault_feeds_ask"
HOST_MARKERS = ("/Users/", "/home/", "/private/", "/var/folders/", "/Volumes/")


def sources_from_rust(rust_test: str = RUST_TEST) -> dict:
    given = os.environ.get("ARXSHIP_E2E_SOURCES", "").strip()
    if given and rust_test == RUST_TEST:
        return json.loads(Path(given).read_text())
    with tempfile.TemporaryDirectory(prefix="arxship-e2e-") as scratch:
        out = Path(scratch) / "sources.json"
        run = subprocess.run(
            ["cargo", "test", "--lib", rust_test, "--", "--exact"],
            cwd=RUST, env={**os.environ, "ARXSHIP_E2E_SOURCES_OUT": str(out)},
            capture_output=True, text=True,
        )
        assert run.returncode == 0 and "1 passed" in run.stdout, run.stdout[-2000:] + run.stderr[-2000:]
        return json.loads(out.read_text())


VAULT = ScratchVault()
ACCOUNT = VAULT.account("e2e-tester")
TOKEN = VAULT.session(ACCOUNT)


def ask_about(sources, path, question, code, token):
    assert [s["relative_path"] for s in sources] == [path], sources
    assert sources[0]["source_type"] == "plain_text"
    assert not any(marker in json.dumps(sources) for marker in HOST_MARKERS), "a host path reached the request"
    body = {
        "prompt": question,
        "use_rag": True,
        "provider": "ollama",
        "context": {"scope": "file", "location": "drive", "relative_path": path},
        "sources": sources,
    }
    with TestClient(app) as client:
        assert client.post("/chat", json=body).status_code == 401, "Ask needs a session"
        response = client.post("/chat", json=body, headers=bearer(token))
    assert response.status_code == 200, response.text
    reply = response.json()
    print("answer:", reply["response"].strip()[:200])
    assert code in reply["response"], f"the answer does not name {code}"
    assert [s["relative_path"] for s in reply["sources"]] == [path], reply["sources"]
    assert not any(marker in response.text for marker in HOST_MARKERS), "a host path reached the reply"
    return reply


def test_ask_answers_with_the_fact_from_the_imported_file():
    payload = sources_from_rust()
    assert "ORCHID-7342" in payload["fact"]
    print("rust: folder E2E, import fakta.txt, collected 1 plain_text source")
    ask_about(payload["sources"], "E2E/fakta.txt",
              "Apa kode proyek ARXSHIP E2E? Jawab hanya dengan kodenya.", "ORCHID-7342", TOKEN)


def test_ask_answers_from_a_restored_backup():
    payload = sources_from_rust(RESTORED_TEST)
    assert "HERON-5190" in payload["fact"]
    print("rust: backup, restore on a new Mac, collected 1 plain_text source")
    # A new account here: nothing of this document is indexed yet, as on a
    # new Mac with an empty database, so Ask indexes it again.
    token = VAULT.session(VAULT.account("e2e-restored"))
    reply = ask_about(payload["sources"], "Pulih/fakta-pulih.txt",
                      "Apa kode arsip cadangan ARXSHIP? Jawab hanya dengan kodenya.", "HERON-5190", token)
    indexing = reply["indexing"]
    assert indexing["complete"] and indexing["current"] == 1 and indexing["failed"] == 0, indexing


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
