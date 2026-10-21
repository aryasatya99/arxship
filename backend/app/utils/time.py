from datetime import datetime, timezone


def utcnow_naive() -> datetime:
    """The current UTC time without tzinfo, for the `timestamp without time
    zone` columns, which hold UTC. Same value as the deprecated naive-UTC
    call it replaces."""

    return datetime.now(timezone.utc).replace(tzinfo=None)
