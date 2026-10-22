"""V0.6.1 index integrity: idempotent, all-or-nothing re-indexing of each
document (V0.6.2 M1: one document at a time).

Uses the configured database (run it against a scratch database) and a fake
embedder, so no model is called. Rows are created for synthetic users and
removed by cleanup().
"""

import test_guard as _guard  # first: refuses any database but the test one

import asyncio

from sqlalchemy import text

from app.db.database import SessionLocal, engine
from app.services import document_service, rag_service
from app.services.ai_security import PATH_REDACTED
from app.services.document_service import index_logical_sources
from app.services.rag_scope import LogicalSource, ScopeError, normalize_context
from app.services.rag_service import search_documents
from rag_fixture import RUN, cleanup, user

CALLS = []
FAIL_AFTER = [None]
REAL_EMBEDDINGS = document_service.create_embeddings
REAL_QUERY_EMBEDDING = rag_service.embed_query


async def fake_embedding(chunk):
    """Deterministic 768-d vector; can be told to fail after N calls."""
    if FAIL_AFTER[0] is not None and len(CALLS) >= FAIL_AFTER[0]:
        raise RuntimeError("embedding service went away")
    CALLS.append(chunk)
    seed = sum(chunk.encode("utf-8")) % 997
    return [((seed + i) % 31) / 31.0 for i in range(768)]


async def fake_embeddings(chunks, **_limits):
    """The batch embedder, one fake vector per chunk (same failure rule)."""
    return [await fake_embedding(chunk) for chunk in chunks]


def src(path, body, file_type="txt", source_type="plain_text", location="drive"):
    return LogicalSource(location=location, relative_path=path, filename=path.split("/")[-1],
                         file_type=file_type, source_type=source_type, text=body)


def index(user_id, path, body, **kw):
    db = SessionLocal()
    try:
        context = normalize_context("file", kw.get("location", "drive"), path)
        return asyncio.run(index_logical_sources(db=db, user_id=user_id, context=context, sources=[src(path, body, **kw)]))
    finally:
        db.close()


def state(user_id, path):
    with engine.connect() as connection:
        row = connection.execute(text(
            "SELECT id, content_hash FROM documents WHERE user_id = :u AND relative_path = :p"),
            {"u": user_id, "p": path}).first()
        if row is None:
            return None, []
        chunks = [r[0] for r in connection.execute(text(
            "SELECT content FROM document_chunks WHERE document_id = :d ORDER BY chunk_index"), {"d": row[0]})]
        return row[1], chunks


def search(user_id, path, query):
    db = SessionLocal()
    try:
        context = normalize_context("file", "drive", path)
        return asyncio.run(search_documents(db, user_id, query, context=context, allowed={("drive", path)}, limit=10))
    finally:
        db.close()


def test_duplicate_indexing_is_idempotent():
    owner = user("dup")
    path = f"Research/dup-{RUN}.txt"
    CALLS.clear()
    assert index(owner, path, "Kestrel code VIOLET-4419") == 1
    first = len(CALLS)
    assert first >= 1
    for _ in range(3):
        assert index(owner, path, "Kestrel code VIOLET-4419") == 0, "unchanged text is not indexed again"
    assert len(CALLS) == first, "no embedding calls for unchanged text"
    digest, chunks = state(owner, path)
    assert digest and chunks == ["Kestrel code VIOLET-4419"]


def test_successful_reindex_removes_every_old_chunk():
    owner = user("reindex")
    path = f"Research/plan-{RUN}.pdf"
    old_body = "OLD-FACT-1111 " + ("alpha " * 600)
    index(owner, path, old_body, file_type="pdf", source_type="extracted_text")
    _, old_chunks = state(owner, path)
    assert len(old_chunks) > 1
    index(owner, path, "NEW-FACT-2222 only", file_type="pdf", source_type="extracted_text")
    _, chunks = state(owner, path)
    assert chunks == ["NEW-FACT-2222 only"], chunks
    found = search(owner, path, "OLD-FACT-1111")
    assert all("OLD-FACT-1111" not in hit["content"] for hit in found), "old text retrievable after re-index"


def test_failed_reindex_keeps_the_previous_index_exactly():
    owner = user("fail")
    path = f"Research/fail-{RUN}.docx"
    index(owner, path, "STABLE-FACT-3333 " + ("beta " * 500), file_type="docx", source_type="extracted_text")
    before = state(owner, path)
    CALLS.clear()
    FAIL_AFTER[0] = 1  # the second embedding call fails mid-document
    try:
        index(owner, path, "REPLACEMENT-4444 " + ("gamma " * 500), file_type="docx", source_type="extracted_text")
    except RuntimeError:
        pass
    else:
        raise AssertionError("expected the embedding failure to surface")
    finally:
        FAIL_AFTER[0] = None
    assert state(owner, path) == before, "a failed re-index changed the stored index"
    # The next attempt (embedder back) completes and replaces it.
    index(owner, path, "REPLACEMENT-4444 done", file_type="docx", source_type="extracted_text")
    assert state(owner, path)[1] == ["REPLACEMENT-4444 done"]


def test_an_embedder_that_returns_too_few_vectors_publishes_nothing():
    """Every chunk has its vector, or the document is not published: a
    short answer from the embedder must not store a document with chunks
    silently missing."""
    owner = user("short")
    path = f"Research/short-{RUN}.txt"
    index(owner, path, "SHORT-BEFORE-1111")
    before = state(owner, path)

    async def one_short(chunks, **_limits):
        return [await fake_embedding(chunk) for chunk in chunks][:-1]

    document_service.create_embeddings = one_short
    try:
        index(owner, path, "SHORT-AFTER-2222 " + ("delta " * 600))
    except ValueError:
        pass
    else:
        raise AssertionError("a document with missing chunk vectors was accepted")
    finally:
        document_service.create_embeddings = fake_embeddings
    assert state(owner, path) == before, "a partly embedded document was published"


def test_a_failed_first_index_leaves_no_document_row():
    owner = user("first")
    path = f"Research/new-{RUN}.txt"
    FAIL_AFTER[0] = 0
    try:
        index(owner, path, "never stored")
    except RuntimeError:
        pass
    finally:
        FAIL_AFTER[0] = None
    assert state(owner, path) == (None, []), "no half-indexed document"


def test_a_bad_source_in_a_batch_changes_nothing():
    owner = user("batch")
    good = f"Research/good-{RUN}.txt"
    index(owner, good, "GOOD-5555")
    before = state(owner, good)
    db = SessionLocal()
    try:
        context = normalize_context("folder", "drive", "Research")
        try:
            asyncio.run(index_logical_sources(db=db, user_id=owner, context=context, sources=[
                src(good, "CHANGED-6666"), src("Other/outside.txt", "outside the scope")]))
        except ScopeError:
            pass
        else:
            raise AssertionError("expected the out-of-scope source to be refused")
    finally:
        db.close()
    assert state(owner, good) == before, "an earlier source in a refused batch was changed"


def test_legacy_unsanitized_rows_are_replaced_on_next_index():
    owner = user("legacy")
    path = f"Research/legacy-{RUN}.txt"
    body = "Draft at /Users/someone/private/plan.txt with OPENAI_API_KEY=sk-scratchFAKEabcdefghijklmnop"
    index(owner, path, body)
    with engine.begin() as connection:
        doc_id = connection.execute(text(
            "SELECT id FROM documents WHERE user_id = :u AND relative_path = :p"), {"u": owner, "p": path}).scalar()
        # Simulate a row written before the path boundary existed.
        connection.execute(text("UPDATE document_chunks SET content = :c WHERE document_id = :d"), {"c": body, "d": doc_id})
        connection.execute(text("UPDATE documents SET content_hash = 'legacy' WHERE id = :d"), {"d": doc_id})
    index(owner, path, body)
    _, chunks = state(owner, path)
    joined = "\n".join(chunks)
    assert "/Users/someone" not in joined and "sk-scratchFAKE" not in joined, joined
    assert PATH_REDACTED in joined and "[REDACTED]" in joined
    assert all("/Users/someone" not in c and "sk-scratchFAKE" not in c for c in CALLS), "embedder saw raw text"


def test_retrieval_stays_inside_the_document_and_the_user():
    alice = user("alice")
    bob = user("bob")
    a = f"Research/a-{RUN}.txt"
    b = f"Research/b-{RUN}.txt"
    index(alice, a, "ALICE-ONLY-7777")
    index(alice, b, "ALICE-OTHER-8888")
    index(bob, a, "BOB-SAME-PATH-9999")
    hits = search(alice, a, "ALICE")
    assert hits and all(hit["relative_path"] == a for hit in hits)
    assert all("ALICE-OTHER" not in hit["content"] and "BOB" not in hit["content"] for hit in hits)


async def no_model_digest(*_args, **_kwargs):
    return None  # M2a-2: no real Ollama; the digest is simply not verified


REAL_MODEL_DIGEST = (document_service.model_digest, rag_service.model_digest)
document_service.model_digest = no_model_digest
rag_service.model_digest = no_model_digest
document_service.create_embeddings = fake_embeddings
rag_service.embed_query = fake_embedding
TESTS = [value for name, value in list(globals().items()) if name.startswith("test_")]
try:
    for test in TESTS:
        test()
        print(f"ok {test.__name__}")
finally:
    document_service.create_embeddings = REAL_EMBEDDINGS
    rag_service.embed_query = REAL_QUERY_EMBEDDING
    document_service.model_digest, rag_service.model_digest = REAL_MODEL_DIGEST
    cleanup()
print(f"{len(TESTS)} passed")
