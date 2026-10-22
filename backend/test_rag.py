"""Retrieval fails closed: no scope is refused, never "all documents"."""

import test_guard as _guard  # first: refuses any database but the test one
_guard.require_ollama("nomic-embed-text")

import asyncio

from app.db.database import SessionLocal
from app.services import rag_service
from app.services.rag_scope import AskContext, ScopeError, normalize_context
from app.services.rag_service import answer_with_rag, search_documents
from rag_fixture import RUN, cleanup, index, user

MARK = f"RAGMARK{RUN}"
FILE = AskContext(scope="file", location="drive", relative_path="Projects/a.txt")
FOLDER = AskContext(scope="folder", location="drive", relative_path="Projects")


class NeverCalled:
    def __init__(self):
        self.calls = 0

    async def generate(self, system, prompt):
        self.calls += 1
        return "should not run"


def refused(run, why):
    try:
        asyncio.run(run())
    except (ScopeError, TypeError):
        return
    raise AssertionError(f"not refused: {why}")


def main():
    owner, other = user("rag-owner"), user("rag-other")
    asyncio.run(index(owner, "Projects/a.txt", f"{MARK} alpha notes"))
    asyncio.run(index(owner, "Private/p.txt", f"{MARK} private payroll"))
    asyncio.run(index(other, "Projects/a.txt", f"OTHER{RUN} someone else's notes"))
    db = SessionLocal()
    provider = NeverCalled()
    try:
        # No scope: refused, not widened to every document.
        refused(lambda: search_documents(db, owner, "notes"), "no scope arguments")
        refused(lambda: search_documents(db, owner, "notes", context=None, allowed={("drive", "Projects/a.txt")}), "context None")
        refused(lambda: search_documents(db, owner, "notes", context=FILE, allowed=None), "allowed None")
        refused(lambda: search_documents(db, owner, "notes", context=FILE, allowed=[("drive", "Projects/a.txt")]), "allowed not a set")
        refused(lambda: answer_with_rag(db, owner, "notes", context=FILE, allowed=None, provider=provider), "answer without scope")
        refused(lambda: answer_with_rag(db, owner, "notes", provider=provider), "answer without arguments")
        print("ok no scope is refused")

        # Empty scope: zero retrieval and no provider call.
        assert asyncio.run(search_documents(db, owner, "notes", context=FILE, allowed=set())) == []
        result = asyncio.run(answer_with_rag(db, owner, "notes", context=FILE, allowed=set(), provider=provider))
        assert result["sources"] == [] and provider.calls == 0
        print("ok empty scope retrieves nothing")

        # Valid scope: the expected document, only the caller's own rows.
        hits = asyncio.run(search_documents(db, owner, "alpha notes", context=FILE, allowed={("drive", "Projects/a.txt")}))
        assert hits and all(MARK in hit["content"] for hit in hits)
        assert all(f"OTHER{RUN}" not in hit["content"] for hit in hits), "another user's row with the same path"
        print("ok valid scope retrieves the expected document")

        # Foreign scope: an allowed entry outside the context is refused.
        refused(lambda: search_documents(db, owner, "payroll", context=FILE, allowed={("drive", "Private/p.txt")}), "other file")
        refused(lambda: search_documents(db, owner, "payroll", context=FOLDER, allowed={("drive", "Private/p.txt")}), "other folder")
        refused(lambda: search_documents(db, owner, "x", context=FILE, allowed={("drive", "Projects/a.txt"), ("drive", "Private/p.txt")}), "mixed")
        refused(lambda: search_documents(db, owner, "x", context=FILE, allowed={("drive",)}), "malformed entry")
        print("ok foreign scope is denied")

        # Another Drive or location: refused at the context and in `allowed`.
        refused(lambda: search_documents(db, owner, "x", context=FILE, allowed={("documents", "Projects/a.txt")}), "other location")
        refused(lambda: search_documents(db, owner, "x", context=FILE, allowed={("drv_ffffffff", "Projects/a.txt")}), "other Drive")
        for location in ("drv_ffffffff", "remote", "trash"):
            try:
                normalize_context("file", location, "Projects/a.txt")
            except ScopeError:
                continue
            raise AssertionError(location)
        print("ok another Drive is denied")
        assert provider.calls == 0
    finally:
        db.close()
        cleanup()
    print("5 passed")


if __name__ == "__main__":
    original = rag_service.search_documents
    main()
    assert rag_service.search_documents is original
