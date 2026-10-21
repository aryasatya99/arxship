"""Remote ARXSHIP Drive service.

The desktop client reaches this service only through the HTTP API.
Ownership comes from the authenticated session. File bytes live in a
content-addressed blob directory and are never returned as a path.

Forks, workspaces, and merge stay on the local vault. This service is
the remote primary filesystem, not a distributed merge engine.
"""

from __future__ import annotations

import base64
import hashlib
import json
import re
import secrets
import time
from contextvars import ContextVar
from pathlib import Path

from argon2 import PasswordHasher
from argon2.exceptions import InvalidHashError, VerificationError, VerifyMismatchError
from sqlalchemy import or_
from sqlalchemy.exc import IntegrityError
from sqlalchemy.orm import Session

from app.services.storage_provider import LOCAL_PROVIDER_ID, ProviderFailure, ProviderRegistry
from app.models.remote_drive import (
    RemoteAuditEvent,
    RemoteAuthAttempt,
    RemoteDrive,
    RemoteEntry,
    RemoteOperation,
    RemoteSession,
    RemoteSyncChange,
    RemoteUser,
    RemoteVersion,
)

HASHER = PasswordHasher()
DUMMY_HASH = HASHER.hash("arxship-dummy-verifier")

MAX_FILE_BYTES = 32 * 1024 * 1024
MAX_DRIVES = 32
SESSION_TTL_SECS = 12 * 60 * 60
AUTH_FAILURE_LIMIT = 8
AUTH_FAILURE_WINDOW_SECS = 5 * 60
AUTH_BACKOFF_SECS = 30
AUTH_FAILED = "Authentication failed"
SESSION_INVALID = "Session is not valid"
DRIVE_UNAVAILABLE = "Drive is not available"

_USERNAME = re.compile(r"^[a-z0-9][a-z0-9_-]{2,31}$")
_OPERATION = re.compile(r"^op_[0-9a-f]{32}$")
_DRIVE_ID = re.compile(r"^drv_[0-9a-f]{16}$")
_VERSION_ID = re.compile(r"^ver_[0-9a-f]{16}$")


def call(action):
    try:
        return action()
    except RemoteError:
        raise
    except Exception:
        raise RemoteError(500, "server_error", "Remote drive request failed")


class RemoteError(Exception):
    def __init__(self, status: int, code: str, message: str, conflict: dict | None = None):
        super().__init__(message)
        self.status = status
        self.code = code
        self.message = message
        self.conflict = conflict


def reject_untrusted_actor(actor: str | None) -> None:
    """The session user is the actor. A client-supplied agent is not authority."""
    if actor is None or actor == "" or actor == "user":
        return
    if actor == "agent":
        raise RemoteError(403, "unauthorized", "Agents cannot synchronize")
    raise RemoteError(400, "validation", "Actor is invalid")


class RequestLimiter:
    """In-process request cap. A full window clears the block; it does not lock the account out."""

    def __init__(self, limit: int = 120, window_secs: int = 60):
        self.limit = limit
        self.window_secs = window_secs
        self.events: dict[str, list[float]] = {}

    def allow(self, key: str, now: float | None = None) -> bool:
        moment = time.time() if now is None else now
        recent = [
            item
            for item in self.events.get(key, [])
            if moment - item < self.window_secs
        ]
        if len(recent) >= self.limit:
            self.events[key] = recent
            return False
        recent.append(moment)
        self.events[key] = recent
        return True


REQUEST_LIMITER = RequestLimiter()
REQUEST_ID: ContextVar[str] = ContextVar("arxship_request_id", default="")
DEFAULT_PAGE_LIMIT = 50
MAX_PAGE_LIMIT = 100
MAX_DIRECTORY_ITEMS = 1000
MAX_RANGE_BYTES = 1024 * 1024


def set_request_id(value: str):
    return REQUEST_ID.set(value)


def reset_request_id(token) -> None:
    REQUEST_ID.reset(token)


def current_request_id() -> str:
    return REQUEST_ID.get()


def logical_path(value: str) -> str:
    if not isinstance(value, str):
        raise RemoteError(400, "validation", "Path is invalid")

    if value == "":
        return ""

    if (
        len(value) > 1024
        or "\0" in value
        or "\\" in value
        or value.startswith("/")
        or value.startswith("~")
        or "%" in value
        or (len(value) >= 2 and value[1] == ":")
    ):
        raise RemoteError(400, "validation", "Path is invalid")

    parts = value.split("/")

    if any(part in {"", ".", ".."} for part in parts):
        raise RemoteError(400, "validation", "Path is invalid")

    return value


def _drive_name(value: str) -> str:
    if not isinstance(value, str):
        raise RemoteError(400, "validation", "Name is invalid")
    name = value.strip()
    if (
        not name
        or len(name) > 64
        or name in {".", ".."}
        or any(character in name for character in "/\\\0%")
    ):
        raise RemoteError(400, "validation", "Name is invalid")
    return name


_BYTE_RANGE = re.compile(r"^bytes=(\d+)-(\d+)$")


def parse_byte_range(header: str) -> tuple[int, int]:
    match = _BYTE_RANGE.fullmatch((header or "").strip())
    if not match:
        raise RemoteError(416, "validation", "Range is invalid")
    start = int(match.group(1))
    end = int(match.group(2))
    if start > 2**62 or end > 2**62:
        raise RemoteError(416, "validation", "Range is invalid")
    return start, end


def paginate(items: list, cursor: str, limit: int, key):
    if limit < 1 or limit > MAX_PAGE_LIMIT:
        raise RemoteError(400, "validation", "Page size is invalid")

    start = 0
    if cursor:
        try:
            padded = cursor + ("=" * (-len(cursor) % 4))
            marker = base64.urlsafe_b64decode(padded.encode()).decode("utf-8")
        except (ValueError, UnicodeError):
            raise RemoteError(400, "validation", "Page cursor is invalid")
        for index, item in enumerate(items):
            if key(item) == marker:
                start = index + 1
                break
        else:
            raise RemoteError(400, "validation", "Page cursor is invalid")

    page = items[start : start + limit]
    next_cursor = None
    if page and start + limit < len(items):
        next_cursor = base64.urlsafe_b64encode(key(page[-1]).encode()).decode().rstrip("=")
    return page, next_cursor


def item_name(value: str) -> str:
    if (
        not isinstance(value, str)
        or not value
        or len(value) > 255
        or value in {".", ".."}
        or "/" in value
        or "\\" in value
        or "\0" in value
        or "%" in value
    ):
        raise RemoteError(400, "validation", "Name is invalid")

    return value


def normalize_username(value: str) -> str:
    return value.strip().lower() if isinstance(value, str) else ""


def acceptable_password(value: str) -> bool:
    if not isinstance(value, str) or "\0" in value:
        return False
    size = len(value.encode("utf-8"))
    return 8 <= size <= 128


def _now() -> int:
    return int(time.time())


def _prefixed(prefix: str, nbytes: int) -> str:
    return prefix + secrets.token_hex(nbytes)


def _digest(payload: bytes) -> str:
    return hashlib.sha256(payload).hexdigest()


def _parent(path: str) -> str:
    if "/" not in path:
        return ""
    return path.rsplit("/", 1)[0]


def _name_of(path: str) -> str:
    return path.rsplit("/", 1)[-1]


def _join(parent: str, name: str) -> str:
    return name if parent == "" else f"{parent}/{name}"


class RemoteDriveService:
    def __init__(
        self,
        db: Session,
        blob_root: Path | None = None,
        providers: ProviderRegistry | None = None,
    ):
        self.db = db
        if providers is None:
            root = blob_root if blob_root is not None else Path("var/remote-blobs")
            providers = ProviderRegistry.local_only(root)
        elif blob_root is not None:
            providers = providers.with_local(blob_root)
        self.providers = providers

    def _objects(self, drive: RemoteDrive):
        provider = self.providers.get(drive.provider_id or LOCAL_PROVIDER_ID)
        if provider is None:
            raise RemoteError(500, "server_error", "Storage is unavailable")
        return provider

    def _put(self, drive: RemoteDrive, digest: str, data: bytes) -> None:
        try:
            self._objects(drive).put(digest, data)
        except ProviderFailure:
            self.db.rollback()
            raise RemoteError(500, "server_error", "Storage is unavailable")

    def _get(self, drive: RemoteDrive, digest: str) -> bytes:
        try:
            return self._objects(drive).get(digest)
        except ProviderFailure as failure:
            if failure.kind == "not_found":
                raise RemoteError(404, "not_found", "Item is not available")
            raise RemoteError(500, "server_error", "Storage is unavailable")

    def _get_range(self, drive: RemoteDrive, digest: str, start: int, end: int) -> bytes:
        try:
            return self._objects(drive).get_range(digest, start, end)
        except ProviderFailure as failure:
            if failure.kind == "not_found":
                raise RemoteError(404, "not_found", "Item is not available")
            if failure.kind == "configuration":
                raise RemoteError(416, "validation", "Range is invalid")
            raise RemoteError(500, "server_error", "Storage is unavailable")

    def audit(self, event: str, user_id: str, resource: str = "") -> None:
        self.db.add(
            RemoteAuditEvent(
                created_unix=_now(),
                event=event,
                user_id=user_id or "unknown",
                request_id=current_request_id(),
                resource=(resource or "")[:256],
            )
        )

    def register(self, username: str, password: str) -> dict:
        name = normalize_username(username)

        if not _USERNAME.fullmatch(name) or not acceptable_password(password):
            raise RemoteError(400, "validation", "Account is not available")

        if self.db.query(RemoteUser).count() >= 32:
            raise RemoteError(400, "validation", "Account is not available")

        user_id = _prefixed("usr_", 8)
        record = RemoteUser(
            user_id=user_id,
            username=name,
            password_hash=HASHER.hash(password),
            created_unix=_now(),
        )
        self.db.add(record)

        try:
            self.db.flush()
        except IntegrityError:
            self.db.rollback()
            raise RemoteError(400, "validation", "Account is not available")

        self.audit("account_created", user_id)
        self.db.commit()
        return {"user_id": user_id}

    def login(self, username: str, password: str) -> dict:
        name = normalize_username(username)
        now = _now()
        attempt = self._attempt(name, now)
        blocked = attempt.blocked_until_unix > now
        user = (
            self.db.query(RemoteUser).filter(RemoteUser.username == name).one_or_none()
            if _USERNAME.fullmatch(name)
            else None
        )
        password_hash = user.password_hash if user else DUMMY_HASH
        matched = _verify(password, password_hash) and acceptable_password(password)

        if blocked or user is None or not matched:
            if not blocked:
                attempt.failures += 1
                if attempt.failures == 1:
                    attempt.window_started_unix = now
                if attempt.failures >= AUTH_FAILURE_LIMIT:
                    attempt.blocked_until_unix = now + AUTH_BACKOFF_SECS
            self.audit("login_failure", user.user_id if user else "unknown")
            self.db.commit()
            raise RemoteError(401, "unauthenticated", AUTH_FAILED)

        attempt.failures = 0
        attempt.blocked_until_unix = 0
        session = RemoteSession(
            session_id=_prefixed("ses_", 32),
            user_id=user.user_id,
            expires_unix=now + SESSION_TTL_SECS,
            created_unix=now,
        )
        self.db.add(session)
        self.audit("login_success", user.user_id)
        self.db.commit()
        return {
            "session_id": session.session_id,
            "user_id": user.user_id,
            "expires_unix": session.expires_unix,
        }

    def logout(self, token: str) -> None:
        session = self._session(token)
        self.db.delete(session)
        self.audit("logout", session.user_id)
        self.db.commit()

    def session_user(self, token: str) -> RemoteUser:
        session = self._session(token)
        user = self.db.get(RemoteUser, session.user_id)
        if user is None or not user.password_hash.startswith("$argon2id$"):
            raise RemoteError(401, "unauthenticated", SESSION_INVALID)
        return user

    def create_drive(self, token: str, operation_id: str, name: str = "ARXSHIP Drive") -> dict:
        user = self.session_user(token)
        drive_name = _drive_name(name)
        digest = _digest(b"create-drive\n" + drive_name.encode())
        replay = self._replay(user.user_id, "", operation_id, digest)
        if replay is not None:
            return replay

        if (
            self.db.query(RemoteDrive)
            .filter(RemoteDrive.owner_user_id == user.user_id)
            .count()
            >= MAX_DRIVES
        ):
            raise RemoteError(400, "validation", "Too many drives")

        now = _now()
        drive = RemoteDrive(
            drive_id=_prefixed("drv_", 8),
            owner_user_id=user.user_id,
            name=drive_name,
            provider_id=self.providers.default_id,
            generation=_prefixed("gen_", 8),
            created_unix=now,
            updated_unix=now,
        )
        self.db.add(drive)
        self.audit("drive_created", user.user_id, drive.drive_id)
        payload = self._drive_view(drive)
        self._store_operation(operation_id, user.user_id, drive.drive_id, digest, payload)
        self.db.commit()
        return payload

    def list_drives(self, token: str) -> dict:
        user = self.session_user(token)
        drives = (
            self.db.query(RemoteDrive)
            .filter(RemoteDrive.owner_user_id == user.user_id)
            .order_by(RemoteDrive.drive_id)
            .all()
        )
        return {"drives": [self._drive_view(drive) for drive in drives]}

    def list_items(self, token: str, drive_id: str, path: str) -> dict:
        drive = self._owned_drive(token, drive_id)
        directory = logical_path(path)
        self._require_directory(drive, directory)
        items = [
            self._entry_view(entry)
            for entry in self._entries(drive.drive_id)
            if _parent(entry.logical_path) == directory
        ]
        items.sort(key=lambda item: (item["kind"] != "folder", item["name"]))
        if len(items) > MAX_DIRECTORY_ITEMS:
            raise RemoteError(400, "validation", "Directory is too large")
        return {"drive_id": drive.drive_id, "generation": drive.generation, "items": items}

    def stat_item(self, token: str, drive_id: str, path: str) -> dict:
        drive = self._owned_drive(token, drive_id)
        logical = logical_path(path)
        if logical == "":
            return {
                "drive_id": drive.drive_id,
                "generation": drive.generation,
                "file_id": None,
                "name": "",
                "relative_path": "",
                "kind": "folder",
                "size_bytes": 0,
                "version_id": None,
                "content_hash": None,
            }
        entry = self._entry(drive.drive_id, logical)
        view = self._entry_view(entry)
        view["drive_id"] = drive.drive_id
        view["generation"] = drive.generation
        return view

    def read_file(self, token: str, drive_id: str, path: str) -> dict:
        drive = self._owned_drive(token, drive_id)
        entry = self._file(drive.drive_id, logical_path(path))
        data = self._get(drive, entry.content_hash or "")
        return {
            "data": data,
            "generation": drive.generation,
            "version_id": entry.version_id,
            "content_hash": entry.content_hash,
            "size_bytes": entry.size_bytes,
        }

    def read_file_range(self, token: str, drive_id: str, path: str, start: int, end: int) -> dict:
        drive = self._owned_drive(token, drive_id)
        entry = self._file(drive.drive_id, logical_path(path))
        size = entry.size_bytes
        if (
            start < 0
            or end < start
            or size <= 0
            or end >= size
            or (end - start + 1) > MAX_RANGE_BYTES
        ):
            raise RemoteError(416, "validation", "Range is invalid")
        data = self._get_range(drive, entry.content_hash or "", start, end)
        return {
            "data": data,
            "start": start,
            "end": end,
            "size_bytes": size,
            "generation": drive.generation,
            "version_id": entry.version_id,
        }

    def write_file(
        self,
        token: str,
        drive_id: str,
        path: str,
        data: bytes,
        expected_generation: str,
        expected_version_id: str,
        operation_id: str,
    ) -> dict:
        if len(data) > MAX_FILE_BYTES:
            raise RemoteError(400, "validation", "File is too large")

        user = self.session_user(token)
        drive = self._owned_drive(token, drive_id)
        logical = logical_path(path)
        if logical == "":
            raise RemoteError(400, "validation", "Path is invalid")

        digest = _digest(
            logical.encode()
            + b"\n"
            + expected_generation.encode()
            + b"\n"
            + expected_version_id.encode()
            + b"\n"
            + data
        )
        replay = self._replay(user.user_id, drive.drive_id, operation_id, digest)
        if replay is not None:
            return replay

        existing = self._find(drive.drive_id, logical)
        self._expect_generation(
            drive, expected_generation, user.user_id, operation_id, existing, expected_version_id
        )
        parent = self._require_directory(drive, _parent(logical))
        content_hash = hashlib.sha256(data).hexdigest()

        if existing is not None and existing.kind != "file":
            raise self._conflict(
                drive,
                existing,
                expected_generation,
                expected_version_id,
                operation_id,
                user.user_id,
                "name_exists",
                "An item with this name already exists",
            )

        if existing is None:
            if expected_version_id:
                raise self._conflict(
                    drive, None, expected_generation, expected_version_id, operation_id, user.user_id, "stale_version"
                )
            if parent is None and _parent(logical) != "":
                raise RemoteError(404, "not_found", "Item is not available")
            entry = RemoteEntry(
                entry_id=_prefixed("fil_", 8),
                drive_id=drive.drive_id,
                kind="file",
                logical_path=logical,
                content_hash=content_hash,
                size_bytes=len(data),
                version_id=None,
                created_unix=_now(),
                updated_unix=_now(),
            )
            self.db.add(entry)
            version = self._add_version(drive, entry, content_hash, len(data), None)
            self._put(drive, content_hash, data)
            before = drive.generation
            self._rotate(drive)
            self._record_change(
                user.user_id, drive, before, operation_id, "file_created", entry, version.version_id, logical
            )
            self.audit("file_created", user.user_id, f"{drive.drive_id}:{logical}")
            payload = self._file_result(drive, entry, version, True)
            self._store_operation(operation_id, user.user_id, drive.drive_id, digest, payload)
            self.db.commit()
            return payload

        if existing.version_id != expected_version_id:
            raise self._conflict(
                drive, existing, expected_generation, expected_version_id, operation_id, user.user_id, "stale_version"
            )

        if existing.content_hash == content_hash:
            version = self.db.get(RemoteVersion, existing.version_id)
            payload = self._file_result(drive, existing, version, False)
            self._store_operation(operation_id, user.user_id, drive.drive_id, digest, payload)
            self.db.commit()
            return payload

        self._put(drive, content_hash, data)
        version = self._add_version(drive, existing, content_hash, len(data), None)
        existing.content_hash = content_hash
        existing.size_bytes = len(data)
        existing.updated_unix = _now()
        before = drive.generation
        self._rotate(drive)
        self._record_change(
            user.user_id, drive, before, operation_id, "file_modified", existing, version.version_id, logical
        )
        self.audit("file_modified", user.user_id, f"{drive.drive_id}:{logical}")
        payload = self._file_result(drive, existing, version, True)
        self._store_operation(operation_id, user.user_id, drive.drive_id, digest, payload)
        self.db.commit()
        return payload

    def create_folder(
        self,
        token: str,
        drive_id: str,
        path: str,
        expected_generation: str,
        operation_id: str,
    ) -> dict:
        user = self.session_user(token)
        drive = self._owned_drive(token, drive_id)
        logical = logical_path(path)
        if logical == "":
            raise RemoteError(400, "validation", "Path is invalid")

        digest = _digest(b"folder\n" + logical.encode() + b"\n" + expected_generation.encode())
        replay = self._replay(user.user_id, drive.drive_id, operation_id, digest)
        if replay is not None:
            return replay

        occupied = self._find(drive.drive_id, logical)
        self._expect_generation(
            drive, expected_generation, user.user_id, operation_id, occupied, ""
        )
        self._require_directory(drive, _parent(logical))
        if occupied is not None:
            raise RemoteError(409, "conflict", "An item with this name already exists")

        entry = RemoteEntry(
            entry_id=_prefixed("fld_", 8),
            drive_id=drive.drive_id,
            kind="folder",
            logical_path=logical,
            content_hash=None,
            size_bytes=0,
            version_id=None,
            created_unix=_now(),
            updated_unix=_now(),
        )
        self.db.add(entry)
        before = drive.generation
        self._rotate(drive)
        self._record_change(user.user_id, drive, before, operation_id, "folder_created", entry, None, logical)
        self.audit("folder_created", user.user_id, f"{drive.drive_id}:{logical}")
        payload = self._entry_view(entry)
        payload["drive_id"] = drive.drive_id
        payload["generation"] = drive.generation
        self._store_operation(operation_id, user.user_id, drive.drive_id, digest, payload)
        self.db.commit()
        return payload

    def rename_item(
        self,
        token: str,
        drive_id: str,
        path: str,
        new_name: str,
        expected_generation: str,
        expected_version_id: str,
        operation_id: str,
    ) -> dict:
        user = self.session_user(token)
        drive = self._owned_drive(token, drive_id)
        logical = logical_path(path)
        name = item_name(new_name)
        digest = _digest(
            b"rename\n"
            + logical.encode()
            + b"\n"
            + name.encode()
            + b"\n"
            + expected_generation.encode()
            + b"\n"
            + expected_version_id.encode()
        )
        replay = self._replay(user.user_id, drive.drive_id, operation_id, digest)
        if replay is not None:
            return replay

        entry = self._find(drive.drive_id, logical)
        self._expect_generation(
            drive, expected_generation, user.user_id, operation_id, entry, expected_version_id
        )
        entry = self._entry(drive.drive_id, logical)
        self._expect_version(entry, expected_version_id, drive, user.user_id, operation_id, expected_generation)
        destination = _join(_parent(logical), name)
        if destination != logical and self._find(drive.drive_id, destination) is not None:
            raise RemoteError(409, "conflict", "An item with this name already exists")

        self._relocate(entry, destination)
        before = drive.generation
        self._rotate(drive)
        self._record_change(
            user.user_id, drive, before, operation_id, "renamed", entry, entry.version_id, destination
        )
        self.audit("file_renamed", user.user_id, f"{drive.drive_id}:{destination}")
        payload = self._entry_view(entry)
        payload["drive_id"] = drive.drive_id
        payload["generation"] = drive.generation
        self._store_operation(operation_id, user.user_id, drive.drive_id, digest, payload)
        self.db.commit()
        return payload

    def move_item(
        self,
        token: str,
        drive_id: str,
        path: str,
        destination_directory: str,
        expected_generation: str,
        expected_version_id: str,
        operation_id: str,
    ) -> dict:
        user = self.session_user(token)
        drive = self._owned_drive(token, drive_id)
        logical = logical_path(path)
        directory = logical_path(destination_directory)
        digest = _digest(
            b"move\n"
            + logical.encode()
            + b"\n"
            + directory.encode()
            + b"\n"
            + expected_generation.encode()
            + b"\n"
            + expected_version_id.encode()
        )
        replay = self._replay(user.user_id, drive.drive_id, operation_id, digest)
        if replay is not None:
            return replay

        entry = self._find(drive.drive_id, logical)
        self._expect_generation(
            drive, expected_generation, user.user_id, operation_id, entry, expected_version_id
        )
        entry = self._entry(drive.drive_id, logical)
        self._expect_version(entry, expected_version_id, drive, user.user_id, operation_id, expected_generation)
        self._require_directory(drive, directory)
        if directory == logical or directory.startswith(logical + "/"):
            raise RemoteError(400, "validation", "Path is invalid")

        destination = _join(directory, _name_of(logical))
        if destination != logical and self._find(drive.drive_id, destination) is not None:
            raise RemoteError(409, "conflict", "An item with this name already exists")

        self._relocate(entry, destination)
        before = drive.generation
        self._rotate(drive)
        self._record_change(
            user.user_id, drive, before, operation_id, "moved", entry, entry.version_id, destination
        )
        self.audit("file_moved", user.user_id, f"{drive.drive_id}:{destination}")
        payload = self._entry_view(entry)
        payload["drive_id"] = drive.drive_id
        payload["generation"] = drive.generation
        self._store_operation(operation_id, user.user_id, drive.drive_id, digest, payload)
        self.db.commit()
        return payload

    def delete_item(
        self,
        token: str,
        drive_id: str,
        path: str,
        expected_generation: str,
        expected_version_id: str,
        operation_id: str,
    ) -> dict:
        user = self.session_user(token)
        drive = self._owned_drive(token, drive_id)
        logical = logical_path(path)
        digest = _digest(
            b"delete\n"
            + logical.encode()
            + b"\n"
            + expected_generation.encode()
            + b"\n"
            + expected_version_id.encode()
        )
        replay = self._replay(user.user_id, drive.drive_id, operation_id, digest)
        if replay is not None:
            return replay

        entry = self._find(drive.drive_id, logical)
        self._expect_generation(
            drive, expected_generation, user.user_id, operation_id, entry, expected_version_id
        )
        entry = self._entry(drive.drive_id, logical)
        self._expect_version(entry, expected_version_id, drive, user.user_id, operation_id, expected_generation)
        if entry.kind == "folder":
            prefix = logical + "/"
            occupied = any(
                item.logical_path.startswith(prefix) for item in self._entries(drive.drive_id)
            )
            if occupied:
                raise RemoteError(400, "validation", "Folder is not empty")

        removed_id = entry.entry_id
        removed_kind = entry.kind
        removed_version = entry.version_id
        self.db.delete(entry)
        before = drive.generation
        self._rotate(drive)
        self._record_change(
            user.user_id,
            drive,
            before,
            operation_id,
            "deleted",
            None,
            removed_version,
            logical,
            removed_id,
            removed_kind,
        )
        self.audit("file_deleted", user.user_id, f"{drive.drive_id}:{logical}")
        payload = {
            "drive_id": drive.drive_id,
            "generation": drive.generation,
            "relative_path": logical,
            "deleted": True,
        }
        self._store_operation(operation_id, user.user_id, drive.drive_id, digest, payload)
        self.db.commit()
        return payload

    def list_versions(self, token: str, drive_id: str, path: str) -> dict:
        drive = self._owned_drive(token, drive_id)
        logical = logical_path(path)
        versions = (
            self.db.query(RemoteVersion)
            .filter(
                RemoteVersion.drive_id == drive.drive_id,
                RemoteVersion.logical_path == logical,
            )
            .order_by(RemoteVersion.created_unix, RemoteVersion.version_id)
            .all()
        )
        if len(versions) > MAX_DIRECTORY_ITEMS:
            raise RemoteError(400, "validation", "Directory is too large")
        return {
            "drive_id": drive.drive_id,
            "generation": drive.generation,
            "relative_path": logical,
            "versions": [self._version_view(version) for version in versions],
        }

    def read_version(self, token: str, drive_id: str, version_id: str) -> dict:
        drive = self._owned_drive(token, drive_id)
        if not _VERSION_ID.fullmatch(version_id or ""):
            raise RemoteError(400, "validation", "Version is invalid")

        version = (
            self.db.query(RemoteVersion)
            .filter(
                RemoteVersion.drive_id == drive.drive_id,
                RemoteVersion.version_id == version_id,
            )
            .one_or_none()
        )
        if version is None:
            raise RemoteError(404, "not_found", "Version is not available")

        return {
            "data": self._get(drive, version.content_hash),
            "generation": drive.generation,
            "version_id": version.version_id,
            "content_hash": version.content_hash,
            "relative_path": version.logical_path,
            "size_bytes": version.size_bytes,
        }

    def restore_version(
        self,
        token: str,
        drive_id: str,
        path: str,
        version_id: str,
        expected_generation: str,
        operation_id: str,
    ) -> dict:
        user = self.session_user(token)
        drive = self._owned_drive(token, drive_id)
        logical = logical_path(path)
        if not _VERSION_ID.fullmatch(version_id or ""):
            raise RemoteError(400, "validation", "Version is invalid")

        digest = _digest(
            b"restore\n" + logical.encode() + b"\n" + version_id.encode() + b"\n" + expected_generation.encode()
        )
        replay = self._replay(user.user_id, drive.drive_id, operation_id, digest)
        if replay is not None:
            return replay

        current = self._find(drive.drive_id, logical)
        self._expect_generation(
            drive, expected_generation, user.user_id, operation_id, current, version_id
        )
        source = (
            self.db.query(RemoteVersion)
            .filter(
                RemoteVersion.drive_id == drive.drive_id,
                RemoteVersion.version_id == version_id,
                RemoteVersion.logical_path == logical,
            )
            .one_or_none()
        )
        if source is None:
            raise RemoteError(404, "not_found", "Version is not available")

        data = self._get(drive, source.content_hash)
        entry = self._find(drive.drive_id, logical)
        if entry is None:
            self._require_directory(drive, _parent(logical))
            entry = RemoteEntry(
                entry_id=source.file_id,
                drive_id=drive.drive_id,
                kind="file",
                logical_path=logical,
                content_hash=source.content_hash,
                size_bytes=len(data),
                version_id=None,
                created_unix=_now(),
                updated_unix=_now(),
            )
            self.db.add(entry)
        elif entry.kind != "file" or entry.entry_id != source.file_id:
            raise RemoteError(409, "conflict", "Drive revision has changed")

        version = self._add_version(drive, entry, source.content_hash, len(data), source.version_id)
        entry.content_hash = source.content_hash
        entry.size_bytes = len(data)
        entry.updated_unix = _now()
        before = drive.generation
        self._rotate(drive)
        self._record_change(
            user.user_id, drive, before, operation_id, "version_restored", entry, version.version_id, logical
        )
        self.audit("version_restored", user.user_id, f"{drive.drive_id}:{logical}")
        payload = self._file_result(drive, entry, version, True)
        self._store_operation(operation_id, user.user_id, drive.drive_id, digest, payload)
        self.db.commit()
        return payload

    def _attempt(self, username: str, now: int) -> RemoteAuthAttempt:
        key = _digest(username.encode())
        attempt = self.db.get(RemoteAuthAttempt, key)
        if attempt is None:
            attempt = RemoteAuthAttempt(
                username_hash=key,
                failures=0,
                window_started_unix=now,
                blocked_until_unix=0,
            )
            self.db.add(attempt)
        elif now - attempt.window_started_unix > AUTH_FAILURE_WINDOW_SECS:
            attempt.failures = 0
            attempt.window_started_unix = now
            attempt.blocked_until_unix = 0
        return attempt

    def _session(self, token: str) -> RemoteSession:
        if not isinstance(token, str) or not re.fullmatch(r"ses_[0-9a-f]{64}", token):
            raise RemoteError(401, "unauthenticated", SESSION_INVALID)

        session = self.db.get(RemoteSession, token)
        if session is None:
            raise RemoteError(401, "unauthenticated", SESSION_INVALID)

        if session.expires_unix <= _now():
            user_id = session.user_id
            self.db.delete(session)
            self.audit("session_expired", user_id)
            self.db.commit()
            raise RemoteError(401, "unauthenticated", SESSION_INVALID)

        return session

    def _owned_drive(self, token: str, drive_id: str) -> RemoteDrive:
        user = self.session_user(token)
        if not _DRIVE_ID.fullmatch(drive_id or ""):
            raise RemoteError(400, "validation", "Drive is invalid")

        drive = self.db.get(RemoteDrive, drive_id)
        if drive is None or drive.owner_user_id != user.user_id:
            raise RemoteError(403, "unauthorized", DRIVE_UNAVAILABLE)

        return drive

    def _entries(self, drive_id: str) -> list[RemoteEntry]:
        return self.db.query(RemoteEntry).filter(RemoteEntry.drive_id == drive_id).all()

    def _find(self, drive_id: str, path: str) -> RemoteEntry | None:
        return (
            self.db.query(RemoteEntry)
            .filter(RemoteEntry.drive_id == drive_id, RemoteEntry.logical_path == path)
            .one_or_none()
        )

    def _entry(self, drive_id: str, path: str) -> RemoteEntry:
        if path == "":
            raise RemoteError(400, "validation", "Path is invalid")
        entry = self._find(drive_id, path)
        if entry is None:
            raise RemoteError(404, "not_found", "Item is not available")
        return entry

    def _file(self, drive_id: str, path: str) -> RemoteEntry:
        entry = self._entry(drive_id, path)
        if entry.kind != "file":
            raise RemoteError(400, "validation", "Item is not a file")
        return entry

    def _require_directory(self, drive: RemoteDrive, path: str) -> RemoteEntry | None:
        if path == "":
            return None
        entry = self._find(drive.drive_id, path)
        if entry is None:
            raise RemoteError(404, "not_found", "Item is not available")
        if entry.kind != "folder":
            raise RemoteError(400, "validation", "Item is not a folder")
        return entry

    def list_changes(
        self,
        token: str,
        drive_id: str,
        cursor: str,
        limit: int,
        path: str | None,
    ) -> dict:
        drive = self._owned_drive(token, drive_id)
        logical = None
        if path:
            logical = logical_path(path)
            if logical == "":
                raise RemoteError(400, "validation", "Path is invalid")

        after = 0
        if cursor:
            try:
                padded = cursor + ("=" * (-len(cursor) % 4))
                marker = base64.urlsafe_b64decode(padded.encode()).decode("utf-8")
                if not marker.isdigit():
                    raise ValueError
                after = int(marker)
            except (ValueError, UnicodeError):
                raise RemoteError(400, "validation", "Page cursor is invalid")

        query = self.db.query(RemoteSyncChange).filter(
            RemoteSyncChange.drive_id == drive.drive_id,
            RemoteSyncChange.id > after,
        )
        if logical:
            query = query.filter(
                or_(
                    RemoteSyncChange.logical_path == logical,
                    RemoteSyncChange.logical_path.startswith(logical + "/"),
                )
            )
        rows = query.order_by(RemoteSyncChange.id).limit(limit + 1).all()
        page = rows[:limit]
        next_cursor = None
        if len(rows) > limit and page:
            next_cursor = base64.urlsafe_b64encode(str(page[-1].id).encode()).decode().rstrip("=")
        return {
            "drive_id": drive.drive_id,
            "generation": drive.generation,
            "changes": [self._change_view(row) for row in page],
            "next_cursor": next_cursor,
        }

    def _expect_generation(
        self,
        drive: RemoteDrive,
        expected: str,
        user_id: str,
        operation_id: str,
        entry: RemoteEntry | None,
        requested_version: str,
    ) -> None:
        if not expected or expected != drive.generation:
            raise self._conflict(
                drive, entry, expected, requested_version, operation_id, user_id, "stale_generation"
            )

    def _expect_version(
        self,
        entry: RemoteEntry,
        expected: str,
        drive: RemoteDrive,
        user_id: str,
        operation_id: str,
        requested_generation: str,
    ) -> None:
        if entry.kind == "file" and entry.version_id != expected:
            raise self._conflict(
                drive, entry, requested_generation, expected, operation_id, user_id, "stale_version"
            )
        if entry.kind == "folder" and expected:
            raise RemoteError(400, "validation", "Version is invalid")

    def _conflict(
        self,
        drive: RemoteDrive,
        entry: RemoteEntry | None,
        requested_generation: str,
        requested_version: str,
        operation_id: str,
        user_id: str,
        reason: str,
        message: str = "Drive revision has changed",
    ) -> RemoteError:
        return RemoteError(
            409,
            "conflict",
            message,
            {
                "drive_id": drive.drive_id,
                "file_id": entry.entry_id if entry is not None else None,
                "current_version": entry.version_id if entry is not None else None,
                "requested_version": requested_version or None,
                "current_generation": drive.generation,
                "requested_generation": requested_generation,
                "operation_id": operation_id,
                "actor": user_id,
                "reason": reason,
            },
        )

    def _record_change(
        self,
        user_id: str,
        drive: RemoteDrive,
        generation_before: str,
        operation_id: str,
        mutation: str,
        entry: RemoteEntry | None,
        version_id: str | None,
        logical: str,
        resource_id: str | None = None,
        resource_kind: str | None = None,
    ) -> None:
        self.db.add(
            RemoteSyncChange(
                drive_id=drive.drive_id,
                actor_user_id=user_id,
                actor_kind="user",
                operation_id=operation_id,
                mutation=mutation,
                resource_id=resource_id or (entry.entry_id if entry is not None else ""),
                resource_kind=resource_kind or (entry.kind if entry is not None else "file"),
                logical_path=logical,
                version_id=version_id,
                generation_before=generation_before,
                generation_after=drive.generation,
                created_unix=_now(),
                request_id=current_request_id(),
            )
        )

    def _change_view(self, row: RemoteSyncChange) -> dict:
        return {
            "file_id": row.resource_id or None,
            "relative_path": row.logical_path,
            "kind": row.resource_kind,
            "mutation": row.mutation,
            "version_id": row.version_id,
            "operation_id": row.operation_id,
            "actor": row.actor_user_id,
            "actor_kind": row.actor_kind,
            "generation_before": row.generation_before,
            "generation_after": row.generation_after,
            "created_unix": row.created_unix,
        }

    def _rotate(self, drive: RemoteDrive) -> None:
        drive.generation = _prefixed("gen_", 8)
        drive.updated_unix = _now()

    def _add_version(
        self,
        drive: RemoteDrive,
        entry: RemoteEntry,
        content_hash: str,
        size_bytes: int,
        restored_from: str | None,
    ) -> RemoteVersion:
        version = RemoteVersion(
            version_id=_prefixed("ver_", 8),
            drive_id=drive.drive_id,
            file_id=entry.entry_id,
            logical_path=entry.logical_path,
            content_hash=content_hash,
            size_bytes=size_bytes,
            created_unix=_now(),
            restored_from=restored_from,
        )
        self.db.add(version)
        self.db.flush()
        entry.version_id = version.version_id
        return version

    def _relocate(self, entry: RemoteEntry, destination: str) -> None:
        old = entry.logical_path
        if old == destination:
            return

        moved = [entry]
        if entry.kind == "folder":
            prefix = old + "/"
            moved.extend(
                item
                for item in self._entries(entry.drive_id)
                if item.logical_path.startswith(prefix)
            )

        for item in moved:
            suffix = item.logical_path[len(old) :]
            item.logical_path = destination + suffix
            item.updated_unix = _now()
            if item.kind == "file":
                (
                    self.db.query(RemoteVersion)
                    .filter(RemoteVersion.file_id == item.entry_id)
                    .update({RemoteVersion.logical_path: item.logical_path})
                )

    def _replay(self, user_id: str, drive_id: str, operation_id: str, digest: str) -> dict | None:
        if not _OPERATION.fullmatch(operation_id or ""):
            raise RemoteError(400, "validation", "Operation is invalid")

        existing = self.db.get(RemoteOperation, operation_id)
        if existing is None:
            return None

        if existing.user_id != user_id or existing.body_hash != digest:
            raise RemoteError(409, "conflict", "Operation id was already used")

        if drive_id and existing.drive_id != drive_id:
            raise RemoteError(409, "conflict", "Operation id was already used")

        return json.loads(existing.response_json)

    def _store_operation(
        self,
        operation_id: str,
        user_id: str,
        drive_id: str,
        digest: str,
        payload: dict,
    ) -> None:
        self.db.add(
            RemoteOperation(
                operation_id=operation_id,
                user_id=user_id,
                drive_id=drive_id,
                body_hash=digest,
                status_code=200,
                response_json=json.dumps(payload, sort_keys=True),
                created_unix=_now(),
            )
        )

    def _drive_view(self, drive: RemoteDrive) -> dict:
        return {
            "drive_id": drive.drive_id,
            "name": drive.name,
            "owner_id": drive.owner_user_id,
            "generation": drive.generation,
            "created_at": drive.created_unix,
            "updated_at": drive.updated_unix,
        }

    def _entry_view(self, entry: RemoteEntry) -> dict:
        return {
            "file_id": entry.entry_id,
            "name": _name_of(entry.logical_path),
            "relative_path": entry.logical_path,
            "kind": entry.kind,
            "size_bytes": entry.size_bytes,
            "version_id": entry.version_id,
            "content_hash": entry.content_hash,
        }

    def _version_view(self, version: RemoteVersion) -> dict:
        return {
            "version_id": version.version_id,
            "content_hash": version.content_hash,
            "size_bytes": version.size_bytes,
            "created_unix": version.created_unix,
            "relative_path": version.logical_path,
        }

    def _file_result(
        self,
        drive: RemoteDrive,
        entry: RemoteEntry,
        version: RemoteVersion | None,
        created: bool,
    ) -> dict:
        return {
            "drive_id": drive.drive_id,
            "file_id": entry.entry_id,
            "generation": drive.generation,
            "relative_path": entry.logical_path,
            "version_id": version.version_id if version else entry.version_id,
            "content_hash": entry.content_hash,
            "size_bytes": entry.size_bytes,
            "created": created,
        }


def _verify(password: str, password_hash: str) -> bool:
    try:
        return HASHER.verify(password_hash, password)
    except (VerifyMismatchError, VerificationError, InvalidHashError):
        return False
