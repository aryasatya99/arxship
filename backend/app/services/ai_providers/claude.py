"""Claude through the official Anthropic SDK (`pip install anthropic`)."""

from __future__ import annotations

from app.db.database import optional_env_setting

from .base import CHAT, STRUCTURED, AIProvider, Availability, ProviderError

DEFAULT_MODEL = "claude-opus-5-5"


class ClaudeProvider(AIProvider):
    id = "claude"
    name = "Claude"
    capabilities = frozenset({CHAT, STRUCTURED})

    def model(self) -> str:
        return optional_env_setting("ARXSHIP_CLAUDE_MODEL") or DEFAULT_MODEL

    async def availability(self) -> Availability:
        if not optional_env_setting("ANTHROPIC_API_KEY"):
            return Availability(False, "Not configured")
        try:
            import anthropic  # noqa: F401
        except ImportError:
            return Availability(False, "Not installed")
        return Availability(True, "Available")

    async def _complete(self, system: str, prompt: str, structured: bool, max_tokens: int) -> str:
        import anthropic

        client = anthropic.AsyncAnthropic(
            api_key=optional_env_setting("ANTHROPIC_API_KEY"),
            timeout=120.0,
            max_retries=1,
        )
        response = await client.beta.messages.create(
            model=self.model(),
            max_tokens=max(max_tokens, 4096),
            system=system,
            messages=[{"role": "user", "content": prompt}],
            # Drafts are short restatements; answers get a little more depth.
            output_config={"effort": "low" if structured else "medium"},
            # On a safety decline the API retries on a suitable fallback model.
            betas=["server-side-fallback-2026-07-01"],
            fallbacks="default",
        )
        if response.stop_reason == "refusal":
            raise ProviderError("Claude declined this request.")
        return "".join(block.text for block in response.content if block.type == "text")
