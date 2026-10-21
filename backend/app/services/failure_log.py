"""Server-side log lines for requests that end in a 5xx.

The client only ever gets a fixed message. The server log gets why: the
exception types along the cause chain, a PostgreSQL SQLSTATE when there is
one, and where in ARXSHIP code it was raised. Exception messages are never
logged: SQL errors carry statement parameters (document text), HTTP errors
carry URLs, and provider errors may carry keys or tokens.
"""

from __future__ import annotations

import logging
import os
import traceback

logger = logging.getLogger("arxship.api")

_MAX_CHAIN = 5
_MAX_FRAMES = 4


def _chain(error: BaseException) -> list[BaseException]:
    chain: list[BaseException] = []
    current: BaseException | None = error
    while current is not None and current not in chain and len(chain) < _MAX_CHAIN:
        chain.append(current)
        current = current.__cause__ or current.__context__
    return chain


def describe(error: BaseException) -> str:
    """Types, SQLSTATE and code locations only; never a message."""

    chain = _chain(error)
    types = " <- ".join(type(item).__name__ for item in chain)
    states = [getattr(getattr(item, "orig", None), "sqlstate", None) or getattr(item, "sqlstate", None) for item in chain]
    sqlstate = next((state for state in states if isinstance(state, str)), None)
    root = chain[-1]
    frames = [
        f"{os.path.basename(frame.filename)}:{frame.lineno}:{frame.name}"
        for frame in traceback.extract_tb(root.__traceback__)
        if "/app/" in frame.filename.replace(os.sep, "/")
    ][-_MAX_FRAMES:]
    parts = [types]
    if sqlstate:
        parts.append(f"sqlstate={sqlstate}")
    if frames:
        parts.append("at " + " > ".join(frames))
    return " | ".join(parts)


def log_failure(route: str, status: int, error: BaseException) -> None:
    """One log line for a request that failed with `status`."""

    level = logging.WARNING if status == 503 else logging.ERROR
    logger.log(level, "%s failed with %d: %s", route, status, describe(error))
