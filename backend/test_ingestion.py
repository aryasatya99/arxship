"""Every indexed chunk passes the one redaction boundary (chunk_text)."""

import test_guard as _guard  # first: refuses any database but the test one
_guard.require_ollama("nomic-embed-text")

import asyncio

from app.services.document_service import chunk_text
from rag_fixture import RUN, chunks, cleanup, index, user

SECRET_TEXT = (
    f"INGEST{RUN} vendor notes\n"
    "DATABASE_URL=postgresql+psycopg://vfs:hunter2@127.0.0.1:5432/vfs\n"
    f"ANTHROPIC_API_KEY=sk-ant-api03-{'Q' * 40}\n"
    f"session ses_{'ab' * 32}\n"
)


def main():
    for chunk in chunk_text(SECRET_TEXT * 40, chunk_size=200, overlap=30):
        assert "hunter2" not in chunk and "QQQQQQQQ" not in chunk and "abababab" not in chunk
    print("ok chunks are redacted even when a secret spans a chunk boundary")

    owner = user("ingest")
    try:
        asyncio.run(index(owner, "Vendors/notes.txt", SECRET_TEXT))
        stored = chunks(owner, "Vendors/notes.txt")
        assert f"INGEST{RUN}" in stored, "the file was indexed"
        for secret in ("hunter2", "QQQQQQQQ", "abababab"):
            assert secret not in stored, secret
        print("ok indexed rows hold no secrets")
    finally:
        cleanup()
    print("2 passed")


if __name__ == "__main__":
    main()
