"""Phase 6.3: the API refuses a session the desktop app signed out.

A sign-out writes `metadata/identity/revocations/<sha256(token)>.json` first;
while it exists the session is refused even if its record survived. Scratch
vault only (never ~/ARXSHIP-Vault), no database, no network, no provider.
Run: .venv/bin/python test_session_revocation.py
"""

import test_guard as _guard  # first: refuses any database but the test one

import hashlib
import json
import os
import stat
from pathlib import Path
from unittest import mock

from fastapi import HTTPException
from starlette.requests import Request

from app.services import arxship_session
from app.services.arxship_session import SIGN_IN, authenticate, require_session, vault_root
from session_fixture import ScratchVault

VAULT = ScratchVault()
assert vault_root() == VAULT.root and VAULT.root != Path.home() / "ARXSHIP-Vault", "scratch vault only"
REVOCATIONS = VAULT.identity / "revocations"
checks = 0


def check(name, body):
    global checks
    body()
    checks += 1
    print(f"ok {name}")


def marker(token: str) -> Path:
    # The app's convention (identity.rs `session_key`): lowercase hex SHA-256
    # of the token's bytes, as the session record is named.
    return REVOCATIONS / f"{hashlib.sha256(token.encode()).hexdigest()}.json"


def revoke(token: str) -> None:
    REVOCATIONS.mkdir(exist_ok=True)
    marker(token).write_text(json.dumps({"session_hash": marker(token).stem, "revoked_unix": 1}))


def refused_with_401(token: str) -> None:
    request = Request({"type": "http", "headers": [(b"authorization", f"Bearer {token}".encode())]})
    try:
        require_session(request)
    except HTTPException as error:
        assert error.status_code == 401 and error.detail == SIGN_IN, error
        assert error.headers == {"WWW-Authenticate": "Bearer"}
        return
    raise AssertionError("revoked session was accepted")


ACCOUNT = VAULT.account("revocation-owner")
OTHER = VAULT.account("revocation-other")


def active_session_is_accepted():
    token = VAULT.session(ACCOUNT)
    assert not REVOCATIONS.exists()
    assert authenticate(token) is not None, "no markers folder"
    REVOCATIONS.mkdir(exist_ok=True)
    assert authenticate(token).user_id == ACCOUNT["user_id"], "empty markers folder"


def revoked_session_with_surviving_record_is_refused():
    # The Phase 6.3 reproduction: sign-out could not remove the record.
    token = VAULT.session(ACCOUNT)
    assert authenticate(token) is not None
    revoke(token)
    assert VAULT.record_path(token).exists(), "record survives"
    assert marker(token).name == VAULT.record_path(token).name, "marker named like the record"
    assert authenticate(token) is None
    refused_with_401(token)
    # The app finishes the sign-out later: record gone, then marker gone.
    VAULT.logout(token)
    marker(token).unlink()
    assert authenticate(token) is None, "a removed record stays refused"


def a_marker_affects_only_its_own_session():
    mine, theirs = VAULT.session(ACCOUNT), VAULT.session(OTHER)
    revoke(mine)
    assert authenticate(mine) is None
    assert authenticate(theirs).user_id == OTHER["user_id"]


def missing_marker_means_not_revoked_and_missing_record_still_refuses():
    token = VAULT.session(ACCOUNT)
    REVOCATIONS.mkdir(exist_ok=True)
    assert not marker(token).exists() and authenticate(token) is not None
    VAULT.logout(token)
    assert authenticate(token) is None, "no record, no marker"
    revoke(token)
    assert authenticate(token) is None, "no record, marker"


def unreadable_markers_folder_fails_closed():
    token = VAULT.session(ACCOUNT)
    REVOCATIONS.mkdir(exist_ok=True)
    os.chmod(REVOCATIONS, 0)
    try:
        assert authenticate(token) is None, "cannot tell whether it is revoked"
        refused_with_401(token)
    finally:
        os.chmod(REVOCATIONS, stat.S_IRWXU)
    assert authenticate(token) is not None, "readable again: accepted"


def unexpected_markers_folder_or_marker_fails_closed():
    token = VAULT.session(ACCOUNT)
    # The markers "folder" is a file, or a link (the app never makes one).
    REVOCATIONS.mkdir(exist_ok=True)
    moved = VAULT.identity / "revocations.saved"
    REVOCATIONS.rename(moved)
    try:
        REVOCATIONS.write_text("not a folder")
        assert authenticate(token) is None, "file"
        REVOCATIONS.unlink()
        REVOCATIONS.symlink_to(moved, target_is_directory=True)
        assert authenticate(token) is None, "link"
        REVOCATIONS.unlink()
    finally:
        moved.rename(REVOCATIONS)
    assert authenticate(token) is not None
    # Any entry at the marker's name revokes: a folder, a link, an empty file.
    marker(token).mkdir()
    assert authenticate(token) is None, "folder"
    marker(token).rmdir()
    for make in (lambda p: p.symlink_to("/nonexistent"), lambda p: p.write_bytes(b"")):
        make(marker(token))
        assert authenticate(token) is None, "link or empty file"
        marker(token).unlink()
    assert authenticate(token) is not None


def io_errors_on_the_marker_fail_closed():
    token = VAULT.session(ACCOUNT)
    REVOCATIONS.mkdir(exist_ok=True)
    real = os.lstat
    for error in (PermissionError(13, "denied"), OSError(5, "I/O error"), TimeoutError()):
        def failing(path, *args, **kwargs):
            if Path(path) == marker(token):
                raise error
            return real(path, *args, **kwargs)

        with mock.patch.object(arxship_session.os, "lstat", failing):
            assert authenticate(token) is None, repr(error)
    for error in (PermissionError(13, "denied"), OSError(5, "I/O error")):
        def failing_folder(path, *args, **kwargs):
            if Path(path) == REVOCATIONS:
                raise error
            return real(path, *args, **kwargs)

        with mock.patch.object(arxship_session.os, "lstat", failing_folder):
            assert authenticate(token) is None, repr(error)
    assert authenticate(token) is not None, "no error: accepted"


def existing_checks_are_unchanged():
    REVOCATIONS.mkdir(exist_ok=True)
    expired = VAULT.session(ACCOUNT, ttl=-1)
    assert authenticate(expired) is None, "expiry"
    token = VAULT.session(ACCOUNT)
    assert authenticate(token) is not None
    record = json.loads(VAULT.record_path(token).read_text())
    for field, value in (("principal_id", OTHER["principal_id"]), ("credential_epoch", 1)):
        VAULT.record_path(token).write_text(json.dumps({**record, field: value}))
        assert authenticate(token) is None, field
    VAULT.record_path(token).write_text(json.dumps(record))
    assert authenticate(token) is not None
    assert authenticate("ses_" + "A" * 64) is None and authenticate("") is None, "token format"


try:
    for body in (
        active_session_is_accepted,
        revoked_session_with_surviving_record_is_refused,
        a_marker_affects_only_its_own_session,
        missing_marker_means_not_revoked_and_missing_record_still_refuses,
        unreadable_markers_folder_fails_closed,
        unexpected_markers_folder_or_marker_fails_closed,
        io_errors_on_the_marker_fail_closed,
        existing_checks_are_unchanged,
    ):
        check(body.__name__, body)
finally:
    if REVOCATIONS.exists() and not REVOCATIONS.is_symlink():
        os.chmod(REVOCATIONS, stat.S_IRWXU)
    VAULT.close()

print(f"session revocation tests passed ({checks} checks)")
