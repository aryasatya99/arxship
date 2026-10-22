"""Scoped generation end to end with local Ollama (no cloud provider)."""

import test_guard as _guard  # first: refuses any database but the test one
_guard.require_ollama("nomic-embed-text", "qwen3:4b")

import asyncio

from app.db.database import SessionLocal
from app.services.rag_scope import AskContext
from app.services.rag_service import answer_with_rag
from rag_fixture import RUN, cleanup, index, user


def main():
    owner = user("generation")
    try:
        asyncio.run(index(owner, "Projects/brief.txt", f"The Alpha Reference is AR-{RUN}."))
        db = SessionLocal()
        try:
            result = asyncio.run(answer_with_rag(
                db, owner, "What is the Alpha Reference?",
                context=AskContext(scope="file", location="drive", relative_path="Projects/brief.txt"),
                allowed={("drive", "Projects/brief.txt")},
            ))
        finally:
            db.close()
        assert [source["relative_path"] for source in result["sources"]] == ["Projects/brief.txt"]
        print("ANSWER:", result["answer"])
        print("ok scoped generation used only the scoped source")
    finally:
        cleanup()
    print("1 passed")


if __name__ == "__main__":
    main()
