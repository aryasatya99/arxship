"""Ask index rows of accounts this vault no longer has, e.g. after a restore.

Offered, never automatic: Settings counts them first (dry run) and the user
confirms with those counts; a cleanup whose counts no longer match is
refused. Only `users` rows whose e-mail is a principal address
(pr_<16 hex>@principal.arxship) can be orphans, and only their documents
and document_chunks go with them. Any other user, conversations, and every
remote_* table are never touched.

The valid principals are this vault's principal records, read the way
authentication reads them. If the folder cannot be read, any record is not
a valid principal record, the list is empty, or it does not list the
caller, nothing is counted or deleted: an unreadable vault never makes
every account look orphaned.
"""

import os
import re
import stat
from pathlib import Path

from sqlalchemy import text
from sqlalchemy.orm import Session

from app.services.arxship_session import (
    PRINCIPAL_EMAIL_DOMAIN,
    Principal,
    _PRINCIPAL,
    _read_record,
    vault_root,
)

_PRINCIPAL_EMAIL = re.compile(rf"^(pr_[0-9a-f]{{16}})@{re.escape(PRINCIPAL_EMAIL_DOMAIN)}$")
# One vault on one Mac: far more principal records than this is not one.
MAX_PRINCIPALS = 10_000


class VaultUnreadable(Exception):
    """The vault's accounts could not all be read; nothing may be cleaned."""


class CountsChanged(Exception):
    """The index changed since the dry run; count again before cleaning."""


def vault_principals(root: Path | None = None) -> set[str]:
    directory = (root or vault_root()) / "metadata" / "identity" / "principals"
    try:
        info = os.lstat(directory)
    except OSError as failure:
        raise VaultUnreadable("The vault's accounts cannot be read.") from failure
    if not stat.S_ISDIR(info.st_mode):
        raise VaultUnreadable("The vault's accounts cannot be read.")
    principals: set[str] = set()
    try:
        entries = list(os.scandir(directory))
    except OSError as failure:
        raise VaultUnreadable("The vault's accounts cannot be read.") from failure
    if len(entries) > MAX_PRINCIPALS:
        raise VaultUnreadable("The vault lists too many accounts to check.")
    for entry in entries:
        name = entry.name
        principal_id = name[: -len(".json")] if name.endswith(".json") else ""
        record = _read_record(directory, name) if _PRINCIPAL.fullmatch(principal_id) else None
        if record is None or record.get("principal_id") != principal_id:
            raise VaultUnreadable("An account record in the vault is not readable.")
        principals.add(principal_id)
    if not principals:
        raise VaultUnreadable("The vault lists no accounts.")
    return principals


def _orphans(db: Session, valid: set[str], lock: bool = False) -> list[int]:
    """Ids of principal users not in `valid` and with no conversations."""

    rows = db.execute(
        text(
            "SELECT u.id, u.email FROM users u WHERE u.email LIKE :domain "
            "AND NOT EXISTS (SELECT 1 FROM conversations c WHERE c.user_id = u.id) "
            "ORDER BY u.id" + (" FOR UPDATE OF u" if lock else "")
        ),
        {"domain": f"%@{PRINCIPAL_EMAIL_DOMAIN}"},
    ).all()
    orphans = []
    for user_id, email in rows:
        match = _PRINCIPAL_EMAIL.fullmatch(email or "")
        if match and match.group(1) not in valid:
            orphans.append(user_id)
    return orphans


def _counts(db: Session, ids: list[int]) -> dict:
    if not ids:
        return {"users": 0, "documents": 0, "chunks": 0}
    documents, chunks = db.execute(
        text(
            "SELECT count(DISTINCT d.id), count(ch.id) FROM documents d "
            "LEFT JOIN document_chunks ch ON ch.document_id = d.id WHERE d.user_id = ANY(:ids)"
        ),
        {"ids": ids},
    ).one()
    return {"users": len(ids), "documents": int(documents), "chunks": int(chunks)}


def _valid_for(caller: Principal, root: Path | None) -> set[str]:
    valid = vault_principals(root)
    if caller.principal_id not in valid:
        raise VaultUnreadable("This account is not in the vault's account list.")
    return valid


def count_orphans(db: Session, caller: Principal, root: Path | None = None) -> dict:
    """The dry run: how many rows a cleanup would delete. Writes nothing."""

    valid = _valid_for(caller, root)
    return _counts(db, _orphans(db, valid))


def clean_orphans(db: Session, caller: Principal, expected: dict, root: Path | None = None) -> dict:
    """Delete exactly what the dry run counted, or nothing."""

    try:
        ids = _orphans(db, _valid_for(caller, root), lock=True)
        # Read the vault again with the rows locked: an account made since
        # the first read keeps its rows.
        ids = [user_id for user_id in ids if user_id in set(_orphans(db, _valid_for(caller, root)))]
        found = _counts(db, ids)
        if found != {key: expected.get(key) for key in ("users", "documents", "chunks")}:
            raise CountsChanged("The search index changed. Count again before cleaning up.")
        if ids:
            db.execute(
                text("DELETE FROM document_chunks WHERE document_id IN (SELECT id FROM documents WHERE user_id = ANY(:ids))"),
                {"ids": ids},
            )
            db.execute(text("DELETE FROM documents WHERE user_id = ANY(:ids)"), {"ids": ids})
            db.execute(text("DELETE FROM users WHERE id = ANY(:ids)"), {"ids": ids})
        db.commit()
        return found
    except Exception:
        db.rollback()
        raise
