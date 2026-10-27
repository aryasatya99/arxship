"""Claude prices, USD per million tokens, from Anthropic's pricing page
(https://platform.claude.com/docs/en/about-claude/pricing), checked
2026-10-27. Input is the base input price, output the output price; neither
model has a long-context surcharge. Update both the table and the date
together, from that page."""

PRICES_CHECKED = "2026-10-27"
PRICES_SOURCE = "https://platform.claude.com/docs/en/about-claude/pricing"

# model -> (input $/MTok, output $/MTok)
PRICES: dict[str, tuple[float, float]] = {
    "claude-sonnet-5-5": (2.0, 10.0),
    "claude-opus-5-5": (4.0, 20.0),
}
DEFAULT_MODEL = "claude-sonnet-5-5"


def price(model: str) -> tuple[float, float]:
    return PRICES.get(model, PRICES[DEFAULT_MODEL])


def cost_usd(model: str, input_tokens: int, output_tokens: int) -> float:
    input_price, output_price = price(model)
    return round((input_tokens * input_price + output_tokens * output_price) / 1_000_000, 6)
