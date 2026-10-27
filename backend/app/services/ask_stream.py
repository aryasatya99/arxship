"""Ask ARXSHIP as a stream of events (POST /chat/stream, NDJSON).

The app shows where a question is (indexing, searching, thinking, writing)
while it waits, and can stop it. The answer itself is not streamed: it
arrives once, whole, after the same output firewall as POST /chat
(rag_service.generate_answer). "writing" means the model started its
answer (Ollama streams internally to tell); none of the model's text, its
reasoning least of all, is sent before the whole answer.

Only failures before the first event are HTTP statuses (401, 413, 400,
422). Everything after that is an `error` event with a code and a fixed
message, followed by nothing.

The pipeline runs in its own task with its own database session, opened
and closed there: a client that disconnects cancels the task, and the
session is rolled back and closed whatever happens. Indexing publishes a
document only once all its chunks exist (document_service), so a
cancelled request leaves nothing half-indexed.

Logs carry event types, phase durations and error codes only: never the
question, a source, or the answer.
"""

from __future__ import annotations

import asyncio
import json
import logging
import time
from collections.abc import AsyncIterator, Callable
from dataclasses import dataclass, field

import anyio

from app.db.database import SessionLocal
from app.services.ai_providers import AIProvider, ProviderError
from app.services.ai_providers.base import WRITING, ProviderUnavailable
from app.services.ai_providers.keys import last_cost
from app.services.arxship_session import Principal, principal_user
from app.services.document_service import IndexReport, index_sources, take_snapshot
from app.services.embedding_service import SEARCH_UNAVAILABLE
from app.services.failure_log import log_failure
from app.services.rag_scope import AskContext, LogicalSource, ScopeError
from app.services.rag_service import NO_INDEXED_TEXT, generate_answer, public_sources, search_documents

logger = logging.getLogger("arxship.api")

ROUTE = "POST /chat/stream"
HEARTBEAT_SECONDS = 15.0
REQUEST_FAILED = "ARXSHIP AI request failed."
STILL_INDEXING = (
    "ARXSHIP is still indexing these documents and has not answered yet. "
    "Ask again to continue."
)
NOT_INDEXED = "ARXSHIP could not index these documents, so it has not answered."
_EMBEDDER_DOWN = {"embedding_unavailable", "embedding_unsupported", "embedding_model_missing"}


def early_answer(report: IndexReport) -> str | None:
    """The fixed reply when nothing can be retrieved yet, else None. An
    embedder that is down is the 503 it was before V0.6.2 M1 (raised)."""

    if report.current_digests() or report.summary()["complete"]:
        return None
    for document in report.documents:
        if document.code in _EMBEDDER_DOWN:
            # The embedder's own fixed message: down, needs an update, or
            # needs its model.
            if isinstance(document.error, ProviderUnavailable):
                raise document.error
            raise ProviderUnavailable(SEARCH_UNAVAILABLE)
    return STILL_INDEXING if report.count("pending") else NOT_INDEXED


@dataclass
class AskPlan:
    """A question that passed every check that can be an HTTP status."""

    principal: Principal
    prompt: str
    provider: AIProvider
    context: AskContext
    sources: list[LogicalSource]


@dataclass
class _Trace:
    """What the log line says about one stream: no content, ever."""

    started: float = field(default_factory=time.monotonic)
    phase: str = ""
    phase_started: float = 0.0
    durations: list[str] = field(default_factory=list)
    events: list[str] = field(default_factory=list)

    def enter(self, phase: str) -> None:
        self.leave()
        self.phase, self.phase_started = phase, time.monotonic()

    def leave(self) -> None:
        if self.phase:
            self.durations.append(f"{self.phase}={time.monotonic() - self.phase_started:.2f}s")
            self.phase = ""

    def line(self, outcome: str) -> str:
        self.leave()
        return (
            f"{ROUTE} {outcome} after {time.monotonic() - self.started:.2f}s"
            f" | phases {' '.join(self.durations) or '-'}"
            f" | events {','.join(self.events) or '-'}"
        )


def _error(code: str, message: str) -> dict:
    return {"type": "error", "code": code, "message": message}


async def _pipeline(plan: AskPlan, emit: Callable[[dict], None], trace: _Trace, session_factory) -> None:
    def phase(name: str) -> None:
        trace.enter(name)
        emit({"type": "phase", "phase": name})

    db = session_factory()
    try:
        phase("indexing")
        user_id = principal_user(db, plan.principal).id
        snapshot = await take_snapshot()
        report = await index_sources(
            db=db, user_id=user_id, context=plan.context, sources=plan.sources, snapshot=snapshot,
        )
        indexing = report.summary()
        fixed = early_answer(report)
        if fixed is not None:
            emit({"type": "sources", "sources": []})
            emit({"type": "answer", "text": fixed, "indexing": indexing})
            emit({"type": "done"})
            return

        phase("searching")
        current = report.current_digests()
        results = await search_documents(
            db=db,
            user_id=user_id,
            query=plan.prompt,
            limit=5,
            context=plan.context,
            allowed=set(current),
            digests=current,
            fingerprint=snapshot.fingerprint,
            verified_digest=snapshot.digest,
        )
        # No connection is held while the model writes.
        db.rollback()
        db.close()
        emit({"type": "sources", "sources": public_sources(results)})
        if not results:
            emit({"type": "answer", "text": NO_INDEXED_TEXT, "indexing": indexing})
            emit({"type": "done"})
            return

        phase("thinking")

        def progress(name: str) -> None:
            if name == WRITING:
                phase("writing")

        answer = await generate_answer(plan.provider, results, plan.prompt, on_phase=progress)
        emit({"type": "answer", "text": answer, "indexing": indexing})
        # What a cloud provider charged, for the app's monthly ledger.
        cost = last_cost.get()
        emit({"type": "done", "cost_usd": cost} if cost else {"type": "done"})
    finally:
        db.rollback()
        db.close()


_END = object()


async def ask_events(
    plan: AskPlan,
    *,
    session_factory=None,
    heartbeat_seconds: float | None = None,
) -> AsyncIterator[dict]:
    """The events of one question. Closing the iterator (the client went
    away) cancels the work and waits for its session to be closed."""

    session_factory = session_factory or SessionLocal
    heartbeat_seconds = heartbeat_seconds or HEARTBEAT_SECONDS
    queue: asyncio.Queue = asyncio.Queue()
    trace = _Trace()

    async def produce() -> None:
        try:
            await _pipeline(plan, queue.put_nowait, trace, session_factory)
        except ProviderError as error:
            log_failure(ROUTE, 503, error)
            queue.put_nowait(_error("provider_unavailable", str(error)))
        except ScopeError as error:
            queue.put_nowait(_error("invalid_request", str(error)))
        except Exception as error:
            # Internal details (SQL, paths, provider responses) stay here.
            log_failure(ROUTE, 500, error)
            queue.put_nowait(_error("request_failed", REQUEST_FAILED))
        finally:
            queue.put_nowait(_END)

    task = asyncio.create_task(produce())
    outcome = "cancelled"
    try:
        while True:
            try:
                event = await asyncio.wait_for(queue.get(), heartbeat_seconds)
            except TimeoutError:
                event = {"type": "heartbeat"}
            if event is _END:
                return
            trace.events.append(event["type"])
            if event["type"] == "done":
                outcome = "done"
            elif event["type"] == "error":
                outcome = f"error:{event['code']}"
            yield event
    finally:
        task.cancel()
        # Shielded: a disconnect cancels this generator, and the session
        # must still be closed before the response is over.
        with anyio.CancelScope(shield=True):
            await asyncio.gather(task, return_exceptions=True)
        logger.info(trace.line(outcome))


async def ndjson(events: AsyncIterator[dict]) -> AsyncIterator[bytes]:
    """One JSON object per line."""

    async for event in events:
        yield (json.dumps(event, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8")
