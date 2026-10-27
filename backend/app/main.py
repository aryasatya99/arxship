import secrets
from pathlib import Path

from fastapi import Depends, FastAPI, HTTPException, Request
from fastapi.exceptions import RequestValidationError
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import JSONResponse, StreamingResponse
from pydantic import BaseModel, Field
from sqlalchemy.orm import Session

from app.db.database import get_db, optional_env_setting
from app.routes.documents import MAX_UPLOAD_BYTES, router as documents_router
from app.routes.public_api import public_error_response, router as public_api_router
from app.routes.remote_drive import remote_error_response, router as remote_drive_router
from app.services.remote_drive import RemoteError, current_request_id, reset_request_id, set_request_id
from app.services.storage_provider import registry_for
from app.services.action_proposal import build_action_prompt, complete_action_prompt
from app.services.ai_providers import ProviderError, get_provider, provider_statuses
from app.services.ai_providers.claude import BudgetExceeded
from app.services.ai_providers.keys import (
    ANTHROPIC_KEY_HEADER,
    CLAUDE_BUDGET_HEADER,
    CLAUDE_MODEL_HEADER,
    anthropic_key,
    claude_budget,
    claude_model,
    last_cost,
    parse_budget,
)
from app.services.arxship_session import Principal, principal_user, require_session
from app.services.document_service import index_sources, take_snapshot
from app.services.rag_scope import LogicalSource, ScopeError, normalize_context, validate_source
from app.services.ask_stream import AskPlan, ask_events, early_answer, ndjson
from app.services.failure_log import log_failure
from app.services.office.draft import OfficeDraftError, draft_office_file
from app.services.office.fill import FillError, draft_fill
from app.services.index_cleanup import CountsChanged, VaultUnreadable, clean_orphans, count_orphans
from app.services.rag_service import answer_with_rag

MAX_PUBLIC_JSON_BYTES = 64 * 1024
MAX_PUBLIC_FILE_BYTES = 32 * 1024 * 1024


def _chat_body_limit() -> int:
    """Ask request bodies (V0.6.2 M1). 32 MiB by default, as for file
    bodies: about 60 sources at the desktop app's 512 KiB per-source cap
    (each is about 519 KiB as JSON). ARXSHIP_CHAT_MAX_BODY_BYTES overrides
    it; a malformed or non-positive value keeps the default."""

    try:
        value = int(optional_env_setting("ARXSHIP_CHAT_MAX_BODY_BYTES"))
    except ValueError:
        return MAX_PUBLIC_FILE_BYTES
    return value if value > 0 else MAX_PUBLIC_FILE_BYTES


MAX_CHAT_BODY_BYTES = _chat_body_limit()
CHAT_TOO_LARGE = "The request is too large. Ask about a smaller folder or a single file."


MAX_JSON_BODY_BYTES = MAX_PUBLIC_JSON_BYTES
UPLOAD_FORM_OVERHEAD_BYTES = 64 * 1024


def _public_too_large():
    request_id = current_request_id()
    return JSONResponse(
        status_code=400,
        content={"error": {"code": "invalid_request", "message": "Request is too large", "request_id": request_id}},
        headers={"X-Request-Id": request_id},
    )


def body_limit_for(method: str, path: str):
    """(limit in bytes, response factory) for a request body, chosen by
    path prefix. Each refusal matches what that prefix already returned for
    an oversized declared Content-Length or file."""

    if path == "/chat" or path.startswith("/chat/"):
        return MAX_CHAT_BODY_BYTES, lambda: JSONResponse(status_code=413, content={"detail": CHAT_TOO_LARGE})
    uploading = method == "PUT" and path.endswith("/content")
    if path.startswith("/api/v1"):
        return (MAX_PUBLIC_FILE_BYTES if uploading else MAX_PUBLIC_JSON_BYTES), _public_too_large
    if path.startswith("/remote/"):
        message = "File is too large" if uploading else "Request is too large"
        return (MAX_PUBLIC_FILE_BYTES if uploading else MAX_JSON_BODY_BYTES), (
            lambda: remote_error_response(RemoteError(400, "validation", message)))
    if path == "/office/fill":
        # A file of at most 10 MB, as base64, and the request text.
        return 16 * 1024 * 1024, lambda: JSONResponse(status_code=413, content={"detail": "The file is larger than 10 MB."})
    if path == "/documents/upload":
        return MAX_UPLOAD_BYTES + UPLOAD_FORM_OVERHEAD_BYTES, (
            lambda: JSONResponse(status_code=413, content={"detail": "The file is too large."}))
    return MAX_JSON_BODY_BYTES, lambda: JSONResponse(status_code=413, content={"detail": "Request is too large."})


class BodyLimit:
    """Refuse a request body over its limit before the route runs: before
    parsing, authentication, or any model call. Bytes are counted from
    receive(), so a chunked body or one without Content-Length is limited
    too; on the first byte past the limit the request is refused and the
    rest is never read. A body within the limit is handed on unchanged."""

    def __init__(self, app):
        self.app = app

    async def __call__(self, scope, receive, send):
        if scope["type"] != "http" or scope.get("method") in {"GET", "HEAD", "OPTIONS", "DELETE"}:
            await self.app(scope, receive, send)
            return

        limit, too_large = body_limit_for(scope.get("method", ""), scope.get("path", ""))
        for name, value in scope.get("headers", []):
            if name == b"content-length":
                try:
                    declared = int(value)
                except ValueError:
                    declared = limit + 1
                if declared > limit:
                    await too_large()(scope, receive, send)
                    return

        chunks = []
        size = 0
        while True:
            message = await receive()
            if message["type"] == "http.disconnect":
                return
            chunk = message.get("body", b"")
            size += len(chunk)
            if size > limit:
                chunks.clear()
                await too_large()(scope, receive, send)
                return
            chunks.append(chunk)
            if not message.get("more_body", False):
                break

        delivered = False

        async def replay():
            nonlocal delivered
            if not delivered:
                delivered = True
                body = b"".join(chunks)
                chunks.clear()
                return {"type": "http.request", "body": body, "more_body": False}
            return await receive()

        await self.app(scope, replay, send)


app = FastAPI(
    title="ARXSHIP API",
    version="1",
    description=(
        "Public contract: /api/v1. "
        "Authenticate with the bearer session from POST /api/v1/auth/login. "
        "A user id, principal id, or drive owner field is not authority. "
        "Mutations require Idempotency-Key (op_ plus 32 hex characters) and the current drive generation. "
        "The same user, key, and body return the original result. A different body is HTTP 409. "
        "A stale drive generation or file version is HTTP 409 and does not change the Drive. "
        "The conflict names both revisions and does not choose a winner. "
        "GET /api/v1/drives/{drive_id}/changes lists applied mutations and does not return file bytes. "
        "X-Arxship-Actor: agent is rejected. "
        "Listings use an opaque cursor. The default page size is 50 and the maximum is 100. "
        "JSON bodies are limited to 64 KiB. File bodies are limited to 32 MiB. Logical paths are limited to 1024 characters. "
        "Rate limiting is 120 requests per minute per session and applies inside this process. "
        "Webhook delivery is not part of v1. "
        "Ask ARXSHIP and retrieval internals are not part of this contract. "
        "Object storage is chosen by the server. A client cannot choose a bucket, endpoint, credential, or object key. "
        "A content read without Range is HTTP 200. Range: bytes=start-end is HTTP 206, and an unsatisfiable range is HTTP 416. "
        "One range is at most 1 MiB."
    ),
)

app.add_middleware(BodyLimit)

app.add_middleware(
    CORSMiddleware,
    allow_origins=[
        "http://localhost:1420",
        "http://127.0.0.1:1420",
        "tauri://localhost",
    ],
    allow_credentials=True,
    allow_methods=["*"],
    allow_headers=["*"],
    expose_headers=["X-Request-Id"],
)

app.include_router(documents_router)
app.include_router(remote_drive_router)
app.include_router(public_api_router)
app.state.remote_blob_root = Path(__file__).resolve().parents[1] / "var" / "remote-blobs"
app.state.storage_providers = registry_for(app.state.remote_blob_root)


@app.middleware("http")
async def provider_key_for_this_request(request: Request, call_next):
    """A cloud provider key from the desktop app's header, for this request
    only (F4-M1). It is cleared afterwards and never logged or returned."""

    tokens = (
        anthropic_key.set(request.headers.get(ANTHROPIC_KEY_HEADER) or None),
        claude_model.set(request.headers.get(CLAUDE_MODEL_HEADER) or None),
        claude_budget.set(parse_budget(request.headers.get(CLAUDE_BUDGET_HEADER))),
        last_cost.set(None),
    )
    try:
        return await call_next(request)
    finally:
        for var, token in zip((anthropic_key, claude_model, claude_budget, last_cost), tokens, strict=True):
            var.reset(token)


@app.middleware("http")
async def assign_request_id(request: Request, call_next):
    request_id = "req_" + secrets.token_hex(8)
    token = set_request_id(request_id)
    response = await call_next(request)
    response.headers["X-Request-Id"] = request_id
    reset_request_id(token)
    return response


@app.exception_handler(RemoteError)
async def handle_remote_error(request: Request, error: RemoteError):
    if error.status >= 500:
        log_failure(f"{request.method} {request.url.path}", error.status, error)
    if request.url.path.startswith("/api/v1"):
        return public_error_response(error)
    return remote_error_response(error)


@app.exception_handler(RequestValidationError)
async def handle_validation_error(request: Request, _error: RequestValidationError):
    if request.url.path.startswith("/api/v1"):
        return JSONResponse(
            status_code=400,
            content={
                "error": {
                    "code": "invalid_request",
                    "message": "Request is invalid",
                    "request_id": current_request_id(),
                }
            },
        )
    return JSONResponse(status_code=422, content={"detail": "Request is invalid"})


class LogicalSourceRequest(BaseModel):
    location: str
    relative_path: str
    filename: str
    file_type: str
    source_type: str
    text: str


class AskContextRequest(BaseModel):
    scope: str
    location: str
    relative_path: str = ""


class ChatRequest(BaseModel):
    # Identity comes from the ARXSHIP session (Authorization: Bearer), never
    # from the body. A legacy `email` field is ignored, not trusted.
    prompt: str
    conversation_id: int | None = None
    use_rag: bool = False
    provider: str | None = None
    context: AskContextRequest | None = None
    sources: list[LogicalSourceRequest] = Field(default_factory=list)


@app.get("/", include_in_schema=False)
def root():
    return {
        "service": "ARXSHIP",
        "status": "online",
        "model": "qwen3:4b",
    }


class ActionProposalRequest(BaseModel):
    prompt: str
    action_type: str
    resource_id: str
    expected_version: str = ""
    provider: str | None = None
    sources: list[str] = Field(default_factory=list)


class OfficeDraftRequest(BaseModel):
    kind: str
    prompt: str
    provider: str | None = None


class OfficeFillRequest(BaseModel):
    kind: str
    file_base64: str
    prompt: str
    provider: str | None = None


# Tests replace the provider for /office/draft with a scripted one.
office_provider_override = None


class IndexCleanupRequest(BaseModel):
    """The dry run's counts: a cleanup deletes exactly these, or nothing."""

    users: int = Field(ge=0)
    documents: int = Field(ge=0)
    chunks: int = Field(ge=0)


@app.post("/index/orphans/count", include_in_schema=False)
def index_orphans_count(principal: Principal = Depends(require_session), db: Session = Depends(get_db)):
    """Dry run: Ask index rows of accounts this vault no longer has."""

    try:
        return count_orphans(db, principal)
    except VaultUnreadable as failure:
        raise HTTPException(status_code=409, detail=str(failure)) from failure


@app.post("/index/orphans/cleanup", include_in_schema=False)
def index_orphans_cleanup(
    request: IndexCleanupRequest,
    principal: Principal = Depends(require_session),
    db: Session = Depends(get_db),
):
    """Delete the rows the dry run counted. Never remote_* or other users."""

    try:
        return {"deleted": clean_orphans(db, principal, request.model_dump())}
    except (VaultUnreadable, CountsChanged) as failure:
        raise HTTPException(status_code=409, detail=str(failure)) from failure


@app.get("/ai/providers", include_in_schema=False)
async def ai_providers():
    """Which providers Ask may use. Status only: never keys or error text."""

    return {"providers": await provider_statuses()}


@app.post("/chat/action-proposal", include_in_schema=False)
async def action_proposal(
    request: ActionProposalRequest,
    _principal: Principal = Depends(require_session),
):
    """Return raw model text. This route does not write files or records."""

    try:
        prompt = build_action_prompt(
            request.prompt,
            request.action_type,
            request.resource_id,
            request.expected_version,
            request.sources,
        )
        provider = get_provider(request.provider)
        model_output = await complete_action_prompt(prompt, provider)
    except ScopeError as failure:
        raise HTTPException(status_code=400, detail=str(failure)) from failure
    except BudgetExceeded as failure:
        return _paid_failure(402, str(failure))
    except ProviderError as failure:
        log_failure("POST /chat/action-proposal", 503, failure)
        return _paid_failure(503, str(failure))
    except Exception as failure:
        log_failure("POST /chat/action-proposal", 503, failure)
        raise HTTPException(status_code=503, detail="The model did not return a proposal") from failure

    return {"model_output": model_output, "cost_usd": last_cost.get() or 0}


def _paid_failure(status: int, detail: str) -> JSONResponse:
    """A failure that still reports what a cloud provider charged before it
    (earlier tries), so the app's monthly ledger stays true."""

    return JSONResponse({"detail": detail, "cost_usd": last_cost.get() or 0}, status_code=status)


@app.post("/office/draft", include_in_schema=False)
async def office_draft(request: OfficeDraftRequest, _principal: Principal = Depends(require_session)):
    """Draft an Office file from a request. The model drafts a JSON spec that
    is checked and built here; nothing is written to the vault. The window
    proposes the returned file for review."""

    try:
        provider = office_provider_override or get_provider(request.provider)
        draft = await draft_office_file(request.kind, request.prompt, provider)
    except (ValueError, ScopeError) as failure:
        raise HTTPException(status_code=400, detail=str(failure)) from failure
    except OfficeDraftError as failure:
        log_failure("POST /office/draft", 422, Exception(failure.last_reason[:200]))
        return _paid_failure(422, str(failure))
    except BudgetExceeded as failure:
        return _paid_failure(402, str(failure))
    except ProviderError as failure:
        log_failure("POST /office/draft", 503, failure)
        return _paid_failure(503, str(failure))
    return {
        "kind": draft.kind,
        "extension": draft.extension,
        "file_base64": draft.file_base64,
        "review": draft.review,
        "attempts": draft.attempts,
        "model": draft.model,
        "seconds": draft.seconds,
        "cost_usd": last_cost.get() or 0,
    }


@app.post("/office/fill", include_in_schema=False)
async def office_fill(request: OfficeFillRequest, _principal: Principal = Depends(require_session)):
    """Fill the safe places of an Office file the app sent (from the Drive).
    Nothing is written to the vault; the window proposes the result."""

    import base64
    import binascii

    try:
        data = base64.b64decode(request.file_base64, validate=True)
    except (binascii.Error, ValueError) as failure:
        raise HTTPException(status_code=400, detail="The file is not valid base64") from failure
    try:
        provider = office_provider_override or get_provider(request.provider)
        draft = await draft_fill(request.kind, data, request.prompt, provider)
    except FillError as failure:
        raise HTTPException(status_code=422, detail=str(failure)) from failure
    except ScopeError as failure:
        raise HTTPException(status_code=400, detail=str(failure)) from failure
    except OfficeDraftError as failure:
        log_failure("POST /office/fill", 422, Exception(failure.last_reason[:200]))
        return _paid_failure(422, str(failure))
    except BudgetExceeded as failure:
        return _paid_failure(402, str(failure))
    except ProviderError as failure:
        log_failure("POST /office/fill", 503, failure)
        return _paid_failure(503, str(failure))
    return {
        "kind": request.kind,
        "extension": request.kind,
        "file_base64": draft.file_base64,
        "review": draft.review,
        "attempts": draft.attempts,
        "model": draft.model,
        "seconds": draft.seconds,
        "cost_usd": last_cost.get() or 0,
    }


def plan_ask(request: ChatRequest, principal: Principal) -> AskPlan:
    """Every check that needs no database or model: a failure here is an
    HTTP status, before any event. Raises ScopeError."""

    # Ask always names a context. Requests without one (whole-index RAG
    # or email-keyed conversation history) cannot be scoped: refuse them.
    if request.context is None:
        raise ScopeError("Ask ARXSHIP requires a context")
    provider = get_provider(request.provider)
    context = normalize_context(request.context.scope, request.context.location, request.context.relative_path)
    sources = [
        validate_source(
            LogicalSource(
                location=source.location,
                relative_path=source.relative_path,
                filename=source.filename,
                file_type=source.file_type,
                source_type=source.source_type,
                text=source.text,
            ),
            context,
        )
        for source in request.sources
    ]
    keys = [(source.location, source.relative_path) for source in sources]
    if len(set(keys)) != len(keys):
        raise ScopeError("A source is listed twice")
    return AskPlan(principal=principal, prompt=request.prompt, provider=provider, context=context, sources=sources)


@app.post("/chat/stream", include_in_schema=False)
async def chat_stream(request: ChatRequest, principal: Principal = Depends(require_session)):
    """Ask ARXSHIP with progress events (NDJSON; see ask_stream). The
    answer arrives whole, through the same firewall as POST /chat."""

    try:
        plan = plan_ask(request, principal)
    except ScopeError as error:
        raise HTTPException(status_code=400, detail=str(error)) from error
    return StreamingResponse(
        ndjson(ask_events(plan)),
        media_type="application/x-ndjson",
        headers={"Cache-Control": "no-store"},
    )


@app.post("/chat", include_in_schema=False)
async def chat(
    request: ChatRequest,
    principal: Principal = Depends(require_session),
    db: Session = Depends(get_db),
):
    try:
        # Ask always names a context. Requests without one (whole-index RAG
        # or email-keyed conversation history) cannot be scoped: refuse them.
        if request.context is None:
            raise ScopeError("Ask ARXSHIP requires a context")

        provider = get_provider(request.provider)
        context = normalize_context(
            request.context.scope,
            request.context.location,
            request.context.relative_path,
        )
        sources = [
            validate_source(
                LogicalSource(
                    location=source.location,
                    relative_path=source.relative_path,
                    filename=source.filename,
                    file_type=source.file_type,
                    source_type=source.source_type,
                    text=source.text,
                ),
                context,
            )
            for source in request.sources
        ]
        user = principal_user(db, principal)

        # Bounded, per-document indexing (V0.6.2 M1): what is not finished
        # within this request's limits stays pending for the next one. One
        # configuration snapshot (M2a-2) serves indexing and retrieval.
        snapshot = await take_snapshot()
        report = await index_sources(
            db=db,
            user_id=user.id,
            context=context,
            sources=sources,
            snapshot=snapshot,
        )

        # The context firewall: retrieval may return only the documents
        # ARXSHIP authorized and sent for this request, never other indexed
        # rows, and of those only the ones whose published index is the
        # text sent now. A pending or failed document's older index is kept
        # but never retrieved.
        current = report.current_digests()
        indexing = report.summary()

        # An embedder that is down is HTTP 503 (raised), as before M1.
        fixed = early_answer(report)
        if fixed is not None:
            return {
                "user_id": user.id,
                "response": fixed,
                "sources": [],
                "scope": context.scope,
                "location": context.location,
                "relative_path": context.relative_path,
                "indexing": indexing,
            }

        result = await answer_with_rag(
            db=db,
            user_id=user.id,
            query=request.prompt,
            limit=5,
            context=context,
            provider=provider,
            allowed=set(current),
            digests=current,
            fingerprint=snapshot.fingerprint,
            verified_digest=snapshot.digest,
        )

        return {
            "user_id": user.id,
            "response": result["answer"],
            "sources": result["sources"],
            "scope": context.scope,
            "location": context.location,
            "relative_path": context.relative_path,
            "indexing": indexing,
        }

    except ScopeError as error:
        db.rollback()
        raise HTTPException(
            status_code=400,
            detail=str(error),
        )

    except ProviderError as error:
        db.rollback()
        log_failure("POST /chat", 503, error)
        raise HTTPException(status_code=503, detail=str(error)) from error

    except HTTPException:
        raise

    except Exception as error:
        # Internal details (SQL, paths, provider responses) stay on the server.
        db.rollback()
        log_failure("POST /chat", 500, error)
        raise HTTPException(
            status_code=500,
            detail="ARXSHIP AI request failed.",
        ) from error
