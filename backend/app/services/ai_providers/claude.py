"""Claude through the official Anthropic SDK (`pip install anthropic`).

The key comes only from the current request (`keys.anthropic_key`, set from
the header the desktop app adds from the keychain); never from the
environment or .env. Not yet tested against the real API: tests use a fake
SDK (see docs/F4_CLAUDE.md).
"""

from __future__ import annotations

from . import pricing
from .base import CHAT, STRUCTURED, AIProvider, Availability, ProviderError
from .keys import DEFAULT_BUDGET, anthropic_key, claude_budget, claude_model, last_cost

DEFAULT_MODEL = pricing.DEFAULT_MODEL


class BudgetExceeded(ProviderError):
    """A request whose worst-case cost is over a spending limit: never sent."""


class ClaudeProvider(AIProvider):
    id = "claude"
    name = "Claude"
    capabilities = frozenset({CHAT, STRUCTURED})

    def model(self) -> str:
        chosen = claude_model.get()
        return chosen if chosen in pricing.PRICES else DEFAULT_MODEL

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
        model = self.model()
        max_tokens = max(max_tokens, 4096)
        messages = [{"role": "user", "content": prompt}]
        output_config: dict = {"effort": "low" if structured else "medium"}
        if schema is not None:
            output_config["format"] = {"type": "json_schema", "schema": schema}

        # The worst case (all input, every output token), plus what earlier
        # tries of this request spent, must fit the limits before anything is
        # sent. Counting tokens is free.
        per_request, remaining = claude_budget.get() or DEFAULT_BUDGET
        spent = last_cost.get() or 0.0
        counted = await client.beta.messages.count_tokens(model=model, system=system, messages=messages)
        worst = spent + pricing.cost_usd(model, counted.input_tokens, max_tokens)
        if worst > per_request:
            raise BudgetExceeded(
                f"This request could cost up to ${worst:.2f}, above your per-request limit of ${per_request:.2f}."
            )
        if worst > remaining:
            raise BudgetExceeded(
                f"This request could cost up to ${worst:.2f}, more than the ${remaining:.2f} left of your monthly limit."
            )

        response = await client.beta.messages.create(
            model=model,
            max_tokens=max_tokens,
            system=system,
            messages=messages,
            output_config=output_config,
            # On a safety decline the API retries on a suitable fallback model.
            betas=["server-side-fallback-2026-07-01"],
            fallbacks="default",
        )
        usage = getattr(response, "usage", None)
        if usage is not None:
            served = getattr(response, "model", model)
            last_cost.set(spent + pricing.cost_usd(served if served in pricing.PRICES else model,
                                                   usage.input_tokens, usage.output_tokens))
        if response.stop_reason == "refusal":
            raise ProviderError("Claude declined this request.")
        return "".join(block.text for block in response.content if block.type == "text")
