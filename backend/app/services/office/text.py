"""Text a template holds: plain strings, no control characters, bounded."""

from __future__ import annotations

MAX_TEXT_CHARS = 4000


class SpecError(ValueError):
    """Why a spec is refused; safe to show and to give back to the model."""


def clean(value, what: str, *, required: bool = True, limit: int = MAX_TEXT_CHARS) -> str:
    if value is None and not required:
        return ""
    if not isinstance(value, str):
        raise SpecError(f"{what} must be a string")
    if len(value) > limit:
        raise SpecError(f"{what} is too long (at most {limit} characters)")
    # Tabs and newlines stay; other control characters (bells, escapes) go.
    text = "".join(ch for ch in value if ch in "\t\n" or ch >= " ").strip()
    if required and not text:
        raise SpecError(f"{what} must not be empty")
    return text


def text_list(value, what: str, limit: int) -> list[str]:
    if value is None:
        return []
    if not isinstance(value, list) or len(value) > limit:
        raise SpecError(f"{what} must be a list of at most {limit} items")
    return [item for item in (clean(entry, what) for entry in value) if item]
