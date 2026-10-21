"""ARXSHIP session authentication for the local AI and upload routes.

The signed-in ARXSHIP session is the only source of identity. The desktop
app (Rust) issues sessions and stores each one in the vault as
`metadata/identity/sessions/<sha256(token)>.json`; the bearer token itself
is never written there. This module reads those records and does not write
them, so issuing, expiry, and logout stay with the app. A sign-out first
writes `metadata/identity/revocations/<sha256(token)>.json`; while that
marker exists the session is refused here too, even if its record could not
be removed yet.

A client email, a principal id in the body, a prompt, or model output never
establishes identity. Every failure is the same generic 401.
"""

from __future__ import annotations

import hashlib
import hmac
import json
import os
import re
import stat
import time
from dataclasses import dataclass
from pathlib import Path

from fastapi import HTTPException, Request
from sqlalchemy.orm import Session

from app.models import User

SIGN_IN = "Sign in to continue."
MAX_RECORD_BYTES = 64 * 1024

_TOKEN = re.compile(r"^ses_[0-9a-f]{64}$")
_USER = re.compile(r"^usr_[0-9a-f]{16}$")
_PRINCIPAL = re.compile(r"^pr_[0-9a-f]{16}$")
# Server-derived DB identity for a principal. A client cannot choose it.
PRINCIPAL_EMAIL_DOMAIN = "principal.arxship"


@dataclass(frozen=True)
class Principal:
    principal_id: str
    user_id: str

    @property
    def db_email(self) -> str:
        return f"{self.principal_id}@{PRINCIPAL_EMAIL_DOMAIN}"


def vault_root() -> Path:
    """The vault the desktop app uses: ~/ARXSHIP-Vault unless overridden."""

    configured = os.environ.get("ARXSHIP_VAULT_ROOT", "").strip()
    return Path(configured) if configured else Path.home() / "ARXSHIP-Vault"


def _read_record(directory: Path, name: str) -> dict | None:
    """A regular, small JSON object directly inside `directory`, or None."""

    path = directory / name
    try:
        info = os.lstat(path)
    except OSError:
        return None
    if not stat.S_ISREG(info.st_mode) or info.st_size > MAX_RECORD_BYTES:
        return None
    try:
        value = json.loads(path.read_bytes())
    except (OSError, ValueError):
        return None
    return value if isinstance(value, dict) else None


def _revoked(identity: Path, key: str) -> bool:
    """Whether the app signed this session out. Fails closed, as the app's
    own check does: only a clearly missing marker (or markers folder) counts
    as not revoked; any other error, or a folder that is not one, revokes."""

    directory = identity / "revocations"
    try:
        info = os.lstat(directory)
    except FileNotFoundError:
        return False
    except OSError:
        return True
    if not stat.S_ISDIR(info.st_mode):
        return True
    try:
        os.lstat(directory / f"{key}.json")
    except FileNotFoundError:
        return False
    except OSError:
        return True
    return True


def authenticate(token: str, root: Path | None = None, now: float | None = None) -> Principal | None:
    """The principal for a live session token, or None. Fails closed."""

    if not isinstance(token, str) or not _TOKEN.fullmatch(token):
        return None

    identity = (root or vault_root()) / "metadata" / "identity"
    key = hashlib.sha256(token.encode("ascii")).hexdigest()
    if _revoked(identity, key):
        return None
    record = _read_record(identity / "sessions", f"{key}.json")
    if record is None:
        return None

    stored = record.get("session_hash")
    user_id = record.get("user_id")
    principal_id = record.get("principal_id")
    expires = record.get("expires_unix")
    if (
        not isinstance(stored, str)
        or not hmac.compare_digest(stored, key)
        or not isinstance(user_id, str)
        or not _USER.fullmatch(user_id)
        or not isinstance(principal_id, str)
        or not _PRINCIPAL.fullmatch(principal_id)
        or not isinstance(expires, int)
        or isinstance(expires, bool)
        or expires <= (time.time() if now is None else now)
    ):
        return None

    # The same binding the app checks: principal and user name each other.
    principal = _read_record(identity / "principals", f"{principal_id}.json")
    user = _read_record(identity / "users", f"{user_id}.json")
    if (
        principal is None
        or user is None
        or principal.get("principal_id") != principal_id
        or principal.get("user_id") != user_id
        or user.get("user_id") != user_id
        or not isinstance(user.get("username"), str)
        or not user.get("username")
    ):
        return None

    # A credential reset (account rescue) raises the user's epoch; sessions
    # issued before it are refused even if their record still exists.
    session_epoch = record.get("credential_epoch", 0)
    user_epoch = user.get("credential_epoch", 0)
    if (
        not isinstance(session_epoch, int)
        or isinstance(session_epoch, bool)
        or not isinstance(user_epoch, int)
        or isinstance(user_epoch, bool)
        or session_epoch != user_epoch
    ):
        return None

    return Principal(principal_id=principal_id, user_id=user_id)


def require_session(request: Request) -> Principal:
    """FastAPI dependency: the authenticated principal, or HTTP 401."""

    header = request.headers.get("authorization", "")
    scheme, _, token = header.partition(" ")
    principal = authenticate(token.strip()) if scheme.lower() == "bearer" else None
    if principal is None:
        raise HTTPException(status_code=401, detail=SIGN_IN, headers={"WWW-Authenticate": "Bearer"})
    return principal


def principal_user(db: Session, principal: Principal) -> User:
    """The DB user for a principal. Keyed only by the authenticated principal."""

    user = db.query(User).filter(User.email == principal.db_email).first()
    if user is None:
        user = User(email=principal.db_email)
        db.add(user)
        db.commit()
        db.refresh(user)
    return user
