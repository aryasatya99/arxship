"""Provider-neutral AI interface for Ask ARXSHIP.

A provider turns a system policy and a user prompt into text. It never sees
the vault, a session, a host path, or another provider's credentials:
ARXSHIP builds the prompt (scoped, fenced retrieval) and validates anything
that comes back. Credentials are read here, server-side, and never returned.
"""

from __future__ import annotations

from abc import ABC, abstractmethod
from dataclasses import dataclass

CHAT = "chat"
STRUCTURED = "structured"
LOCAL = "local"


class ProviderError(Exception):
    """A provider failed. `str(error)` is safe to show; details are not kept."""


class ProviderUnavailable(ProviderError):
    pass


@dataclass(frozen=True)
class Availability:
    available: bool
    label: str


class AIProvider(ABC):
    id: str
    name: str
    capabilities: frozenset[str]

    @abstractmethod
    def model(self) -> str: ...

    @abstractmethod
    async def availability(self) -> Availability: ...

    @abstractmethod
    async def _complete(self, system: str, prompt: str, structured: bool, max_tokens: int) -> str: ...

    def unavailable_message(self) -> str:
        return f"{self.name} is unavailable."

    async def generate(self, system: str, prompt: str, *, max_tokens: int = 2048) -> str:
        return await self._run(system, prompt, structured=False, max_tokens=max_tokens)

    async def generate_structured(self, system: str, prompt: str, *, max_tokens: int = 512) -> str:
        """Ask for one JSON object. The caller validates it; nothing here trusts it."""
        if STRUCTURED not in self.capabilities:
            raise ProviderUnavailable(f"{self.name} cannot draft structured output.")
        return await self._run(system, prompt, structured=True, max_tokens=max_tokens)

    async def _run(self, system: str, prompt: str, structured: bool, max_tokens: int) -> str:
        status = await self.availability()
        if not status.available:
            raise ProviderUnavailable(f"{self.name} is {status.label.lower()}.")
        try:
            text = await self._complete(system, prompt, structured, max_tokens)
        except ProviderError:
            raise
        except Exception as failure:  # SDK or network error: never echo it.
            raise ProviderError(self.unavailable_message()) from failure
        if not isinstance(text, str) or not text.strip():
            raise ProviderError(f"{self.name} returned no answer.")
        return text
