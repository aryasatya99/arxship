"""V0.6.2 M1 limits: the Ask body limit (HTTP 413 before anything runs), the
configurable indexing limits, the batch embedder's bounded retries and
total deadline, and index_sources' ordering and cancellation safety.

No database (lookups and publication are replaced by an in-memory store),
no model. Two kinds of test: deterministic unit tests (fake embedder, fake
store), and local network tests against a mock HTTP server on 127.0.0.1
(real sockets and timers, with generous margins).
Run: .venv/bin/python test_index_limits.py
"""

import test_guard as _guard  # first: refuses any database but the test one

import asyncio
import json
import os
import threading
import time
from http.server import BaseHTTPRequestHandler, HTTPServer

LIMIT = 4096
os.environ["ARXSHIP_CHAT_MAX_BODY_BYTES"] = str(LIMIT)

from fastapi.testclient import TestClient  # noqa: E402

from app import main  # noqa: E402
from app.services import document_service, embedding_service, rag_service  # noqa: E402
from app.services.ai_providers.base import ProviderUnavailable  # noqa: E402
from app.services.document_service import IndexLimits  # noqa: E402
from app.services.embedding_service import (  # noqa: E402
    EMBED_ENDPOINT_UNSUPPORTED,
    EMBED_MODEL_MISSING,
    EMBEDDING_DIMENSIONS,
    SEARCH_UNAVAILABLE,
    EmbeddingDeadline,
    EmbeddingUnsupported,
    create_embeddings,
)
from app.services.rag_scope import LogicalSource, ScopeError, normalize_context  # noqa: E402
from session_fixture import ScratchVault, bearer  # noqa: E402

checks = 0


def check(name, body):
    global checks
    body()
    checks += 1
    print(f"ok {name}")


INDEXED = []


async def recording_index(*args, **kwargs):
    INDEXED.append(kwargs.get("sources"))
    raise AssertionError("indexing must not start")


main.index_sources = recording_index
client = TestClient(main.app)

# No test here talks to Ollama: the model digest comes from this fake.
DIGEST = {"value": None, "after": []}


async def fake_model_digest(*_args, **_kwargs):
    if DIGEST["after"]:
        DIGEST["value"] = DIGEST["after"].pop(0)
    return DIGEST["value"]


REAL_MODEL_DIGEST = (document_service.model_digest, rag_service.model_digest)
document_service.model_digest = fake_model_digest
rag_service.model_digest = fake_model_digest


def ask_body(size):
    text = "x" * size
    return {
        "prompt": "q",
        "context": {"scope": "file", "location": "drive", "relative_path": "a.txt"},
        "sources": [{"location": "drive", "relative_path": "a.txt", "filename": "a.txt",
                     "file_type": "txt", "source_type": "plain_text", "text": text}],
    }


def oversized_requests_are_refused_before_anything_runs():
    assert main.MAX_CHAT_BODY_BYTES == LIMIT
    # Declared too large: refused before authentication (no session sent).
    reply = client.post("/chat", content=json.dumps(ask_body(LIMIT)), headers={"Content-Type": "application/json"})
    assert reply.status_code == 413 and reply.json() == {"detail": main.CHAT_TOO_LARGE}, reply.text
    # No Content-Length (chunked): counted while reading.
    payload = json.dumps(ask_body(LIMIT)).encode()
    reply = client.post("/chat", content=iter([payload[:1000], payload[1000:]]),
                        headers={"Content-Type": "application/json"})
    assert reply.status_code == 413, reply.status_code
    # A malformed length is refused as too large.
    reply = client.post("/chat", content=b"{}", headers={"Content-Type": "application/json", "Content-Length": "x"})
    assert reply.status_code == 413 and reply.json() == {"detail": main.CHAT_TOO_LARGE}, reply.status_code
    # The drafting route shares the limit.
    reply = client.post("/chat/action-proposal", content=b"{" + b" " * LIMIT + b"}",
                        headers={"Content-Type": "application/json"})
    assert reply.status_code == 413
    assert INDEXED == [], "indexing started"


def requests_under_the_limit_reach_the_route_unchanged():
    # Under the limit, the body is handed on whole: the route runs and
    # refuses the missing session (401), so nothing is indexed either.
    for content in (json.dumps(ask_body(100)).encode(), iter([b'{"prompt":', b'"q"}'])):
        reply = client.post("/chat", content=content, headers={"Content-Type": "application/json"})
        assert reply.status_code == 401, (reply.status_code, reply.text)
    # Other routes are not limited by it.
    assert client.get("/").status_code == 200
    assert INDEXED == []


def limits_are_configurable_and_fail_safe():
    names = {
        "ARXSHIP_INDEX_MAX_CHUNKS_PER_REQUEST": ("max_chunks_per_request", "7", 7),
        "ARXSHIP_INDEX_SOFT_SECONDS": ("soft_seconds", "1.5", 1.5),
        "ARXSHIP_INDEX_HARD_SECONDS": ("hard_seconds", "9", 9.0),
        "ARXSHIP_INDEX_MAX_DOCUMENT_CHUNKS": ("max_document_chunks", "11", 11),
        "ARXSHIP_EMBED_BATCH_SIZE": ("batch_size", "4", 4),
        "ARXSHIP_EMBED_ATTEMPTS": ("attempts", "3", 3),
        "ARXSHIP_EMBED_TIMEOUT_SECONDS": ("call_timeout_seconds", "2.5", 2.5),
        "ARXSHIP_INDEX_LOCK_TIMEOUT_SECONDS": ("lock_timeout_seconds", "0.25", 0.25),
    }
    defaults = IndexLimits()
    try:
        for name, (_, raw, _) in names.items():
            os.environ[name] = raw
        configured = IndexLimits.from_env()
        for field, _, value in names.values():
            assert getattr(configured, field) == value, field
        for bad in ("", "0", "-3", "many", "nan"):
            for name in names:
                os.environ[name] = bad
            fallback = IndexLimits.from_env()
            for field, _, _ in names.values():
                assert getattr(fallback, field) == getattr(defaults, field), (bad, field)
    finally:
        for name in names:
            os.environ.pop(name, None)
    assert defaults.max_document_chunks <= defaults.max_chunks_per_request
    assert defaults.soft_seconds < defaults.hard_seconds < 300, "inside the desktop app's 300 s Ask limit"


class Embedder(BaseHTTPRequestHandler):
    """Answers /api/embed as scripted: 'ok', 'error', 'short', or 'slow'."""

    script: list[str] = []
    hits = 0

    def do_POST(self):
        type(self).hits += 1
        length = int(self.headers.get("Content-Length", "0"))
        texts = json.loads(self.rfile.read(length))["input"]
        mode = type(self).script.pop(0) if type(self).script else "ok"
        if mode == "slow":
            time.sleep(1.5)
        if mode == "error":
            self.send_response(500)
            self.end_headers()
            return
        vectors = [[0.1] * (EMBEDDING_DIMENSIONS - (1 if mode == "short" else 0)) for _ in texts]
        body = json.dumps({"embeddings": vectors}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


def with_embedder(script, run):
    server = HTTPServer(("127.0.0.1", 0), Embedder)
    Embedder.script, Embedder.hits = list(script), 0
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    original = embedding_service.OLLAMA_EMBED_BATCH_URL
    embedding_service.OLLAMA_EMBED_BATCH_URL = f"http://127.0.0.1:{server.server_address[1]}/api/embed"
    try:
        return run()
    finally:
        embedding_service.OLLAMA_EMBED_BATCH_URL = original
        server.shutdown()
        server.server_close()


def embed(**kwargs):
    options = {"deadline": time.monotonic() + 30, "timeout": 5, "attempts": 2, "backoff": 0.01}
    options.update(kwargs)
    return asyncio.run(create_embeddings(["a", "b", "c"], **options))


def raises(kind, run):
    try:
        run()
    except kind:
        return
    raise AssertionError(f"expected {kind.__name__}")


def the_batch_embedder_is_bounded():
    # One request per batch, one vector per text.
    vectors, hits = with_embedder(["ok"], lambda: (embed(), Embedder.hits))
    assert len(vectors) == 3 and hits == 1
    # A failed try is retried once, then succeeds.
    assert with_embedder(["error", "ok"], lambda: (len(embed()), Embedder.hits)) == (3, 2)
    # Every try fails: exactly `attempts` requests, then ProviderUnavailable
    # with the fixed, generic message.
    def always_failing():
        raises(ProviderUnavailable, lambda: embed(attempts=3))
        return Embedder.hits
    assert with_embedder(["error"] * 5, always_failing) == 3
    # A malformed answer (wrong dimension) is a failure, never stored.
    def malformed():
        raises(ProviderUnavailable, lambda: embed(attempts=2))
        return Embedder.hits
    assert with_embedder(["short", "short"], malformed) == 2
    # The deadline bounds the wait: a slow answer past it is EmbeddingDeadline.
    def slow():
        started = time.monotonic()
        raises(EmbeddingDeadline, lambda: embed(deadline=time.monotonic() + 0.5, timeout=5))
        return time.monotonic() - started
    assert with_embedder(["slow"], slow) < 1.4, "waited past the deadline"
    # Nothing is sent once the deadline has passed.
    def late():
        raises(EmbeddingDeadline, lambda: embed(deadline=time.monotonic() - 1))
        return Embedder.hits
    assert with_embedder([], late) == 0
    # The service unreachable: ProviderUnavailable, not a hang.
    original = embedding_service.OLLAMA_EMBED_BATCH_URL
    embedding_service.OLLAMA_EMBED_BATCH_URL = "http://127.0.0.1:9/api/embed"
    try:
        raises(ProviderUnavailable, lambda: embed())
    finally:
        embedding_service.OLLAMA_EMBED_BATCH_URL = original



# ---- Network tests (local mock server): total deadline and 404 handling ----

class Trickle(BaseHTTPRequestHandler):
    """Answers at once, then sends the body in 25 pieces, one every 0.2 s
    (about 5 s in all): every read gets data well inside any per-read
    timeout."""

    hits = 0

    def do_POST(self):
        type(self).hits += 1
        self.rfile.read(int(self.headers.get("Content-Length", "0")))
        body = json.dumps({"embeddings": [[0.1] * EMBEDDING_DIMENSIONS]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        step = len(body) // 25 + 1
        try:
            for index in range(0, len(body), step):  # the whole body, over about 5 s
                self.wfile.write(body[index : index + step])
                self.wfile.flush()
                time.sleep(0.2)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def log_message(self, *args):
        pass


class NotFound(BaseHTTPRequestHandler):
    body = b"404 page not found"
    content_type = "text/plain"
    hits = 0

    def do_POST(self):
        type(self).hits += 1
        self.rfile.read(int(self.headers.get("Content-Length", "0")))
        self.send_response(404)
        self.send_header("Content-Type", type(self).content_type)
        self.send_header("Content-Length", str(len(type(self).body)))
        self.end_headers()
        self.wfile.write(type(self).body)

    def log_message(self, *args):
        pass


def serving(handler, run):
    server = HTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    original = embedding_service.OLLAMA_EMBED_BATCH_URL
    embedding_service.OLLAMA_EMBED_BATCH_URL = f"http://127.0.0.1:{server.server_address[1]}/api/embed"
    try:
        return run()
    finally:
        embedding_service.OLLAMA_EMBED_BATCH_URL = original
        server.shutdown()
        server.server_close()


def a_slow_answer_cannot_outlast_the_total_deadline():
    # Per-read timeouts never fire here (a byte every 0.2 s against 10 s);
    # only the total wall-clock bound can stop it, at the deadline.
    def slow():
        Trickle.hits = 0
        started = time.monotonic()
        raises(EmbeddingDeadline, lambda: asyncio.run(create_embeddings(
            ["a"], deadline=time.monotonic() + 1.0, timeout=10, attempts=3, backoff=0.01)))
        return time.monotonic() - started, Trickle.hits
    elapsed, hits = serving(Trickle, slow)
    assert 0.9 <= elapsed < 2.0, f"stopped after {elapsed:.2f}s, not at the 1 s deadline (the body takes 5 s)"
    assert hits == 1, "no further try after the deadline"

    # The per-call timeout is a total bound too (deadline far away): each
    # try stops at 0.6 s, then the tries are used up.
    def per_call():
        Trickle.hits = 0
        started = time.monotonic()
        raises(ProviderUnavailable, lambda: asyncio.run(create_embeddings(
            ["a"], deadline=time.monotonic() + 60, timeout=0.6, attempts=2, backoff=0.01)))
        return time.monotonic() - started, Trickle.hits
    elapsed, hits = serving(Trickle, per_call)
    assert 1.1 <= elapsed < 2.5 and hits == 2, (elapsed, hits)


def no_retry_or_backoff_starts_past_the_deadline():
    def failing():
        raises(ProviderUnavailable, lambda: embed(deadline=time.monotonic() + 0.3, attempts=5, backoff=0.5))
        return Embedder.hits
    assert with_embedder(["error"] * 5, failing) == 1, "the backoff would cross the deadline: no second try"


def an_ollama_without_the_endpoint_gets_an_actionable_error():
    def old_ollama():
        NotFound.body, NotFound.content_type, NotFound.hits = b"404 page not found", "text/plain", 0
        try:
            embed(attempts=3)
        except EmbeddingUnsupported as error:
            return str(error), error.code, NotFound.hits
        raise AssertionError("expected EmbeddingUnsupported")
    message, code, hits = serving(NotFound, old_ollama)
    assert (message, code, hits) == (EMBED_ENDPOINT_UNSUPPORTED, "embedding_unsupported", 1), (message, code, hits)
    assert "Start Ollama" not in message and message != SEARCH_UNAVAILABLE

    def missing_model():
        NotFound.body = b'{"error":"model \\"nomic-embed-text\\" not found, try pulling it first"}'
        NotFound.content_type, NotFound.hits = "application/json", 0
        try:
            embed(attempts=3)
        except EmbeddingUnsupported as error:
            return str(error), error.code, NotFound.hits
        raise AssertionError("expected EmbeddingUnsupported")
    assert serving(NotFound, missing_model) == (EMBED_MODEL_MISSING, "embedding_model_missing", 1)
    # Both messages pass the app's plain-text filter, so they are shown as is.
    import re
    for text_ in (EMBED_ENDPOINT_UNSUPPORTED, EMBED_MODEL_MISSING):
        assert re.fullmatch(r"[A-Za-z0-9 .,'-]{1,90}", text_), text_


# ---- Deterministic unit tests: index_sources with a fake store and embedder ----

class Store:
    """Stands in for the database: published versions and publications."""

    def __init__(self):
        self.versions = {}
        self.publications = []

    def published(self, _db, _user, location, path):
        stored = self.versions.get((location, path))
        if stored is None:
            return None
        content_hash, fingerprint, digest = stored
        return type("Row", (), {"content_hash": content_hash, "index_fingerprint": fingerprint,
                                "embedding_model_digest": digest})()

    def publish(self, _db, _user, source, digest, embedded, _lock_timeout=5.0, snapshot=None):
        self.publications.append((source.relative_path, len(embedded)))
        self.versions[(source.location, source.relative_path)] = (digest, snapshot.fingerprint, snapshot.digest)
        return True


class NoDatabase:
    def rollback(self):
        pass


def with_store(embedder, run):
    store = Store()
    saved = (document_service._published, document_service._publish, document_service.create_embeddings)
    document_service._published, document_service._publish = store.published, store.publish
    document_service.create_embeddings = embedder
    try:
        return run(store)
    finally:
        document_service._published, document_service._publish, document_service.create_embeddings = saved


def source(name, text_):
    return LogicalSource("drive", f"Docs/{name}", name, "txt", "plain_text", text_)


def index(sources, limits=None):
    context = normalize_context("folder", "drive", "Docs")
    return asyncio.run(document_service.index_sources(NoDatabase(), 1, context, sources, limits=limits or IndexLimits()))


def outcome(report):
    return {doc.relative_path.split("/")[-1]: (doc.state, doc.code) for doc in report.documents}


def vectors(chunks):
    return [[0.1] * EMBEDDING_DIMENSIONS for _ in chunks]


def a_large_timing_out_document_never_starves_smaller_ones():
    big = "BIG " * 3000  # about 15 chunks, and first in path order
    smalls = [source(f"s{n}.txt", f"SMALL {n}") for n in range(3)]

    async def embedder(chunks, **_):
        if any("BIG" in chunk for chunk in chunks):
            raise EmbeddingDeadline()  # this document never finishes in time
        return vectors(chunks)

    def run(store):
        results = []
        for _ in range(3):  # every request: the big one times out again
            results.append(outcome(index([source("a-big.txt", big), *smalls])))
        return results, store.publications
    results, publications = with_store(embedder, run)
    assert results[0] == {"a-big.txt": ("failed", "indexing_timed_out"), "s0.txt": ("current", ""),
                          "s1.txt": ("current", ""), "s2.txt": ("current", "")}, results[0]
    assert sorted(path for path, _ in publications) == ["Docs/s0.txt", "Docs/s1.txt", "Docs/s2.txt"], publications
    assert results[2]["a-big.txt"] == ("failed", "indexing_timed_out"), "retryable, tried again each time"


def a_document_that_always_fails_cannot_keep_a_larger_one_from_starting():
    async def embedder(chunks, **_):
        if any("POISON" in chunk for chunk in chunks):
            raise RuntimeError("the embedder rejects this text")
        return vectors(chunks)

    def run(store):
        # Budget (2 chunks) smaller than the large document (about 4).
        return outcome(index([source("poison.txt", "POISON"), source("large.txt", "LARGE " * 700)],
                             limits=IndexLimits(max_chunks_per_request=2)))
    assert with_store(embedder, run) == {"poison.txt": ("failed", "embedding_unavailable"),
                                         "large.txt": ("current", "")}


def the_budget_still_bounds_work_once_a_document_is_done():
    async def embedder(chunks, **_):
        return vectors(chunks)

    def run(store):
        report = index([source(f"d{n}.txt", "WORD " * 300) for n in range(4)],  # 2 chunks each
                       limits=IndexLimits(max_chunks_per_request=3))
        return outcome(report), report.embedded_chunks
    result, embedded = with_store(embedder, run)
    assert result == {"d0.txt": ("current", ""), "d1.txt": ("pending", ""), "d2.txt": ("pending", ""),
                      "d3.txt": ("pending", "")}, result
    assert embedded == 2


def cancellation_and_timeouts_never_publish_part_of_a_document():
    calls = []

    async def embedder(chunks, **_):
        calls.append(chunks)
        if len(calls) == 3:  # the second document's second batch hangs
            await asyncio.sleep(30)
        return vectors(chunks)

    def cancelled(store):
        async def request():
            context = normalize_context("folder", "drive", "Docs")
            await document_service.index_sources(
                NoDatabase(), 1, context,
                [source("one.txt", "ONE " * 300), source("two.txt", "TWO " * 300)],
                limits=IndexLimits(batch_size=1))

        async def client_goes_away():
            task = asyncio.create_task(request())
            while len(calls) < 3:
                await asyncio.sleep(0.01)
            task.cancel()  # the request is cancelled mid-document
            try:
                await task
            except asyncio.CancelledError:
                return "cancelled"
        return asyncio.run(client_goes_away()), store.publications
    state, publications = with_store(embedder, cancelled)
    assert state == "cancelled"
    assert publications == [("Docs/one.txt", 2)], f"only the finished document: {publications}"

    batches = []

    async def deadline_mid_document(chunks, **_):
        batches.append(chunks)
        if len(batches) == 2:
            raise EmbeddingDeadline()
        return vectors(chunks)

    def timed_out(store):
        return outcome(index([source("three.txt", "THREE " * 300)], limits=IndexLimits(batch_size=1))), store.publications
    result, publications = with_store(deadline_mid_document, timed_out)
    assert result == {"three.txt": ("failed", "indexing_timed_out")} and publications == [], (result, publications)


def an_unsupported_embedder_stops_indexing_with_its_own_error():
    async def embedder(chunks, **_):
        raise EmbeddingUnsupported(EMBED_ENDPOINT_UNSUPPORTED, "embedding_unsupported")

    def run(store):
        report = index([source("a.txt", "A"), source("b.txt", "B")])
        return outcome(report), [doc.retryable for doc in report.documents], store.publications
    result, retryable, publications = with_store(embedder, run)
    assert result == {"a.txt": ("failed", "embedding_unsupported"), "b.txt": ("pending", "")}, result
    assert retryable == [False, False] and publications == []



# ---- M2a-1: logical path limits (1,024 characters and 1,024 UTF-8 bytes) ----

def named(target_chars=None, unit="a", count=None, tail=""):
    """Docs/<name>: either padded with ASCII to `target_chars` characters, or
    `count` copies of `unit` plus `tail`."""
    if target_chars is not None:
        return "Docs/" + "a" * (target_chars - len("Docs/"))
    return "Docs/" + unit * count + tail


def long_source(path, text_="BODY"):
    return LogicalSource("drive", path, path.rsplit("/", 1)[-1], "txt", "plain_text", text_)


def paths_at_the_limit_index_and_over_it_fail_for_good():
    from app.services.document_service import MAX_PATH_BYTES, MAX_PATH_CHARS, path_too_long

    assert (MAX_PATH_CHARS, MAX_PATH_BYTES) == (1024, 1024)
    prefix = len("Docs/")
    cases = {
        # name: (path, expected over the limit?)
        "ascii-1024": (named(1024), False),
        "ascii-1025": (named(1025), True),
        # 2-byte characters: 1,024 bytes accepted, 1,026 bytes refused although
        # far below 1,024 characters.
        "two-byte-1024-bytes": (named(unit="é", count=(1024 - prefix - 1) // 2, tail="a" * ((1024 - prefix - 1) % 2 + 1)), False),
        "two-byte-1026-bytes": (named(unit="é", count=(1026 - prefix) // 2, tail="a" * ((1026 - prefix) % 2)), True),
        # 3-byte characters (CJK) right at the byte boundary.
        "cjk-1024-bytes": (named(unit="文", count=(1024 - prefix) // 3, tail="a" * ((1024 - prefix) % 3)), False),
        "cjk-1025-bytes": (named(unit="文", count=(1025 - prefix) // 3, tail="a" * ((1025 - prefix) % 3)), True),
        # 4-byte characters (emoji).
        "emoji-1024-bytes": (named(unit="😀", count=(1024 - prefix) // 4, tail="a" * ((1024 - prefix) % 4)), False),
        "emoji-1025-bytes": (named(unit="😀", count=(1025 - prefix) // 4, tail="a" * ((1025 - prefix) % 4)), True),
        # Characters within the limit but bytes over it.
        "two-byte-1024-chars": (named(unit="é", count=1024 - prefix), True),
    }
    # With equal limits the byte check implies the character check (UTF-8
    # never uses fewer bytes than characters). Each is still enforced on its
    # own: with the byte limit raised, characters alone still refuse.
    saved = document_service.MAX_PATH_BYTES
    document_service.MAX_PATH_BYTES = 4096
    try:
        assert path_too_long(named(1025)) is True, "1,025 characters refused by the character limit"
        assert path_too_long(named(unit="é", count=1024 - prefix)) is False, "1,024 characters, 2,043 bytes"
    finally:
        document_service.MAX_PATH_BYTES = saved

    for name, (path, over) in cases.items():
        size = (len(path), len(path.encode("utf-8")))
        if name.startswith("ascii"):
            assert size[0] == int(name.split("-")[1]), (name, size)
        elif "bytes" in name:
            assert size[1] == int(name.split("-")[-2]), (name, size)
        assert path_too_long(path) is over, (name, size)

    calls = []

    async def embedder(chunks, **_):
        calls.extend(chunks)
        return vectors(chunks)

    def run(store):
        sources = [long_source(path, f"TEXT-{name}") for name, (path, _) in cases.items()]
        first = index(sources)
        embedded_first = list(calls)
        second = index(sources)  # asked again: refused again, never embedded
        return first, second, embedded_first, store.publications

    first, second, embedded_first, publications = with_store(embedder, run)
    by_path = {doc.relative_path: doc for doc in first.documents}
    for name, (path, over) in cases.items():
        doc = by_path[path]
        if over:
            assert (doc.state, doc.code, doc.retryable) == ("failed", "path_too_long", False), (name, doc)
            assert not any(f"TEXT-{name}" in chunk for chunk in calls), f"{name} was embedded"
        else:
            assert doc.state == "current", (name, doc.state, doc.code)
    published = {path for path, _ in publications}
    assert published == {path for path, over in cases.values() if not over}, "valid documents still indexed"
    # The second request re-embeds nothing: valid ones are current, long ones refused again.
    assert len(calls) == len(embedded_first), "a path_too_long document was retried"
    assert all(doc.code == "path_too_long" for doc in second.documents if doc.state == "failed")
    summary = first.summary()
    assert summary["failed"] == 5 and summary["current"] == 4 and summary["pending"] == 0, summary
    assert all(d["code"] == "path_too_long" and d["retryable"] is False for d in summary["documents"])

    # The older interface reports it as a path problem, not "too large".
    def legacy(store):
        try:
            asyncio.run(document_service.index_logical_sources(
                NoDatabase(), 1, normalize_context("folder", "drive", "Docs"), [long_source(named(1025))]))
        except Exception as error:  # noqa: BLE001 - the message is what is checked
            return type(error).__name__, str(error)
        return None
    assert with_store(embedder, legacy) == ("ScopeError", "Source path is too long")


# ---- M2a-2: index fingerprint, configuration snapshot, model digest ----

HEX_A, HEX_B = "a" * 64, "b" * 64


def the_fingerprint_is_deterministic_and_covers_every_input():
    import dataclasses
    import hashlib as _hashlib
    from app.services.document_service import IndexConfigSnapshot

    base = IndexConfigSnapshot()
    assert base.fingerprint == IndexConfigSnapshot().fingerprint, "same inputs, same fingerprint"
    # The exact format: SHA-256 of canonical JSON (sorted keys, no spaces).
    canonical = json.dumps({
        "schema": 1, "chunker": "chars-v1", "chunk_size": 1000, "chunk_overlap": 150,
        "model": "nomic-embed-text", "dimensions": 768, "document_endpoint": "/api/embed",
        "vector_normalization": "unit",
    }, sort_keys=True, separators=(",", ":"))
    assert base.fingerprint == _hashlib.sha256(canonical.encode()).hexdigest(), canonical
    changed = {
        "schema": 2, "chunker": "chars-v2", "chunk_size": 900, "chunk_overlap": 100,
        "model": "other-embed", "dimensions": 1024, "document_endpoint": "/api/embeddings",
        "vector_normalization": "none",
    }
    seen = {base.fingerprint}
    for name, value in changed.items():
        fingerprint = dataclasses.replace(base, **{name: value}).fingerprint
        assert fingerprint not in seen, f"{name} does not change the fingerprint"
        seen.add(fingerprint)
    # The digest is kept apart from the fingerprint.
    assert dataclasses.replace(base, digest="sha256:" + HEX_A).fingerprint == base.fingerprint
    # Immutable: one request cannot change its snapshot.
    try:
        base.chunk_size = 10
    except dataclasses.FrozenInstanceError:
        pass
    else:
        raise AssertionError("the snapshot can be changed")


def only_an_exact_well_formed_digest_is_verified():
    from app.services.embedding_service import parse_model_digest

    entry = lambda name, digest: {"name": name, "model": name, "digest": digest}  # noqa: E731
    cases = [
        ({"models": [entry("nomic-embed-text:latest", HEX_A)]}, "sha256:" + HEX_A),
        ({"models": [entry("nomic-embed-text:latest", "sha256:" + HEX_A)]}, "sha256:" + HEX_A),
        ({"models": [entry("nomic-embed-text:latest", HEX_A), entry("nomic-embed-text:latest", HEX_A)]}, "sha256:" + HEX_A),
        ({"models": [entry("other:latest", HEX_A), entry("nomic-embed-text:latest", HEX_B)]}, "sha256:" + HEX_B),
        # Unknown: missing, other tag, ambiguous, malformed, wrong shape.
        ({"models": []}, None),
        ({"models": [entry("nomic-embed-text:v1.5", HEX_A)]}, None),
        ({"models": [entry("nomic-embed-text-v2:latest", HEX_A)]}, None),
        ({"models": [entry("nomic-embed-text:latest", HEX_A), entry("nomic-embed-text:latest", HEX_B)]}, None),
        ({"models": [entry("nomic-embed-text:latest", HEX_A.upper())]}, None),
        ({"models": [entry("nomic-embed-text:latest", HEX_A[:63])]}, None),
        ({"models": [entry("nomic-embed-text:latest", "md5:" + HEX_A)]}, None),
        ({"models": [entry("nomic-embed-text:latest", None)]}, None),
        ({"models": "nomic-embed-text"}, None),
        ([], None),
        (None, None),
    ]
    for body, expected in cases:
        assert parse_model_digest(body) == expected, (body, expected)


def an_unavailable_or_odd_tags_answer_is_unknown():
    import httpx
    from app.services.embedding_service import model_digest

    def answer(handler):
        return asyncio.run(model_digest(timeout=0.5, transport=httpx.MockTransport(handler)))

    valid = {"models": [{"name": "nomic-embed-text:latest", "digest": HEX_A}]}
    assert answer(lambda request: httpx.Response(200, json=valid)) == "sha256:" + HEX_A
    assert answer(lambda request: httpx.Response(500, json=valid)) is None
    assert answer(lambda request: httpx.Response(404, text="404 page not found")) is None
    assert answer(lambda request: httpx.Response(200, text="not json")) is None

    def refused(request):
        raise httpx.ConnectError("refused", request=request)
    assert answer(refused) is None

    async def slow(request):
        await asyncio.sleep(5)
        return httpx.Response(200, json=valid)
    started = time.monotonic()
    assert answer(slow) is None and time.monotonic() - started < 2, "bounded, then unknown"


def stale_or_unverifiable_configurations_are_decided_correctly():
    from app.services.document_service import IndexConfigSnapshot

    snap = IndexConfigSnapshot(digest="sha256:" + HEX_A)
    unknown = IndexConfigSnapshot()
    row = lambda content, fingerprint, digest: type("Row", (), {  # noqa: E731
        "content_hash": content, "index_fingerprint": fingerprint, "embedding_model_digest": digest})()
    fp = snap.fingerprint
    assert snap.indexes(row(HEX_B, fp, "sha256:" + HEX_A), HEX_B)
    assert not snap.indexes(None, HEX_B)
    assert not snap.indexes(row(HEX_B, None, None), HEX_B), "NULL fingerprint (before M2a-2) is stale"
    assert not snap.indexes(row(HEX_B, "c" * 64, None), HEX_B), "another configuration is stale"
    assert not snap.indexes(row(HEX_A, fp, None), HEX_B), "other content is stale"
    assert not snap.indexes(row(HEX_B, fp, "sha256:" + "c" * 64), HEX_B), "a conflicting verified digest is stale"
    assert snap.indexes(row(HEX_B, fp, None), HEX_B), "a row without a verified digest is not stale for it"
    assert unknown.indexes(row(HEX_B, fp, "sha256:" + "c" * 64), HEX_B), "an unknown digest never makes it stale"


def lazy_reindexing_uses_one_snapshot_and_never_repeats_for_an_unknown_digest():
    calls = []

    async def embedder(chunks, **_):
        calls.extend(chunks)
        return vectors(chunks)

    def run(store):
        sources = [source("a.txt", "ALPHA"), source("b.txt", "BETA")]
        # Rows from before M2a-2 (NULL fingerprint) and from another config.
        store.versions[("drive", "Docs/a.txt")] = (document_service.hashlib.sha256(b"ALPHA").hexdigest(), None, None)
        store.versions[("drive", "Docs/b.txt")] = (document_service.hashlib.sha256(b"BETA").hexdigest(), "c" * 64, None)
        DIGEST["value"], DIGEST["after"] = None, []
        first = index(sources)
        reasons = {doc.relative_path: doc.reason for doc in first.documents}
        after_first = len(calls)
        second = index(sources)  # digest still unknown: nothing to redo
        return first, second, reasons, after_first, store
    first, second, reasons, after_first, store = with_store(embedder, run)
    assert reasons == {"Docs/a.txt": "index_config_changed", "Docs/b.txt": "index_config_changed"}, reasons
    assert all(doc.state == "current" for doc in first.documents) and after_first == 2
    fingerprint = document_service.IndexConfigSnapshot().fingerprint
    assert all(fp == fingerprint and digest is None for _, fp, digest in store.versions.values())
    assert all(doc.state == "current" for doc in second.documents) and len(calls) == after_first, "re-indexed again"


def a_model_change_during_indexing_stops_publication():
    async def embedder(chunks, **_):
        return vectors(chunks)

    def run(store):
        # Verified A at the start and before the first publication; B
        # before the second: nothing more is published under A.
        DIGEST["value"], DIGEST["after"] = None, ["sha256:" + HEX_A, "sha256:" + HEX_A, "sha256:" + HEX_B]
        report = index([source(f"d{n}.txt", f"DOC {n}") for n in range(3)])
        return report, store
    report, store = with_store(embedder, run)
    DIGEST["value"], DIGEST["after"] = None, []
    assert [(d.state, d.reason) for d in report.documents] == [
        ("current", "not_indexed"), ("pending", "index_config_changed"), ("pending", "not_indexed")], report.documents
    assert report.config_changed is True and report.snapshot.digest == "sha256:" + HEX_A
    assert [path for path, _ in store.publications] == ["Docs/d0.txt"], store.publications
    assert store.versions[("drive", "Docs/d0.txt")][2] == "sha256:" + HEX_A, "published with its snapshot's digest"

    # A digest that becomes unknown mid-request does not stop anything.
    def unknown_later(store):
        DIGEST["value"], DIGEST["after"] = None, ["sha256:" + HEX_A, None, None]
        return index([source(f"e{n}.txt", f"DOC {n}") for n in range(2)]), store
    report, store = with_store(embedder, unknown_later)
    DIGEST["value"], DIGEST["after"] = None, []
    assert all(d.state == "current" for d in report.documents) and not report.config_changed


def a_model_change_while_asking_returns_nothing():
    from app.services.rag_scope import normalize_context as context_of

    async def query_vector(_text):
        return [0.1] * EMBEDDING_DIMENSIONS

    saved = rag_service.embed_query
    rag_service.embed_query = query_vector
    try:
        DIGEST["value"], DIGEST["after"] = "sha256:" + HEX_B, []
        try:
            asyncio.run(rag_service.search_documents(
                NoDatabase(), 1, "q", context=context_of("folder", "drive", "Docs"),
                allowed={("drive", "Docs/a.txt")}, digests={("drive", "Docs/a.txt"): HEX_A},
                fingerprint=document_service.IndexConfigSnapshot().fingerprint,
                verified_digest="sha256:" + HEX_A))
        except ProviderUnavailable as error:
            assert str(error) == embedding_service.SEARCH_MODEL_CHANGED
        else:
            raise AssertionError("results from a changed model were returned")
    finally:
        rag_service.embed_query = saved
        DIGEST["value"], DIGEST["after"] = None, []
    import re
    assert re.fullmatch(r"[A-Za-z0-9 .,'-]{1,90}", embedding_service.SEARCH_MODEL_CHANGED), "shown as is, no detail"
    # Through /chat it is the existing 503 contract, with only that message.
    async def changed(**_kwargs):
        raise ProviderUnavailable(embedding_service.SEARCH_MODEL_CHANGED)
    from app.services.document_service import DocumentIndexState
    reply, seen = chat_with([DocumentIndexState("drive", "Docs/a.txt", "current", HEX_A)], answer=changed)
    assert reply.status_code == 503 and reply.json() == {"detail": embedding_service.SEARCH_MODEL_CHANGED}, reply.text
    assert "Docs/a.txt" not in reply.text and seen["fingerprint"] not in reply.text


def retrieval_pins_are_all_or_nothing():
    from app.services.rag_service import _pins

    allowed = frozenset({("drive", "Docs/a.txt")})
    fingerprint = document_service.IndexConfigSnapshot().fingerprint
    ok = {("drive", "Docs/a.txt"): HEX_A}
    assert _pins(allowed, None, None, None) is None
    assert _pins(allowed, ok, fingerprint, None) == ok
    assert _pins(allowed, ok, fingerprint, "sha256:" + HEX_B) == ok
    for bad in (
        (ok, None, None),                       # hashes without a fingerprint
        (None, fingerprint, None),              # fingerprint without hashes
        (None, None, "sha256:" + HEX_A),        # digest without hashes
        (ok, "short", None),                    # malformed fingerprint
        (ok, fingerprint, HEX_A),               # digest without its prefix
        (ok, fingerprint.upper(), None),        # not lowercase hex
    ):
        try:
            _pins(allowed, *bad)
        except ScopeError:
            continue
        raise AssertionError(f"accepted pins {bad}")


# ---- M2a-3: questions are embedded through /api/embed (embed_query) ----

class Capture(BaseHTTPRequestHandler):
    """Records each request (path and JSON body) and answers one vector per input."""

    seen: list = []

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", "0"))))
        type(self).seen.append((self.path, body))
        payload = json.dumps({"embeddings": [[0.1] * EMBEDDING_DIMENSIONS for _ in body.get("input", [])]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def log_message(self, *args):
        pass


def a_question_is_one_input_to_the_document_endpoint():
    from app.services.embedding_service import QUERY_EMBED_ATTEMPTS, QUERY_EMBED_TIMEOUT_SECONDS, embed_query

    assert (QUERY_EMBED_TIMEOUT_SECONDS, QUERY_EMBED_ATTEMPTS) == (30.0, 2)
    Capture.seen = []
    vector = serving(Capture, lambda: asyncio.run(embed_query("what is the plan?")))
    assert Capture.seen == [("/api/embed", {"model": "nomic-embed-text", "input": ["what is the plan?"]})], Capture.seen
    assert isinstance(vector, list) and len(vector) == EMBEDDING_DIMENSIONS, len(vector)


def a_malformed_or_failed_answer_is_search_unavailable():
    from app.services.embedding_service import embed_query

    def failing(script):
        def run():
            try:
                asyncio.run(embed_query("q", timeout=5))
            except ProviderUnavailable as error:
                return str(error), Embedder.hits
            raise AssertionError(f"{script}: a bad answer was accepted")
        return with_embedder(script, run)
    # Wrong dimension (767), twice: both tries used, then the fixed message.
    assert failing(["short", "short"]) == (SEARCH_UNAVAILABLE, 2)
    # A server error, then a good answer: retried once and returned.
    assert with_embedder(["error", "ok"], lambda: (len(asyncio.run(embed_query("q", timeout=5))), Embedder.hits)) == (EMBEDDING_DIMENSIONS, 2)
    # Errors every time: exactly two tries.
    assert failing(["error"] * 4) == (SEARCH_UNAVAILABLE, 2)


def an_outdated_ollama_or_missing_model_keeps_its_message():
    from app.services.embedding_service import embed_query

    def ask(body, content_type):
        NotFound.body, NotFound.content_type, NotFound.hits = body, content_type, 0
        try:
            asyncio.run(embed_query("q", timeout=5))
        except EmbeddingUnsupported as error:
            return str(error), NotFound.hits
        raise AssertionError("expected EmbeddingUnsupported")
    assert serving(NotFound, lambda: ask(b"404 page not found", "text/plain")) == (EMBED_ENDPOINT_UNSUPPORTED, 1)
    assert serving(NotFound, lambda: ask(b'{"error":"model \\"nomic-embed-text\\" not found, try pulling it first"}',
                                         "application/json")) == (EMBED_MODEL_MISSING, 1)


def the_question_has_one_overall_time_limit():
    from app.services.embedding_service import embed_query

    def slow():
        Trickle.hits = 0
        started = time.monotonic()
        try:
            asyncio.run(embed_query("q", timeout=1.0))
        except EmbeddingDeadline:
            raise AssertionError("EmbeddingDeadline escaped (would be HTTP 500)")
        except ProviderUnavailable as error:
            return str(error), time.monotonic() - started, Trickle.hits
        raise AssertionError("a slow answer was accepted")
    message, elapsed, hits = serving(Trickle, slow)
    assert message == SEARCH_UNAVAILABLE, message
    assert 0.9 <= elapsed < 2.0, f"took {elapsed:.2f}s for a 1 s limit (the answer takes 5 s)"
    assert hits == 1, "no second try after the time is used up"


def cancelling_a_question_propagates():
    from app.services.embedding_service import embed_query

    def cancelled():
        async def go():
            task = asyncio.create_task(embed_query("q", timeout=10))
            await asyncio.sleep(0.3)
            task.cancel()
            try:
                await task
            except asyncio.CancelledError:
                return "cancelled"
            return "finished"
        return asyncio.run(go())
    assert serving(Trickle, cancelled) == "cancelled"


class EmptyResults:
    """A database stand-in for retrieval that finds nothing."""

    def execute(self, _statement):
        return type("Result", (), {"all": lambda self: []})()


def an_unknown_digest_after_the_question_changes_nothing():
    from app.services.rag_scope import normalize_context as context_of

    async def query_vector(_text):
        return [0.1] * EMBEDDING_DIMENSIONS

    saved = rag_service.embed_query
    rag_service.embed_query = query_vector
    try:
        for verified, installed in (("sha256:" + HEX_A, None), ("sha256:" + HEX_A, "sha256:" + HEX_A), (None, "sha256:" + HEX_B)):
            DIGEST["value"], DIGEST["after"] = installed, []
            hits = asyncio.run(rag_service.search_documents(
                EmptyResults(), 1, "q", context=context_of("folder", "drive", "Docs"),
                allowed={("drive", "Docs/a.txt")}, digests={("drive", "Docs/a.txt"): HEX_A},
                fingerprint=document_service.IndexConfigSnapshot().fingerprint, verified_digest=verified))
            assert hits == [], (verified, installed)
    finally:
        rag_service.embed_query = saved
        DIGEST["value"], DIGEST["after"] = None, []


def chat_answers_503_safely_when_the_question_cannot_be_embedded():
    from app.services.document_service import DocumentIndexState
    from app.services.embedding_service import SEARCH_MODEL_CHANGED
    import re

    async def real_answer(**kwargs):
        return await rag_service.answer_with_rag(**kwargs)

    model = []

    class Model:
        id = "ollama"

        async def generate(self, *_args, **_kwargs):
            model.append("called")
            return "answer"

    cases = {
        "timeout": (lambda: EmbeddingDeadline(), None, SEARCH_UNAVAILABLE),
        "outdated Ollama": (lambda: EmbeddingUnsupported(EMBED_ENDPOINT_UNSUPPORTED, "embedding_unsupported"), None, EMBED_ENDPOINT_UNSUPPORTED),
        "model changed": (None, ["sha256:" + HEX_A, "sha256:" + HEX_B], SEARCH_MODEL_CHANGED),
    }
    saved = embedding_service.create_embeddings
    saved_provider = main.get_provider
    main.get_provider = lambda _name: Model()  # the provider /chat would ask
    try:
        for name, (error, digests, message) in cases.items():
            async def embedder(texts, **_limits):
                if error is not None:
                    raise error()
                return [[0.1] * EMBEDDING_DIMENSIONS for _ in texts]
            embedding_service.create_embeddings = embedder
            DIGEST["value"], DIGEST["after"] = None, list(digests or [])
            reply, seen = chat_with([DocumentIndexState("drive", "Docs/a.txt", "current", HEX_A)], answer=real_answer)
            assert reply.status_code == 503 and reply.json() == {"detail": message}, (name, reply.status_code, reply.text)
            assert re.fullmatch(r"[A-Za-z0-9 .,'-]{1,90}", message), message
            for secret in ("Docs/", "/Users", "ses_", "sha256", HEX_A, document_service.IndexConfigSnapshot().fingerprint, "11434"):
                assert secret not in reply.text, (name, secret)
            assert model == [], f"{name}: the model was asked"
    finally:
        embedding_service.create_embeddings = saved
        main.get_provider = saved_provider
        DIGEST["value"], DIGEST["after"] = None, []

    # Control: with a good question embedding, that same provider is asked.
    async def good(texts, **_limits):
        return [[0.1] * EMBEDDING_DIMENSIONS for _ in texts]

    async def found(**_kwargs):
        return [{"chunk_id": 1, "document_id": 1, "content": "text", "distance": 0.1, "filename": "a.txt",
                 "location": "drive", "relative_path": "Docs/a.txt", "source_type": "plain_text"}]

    saved_search = rag_service.search_documents
    embedding_service.create_embeddings, rag_service.search_documents = good, found
    main.get_provider = lambda _name: Model()
    try:
        reply, _ = chat_with([DocumentIndexState("drive", "Docs/a.txt", "current", HEX_A)], answer=real_answer)
    finally:
        embedding_service.create_embeddings, rag_service.search_documents = saved, saved_search
        main.get_provider = saved_provider
    assert reply.status_code == 200 and model == ["called"], (reply.status_code, model)


def retrieval_no_longer_uses_the_old_query_endpoint():
    import inspect
    import re

    source = inspect.getsource(rag_service)
    assert not re.search(r"\bcreate_embedding\b", source), "rag_service still refers to create_embedding"
    assert "await embed_query(model_input_text(query))" in source
    assert rag_service.embed_query is embedding_service.embed_query or rag_service.embed_query.__name__ == "embed_query"
    embed_source = inspect.getsource(embedding_service.embed_query)
    assert "create_embeddings([text]" in embed_source and "OLLAMA_EMBED_URL" not in embed_source


def cosine_ranking_ignores_vector_length():
    """Synthetic vectors only: shows the math, not pgvector or Ollama behavior."""
    import math
    import random

    rng = random.Random(20261010)
    docs = [[rng.uniform(-1, 1) for _ in range(EMBEDDING_DIMENSIONS)] for _ in range(50)]
    query = [rng.uniform(-1, 1) for _ in range(EMBEDDING_DIMENSIONS)]

    def unit(v):
        n = math.sqrt(sum(x * x for x in v))
        return [x / n for x in v]

    def cosine_distance(a, b):
        return 1 - sum(x * y for x, y in zip(a, b, strict=True)) / (math.sqrt(sum(x * x for x in a)) * math.sqrt(sum(y * y for y in b)))

    unit_docs = [unit(d) for d in docs]
    for query_vector in (query, unit(query), [x * 21.36 for x in unit(query)]):
        distances = [cosine_distance(query_vector, d) for d in unit_docs]
        reference = [cosine_distance(unit(query), d) for d in unit_docs]
        assert sorted(range(50), key=distances.__getitem__) == sorted(range(50), key=reference.__getitem__)
        assert max(abs(x - y) for x, y in zip(distances, reference, strict=True)) < 1e-12

# ---- /chat wiring (no database): only current documents reach retrieval ----

def chat_with(report_documents, answer=None):
    vault = ScratchVault()
    seen = {}
    token = vault.session(vault.account("limits-chat"))

    async def fake_index(**kwargs):
        return document_service.IndexReport(documents=report_documents)

    async def fake_answer(**kwargs):
        seen.update(kwargs)
        if answer is not None:
            return await answer(**kwargs)
        return {"answer": "ok", "sources": []}

    saved = (main.index_sources, main.answer_with_rag, main.principal_user)
    main.index_sources, main.answer_with_rag = fake_index, fake_answer
    main.principal_user = lambda _db, _principal: type("User", (), {"id": 1})()
    try:
        body = {
            "prompt": "q", "provider": "ollama",
            "context": {"scope": "folder", "location": "drive", "relative_path": "Docs"},
            "sources": [{"location": "drive", "relative_path": f"Docs/{n}", "filename": n, "file_type": "txt",
                         "source_type": "plain_text", "text": n} for n in ("a.txt", "b.txt")],
        }
        reply = client.post("/chat", json=body, headers=bearer(token))
        return reply, seen
    finally:
        main.index_sources, main.answer_with_rag, main.principal_user = saved
        vault.close()


def chat_retrieves_only_current_versions():
    from app.services.document_service import DocumentIndexState
    current = DocumentIndexState("drive", "Docs/a.txt", "current", "a" * 64)
    failed = DocumentIndexState("drive", "Docs/b.txt", "failed", "b" * 64, "embedding_unavailable", True)
    reply, seen = chat_with([current, failed])
    assert reply.status_code == 200, reply.text
    assert seen["allowed"] == {("drive", "Docs/a.txt")}, seen["allowed"]
    assert seen["digests"] == {("drive", "Docs/a.txt"): "a" * 64}, seen["digests"]
    expected = document_service.IndexConfigSnapshot().fingerprint
    assert seen["fingerprint"] == expected, "retrieval is pinned to the configuration"
    assert seen["verified_digest"] is None, "an unknown digest is passed as unknown"
    assert reply.json()["indexing"]["failed"] == 1 and "b" * 64 not in reply.text
    assert expected not in reply.text, "no configuration detail reaches the app"

    # Nothing current and Ollama needs an update: 503 with that message.
    error = EmbeddingUnsupported(EMBED_ENDPOINT_UNSUPPORTED, "embedding_unsupported")
    outdated = DocumentIndexState("drive", "Docs/a.txt", "failed", "a" * 64, "embedding_unsupported", False, error)
    reply, seen = chat_with([outdated, DocumentIndexState("drive", "Docs/b.txt", "pending", "b" * 64)])
    assert reply.status_code == 503 and reply.json()["detail"] == EMBED_ENDPOINT_UNSUPPORTED, reply.text
    assert seen == {}, "no model call"

try:
    for test in (
        oversized_requests_are_refused_before_anything_runs,
        requests_under_the_limit_reach_the_route_unchanged,
        limits_are_configurable_and_fail_safe,
        the_batch_embedder_is_bounded,
        a_slow_answer_cannot_outlast_the_total_deadline,
        no_retry_or_backoff_starts_past_the_deadline,
        an_ollama_without_the_endpoint_gets_an_actionable_error,
        a_large_timing_out_document_never_starves_smaller_ones,
        a_document_that_always_fails_cannot_keep_a_larger_one_from_starting,
        the_budget_still_bounds_work_once_a_document_is_done,
        cancellation_and_timeouts_never_publish_part_of_a_document,
        an_unsupported_embedder_stops_indexing_with_its_own_error,
        chat_retrieves_only_current_versions,
        paths_at_the_limit_index_and_over_it_fail_for_good,
        the_fingerprint_is_deterministic_and_covers_every_input,
        only_an_exact_well_formed_digest_is_verified,
        an_unavailable_or_odd_tags_answer_is_unknown,
        stale_or_unverifiable_configurations_are_decided_correctly,
        lazy_reindexing_uses_one_snapshot_and_never_repeats_for_an_unknown_digest,
        a_model_change_during_indexing_stops_publication,
        a_model_change_while_asking_returns_nothing,
        retrieval_pins_are_all_or_nothing,
        a_question_is_one_input_to_the_document_endpoint,
        a_malformed_or_failed_answer_is_search_unavailable,
        an_outdated_ollama_or_missing_model_keeps_its_message,
        the_question_has_one_overall_time_limit,
        cancelling_a_question_propagates,
        an_unknown_digest_after_the_question_changes_nothing,
        chat_answers_503_safely_when_the_question_cannot_be_embedded,
        retrieval_no_longer_uses_the_old_query_endpoint,
        cosine_ranking_ignores_vector_length,
    ):
        check(test.__name__, test)
finally:
    os.environ.pop("ARXSHIP_CHAT_MAX_BODY_BYTES", None)
    main.index_sources = document_service.index_sources
    document_service.model_digest, rag_service.model_digest = REAL_MODEL_DIGEST

print(f"index limit tests passed ({checks} checks)")
