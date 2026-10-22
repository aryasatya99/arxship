from dataclasses import dataclass, field
import hashlib
import json
import time

from sqlalchemy import func, select, text as sql
from sqlalchemy.orm import Session

from app.db.database import optional_env_setting
from app.models import Document, DocumentChunk
from app.services.ai_security import model_input_text
from app.services.embedding_service import (
    DOCUMENT_EMBED_ENDPOINT,
    DOCUMENT_VECTOR_NORMALIZATION,
    EMBEDDING_DIMENSIONS,
    EMBEDDING_MODEL,
    EmbeddingDeadline,
    EmbeddingUnsupported,
    create_embeddings,
    model_digest,
)
from app.services.rag_scope import (
    AskContext,
    LogicalSource,
    ScopeError,
    logical_identity,
    validate_source,
)
from app.utils.time import utcnow_naive


# The chunker (V0.6.2 M2a-2): its name changes whenever chunk_text would
# cut the same text differently, so existing indexes become stale.
CHUNKER = "chars-v1"
CHUNK_SIZE = 1000
CHUNK_OVERLAP = 150
FINGERPRINT_SCHEMA = 1


def chunk_text(
    text: str,
    chunk_size: int = CHUNK_SIZE,
    overlap: int = CHUNK_OVERLAP,
) -> list[str]:
    """Every chunk that enters the index is made here, so this is the one
    redaction boundary for indexed text (upload, extraction, and Ask):
    secrets and host/vault-internal paths never reach the index or the
    embedding model. The stored file is not changed."""
    text = model_input_text(text).strip()

    if not text:
        return []

    chunks = []
    start = 0

    while start < len(text):
        end = start + chunk_size
        chunk = text[start:end].strip()

        if chunk:
            chunks.append(chunk)

        if end >= len(text):
            break

        start = end - overlap

    return chunks


@dataclass(frozen=True)
class IndexLimits:
    """Bounds on the indexing one Ask request may do (V0.6.2 M1).

    Defaults come from measurements on the local embedder (nomic-embed-text,
    Ollama 0.35.1): about 12.5 ms per chunk in batches of 32, 20 ms one at a
    time; a 512 KiB source (the desktop app's cap) is about 617 chunks.
    """

    # Chunks embedded per request. A request always finishes its first
    # waiting document, and no document may exceed `max_document_chunks`,
    # so every request completes at least one document: nothing stays
    # pending because of this budget alone.
    max_chunks_per_request: int = 1024
    # No new document is started after this many seconds...
    soft_seconds: float = 60.0
    # ...and none is still embedded after this many. Both leave room for
    # the answer inside the desktop app's 300 second limit.
    hard_seconds: float = 120.0
    # rag_scope.MAX_TEXT_CHARS (500,000) makes at most about 590 chunks.
    max_document_chunks: int = 640
    batch_size: int = 32
    attempts: int = 2
    call_timeout_seconds: float = 30.0
    # Longest wait for another request publishing the same document. The
    # other side holds it only for one short write, so this is generous.
    lock_timeout_seconds: float = 5.0

    @classmethod
    def from_env(cls) -> "IndexLimits":
        """Each limit can be set in the environment; a missing, malformed,
        or non-positive value keeps the default."""

        def setting(name: str, default, kind):
            raw = optional_env_setting(name)
            try:
                value = kind(raw)
            except (TypeError, ValueError):
                return default
            return value if value > 0 else default

        defaults = cls()
        return cls(
            max_chunks_per_request=setting("ARXSHIP_INDEX_MAX_CHUNKS_PER_REQUEST", defaults.max_chunks_per_request, int),
            soft_seconds=setting("ARXSHIP_INDEX_SOFT_SECONDS", defaults.soft_seconds, float),
            hard_seconds=setting("ARXSHIP_INDEX_HARD_SECONDS", defaults.hard_seconds, float),
            max_document_chunks=setting("ARXSHIP_INDEX_MAX_DOCUMENT_CHUNKS", defaults.max_document_chunks, int),
            batch_size=setting("ARXSHIP_EMBED_BATCH_SIZE", defaults.batch_size, int),
            attempts=setting("ARXSHIP_EMBED_ATTEMPTS", defaults.attempts, int),
            call_timeout_seconds=setting("ARXSHIP_EMBED_TIMEOUT_SECONDS", defaults.call_timeout_seconds, float),
            lock_timeout_seconds=setting("ARXSHIP_INDEX_LOCK_TIMEOUT_SECONDS", defaults.lock_timeout_seconds, float),
        )


CURRENT = "current"
PENDING = "pending"
FAILED = "failed"

# Longest logical path a document may have (V0.6.2 M2a-1): both limits
# apply. 1,024 characters is the relative_path column and the public API
# limit; 1,024 UTF-8 bytes keeps a path within one index entry. A longer
# path fails for good (`path_too_long`) before any chunking or embedding.
MAX_PATH_CHARS = 1024
MAX_PATH_BYTES = 1024


def path_too_long(relative_path: str) -> bool:
    return len(relative_path) > MAX_PATH_CHARS or len(relative_path.encode("utf-8")) > MAX_PATH_BYTES


@dataclass(frozen=True)
class IndexConfigSnapshot:
    """The index configuration one request works with, taken once at its
    start (V0.6.2 M2a-2). Every document the request chunks, embeds, and
    publishes uses these values, so one request never mixes configurations.

    `fingerprint` covers what determines stored vectors and chunk
    boundaries. The model digest is kept apart from it: a digest that cannot
    be verified (None) never makes an index stale, so an unreachable or
    unclear /api/tags cannot cause re-indexing; a verified digest that
    differs from a document's verified digest does."""

    schema: int = FINGERPRINT_SCHEMA
    chunker: str = CHUNKER
    chunk_size: int = CHUNK_SIZE
    chunk_overlap: int = CHUNK_OVERLAP
    model: str = EMBEDDING_MODEL
    dimensions: int = EMBEDDING_DIMENSIONS
    document_endpoint: str = DOCUMENT_EMBED_ENDPOINT
    vector_normalization: str = DOCUMENT_VECTOR_NORMALIZATION
    digest: str | None = None

    @property
    def fingerprint(self) -> str:
        """SHA-256 of canonical JSON (sorted keys, no spaces) of every field
        but the digest."""

        canonical = json.dumps(
            {
                "schema": self.schema,
                "chunker": self.chunker,
                "chunk_size": self.chunk_size,
                "chunk_overlap": self.chunk_overlap,
                "model": self.model,
                "dimensions": self.dimensions,
                "document_endpoint": self.document_endpoint,
                "vector_normalization": self.vector_normalization,
            },
            sort_keys=True,
            separators=(",", ":"),
        )
        return hashlib.sha256(canonical.encode("utf-8")).hexdigest()

    def indexes(self, row, content_hash: str) -> bool:
        """Whether a stored document is current for `content_hash` under
        this configuration: same content, same fingerprint (a NULL one never
        matches), and no conflicting verified digest."""

        if row is None or row.content_hash != content_hash or row.index_fingerprint != self.fingerprint:
            return False
        stored = row.embedding_model_digest
        return stored is None or self.digest is None or stored == self.digest


async def take_snapshot() -> IndexConfigSnapshot:
    """This request's configuration, with the model digest when verified."""

    return IndexConfigSnapshot(digest=await model_digest())


NOT_INDEXED = "not_indexed"
CONTENT_CHANGED = "content_changed"
CONFIG_CHANGED = "index_config_changed"


@dataclass
class DocumentIndexState:
    """One source after a request. `current`: its published index matches
    the text sent now, and only then may it be retrieved. `pending`: not
    reached within this request's limits; asking again continues. `failed`:
    tried and not published (`retryable` says whether asking again can
    help). A failure never touches the previously published index."""

    location: str
    relative_path: str
    state: str
    digest: str
    code: str = ""
    retryable: bool = False
    error: BaseException | None = field(default=None, repr=False)
    # Why a document was not current (not shown to the app): never indexed,
    # its content changed, or the index configuration did.
    reason: str = ""

    def public(self) -> dict:
        """No text, no digest, no exception detail: logical identity only."""

        return {
            "location": self.location,
            "relative_path": self.relative_path,
            "state": self.state,
            "code": self.code,
            "retryable": self.retryable,
        }


@dataclass
class IndexReport:
    documents: list[DocumentIndexState]
    published: int = 0
    embedded_chunks: int = 0
    snapshot: "IndexConfigSnapshot | None" = None
    # The verified model digest changed during the request (M2a-2).
    config_changed: bool = False

    def current_digests(self) -> dict[tuple[str, str], str]:
        """The documents retrieval may use, each with the version it may use."""

        return {
            (document.location, document.relative_path): document.digest
            for document in self.documents
            if document.state == CURRENT
        }

    def count(self, state: str) -> int:
        return sum(1 for document in self.documents if document.state == state)

    def summary(self) -> dict:
        return {
            "complete": self.count(PENDING) == 0 and self.count(FAILED) == 0,
            "current": self.count(CURRENT),
            "pending": self.count(PENDING),
            "failed": self.count(FAILED),
            "documents": [document.public() for document in self.documents if document.state != CURRENT],
        }


def _lock_key(user_id: int, location: str, relative_path: str) -> int:
    """A signed 64-bit advisory lock key for one user's document."""

    digest = hashlib.sha256(f"{user_id}\0{location}\0{relative_path}".encode("utf-8")).digest()
    return int.from_bytes(digest[:8], "big", signed=True)


def _published(db: Session, user_id: int, location: str, relative_path: str) -> Document | None:
    return (
        db.query(Document)
        .filter(
            Document.user_id == user_id,
            Document.location == location,
            Document.relative_path == relative_path,
        )
        .order_by(Document.id)
        .first()
    )


def _estimated_chunks(text: str, chunk_size: int = 1000, overlap: int = 150) -> int:
    """About how many chunks chunk_text makes, without chunking."""

    length = len(text.strip())
    if length <= chunk_size:
        return 1 if length else 0
    return -(-(length - chunk_size) // (chunk_size - overlap)) + 1


def _is_lock_timeout(error: BaseException) -> bool:
    """PostgreSQL lock_not_available (55P03): lock_timeout ran out."""

    return getattr(getattr(error, "orig", None), "sqlstate", None) == "55P03"


def _publish(
    db: Session,
    user_id: int,
    source: LogicalSource,
    digest: str,
    embedded: list[tuple[str, list[float]]],
    lock_timeout_seconds: float = 5.0,
    snapshot: IndexConfigSnapshot | None = None,
) -> bool:
    """Replace one document's index in one short transaction. Serialized per
    document by a transaction advisory lock, so two requests can neither
    interleave chunks nor both create the document. If the published
    version is already current for `digest` under `snapshot` (another
    request got there first), nothing is written. The fingerprint and the
    verified model digest (or NULL) are stored with the document. True when
    this call published it."""

    snapshot = snapshot or IndexConfigSnapshot()

    try:
        # Waiting for the lock (or a row lock) is bounded: past it the
        # transaction fails with lock_not_available and nothing is written.
        milliseconds = max(1, int(lock_timeout_seconds * 1000))
        db.execute(sql(f"SET LOCAL lock_timeout = {milliseconds}"))
        db.execute(select(func.pg_advisory_xact_lock(_lock_key(user_id, source.location, source.relative_path))))
        document = _published(db, user_id, source.location, source.relative_path)
        if snapshot.indexes(document, digest):
            db.rollback()
            return False

        if document is None:
            document = Document(
                user_id=user_id,
                filename=source.filename,
                content_type=source.file_type,
                file_path=logical_identity(source.location, source.relative_path),
                location=source.location,
                relative_path=source.relative_path,
                file_type=source.file_type,
                source_type=source.source_type,
                content_hash=digest,
                index_fingerprint=snapshot.fingerprint,
                embedding_model_digest=snapshot.digest,
                indexed_at=utcnow_naive(),
            )
            db.add(document)
            db.flush()
        else:
            db.query(DocumentChunk).filter(DocumentChunk.document_id == document.id).delete()
            document.filename = source.filename
            document.content_type = source.file_type
            document.file_path = logical_identity(source.location, source.relative_path)
            document.file_type = source.file_type
            document.source_type = source.source_type
            document.content_hash = digest
            document.index_fingerprint = snapshot.fingerprint
            document.embedding_model_digest = snapshot.digest
            document.indexed_at = utcnow_naive()

        for index, (chunk, embedding) in enumerate(embedded):
            db.add(DocumentChunk(document_id=document.id, chunk_index=index, content=chunk, embedding=embedding))

        db.commit()
        return True
    except BaseException:
        db.rollback()
        raise


async def index_sources(
    db: Session,
    user_id: int,
    context: AskContext,
    sources: list[LogicalSource],
    *,
    limits: IndexLimits | None = None,
    clock=time.monotonic,
    snapshot: IndexConfigSnapshot | None = None,
) -> IndexReport:
    """Index logical Drive text, one document at a time (V0.6.2 M1).

    One configuration snapshot (V0.6.2 M2a-2) governs the whole request: a
    document is current only if its content hash and index fingerprint
    match (and no verified model digest conflicts); everything else is
    re-indexed lazily. If the verified model digest changes while the
    request runs, nothing more is published under the old snapshot and the
    remaining documents stay pending.

    Every source is validated before anything changes (a refused source
    changes nothing). Then each document whose published version differs
    from the text sent now is chunked, embedded in bounded batches held in
    memory, and published in its own transaction only once every chunk
    exists. Nothing partial is ever stored, so an incomplete document is
    never retrievable, and a failure leaves its previous index exactly as
    it was. Work stops at the request's limits; what is left is `pending`
    and continues on the next request. Unchanged documents cost one lookup.

    Smallest documents first (estimated chunks, then path): a large document
    that is slow, or that times out on every request, holds back only
    documents at least as large, never the smaller ones.
    """

    limits = limits or IndexLimits.from_env()
    snapshot = snapshot or await take_snapshot()
    checked = [validate_source(raw, context) for raw in sources]
    keys = [(source.location, source.relative_path) for source in checked]
    if len(set(keys)) != len(keys):
        raise ScopeError("A source is listed twice")

    started = clock()
    soft_deadline = started + limits.soft_seconds
    hard_deadline = started + limits.hard_seconds
    report = IndexReport(documents=[], snapshot=snapshot)
    work: list[tuple[DocumentIndexState, LogicalSource, str]] = []

    try:
        for source in checked:
            # Secret-shaped text and host paths never reach the index or the
            # embedding model. Hashing the redacted text re-indexes (and so
            # purges) rows stored before a redaction rule was added.
            text = model_input_text(source.text)
            version = hashlib.sha256(text.encode("utf-8")).hexdigest()
            if path_too_long(source.relative_path):
                # Terminal: never chunked, embedded, stored, or retried.
                report.documents.append(DocumentIndexState(
                    source.location, source.relative_path, FAILED, version, "path_too_long", False))
                continue
            published = _published(db, user_id, source.location, source.relative_path)
            state = CURRENT if snapshot.indexes(published, version) else PENDING
            entry = DocumentIndexState(source.location, source.relative_path, state, version)
            if state == PENDING:
                entry.reason = (
                    NOT_INDEXED if published is None
                    else CONTENT_CHANGED if published.content_hash != version
                    else CONFIG_CHANGED
                )
            report.documents.append(entry)
            if state == PENDING:
                work.append((entry, source, text))
    finally:
        # No transaction stays open while the embedder works.
        db.rollback()

    work.sort(key=lambda item: (_estimated_chunks(item[2]), item[1].relative_path))

    # Until one document is done in this request, the next waiting one may
    # start whatever the budget or soft deadline say (the hard deadline and
    # the two-failures stop still apply), so a document that fails on every
    # request cannot keep a larger one from ever starting.
    progressed = False
    failures_in_a_row = 0
    for entry, source, text in work:
        now = clock()
        if now >= hard_deadline:
            break
        chunks = chunk_text(text, snapshot.chunk_size, snapshot.chunk_overlap)
        if progressed and (
            now >= soft_deadline or report.embedded_chunks + len(chunks) > limits.max_chunks_per_request
        ):
            break  # smallest first: no later document fits either; they stay pending

        if not chunks:
            entry.state, entry.code = FAILED, "no_text"
            continue
        if len(chunks) > limits.max_document_chunks:
            entry.state, entry.code = FAILED, "too_large"
            continue

        embedded: list[tuple[str, list[float]]] = []
        try:
            for offset in range(0, len(chunks), limits.batch_size):
                batch = chunks[offset : offset + limits.batch_size]
                vectors = await create_embeddings(
                    batch,
                    deadline=hard_deadline,
                    timeout=limits.call_timeout_seconds,
                    attempts=limits.attempts,
                )
                # Every chunk has its vector, or nothing is published.
                embedded.extend(zip(batch, vectors, strict=True))
                report.embedded_chunks += len(batch)
        except EmbeddingDeadline as error:
            entry.state, entry.code, entry.retryable, entry.error = FAILED, "indexing_timed_out", True, error
            break
        except EmbeddingUnsupported as error:
            # Ollama is running but needs an update or the model: every
            # document would fail the same way until the user acts.
            entry.state, entry.code, entry.retryable, entry.error = FAILED, error.code, False, error
            break
        except Exception as error:
            entry.state, entry.code, entry.retryable, entry.error = FAILED, "embedding_unavailable", True, error
            # One more document is tried, so a single document the embedder
            # rejects cannot hold back the rest on every request. A second
            # failure in a row means the embedder is down: the remaining
            # documents stay pending for the next request.
            failures_in_a_row += 1
            if failures_in_a_row >= 2:
                break
            continue
        failures_in_a_row = 0

        if snapshot.digest is not None:
            # The model was verified at the start: if a different build is
            # installed now, this document's vectors may come from either.
            # Publish nothing more under this snapshot; the next request
            # starts with a new one.
            installed = await model_digest()
            if installed is not None and installed != snapshot.digest:
                entry.reason = CONFIG_CHANGED
                report.config_changed = True
                break

        try:
            if _publish(db, user_id, source, entry.digest, embedded, limits.lock_timeout_seconds, snapshot):
                report.published += 1
        except Exception as error:
            code = "index_busy" if _is_lock_timeout(error) else "index_write_failed"
            entry.state, entry.code, entry.retryable, entry.error = FAILED, code, True, error
            continue
        entry.state = CURRENT
        progressed = True

    return report


async def index_logical_sources(
    db: Session,
    user_id: int,
    context: AskContext,
    sources: list[LogicalSource],
) -> int:
    """The earlier interface (upload route, fixtures): index everything,
    one document at a time, and raise the first failure. Documents that
    were published before it stay published; the failed one keeps its
    previous index. Returns how many documents this call published."""

    unlimited = IndexLimits(
        max_chunks_per_request=10**9,
        soft_seconds=float("inf"),
        hard_seconds=float("inf"),
    )
    report = await index_sources(db, user_id, context, sources, limits=unlimited)
    for document in report.documents:
        if document.state == FAILED:
            if document.error is not None:
                raise document.error
            raise ScopeError({
                "no_text": "Source has no indexable text",
                "path_too_long": "Source path is too long",
            }.get(document.code, "Source is too large"))
    return report.published
