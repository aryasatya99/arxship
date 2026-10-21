import asyncio
import re
import time

import httpx

from app.services.ai_providers.base import ProviderUnavailable
from app.services.ai_providers.ollama import ollama_base_url

# The same Ollama as the answers (OLLAMA_BASE_URL, default localhost:11434).
OLLAMA_BASE_URL = ollama_base_url()
OLLAMA_EMBED_URL = f"{OLLAMA_BASE_URL}/api/embeddings"
# Batch endpoint (Ollama 0.3.4 and later). Its vectors are unit length; the
# single endpoint's are not. Retrieval ranks by cosine distance, which does
# not depend on length, so both kinds compare correctly.
OLLAMA_EMBED_BATCH_URL = f"{OLLAMA_BASE_URL}/api/embed"
# Installed models and their digests (read only, to identify the model build).
OLLAMA_TAGS_URL = f"{OLLAMA_BASE_URL}/api/tags"
EMBEDDING_MODEL = "nomic-embed-text"
EMBEDDING_DIMENSIONS = 768
# What shapes stored document vectors (V0.6.2 M2a-2): the endpoint they come
# from and its output length (/api/embed returns unit-length vectors).
DOCUMENT_EMBED_ENDPOINT = "/api/embed"
DOCUMENT_VECTOR_NORMALIZATION = "unit"

# Retrieval always runs locally, whichever model writes the answer.
SEARCH_UNAVAILABLE = "ARXSHIP search is unavailable. Start Ollama Local for retrieval."


# Shown as is by the app (plain words, under 90 characters).
EMBED_ENDPOINT_UNSUPPORTED = "Update Ollama Local to 0.3.4 or later to index documents for ARXSHIP search."
EMBED_MODEL_MISSING = "Install the nomic-embed-text model in Ollama Local for ARXSHIP search."
SEARCH_MODEL_CHANGED = "ARXSHIP search changed while answering. Ask again."

# A question is embedded like a document chunk (V0.6.2 M2a-3): same endpoint,
# model, and checks, within 30 seconds in all (tries and backoff included).
QUERY_EMBED_TIMEOUT_SECONDS = 30.0
QUERY_EMBED_ATTEMPTS = 2

_DIGEST = re.compile(r"^(?:sha256:)?([0-9a-f]{64})$")


class EmbeddingDeadline(Exception):
    """The indexing time limit ran out before the batch was embedded."""


class EmbeddingUnsupported(ProviderUnavailable):
    """Ollama is running but cannot embed for indexing: `/api/embed` is
    missing (Ollama before 0.3.4) or the embedding model is not installed.
    Retrying cannot help until the user acts, so it is not retried."""

    def __init__(self, message: str, code: str):
        super().__init__(message)
        self.code = code


def _unsupported(response: httpx.Response) -> EmbeddingUnsupported:
    """A 404 from /api/embed: Ollama names a missing model in a JSON error;
    an Ollama without the endpoint answers with a plain "404 page not found"."""

    try:
        message = response.json().get("error", "")
    except (ValueError, AttributeError):
        message = ""
    if isinstance(message, str) and "model" in message and "not found" in message:
        return EmbeddingUnsupported(EMBED_MODEL_MISSING, "embedding_model_missing")
    return EmbeddingUnsupported(EMBED_ENDPOINT_UNSUPPORTED, "embedding_unsupported")


def parse_model_digest(body: object, model: str = EMBEDDING_MODEL) -> str | None:
    """The digest of exactly `model` in an /api/tags answer, as
    `sha256:<64 hex>`, or None when it cannot be told for certain: the model
    is not listed, is listed with different digests, or the digest is not a
    lowercase SHA-256. A name without a tag means `:latest`, as in Ollama."""

    wanted = model if ":" in model else f"{model}:latest"
    models = body.get("models") if isinstance(body, dict) else None
    if not isinstance(models, list):
        return None
    digests = set()
    for entry in models:
        if not isinstance(entry, dict):
            continue
        if wanted not in (entry.get("name"), entry.get("model")):
            continue
        digest = entry.get("digest")
        match = _DIGEST.fullmatch(digest) if isinstance(digest, str) else None
        if match is None:
            return None
        digests.add(match.group(1))
    if len(digests) != 1:
        return None
    return f"sha256:{digests.pop()}"


async def model_digest(timeout: float = 2.0, transport: httpx.AsyncBaseTransport | None = None) -> str | None:
    """The installed embedding model's verified digest, or None (unknown).
    Bounded in total time; any failure is "unknown", never an error."""

    try:
        async with asyncio.timeout(timeout):
            async with httpx.AsyncClient(timeout=timeout, transport=transport) as client:
                response = await client.get(OLLAMA_TAGS_URL)
                if response.status_code != 200:
                    return None
                return parse_model_digest(response.json())
    except (TimeoutError, httpx.HTTPError, ValueError):
        return None


async def create_embedding(text: str) -> list[float]:
    """The older single-text endpoint. Not used by Ask since V0.6.2 M2a-3
    (see embed_query); kept for existing tests and tools."""
    try:
        async with httpx.AsyncClient(timeout=120) as client:
            response = await client.post(
                OLLAMA_EMBED_URL,
                json={
                    "model": EMBEDDING_MODEL,
                    "prompt": text,
                },
            )
        response.raise_for_status()
        return response.json()["embedding"]
    except (httpx.HTTPError, KeyError, ValueError) as failure:
        raise ProviderUnavailable(SEARCH_UNAVAILABLE) from failure


def _vectors(body: object, count: int) -> list[list[float]]:
    """Exactly `count` vectors of the index's dimension, or ValueError."""

    vectors = body.get("embeddings") if isinstance(body, dict) else None
    if not isinstance(vectors, list) or len(vectors) != count:
        raise ValueError("wrong number of embeddings")
    for vector in vectors:
        if (
            not isinstance(vector, list)
            or len(vector) != EMBEDDING_DIMENSIONS
            or not all(isinstance(value, (int, float)) and not isinstance(value, bool) for value in vector)
        ):
            raise ValueError("malformed embedding")
    return vectors


async def create_embeddings(
    texts: list[str],
    *,
    deadline: float,
    timeout: float,
    attempts: int,
    backoff: float = 0.5,
) -> list[list[float]]:
    """Embed one batch in one request. At most `attempts` tries; each try
    is cut off, in total wall-clock time (connecting, sending, and however
    slowly the answer arrives), at `timeout` seconds or at `deadline` (a
    `time.monotonic()` value), whichever is sooner, and no try or backoff
    starts past `deadline`. Raises EmbeddingDeadline when time runs out,
    EmbeddingUnsupported (not retried) for a 404, and ProviderUnavailable
    when the service fails every try."""

    failure: BaseException | None = None
    for attempt in range(max(1, attempts)):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise EmbeddingDeadline()
        limit = min(timeout, remaining)
        deadline_bound = remaining <= timeout
        try:
            async with asyncio.timeout(limit):
                async with httpx.AsyncClient(timeout=limit) as client:
                    response = await client.post(
                        OLLAMA_EMBED_BATCH_URL,
                        json={"model": EMBEDDING_MODEL, "input": texts},
                    )
                    if response.status_code == 404:
                        raise _unsupported(response)
                    response.raise_for_status()
                    return _vectors(response.json(), len(texts))
        except (TimeoutError, httpx.TimeoutException) as error:
            failure = error
            if deadline_bound or time.monotonic() >= deadline:
                raise EmbeddingDeadline() from error
        except (httpx.HTTPError, ValueError) as error:
            failure = error
        if attempt + 1 < attempts:
            if time.monotonic() + backoff >= deadline:
                break
            await asyncio.sleep(backoff)
    raise ProviderUnavailable(SEARCH_UNAVAILABLE) from failure


async def embed_query(
    text: str,
    *,
    timeout: float = QUERY_EMBED_TIMEOUT_SECONDS,
    attempts: int = QUERY_EMBED_ATTEMPTS,
) -> list[float]:
    """Embed a question exactly as document chunks are embedded (V0.6.2
    M2a-3): one input to /api/embed through create_embeddings, so the same
    model, unit-length vectors, and the same count and 768-dimension checks.
    Everything, tries and backoff included, ends `timeout` seconds after the
    call. Running out of time is the usual "search unavailable" (HTTP 503 in
    /chat); an outdated Ollama or a missing model keeps its own message.
    Cancellation propagates unchanged."""

    deadline = time.monotonic() + timeout
    try:
        vectors = await create_embeddings([text], deadline=deadline, timeout=timeout, attempts=attempts)
    except EmbeddingDeadline as error:
        raise ProviderUnavailable(SEARCH_UNAVAILABLE) from error
    return vectors[0]
