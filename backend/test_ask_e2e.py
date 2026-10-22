"""Ask end to end, quick start steps 4-7: folder -> import .txt -> text -> Ask.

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
CODE = "ORCHID-7342"
HOST_MARKERS = ("/Users/", "/home/", "/private/", "/var/folders/", "/Volumes/")


def sources_from_rust() -> dict:
    given = os.environ.get("ARXSHIP_E2E_SOURCES", "").strip()
    if given:
        return json.loads(Path(given).read_text())
    with tempfile.TemporaryDirectory(prefix="arxship-e2e-") as scratch:
        out = Path(scratch) / "sources.json"
        run = subprocess.run(
            ["cargo", "test", "--lib", RUST_TEST, "--", "--exact"],
            cwd=RUST, env={**os.environ, "ARXSHIP_E2E_SOURCES_OUT": str(out)},
            capture_output=True, text=True,
        )
        assert run.returncode == 0 and "1 passed" in run.stdout, run.stdout[-2000:] + run.stderr[-2000:]
        return json.loads(out.read_text())


VAULT = ScratchVault()
ACCOUNT = VAULT.account("e2e-tester")
TOKEN = VAULT.session(ACCOUNT)
EMAIL = f"{ACCOUNT['principal_id']}@principal.arxship"


def test_ask_answers_with_the_fact_from_the_imported_file():
    payload = sources_from_rust()
    sources = payload["sources"]
    assert CODE in payload["fact"]
    assert [s["relative_path"] for s in sources] == ["E2E/fakta.txt"], sources
    assert sources[0]["source_type"] == "plain_text"
    assert not any(marker in json.dumps(sources) for marker in HOST_MARKERS), "a host path reached the request"
    print("rust: folder E2E, import fakta.txt, collected 1 plain_text source")

    body = {
        "prompt": "Apa kode proyek ARXSHIP E2E? Jawab hanya dengan kodenya.",
        "use_rag": True,
        "provider": "ollama",
        "context": {"scope": "file", "location": "drive", "relative_path": "E2E/fakta.txt"},
        "sources": sources,
    }
    with TestClient(app) as client:
        assert client.post("/chat", json=body).status_code == 401, "Ask needs a session"
        response = client.post("/chat", json=body, headers=bearer(TOKEN))
    assert response.status_code == 200, response.text
    reply = response.json()
    print("answer:", reply["response"].strip()[:200])
    assert CODE in reply["response"], f"the answer does not name {CODE}"
    assert [s["relative_path"] for s in reply["sources"]] == ["E2E/fakta.txt"], reply["sources"]
    assert not any(marker in response.text for marker in HOST_MARKERS), "a host path reached the reply"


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
