"""POST /chat/stream end to end with local Ollama (nomic-embed-text and
qwen3:4b), over real HTTP: the events arrive in order, the answer comes
whole, and the time to the first phase event and to the answer is printed.
SKIPPED (exit 77) without Ollama. Uses a scratch vault (never
~/ARXSHIP-Vault) and the test database; rows created here are removed.
"""

import test_guard as _guard  # first: refuses any database but the test one
_guard.require_ollama("nomic-embed-text", "qwen3:4b")

import http.client
import json
import secrets
import socket
import threading
import time

import uvicorn
from sqlalchemy import text

from app import main
from app.db.database import engine
from session_fixture import ScratchVault

RUN = secrets.token_hex(4)
VAULT = ScratchVault()
ACCOUNT = VAULT.account(f"stream-e2e-{RUN}")
TOKEN = VAULT.session(ACCOUNT)
EMAIL = f"{ACCOUNT['principal_id']}@principal.arxship"
REFERENCE = f"AR-{RUN}"


def free_port() -> int:
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def main_test():
    port = free_port()
    server = uvicorn.Server(uvicorn.Config(main.app, host="127.0.0.1", port=port, log_level="warning", lifespan="off"))
    thread = threading.Thread(target=server.run, daemon=True)
    thread.start()
    try:
        while not server.started:
            time.sleep(0.05)
        path = f"e2e-{RUN}/brief.txt"
        payload = json.dumps({
            "prompt": "What is the Alpha Reference?",
            "provider": "ollama",
            "context": {"scope": "file", "location": "drive", "relative_path": path},
            "sources": [{"location": "drive", "relative_path": path, "filename": "brief.txt", "file_type": "txt",
                         "source_type": "plain_text", "text": f"The Alpha Reference is {REFERENCE}."}],
        })
        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=300)
        started = time.monotonic()
        connection.request("POST", "/chat/stream", body=payload, headers={
            "Content-Type": "application/json", "Authorization": f"Bearer {TOKEN}"})
        response = connection.getresponse()
        assert response.status == 200, response.status
        events, at = [], {}
        for raw in response:
            event = json.loads(raw)
            events.append(event)
            name = event["type"] if event["type"] != "phase" else f"phase:{event['phase']}"
            at.setdefault(name, time.monotonic() - started)
        kinds = [e["type"] if e["type"] != "phase" else f"phase:{e['phase']}" for e in events if e["type"] != "heartbeat"]
        assert kinds == ["phase:indexing", "phase:searching", "sources", "phase:thinking", "phase:writing", "answer", "done"], kinds
        answer = next(e for e in events if e["type"] == "answer")["text"]
        assert answer.strip(), answer
        print("ANSWER:", answer)
        print("TIMING " + " ".join(f"{name}={seconds:.2f}s" for name, seconds in at.items()))
        print(f"ok first phase event after {at['phase:indexing']:.2f}s, answer after {at['answer']:.2f}s"
              f" (mentions reference: {REFERENCE in answer})")
    finally:
        server.should_exit = True
        thread.join(10)


try:
    main_test()
finally:
    with engine.begin() as connection:
        connection.execute(text("DELETE FROM users WHERE email = :e"), {"e": EMAIL})
    VAULT.close()
print("1 passed")
