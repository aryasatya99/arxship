"""V0.6.2 M1: per-document publication and bounded, resumable indexing.

Uses the configured database (run it against a disposable database only), a
fake embedder (no model is called), a scratch vault, and a recording model.
Rows are created for synthetic users and removed by cleanup().
"""

import test_guard as _guard  # first: refuses any database but the test one

import asyncio
import hashlib
import threading
import time

from fastapi.testclient import TestClient
from sqlalchemy import text

from app.db.database import SessionLocal, engine
from app.main import app
from app.services.ask_stream import NOT_INDEXED, STILL_INDEXING
from app.services import ai_providers, document_service, rag_service
from app.services.ai_providers import AIProvider, Availability
from app.services.ai_providers.base import CHAT, STRUCTURED, ProviderUnavailable
from app.services.ai_security import model_input_text
from app.services.document_service import (
    IndexConfigSnapshot,
    IndexLimits,
    _lock_key,
    chunk_text,
    index_sources,
)
from app.services.embedding_service import EMBEDDING_DIMENSIONS, SEARCH_UNAVAILABLE, EmbeddingDeadline
from app.services.rag_scope import LogicalSource, ScopeError, normalize_context
from app.services.rag_service import search_documents
from rag_fixture import EMAILS, RUN, cleanup, user
from session_fixture import ScratchVault, bearer

REAL_EMBEDDINGS = document_service.create_embeddings
REAL_QUERY_EMBEDDING = rag_service.embed_query
FOLDER = f"Index{RUN}"


class RecordingModel(AIProvider):
    """Stands in for Ollama Local: records what the model would have seen."""

    id = "ollama"
    name = "Ollama Local"
    capabilities = frozenset({CHAT, STRUCTURED})

    def __init__(self):
        self.calls = []

    def model(self):
        return "recording"

    async def availability(self):
        return Availability(True, "Available")

    async def _complete(self, system, prompt, structured, max_tokens):
        self.calls.append(prompt)
        return "Answer from the scoped file."


class FakeEmbedder:
    """Deterministic vectors. `fail` decides per chunk; `before` runs before
    each batch (to look at the database mid-document, or to wait)."""

    def __init__(self):
        self.calls: list[str] = []
        self.fail = lambda chunk: False
        self.error: BaseException = ProviderUnavailable(SEARCH_UNAVAILABLE)
        self.before = None

    async def __call__(self, chunks, **_limits):
        if self.before is not None:
            self.before(chunks)
        out = []
        for chunk in chunks:
            if self.fail(chunk):
                raise self.error
            self.calls.append(chunk)
            seed = sum(chunk.encode("utf-8")) % 997
            out.append([((seed + i) % 31) / 31.0 for i in range(EMBEDDING_DIMENSIONS)])
        return out


EMBED = FakeEmbedder()


async def query_embedding(text_):
    seed = sum(text_.encode("utf-8")) % 997
    return [((seed + i) % 31) / 31.0 for i in range(EMBEDDING_DIMENSIONS)]


def src(name, body):
    path = f"{FOLDER}/{name}"
    return LogicalSource(location="drive", relative_path=path, filename=name, file_type="txt",
                         source_type="plain_text", text=body)


def digest(body):
    """The version hash the index stores: of the validated (trimmed) text."""
    return hashlib.sha256(model_input_text(body.strip()).encode("utf-8")).hexdigest()


def body_of(chunks, tag):
    """A body that chunk_text splits into exactly `chunks` chunks."""
    unit = (tag + " ") * 200  # 1000+ characters per chunk before overlap
    text_ = (unit * chunks)[: 850 * (chunks - 1) + 900] if chunks > 1 else tag
    assert len(chunk_text(text_)) == chunks, (chunks, len(chunk_text(text_)))
    return text_


def run(owner, sources, limits=None, clock=time.monotonic):
    db = SessionLocal()
    try:
        context = normalize_context("folder", "drive", FOLDER)
        return asyncio.run(index_sources(db, owner, context, sources, limits=limits or IndexLimits(), clock=clock))
    finally:
        db.close()


def rows(owner, name):
    """(document count, [(hash, chunk content...)]) for one path."""
    with engine.connect() as connection:
        docs = connection.execute(text(
            "SELECT id, content_hash FROM documents WHERE user_id = :u AND relative_path = :p ORDER BY id"),
            {"u": owner, "p": f"{FOLDER}/{name}"}).all()
        out = []
        for doc_id, content_hash in docs:
            chunks = [r[0] for r in connection.execute(text(
                "SELECT content FROM document_chunks WHERE document_id = :d ORDER BY chunk_index"), {"d": doc_id})]
            out.append((content_hash, chunks))
        return len(docs), out


def search(owner, names, pins=None):
    db = SessionLocal()
    try:
        context = normalize_context("folder", "drive", FOLDER)
        allowed = {("drive", f"{FOLDER}/{name}") for name in names}
        digests = None if pins is None else {("drive", f"{FOLDER}/{name}"): value for name, value in pins.items()}
        fingerprint = None if pins is None else IndexConfigSnapshot().fingerprint
        return asyncio.run(search_documents(db, owner, "fact", context=context, allowed=allowed, digests=digests,
                                            fingerprint=fingerprint, limit=50))
    finally:
        db.close()


def states(report):
    return {doc.relative_path.rsplit("/", 1)[-1]: (doc.state, doc.code, doc.retryable) for doc in report.documents}


# 1 ---------------------------------------------------------------------------
def test_one_failing_document_does_not_undo_the_others():
    owner = user("m1-abc")
    EMBED.fail = lambda chunk: "C-FACT" in chunk
    report = run(owner, [src("a.txt", "A-FACT one"), src("b.txt", "B-FACT two"), src("c.txt", "C-FACT three")])
    EMBED.fail = lambda chunk: False
    assert states(report) == {
        "a.txt": ("current", "", False),
        "b.txt": ("current", "", False),
        "c.txt": ("failed", "embedding_unavailable", True),
    }, states(report)
    assert rows(owner, "a.txt")[0] == 1 and rows(owner, "b.txt")[0] == 1, "A and B stay published"
    for name, body in (("a.txt", "A-FACT one"), ("b.txt", "B-FACT two")):
        (_, [(content_hash, chunks)]) = rows(owner, name)
        assert content_hash == digest(body) and chunks == [body], f"{name} stored under its own version"
    assert rows(owner, "c.txt") == (0, []), "nothing of C"
    assert report.summary()["complete"] is False and report.summary()["failed"] == 1
    # The failure entry carries no text, digest, or error detail.
    public = report.summary()["documents"]
    assert public == [{"location": "drive", "relative_path": f"{FOLDER}/c.txt", "state": "failed",
                       "code": "embedding_unavailable", "retryable": True}], public


# 2 and the retention/retrieval guarantee ------------------------------------
def test_a_failed_replacement_keeps_the_old_index_but_never_serves_it():
    owner = user("m1-keep")
    old, new = "OLD-C-FACT stable " * 10, "NEW-C-FACT replacement " * 10
    assert states(run(owner, [src("c.txt", old)]))["c.txt"][0] == "current"
    before = rows(owner, "c.txt")
    EMBED.fail = lambda chunk: "NEW-C-FACT" in chunk
    report = run(owner, [src("c.txt", new)])
    EMBED.fail = lambda chunk: False
    assert states(report)["c.txt"][:2] == ("failed", "embedding_unavailable")
    assert rows(owner, "c.txt") == before, "the previous index is kept exactly"
    # Retention is not retrievability: pinned to the text sent now, the old
    # rows are never returned; pinned to the old text they still are.
    assert report.current_digests() == {}, "C is not current"
    assert search(owner, ["c.txt"], pins={"c.txt": digest(new)}) == []
    assert search(owner, ["c.txt"], pins={"c.txt": digest(old)}), "kept, and served only for its own version"
    # Retried with the embedder back, the new version replaces it whole.
    assert states(run(owner, [src("c.txt", new)]))["c.txt"][0] == "current"
    (count, [(content_hash, chunks)]) = rows(owner, "c.txt")
    assert count == 1 and content_hash == digest(new) and all("OLD-C-FACT" not in c for c in chunks)


def test_chat_never_answers_from_a_stale_index():
    owner_vault = ScratchVault()
    try:
        account = owner_vault.account(f"m1-chat-{RUN}")
        token = owner_vault.session(account)
        EMAILS.append(f"{account['principal_id']}@principal.arxship")
        client = TestClient(app)
        path = f"{FOLDER}/memo.txt"

        def ask(body, model):
            payload = {
                "prompt": "What is the fact?", "provider": "ollama",
                "context": {"scope": "file", "location": "drive", "relative_path": path},
                "sources": [{"location": "drive", "relative_path": path, "filename": "memo.txt",
                             "file_type": "txt", "source_type": "plain_text", "text": body}],
            }
            original = ai_providers.PROVIDERS["ollama"]
            ai_providers.PROVIDERS["ollama"] = model
            try:
                return client.post("/chat", json=payload, headers=bearer(token))
            finally:
                ai_providers.PROVIDERS["ollama"] = original

        model = RecordingModel()
        first = ask("SECRET-OLD-VERSION fact", model)
        assert first.status_code == 200 and first.json()["indexing"]["complete"] is True, first.text
        assert "SECRET-OLD-VERSION" in model.calls[-1]
        # The file changed (the old text was removed); its re-index fails.
        EMBED.fail = lambda chunk: "NEW-VERSION" in chunk
        model = RecordingModel()
        second = ask("NEW-VERSION fact", model)
        EMBED.fail = lambda chunk: False
        assert second.status_code == 503 and second.json()["detail"] == SEARCH_UNAVAILABLE, second.text
        assert model.calls == [], "the model never saw the removed text"
        # The embedder is back: the new text is indexed and used.
        model = RecordingModel()
        third = ask("NEW-VERSION fact", model)
        assert third.status_code == 200 and third.json()["indexing"] == {
            "complete": True, "current": 1, "pending": 0, "failed": 0, "documents": []}
        assert "NEW-VERSION" in model.calls[-1] and "SECRET-OLD-VERSION" not in model.calls[-1]
    finally:
        owner_vault.close()


# 3 ---------------------------------------------------------------------------
def test_no_incomplete_document_is_ever_stored_or_retrievable():
    owner = user("m1-partial")
    body = body_of(3, "PARTIAL-FACT")
    seen = []

    def look(_chunks):
        # Mid-document, between batches: nothing of it is in the database.
        seen.append(rows(owner, "d.txt"))
        if len(seen) == 3:
            raise RuntimeError("embedder dropped the connection")

    EMBED.before = look
    report = run(owner, [src("d.txt", body)], limits=IndexLimits(batch_size=1))
    EMBED.before = None
    assert seen == [(0, []), (0, []), (0, [])], seen
    assert states(report)["d.txt"][:2] == ("failed", "embedding_unavailable")
    assert rows(owner, "d.txt") == (0, []), "no document row, no chunks"
    assert search(owner, ["d.txt"]) == [], "nothing retrievable"


# 4 ---------------------------------------------------------------------------
def test_retries_neither_duplicate_nor_repeat_finished_work():
    owner = user("m1-retry")
    sources = [src("a.txt", body_of(2, "RA")), src("b.txt", body_of(2, "RB")), src("c.txt", body_of(2, "RC"))]
    EMBED.calls.clear()
    first = run(owner, sources, limits=IndexLimits(max_chunks_per_request=2))
    assert [s[0] for s in states(first).values()] == ["current", "pending", "pending"]
    assert len(EMBED.calls) == 2
    second = run(owner, sources, limits=IndexLimits(max_chunks_per_request=2))
    assert [s[0] for s in states(second).values()] == ["current", "current", "pending"]
    assert len(EMBED.calls) == 4, "A was not embedded again"
    run(owner, sources, limits=IndexLimits(max_chunks_per_request=2))
    EMBED.calls.clear()
    again = run(owner, sources)
    assert all(s[0] == "current" for s in states(again).values()) and again.published == 0
    assert EMBED.calls == [], "nothing re-embedded once current"
    for name in ("a.txt", "b.txt", "c.txt"):
        count, [(_, chunks)] = rows(owner, name)
        assert count == 1 and len(chunks) == 2, (name, count, len(chunks))


# 5 and 6 ---------------------------------------------------------------------
def test_budgeted_work_stays_pending_and_always_completes():
    owner = user("m1-budget")
    sources = [src(f"{n}.txt", body_of(2, f"BUDGET{n}")) for n in "abcde"]
    limits = IndexLimits(max_chunks_per_request=3)
    rounds = []
    for _ in range(10):
        report = run(owner, sources, limits=limits)
        rounds.append((report.published, report.count("pending")))
        if report.summary()["complete"]:
            break
    assert rounds == [(1, 4), (1, 3), (1, 2), (1, 1), (1, 0)], rounds
    assert all(p >= 1 for p, _ in rounds), "every request finishes at least one document"


def test_a_document_larger_than_the_budget_still_completes():
    owner = user("m1-large")
    big = body_of(6, "LARGE")
    sources = [src("big.txt", big), src("small.txt", "SMALL")]
    limits = IndexLimits(max_chunks_per_request=2)
    # Smallest first: the small document, then nothing else fits.
    first = run(owner, sources, limits=limits)
    assert states(first)["small.txt"][0] == "current" and states(first)["big.txt"][0] == "pending", states(first)
    # Next request: the large document is the first waiting one, so it runs
    # to the end although it is three times the budget.
    second = run(owner, sources, limits=limits)
    assert states(second)["big.txt"][0] == "current", states(second)
    assert len(rows(owner, "big.txt")[1][0][1]) == 6
    # Above the per-document cap it fails for good instead of staying pending.
    report = run(owner, [src("huge.txt", body_of(4, "HUGE"))], limits=IndexLimits(max_document_chunks=3))
    assert states(report)["huge.txt"] == ("failed", "too_large", False)


def test_time_limits_stop_new_work_and_abandon_unfinished_work():
    owner = user("m1-time")
    now = [0.0]

    def clock():
        return now[0]

    def slow(_chunks):
        now[0] += 40  # each batch "takes" 40 seconds

    EMBED.before = slow
    sources = [src("a.txt", "TIME-A"), src("b.txt", "TIME-B"), src("c.txt", "TIME-C")]
    report = run(owner, sources, clock=clock)
    EMBED.before = None
    # a: 0→40s, b starts at 40 (< 60 soft) and ends 80, c is not started.
    assert [s[0] for s in states(report).values()] == ["current", "current", "pending"]

    async def past_deadline(_chunks, **_limits):
        raise EmbeddingDeadline()

    document_service.create_embeddings = past_deadline
    try:
        report = run(owner, [src("c.txt", "TIME-C"), src("d.txt", "TIME-D")])
    finally:
        document_service.create_embeddings = EMBED
    assert states(report) == {"c.txt": ("failed", "indexing_timed_out", True), "d.txt": ("pending", "", False)}
    assert rows(owner, "c.txt") == (0, [])


# 7 ---------------------------------------------------------------------------
def test_concurrent_indexing_publishes_one_consistent_version():
    owner = user("m1-race")
    key = _lock_key(owner, "drive", f"{FOLDER}/race.txt")
    for bodies in (("RACE-SAME " * 50, "RACE-SAME " * 50), ("RACE-V1 " * 50, "RACE-V2 " * 300)):
        results = {}

        def worker(label, body):
            results[label] = run(owner, [src("race.txt", body)])

        # Hold the document's publication lock from outside, so both
        # requests finish embedding and then wait to publish at once.
        holder = engine.connect()
        holder.execute(text("SELECT pg_advisory_lock(:k)"), {"k": key})
        threads = [threading.Thread(target=worker, args=(label, body)) for label, body in zip("xy", bodies, strict=True)]
        for thread in threads:
            thread.start()
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            waiting = holder.execute(text(
                "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND NOT granted")).scalar()
            if waiting == 2:
                break
            time.sleep(0.02)
        assert waiting == 2, f"both publishers should be waiting on the lock, saw {waiting}"
        holder.execute(text("SELECT pg_advisory_unlock(:k)"), {"k": key})
        holder.close()
        for thread in threads:
            thread.join(30)
        assert set(results) == {"x", "y"}, "both requests finished"
        count, versions = rows(owner, "race.txt")
        assert count == 1, f"{count} document rows"
        (content_hash, chunks) = versions[0]
        winner = [body for body in bodies if digest(body) == content_hash]
        assert winner, "the stored hash is one of the versions"
        assert chunks == chunk_text(model_input_text(winner[0])), "chunks are exactly that version's, unmixed"
        assert sum(report.published for report in results.values()) == (1 if bodies[0] == bodies[1] else 2)


# 8 ---------------------------------------------------------------------------
def test_an_embedder_outage_is_reported_and_stops_cleanly():
    owner = user("m1-outage")
    run(owner, [src("kept.txt", "KEPT-FACT")])
    EMBED.fail = lambda chunk: True
    report = run(owner, [src("kept.txt", "KEPT-FACT"), src("x.txt", "X"), src("y.txt", "Y"), src("z.txt", "Z")])
    EMBED.fail = lambda chunk: False
    assert states(report) == {
        "kept.txt": ("current", "", False),
        "x.txt": ("failed", "embedding_unavailable", True),
        "y.txt": ("failed", "embedding_unavailable", True),
        "z.txt": ("pending", "", False),
    }, states(report)
    # A single document the embedder rejects does not block the rest.
    EMBED.fail = lambda chunk: chunk == "X"
    report = run(owner, [src("x.txt", "X"), src("y.txt", "Y"), src("z.txt", "Z")])
    EMBED.fail = lambda chunk: False
    assert [s[0] for s in states(report).values()] == ["failed", "current", "current"]


def test_duplicate_sources_are_refused_before_anything_changes():
    owner = user("m1-dup")
    try:
        run(owner, [src("a.txt", "ONE"), src("a.txt", "TWO")])
    except ScopeError:
        pass
    else:
        raise AssertionError("a source listed twice was accepted")
    assert rows(owner, "a.txt") == (0, [])


def test_pinning_is_exact_and_refuses_mismatched_pins():
    owner = user("m1-pins")
    run(owner, [src("p.txt", "PIN-FACT")])
    for bad in ({"q.txt": digest("PIN-FACT")}, {"p.txt": "short"}):
        try:
            search(owner, ["p.txt"], pins=bad)
        except ScopeError:
            continue
        raise AssertionError(f"accepted pins {bad}")
    assert search(owner, ["p.txt"], pins={"p.txt": digest("PIN-FACT")})


def test_the_chat_reply_says_when_nothing_could_be_answered_yet():
    vault = ScratchVault()
    try:
        account = vault.account(f"m1-pending-{RUN}")
        token = vault.session(account)
        EMAILS.append(f"{account['principal_id']}@principal.arxship")
        client = TestClient(app)
        path = f"{FOLDER}/toolarge.txt"
        payload = {
            "prompt": "What?", "provider": "ollama",
            "context": {"scope": "file", "location": "drive", "relative_path": path},
            "sources": [{"location": "drive", "relative_path": path, "filename": "toolarge.txt",
                         "file_type": "txt", "source_type": "plain_text", "text": body_of(4, "TOOLARGE")}],
        }
        model = RecordingModel()
        original_limits = document_service.IndexLimits.from_env
        original_model = ai_providers.PROVIDERS["ollama"]
        ai_providers.PROVIDERS["ollama"] = model
        document_service.IndexLimits.from_env = classmethod(lambda cls: IndexLimits(max_document_chunks=3))
        try:
            reply = client.post("/chat", json=payload, headers=bearer(token))
        finally:
            document_service.IndexLimits.from_env = original_limits
            ai_providers.PROVIDERS["ollama"] = original_model
        assert reply.status_code == 200 and reply.json()["response"] == NOT_INDEXED, reply.text
        assert reply.json()["indexing"]["documents"][0]["code"] == "too_large" and model.calls == []
        assert "TOOLARGE" not in reply.text, "no document text in the reply"
        assert STILL_INDEXING != NOT_INDEXED
    finally:
        vault.close()



# Audit fixes (database-backed) ----------------------------------------------
def test_chat_uses_only_the_current_document_when_another_fails():
    vault = ScratchVault()
    try:
        account = vault.account(f"m1-mixed-{RUN}")
        token = vault.session(account)
        EMAILS.append(f"{account['principal_id']}@principal.arxship")
        client = TestClient(app)
        folder = f"{FOLDER}/Mixed"

        def payload(files):
            return {
                "prompt": "What are the facts?", "provider": "ollama",
                "context": {"scope": "folder", "location": "drive", "relative_path": folder},
                "sources": [{"location": "drive", "relative_path": f"{folder}/{name}", "filename": name,
                             "file_type": "txt", "source_type": "plain_text", "text": body}
                            for name, body in files],
            }

        def ask(files, model):
            original = ai_providers.PROVIDERS["ollama"]
            ai_providers.PROVIDERS["ollama"] = model
            try:
                return client.post("/chat", json=payload(files), headers=bearer(token))
            finally:
                ai_providers.PROVIDERS["ollama"] = original

        # Both indexed once; then b.txt changes and its re-index fails.
        assert ask([("a.txt", "MIXED-A-CURRENT fact"), ("b.txt", "MIXED-B-OLD fact")], RecordingModel()).status_code == 200
        EMBED.fail = lambda chunk: "MIXED-B-NEW" in chunk
        model = RecordingModel()
        reply = ask([("a.txt", "MIXED-A-CURRENT fact"), ("b.txt", "MIXED-B-NEW fact")], model)
        EMBED.fail = lambda chunk: False
        assert reply.status_code == 200, reply.text
        seen = "\n".join(model.calls)
        assert "MIXED-A-CURRENT" in seen, "the current document is used"
        assert "MIXED-B-OLD" not in seen and "MIXED-B-NEW" not in seen, "nothing of the failed document"
        indexing = reply.json()["indexing"]
        assert (indexing["complete"], indexing["current"], indexing["failed"]) == (False, 1, 1), indexing
        assert [d["relative_path"] for d in reply.json()["sources"]] == [f"{folder}/a.txt"], reply.json()["sources"]
    finally:
        vault.close()


def test_a_busy_publication_lock_times_out_cleanly_and_retries():
    owner = user("m1-lock")
    key = _lock_key(owner, "drive", f"{FOLDER}/locked.txt")
    holder = engine.connect()
    holder.execute(text("SELECT pg_advisory_lock(:k)"), {"k": key})
    try:
        started = time.monotonic()
        report = run(owner, [src("locked.txt", "LOCKED-FACT"), src("free.txt", "FREE-FACT")],
                     limits=IndexLimits(lock_timeout_seconds=0.3))
        waited = time.monotonic() - started
    finally:
        holder.execute(text("SELECT pg_advisory_unlock(:k)"), {"k": key})
        holder.close()
    assert states(report)["locked.txt"] == ("failed", "index_busy", True), states(report)
    assert states(report)["free.txt"][0] == "current", "the other document still made progress"
    assert waited < 3, f"waited {waited:.1f}s for the lock"
    assert rows(owner, "locked.txt") == (0, []), "nothing written while busy"
    assert states(run(owner, [src("locked.txt", "LOCKED-FACT")]))["locked.txt"][0] == "current"

# M2a-2: no real Ollama for the model digest either (None: not verified).
DIGEST = {"value": None}


async def fake_model_digest(*_args, **_kwargs):
    return DIGEST["value"]


def test_rows_from_another_configuration_are_reindexed_lazily_and_never_served():
    owner = user("m2a2-config")
    body = "CONFIG-FACT stable"
    run(owner, [src("cfg.txt", body)])
    fingerprint = IndexConfigSnapshot().fingerprint
    with engine.connect() as connection:
        stored = connection.execute(text(
            "SELECT index_fingerprint, embedding_model_digest FROM documents WHERE user_id = :u AND relative_path = :p"),
            {"u": owner, "p": f"{FOLDER}/cfg.txt"}).one()
    assert tuple(stored) == (fingerprint, None), stored
    # A row from before M2a-2 (NULL fingerprint), and one from another configuration.
    for old in (None, "c" * 64):
        with engine.begin() as connection:
            connection.execute(text("UPDATE documents SET index_fingerprint = :f WHERE user_id = :u"), {"f": old, "u": owner})
        assert search(owner, ["cfg.txt"], pins={"cfg.txt": digest(body)}) == [], f"served with fingerprint {old}"
        EMBED.calls.clear()
        report = run(owner, [src("cfg.txt", body)])
        assert [(d.state, d.reason) for d in report.documents] == [("current", "index_config_changed")]
        assert EMBED.calls, "re-embedded"
        assert search(owner, ["cfg.txt"], pins={"cfg.txt": digest(body)}), "served again once current"
    # A verified digest is stored with the document; a conflicting one makes it stale.
    DIGEST["value"] = "sha256:" + "a" * 64
    with engine.begin() as connection:
        connection.execute(text("UPDATE documents SET index_fingerprint = NULL WHERE user_id = :u"), {"u": owner})
    run(owner, [src("cfg.txt", body)])
    with engine.connect() as connection:
        assert connection.execute(text("SELECT embedding_model_digest FROM documents WHERE user_id = :u"),
                                  {"u": owner}).scalar() == "sha256:" + "a" * 64
    DIGEST["value"] = "sha256:" + "b" * 64
    EMBED.calls.clear()
    assert states(run(owner, [src("cfg.txt", body)]))["cfg.txt"][0] == "current" and EMBED.calls, "stale under B"
    DIGEST["value"] = None
    EMBED.calls.clear()
    assert states(run(owner, [src("cfg.txt", body)]))["cfg.txt"][0] == "current" and not EMBED.calls, "unknown: no redo"


REAL_MODEL_DIGEST = (document_service.model_digest, rag_service.model_digest)
document_service.model_digest = fake_model_digest
rag_service.model_digest = fake_model_digest
document_service.create_embeddings = EMBED
rag_service.embed_query = query_embedding
TESTS = [value for name, value in list(globals().items()) if name.startswith("test_") and callable(value)]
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
