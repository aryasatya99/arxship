"""Cloud provider keys for one request only (F4-M1).

The desktop app keeps keys in the macOS keychain and adds a key as a header
to the loopback requests that chose that provider. The API reads it into a
context variable for that request and clears it afterwards. Keys are never
read from the environment or .env, never stored, and never logged.
"""

from contextvars import ContextVar

ANTHROPIC_KEY_HEADER = "x-arxship-anthropic-key"

anthropic_key: ContextVar[str | None] = ContextVar("anthropic_key", default=None)
