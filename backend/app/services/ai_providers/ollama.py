"""Ollama on this machine (qwen3:4b). Its address and answer timeout can be
set with OLLAMA_BASE_URL and OLLAMA_TIMEOUT_SECONDS."""

from __future__ import annotations

import asyncio
import json
import math
from collections.abc import Callable

import httpx

from app.db.database import optional_env_setting

from .base import CHAT, LOCAL, STRUCTURED, WRITING, AIProvider, Availability, ProviderError

DEFAULT_OLLAMA_URL = "http://localhost:11434"
DEFAULT_TIMEOUT_SECONDS = 120.0
# The desktop app waits 300 s for a question in all (ask_stream.rs). Indexing may
# use its own hard deadline (120 s) and the question embedding 30 s first, so
# one answer may take at most 140 s: 290 s in all, still inside the proxy.
MAX_TIMEOUT_SECONDS = 140.0


def ollama_base_url() -> str:
    """OLLAMA_BASE_URL from the environment or .env, else the local default."""

    return optional_env_setting("OLLAMA_BASE_URL").rstrip("/") or DEFAULT_OLLAMA_URL


def ollama_timeout_seconds() -> float:
    """OLLAMA_TIMEOUT_SECONDS: a missing, malformed, or non-positive value
    keeps the default; a larger one is capped below the proxy's wait."""

    try:
        value = float(optional_env_setting("OLLAMA_TIMEOUT_SECONDS"))
    except ValueError:
        return DEFAULT_TIMEOUT_SECONDS
    if not math.isfinite(value) or value <= 0:
        return DEFAULT_TIMEOUT_SECONDS
    return min(value, MAX_TIMEOUT_SECONDS)


OLLAMA_URL = ollama_base_url()
OLLAMA_TIMEOUT = ollama_timeout_seconds()
OLLAMA_MODEL = "qwen3:4b"


class OllamaProvider(AIProvider):
    id = "ollama"
    name = "Ollama Local"
    capabilities = frozenset({CHAT, STRUCTURED, LOCAL})

    def model(self) -> str:
        return OLLAMA_MODEL

    def request_body(
        self, system: str, prompt: str, structured: bool, max_tokens: int = 256, schema: dict | None = None,
    ) -> dict:
        body = {"model": OLLAMA_MODEL, "system": system, "prompt": prompt, "stream": False}
        if structured:
            # The reasoning text is never used and was most of the latency.
            # With a JSON schema, Ollama constrains the output to its shape.
            body.update({"think": False, "format": schema or "json", "options": {"num_predict": max_tokens}})
        return body

    async def availability(self) -> Availability:
        try:
            async with httpx.AsyncClient(timeout=1.5) as client:
                response = await client.get(f"{OLLAMA_URL}/api/tags")
                response.raise_for_status()
                names = {item.get("name") for item in response.json().get("models", [])}
        except Exception:
            return Availability(False, "Unavailable")
        if OLLAMA_MODEL not in names:
            return Availability(False, "Model not installed")
        return Availability(True, "Available")

    async def _complete(
        self, system: str, prompt: str, structured: bool, max_tokens: int, schema: dict | None = None,
    ) -> str:
        async with httpx.AsyncClient(timeout=OLLAMA_TIMEOUT) as client:
            response = await client.post(
                f"{OLLAMA_URL}/api/generate",
                json=self.request_body(system, prompt, structured, max_tokens, schema),
            )
            response.raise_for_status()
            return response.json().get("response", "")

    async def _complete_with_progress(
        self, system: str, prompt: str, max_tokens: int, on_phase: Callable[[str], None],
    ) -> str:
        """The same request, streamed (Ask streaming M3-lite), only to tell
        thinking from writing: a chunk's `thinking` text is dropped unread,
        its `response` text is kept, and the answer is returned whole. The
        answer may take at most OLLAMA_TIMEOUT in all, as unstreamed.
        Leaving early (Stop) closes the connection, and Ollama stops."""

        body = {**self.request_body(system, prompt, False, max_tokens), "stream": True}
        parts: list[str] = []
        async with asyncio.timeout(OLLAMA_TIMEOUT):
            async with httpx.AsyncClient(timeout=OLLAMA_TIMEOUT) as client:
                async with client.stream("POST", f"{OLLAMA_URL}/api/generate", json=body) as response:
                    response.raise_for_status()
                    async for line in response.aiter_lines():
                        if not line.strip():
                            continue
                        chunk = json.loads(line)
                        if chunk.get("error"):
                            raise ProviderError(self.unavailable_message())
                        piece = chunk.get("response") or ""
                        if piece:
                            if not parts:
                                on_phase(WRITING)
                            parts.append(piece)
                        if chunk.get("done"):
                            break
        return "".join(parts)
