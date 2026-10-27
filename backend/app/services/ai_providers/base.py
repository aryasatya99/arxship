"""Provider-neutral AI interface for Ask ARXSHIP.

A provider turns a system policy and a user prompt into text. It never sees
the vault, a session, a host path, or another provider's credentials:
ARXSHIP builds the prompt (scoped, fenced retrieval) and validates anything
that comes back. Credentials are read here, server-side, and never returned.
"""

from __future__ import annotations

from abc import ABC, abstractmethod
from collections.abc import Callable
from dataclasses import dataclass

CHAT = "chat"
STRUCTURED = "structured"
LOCAL = "local"

# Progress a provider may report while it answers (Ask streaming M3-lite):
# the model started writing its answer. Never any of its text.
WRITING = "writing"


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

    async def installed(self) -> bool:
        """Whether the provider's SDK is present (no credentials are checked)."""
        return True

    def unavailable_message(self) -> str:
        return f"{self.name} is unavailable."

    async def _complete_with_progress(
        self, system: str, prompt: str, max_tokens: int, on_phase: Callable[[str], None],
    ) -> str:
        """The whole answer, calling `on_phase(WRITING)` when the model
        starts writing it. Providers that cannot tell just answer."""
        return await self._complete(system, prompt, False, max_tokens)

    async def generate(
        self,
        system: str,
        prompt: str,
        *,
        max_tokens: int = 2048,
        on_phase: Callable[[str], None] | None = None,
    ) -> str:
        return await self._run(system, prompt, structured=False, max_tokens=max_tokens, on_phase=on_phase)

    async def generate_structured(
        self, system: str, prompt: str, *, max_tokens: int = 512, schema: dict | None = None,
    ) -> str:
        """Ask for one JSON object, shaped by `schema` (a JSON schema) when the
        provider can enforce one. The caller validates it; nothing here trusts it."""
        if STRUCTURED not in self.capabilities:
            raise ProviderUnavailable(f"{self.name} cannot draft structured output.")
        return await self._run(system, prompt, structured=True, max_tokens=max_tokens, schema=schema)

    async def _run(
        self,
        system: str,
        prompt: str,
        structured: bool,
        max_tokens: int,
        on_phase: Callable[[str], None] | None = None,
        schema: dict | None = None,
    ) -> str:
        status = await self.availability()
        if not status.available:
            raise ProviderUnavailable(f"{self.name} is {status.label.lower()}.")
        try:
            if schema is not None:
                text = await self._complete(system, prompt, structured, max_tokens, schema=schema)
            elif on_phase is None or structured:
                text = await self._complete(system, prompt, structured, max_tokens)
            else:
                text = await self._complete_with_progress(system, prompt, max_tokens, on_phase)
        except ProviderError:
            raise
        except Exception as failure:  # SDK or network error: never echo it.
            raise ProviderError(self.unavailable_message()) from failure
        if not isinstance(text, str) or not text.strip():
            raise ProviderError(f"{self.name} returned no answer.")
        return text
