"""Claude through the official Anthropic SDK (`pip install anthropic`).

The key comes only from the current request (`keys.anthropic_key`, set from
the header the desktop app adds from the keychain); never from the
environment or .env. Not yet tested against the real API: tests use a fake
SDK (see docs/F4_CLAUDE.md).
"""

from __future__ import annotations

from .base import CHAT, STRUCTURED, AIProvider, Availability, ProviderError
from .keys import anthropic_key

DEFAULT_MODEL = "claude-sonnet-5-5"


class ClaudeProvider(AIProvider):
    id = "claude"
    name = "Claude"
    capabilities = frozenset({CHAT, STRUCTURED})

    def model(self) -> str:
        return DEFAULT_MODEL

    async def installed(self) -> bool:
        try:
            import anthropic  # noqa: F401
        except ImportError:
            return False
        return True

    async def availability(self) -> Availability:
        if not anthropic_key.get():
            return Availability(False, "Not configured")
        try:
            import anthropic  # noqa: F401
        except ImportError:
            return Availability(False, "Not installed")
        return Availability(True, "Available")

    async def _complete(
        self, system: str, prompt: str, structured: bool, max_tokens: int, schema: dict | None = None,
    ) -> str:
        import anthropic

        client = anthropic.AsyncAnthropic(api_key=anthropic_key.get(), timeout=120.0, max_retries=1)
        output_config: dict = {"effort": "low" if structured else "medium"}
        if schema is not None:
            output_config["format"] = {"type": "json_schema", "schema": schema}
        response = await client.beta.messages.create(
            model=self.model(),
            max_tokens=max(max_tokens, 4096),
            system=system,
            messages=[{"role": "user", "content": prompt}],
            output_config=output_config,
            # On a safety decline the API retries on a suitable fallback model.
            betas=["server-side-fallback-2026-07-01"],
            fallbacks="default",
        )
        if response.stop_reason == "refusal":
            raise ProviderError("Claude declined this request.")
        return "".join(block.text for block in response.content if block.type == "text")
