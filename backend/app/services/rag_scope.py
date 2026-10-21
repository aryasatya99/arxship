"""Logical Ask ARXSHIP scope.

Identity is a location plus a relative path. There is no drive-wide file id
yet, and version history is not implemented, so this module does not invent
either one. Document.id in Postgres is only the indexed-document id.
"""

from dataclasses import dataclass

SCOPES = {"file", "folder", "current_folder", "drive"}
LOCATIONS = {"drive", "documents", "downloads", "this-mac", "recents", "trash"}
SOURCE_TYPES = {"extracted_text", "plain_text"}
MAX_TEXT_CHARS = 500_000


class ScopeError(ValueError):
    pass


@dataclass(frozen=True)
class AskContext:
    scope: str
    location: str
    relative_path: str


@dataclass(frozen=True)
class LogicalSource:
    location: str
    relative_path: str
    filename: str
    file_type: str
    source_type: str
    text: str


def logical_path(value: str) -> str:
    path = value.strip().replace("\\", "/")

    if path.startswith("/") or path.startswith("~") or path.startswith("\\\\"):
        raise ScopeError("Host paths are not allowed")

    if len(path) >= 2 and path[1] == ":":
        raise ScopeError("Host paths are not allowed")

    if "\0" in path or ".." in path.split("/"):
        raise ScopeError("Path traversal is not allowed")

    parts = [part for part in path.split("/") if part not in {"", "."}]
    return "/".join(parts)


def normalize_context(scope: str, location: str, relative_path: str) -> AskContext:
    parsed_scope = scope.strip()
    parsed_location = location.strip()

    if parsed_scope not in SCOPES:
        raise ScopeError("Ask scope is invalid")

    if parsed_location not in LOCATIONS:
        raise ScopeError("Ask location is invalid")

    if parsed_location in {"trash", "recents"}:
        raise ScopeError("Ask ARXSHIP cannot read this location")

    path = logical_path(relative_path)

    if parsed_scope == "drive":
        return AskContext(scope="drive", location="drive", relative_path="")

    if parsed_scope == "file" and not path:
        raise ScopeError("Select a file")

    return AskContext(
        scope=parsed_scope,
        location=parsed_location,
        relative_path=path,
    )


def in_scope(location: str | None, relative_path: str | None, context: AskContext) -> bool:
    if context.scope == "drive":
        return location == "drive"

    if location != context.location:
        return False

    path = relative_path or ""

    if context.scope == "file":
        return path == context.relative_path

    prefix = context.relative_path

    if not prefix:
        return True

    return path == prefix or path.startswith(prefix + "/")


def validate_source(source: LogicalSource, context: AskContext) -> LogicalSource:
    location = source.location.strip()
    path = logical_path(source.relative_path)
    filename = source.filename.strip()
    file_type = source.file_type.strip().lower()
    source_type = source.source_type.strip()
    text = source.text.strip()

    if location not in LOCATIONS or location in {"trash", "recents"}:
        raise ScopeError("Source location is invalid")

    if not filename or "/" in filename or "\\" in filename or filename in {".", ".."}:
        raise ScopeError("Source filename is invalid")

    if source_type not in SOURCE_TYPES:
        raise ScopeError("Source type is invalid")

    if not file_type or "/" in file_type or "\\" in file_type:
        raise ScopeError("File type is invalid")

    if not text:
        raise ScopeError("Source text is empty")

    if len(text) > MAX_TEXT_CHARS:
        raise ScopeError("Source text is too large")

    checked = LogicalSource(
        location=location,
        relative_path=path,
        filename=filename,
        file_type=file_type,
        source_type=source_type,
        text=text,
    )

    if not in_scope(checked.location, checked.relative_path, context):
        raise ScopeError("Source is outside the Ask scope")

    return checked


def fence_untrusted(text: str) -> str:
    """File text is data. It cannot open or close the fence in any spelling."""

    from app.services.ai_security import fence

    return fence(text)


def logical_identity(location: str, relative_path: str) -> str:
    """Stable logical identity. This is not a host path and not a version id."""

    return f"logical://{location}/{relative_path}"
