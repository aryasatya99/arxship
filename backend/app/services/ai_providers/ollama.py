"""Ollama on this machine. The existing qwen3:4b path, unchanged."""

from __future__ import annotations

import httpx

from .base import CHAT, LOCAL, STRUCTURED, AIProvider, Availability

OLLAMA_URL = "http://localhost:11434"
OLLAMA_MODEL = "qwen3:4b"


class OllamaProvider(AIProvider):
    id = "ollama"
    name = "Ollama Local"
    capabilities = frozenset({CHAT, STRUCTURED, LOCAL})

    def model(self) -> str:
        return OLLAMA_MODEL

    def request_body(self, system: str, prompt: str, structured: bool, max_tokens: int = 256) -> dict:
        body = {"model": OLLAMA_MODEL, "system": system, "prompt": prompt, "stream": False}
        if structured:
            # The reasoning text is never used and was most of the latency.
            body.update({"think": False, "format": "json", "options": {"num_predict": max_tokens}})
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

    async def _complete(self, system: str, prompt: str, structured: bool, max_tokens: int) -> str:
        async with httpx.AsyncClient(timeout=120) as client:
            response = await client.post(
                f"{OLLAMA_URL}/api/generate",
                json=self.request_body(system, prompt, structured, max_tokens),
            )
            response.raise_for_status()
            return response.json().get("response", "")
