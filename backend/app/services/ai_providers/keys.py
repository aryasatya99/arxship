"""Cloud provider keys for one request only (F4-M1).

The desktop app keeps keys in the macOS keychain and adds a key as a header
to the loopback requests that chose that provider. The API reads it into a
context variable for that request and clears it afterwards. Keys are never
read from the environment or .env, never stored, and never logged.
"""

from contextvars import ContextVar

ANTHROPIC_KEY_HEADER = "x-arxship-anthropic-key"

anthropic_key: ContextVar[str | None] = ContextVar("anthropic_key", default=None)

CLAUDE_MODEL_HEADER = "x-arxship-claude-model"
CLAUDE_BUDGET_HEADER = "x-arxship-claude-budget"

# The model the request chose (validated against the price table).
claude_model: ContextVar[str | None] = ContextVar("claude_model", default=None)
# (per-request limit, what is left of the monthly limit), in USD, from the app.
claude_budget: ContextVar[tuple[float, float] | None] = ContextVar("claude_budget", default=None)
# What the last Claude call of this request cost, from its usage.
last_cost: ContextVar[float | None] = ContextVar("last_cost", default=None)

DEFAULT_BUDGET = (0.50, 10.0)


def parse_budget(value: str | None) -> tuple[float, float] | None:
    """"0.50;9.12" -> (0.50, 9.12); anything else -> None (the default applies)."""
    if not value:
        return None
    try:
        per_request, remaining = (float(part) for part in value.split(";", 1))
    except ValueError:
        return None
    if per_request < 0 or remaining < 0 or per_request > 100 or remaining > 10_000:
        return None
    return per_request, remaining
