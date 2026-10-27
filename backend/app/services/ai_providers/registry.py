"""The provider registry. Ask ARXSHIP chooses by id; nothing else branches on provider."""

from __future__ import annotations

from app.services.rag_scope import ScopeError

from .base import AIProvider
from .chatgpt import ChatGPTProvider
from .claude import ClaudeProvider
from .gemini import GeminiProvider
from .ollama import OllamaProvider

DEFAULT_PROVIDER = "ollama"

_ORDER: tuple[AIProvider, ...] = (ClaudeProvider(), ChatGPTProvider(), GeminiProvider(), OllamaProvider())
PROVIDERS: dict[str, AIProvider] = {provider.id: provider for provider in _ORDER}


def get_provider(provider_id: str | None) -> AIProvider:
    chosen = (provider_id or DEFAULT_PROVIDER).strip()
    provider = PROVIDERS.get(chosen)
    if provider is None:
        raise ScopeError("AI provider is not available")
    return provider


async def provider_statuses() -> list[dict]:
    """Public status only: no keys, endpoints, or error text."""
    statuses = []
    for provider in _ORDER:
        status = await provider.availability()
        statuses.append(
            {
                "id": provider.id,
                "name": provider.name,
                "model": provider.model(),
                "available": status.available,
                "status": status.label,
                "installed": await provider.installed(),
                "capabilities": sorted(provider.capabilities),
                "default": provider.id == DEFAULT_PROVIDER,
            }
        )
    return statuses
