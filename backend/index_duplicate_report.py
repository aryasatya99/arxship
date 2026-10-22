"""Read-only duplicate report for the document index (V0.6.2 M2b-1).

Groups index rows by their exact logical identity (user_id, location,
relative_path) and classifies every row, without changing anything:

- legacy_null: location or relative_path is NULL (written before logical
  identities existed). Never grouped.
- malformed: the identity is not one the app writes today (unknown location,
  empty or non-normalized path, over the 1,024-character / 1,024-byte limit,
  or a file_path that is not logical://<location>/<path>).
- duplicate: one of several rows with the same exact identity.
- unique: the only row with its identity.
- unclassifiable: the rules could not place the row.

Overlays, reported next to the classes: servability conflicts (more than one
row of an identity carries an index fingerprint), chunk anomalies, and
near-duplicates (case or Unicode variants, and the documents/x versus
this-mac/Documents/x pair). Near-duplicates are information only: they are
distinct identities and are never merged or normalized.

What the output contains: counts, row ids, booleans, and path lengths. It
never contains paths, file names, document text, content hashes, model
digests, fingerprints, or user emails. Identities are referenced by an HMAC
with a random per-run key, stable within one run and not comparable across
runs.

Read-only by construction, not by observation: every statement is in
QUERIES and is a SELECT (or the SET TRANSACTION READ ONLY that starts the
transaction); the transaction is read only, so PostgreSQL itself refuses any
write; the role must not be a superuser; and the transaction is always rolled
back, never committed. The report records that the transaction was read only
and that no transaction id was ever assigned.

The snapshot identifier binds a report to the data it read. Any later step
must call verify_snapshot() and stop if it does not match. Limitation: it
covers the documents and document_chunks tables (ids, identities, hashes,
fingerprints, digests, chunk positions, chunk text checksums, missing
embeddings) and the database; it does not cover embedding values themselves
or other tables.

Run (only with explicit approval for the target database):
    python index_duplicate_report.py --confirm-read-only
"""

from __future__ import annotations

import argparse
import hashlib
import hmac
import json
import secrets
import sys
import unicodedata
from collections import defaultdict
from contextlib import contextmanager

from sqlalchemy import text

from app.services.document_service import MAX_PATH_BYTES, MAX_PATH_CHARS
from app.services.rag_scope import LOCATIONS, ScopeError, logical_identity, logical_path

# Every statement this tool can run. Nothing else is ever executed.
QUERIES = {
    "begin_read_only": "SET TRANSACTION READ ONLY",
    "read_only_state": "SELECT current_setting('transaction_read_only')",
    "role": "SELECT rolsuper FROM pg_roles WHERE rolname = current_user",
    "xid": "SELECT pg_current_xact_id_if_assigned()",
    "can_read_system_id": "SELECT has_function_privilege('pg_control_system()', 'EXECUTE')",
    "system_id": "SELECT system_identifier::text FROM pg_control_system()",
    "database": "SELECT oid::text FROM pg_database WHERE datname = current_database()",
    "documents": (
        "SELECT id, user_id, location, relative_path, file_path, content_hash, "
        "index_fingerprint, embedding_model_digest FROM documents ORDER BY id"
    ),
    "chunk_stats": (
        "SELECT document_id, count(*), count(*) FILTER (WHERE embedding IS NULL), "
        "count(DISTINCT chunk_index), min(chunk_index), max(chunk_index) "
        "FROM document_chunks GROUP BY document_id"
    ),
    "documents_snapshot": (
        # chr(1) marks NULL, so NULL and an empty string never look alike.
        "SELECT count(*), coalesce(max(id), 0), coalesce(md5(string_agg(concat_ws(chr(31), id, user_id, "
        "coalesce(location, chr(1)), coalesce(relative_path, chr(1)), file_path, coalesce(content_hash, chr(1)), "
        "coalesce(index_fingerprint, chr(1)), coalesce(embedding_model_digest, chr(1))), chr(30) ORDER BY id)), '') "
        "FROM documents"
    ),
    "chunks_snapshot": (
        "SELECT count(*), coalesce(max(id), 0), coalesce(md5(string_agg(concat_ws(chr(31), id, document_id, "
        "chunk_index, md5(content), (embedding IS NULL)::text), chr(30) ORDER BY id)), '') "
        "FROM document_chunks"
    ),
}


class ReportRefused(RuntimeError):
    """The report will not run: the connection is not provably read only."""


def _one(connection, name):
    return connection.execute(text(QUERIES[name])).scalar()


@contextmanager
def read_only(connection):
    """Start a read-only transaction on `connection`, prove it, and always
    roll it back. Refuses a superuser role and a transaction that is not
    read only."""

    connection.execute(text(QUERIES["begin_read_only"]))
    try:
        if _one(connection, "read_only_state") != "on":
            raise ReportRefused("The transaction is not read only.")
        if _one(connection, "role") is not False:
            raise ReportRefused("Run the report as the application role, not a superuser.")
        yield connection
    finally:
        connection.rollback()


def snapshot_identifier(connection) -> dict:
    """What the report read, as a comparable identifier (see module doc)."""

    system_id = _one(connection, "system_id") if _one(connection, "can_read_system_id") else None
    docs = connection.execute(text(QUERIES["documents_snapshot"])).one()
    chunks = connection.execute(text(QUERIES["chunks_snapshot"])).one()
    fields = {
        "system_identifier": system_id,
        "database_oid": _one(connection, "database"),
        "documents": {"count": docs[0], "max_id": docs[1], "checksum": docs[2]},
        "document_chunks": {"count": chunks[0], "max_id": chunks[1], "checksum": chunks[2]},
    }
    canonical = json.dumps(fields, sort_keys=True, separators=(",", ":"))
    return {"id": hashlib.sha256(canonical.encode()).hexdigest(), "fields": fields}


def verify_snapshot(connection, expected_id: str) -> bool:
    """True only if the data is still exactly what a report read. Any later
    action based on a report must call this first (read only) and stop on
    False."""

    with read_only(connection):
        return hmac.compare_digest(snapshot_identifier(connection)["id"], expected_id)


def _malformed_reasons(row) -> list[str]:
    location, path, file_path = row["location"], row["relative_path"], row["file_path"]
    reasons = []
    if location not in LOCATIONS:
        reasons.append("unknown_location")
    if path == "":
        reasons.append("empty_path")
    else:
        try:
            if logical_path(path) != path:
                reasons.append("not_normalized")
        except ScopeError:
            reasons.append("not_normalized")
    if len(path) > MAX_PATH_CHARS or len(path.encode("utf-8")) > MAX_PATH_BYTES:
        reasons.append("too_long")
    if file_path != logical_identity(location, path):
        reasons.append("file_path_mismatch")
    return reasons


def _variant_key(path: str) -> str:
    return unicodedata.normalize("NFC", path).casefold()


def build_report(connection, *, salt: bytes | None = None, classify=None) -> dict:
    """The report, read inside one read-only transaction on `connection`.
    `classify` (tests only) replaces the per-row malformed check."""

    salt = salt or secrets.token_bytes(32)
    classify = classify or _malformed_reasons

    def ref(*parts) -> str:
        message = "\0".join(str(part) for part in parts).encode("utf-8")
        return hmac.new(salt, message, hashlib.sha256).hexdigest()[:16]

    with read_only(connection) as db:
        snapshot = snapshot_identifier(db)
        columns = ("id", "user_id", "location", "relative_path", "file_path", "content_hash",
                   "index_fingerprint", "embedding_model_digest")
        rows = [dict(zip(columns, values, strict=True)) for values in db.execute(text(QUERIES["documents"])).all()]
        stats = {values[0]: values[1:] for values in db.execute(text(QUERIES["chunk_stats"])).all()}
        proof = {
            "transaction_read_only": _one(db, "read_only_state") == "on",
            "role_is_superuser": _one(db, "role"),
            "transaction_id_assigned": _one(db, "xid") is not None,
            "statements": "SELECT only (see QUERIES)",
            "ended_with": "ROLLBACK",
        }

    primary: dict[int, str] = {}
    malformed = []
    unclassifiable = []
    groups: dict[tuple, list[dict]] = defaultdict(list)
    legacy = []

    for row in rows:
        try:
            if row["location"] is None or row["relative_path"] is None:
                primary[row["id"]] = "legacy_null"
                legacy.append({
                    "id": row["id"],
                    "missing": [name for name in ("location", "relative_path") if row[name] is None],
                    "file_path_is_logical": isinstance(row["file_path"], str) and row["file_path"].startswith("logical://"),
                    "chunks": stats.get(row["id"], (0,))[0],
                })
                continue
            reasons = classify(row)
            groups[(row["user_id"], row["location"], row["relative_path"])].append(row)
            if reasons:
                primary[row["id"]] = "malformed"
                entry = {"id": row["id"], "reasons": reasons}
                if "too_long" in reasons:
                    entry["path_chars"] = len(row["relative_path"])
                    entry["path_bytes"] = len(row["relative_path"].encode("utf-8"))
                malformed.append(entry)
        except Exception:  # noqa: BLE001 - recorded, never fatal
            primary[row["id"]] = "unclassifiable"
            unclassifiable.append(row["id"])

    duplicates, conflicts = [], []
    for key, members in groups.items():
        if len(members) > 1:
            for member in members:
                primary.setdefault(member["id"], "duplicate")
        else:
            primary.setdefault(members[0]["id"], "unique")
        fingerprinted = [m for m in members if m["index_fingerprint"] is not None]
        if len(members) > 1:
            lowest = min(m["id"] for m in members)
            chunk_counts = [stats.get(m["id"], (0,))[0] for m in members]
            hashes = [m["content_hash"] for m in members]
            duplicates.append({
                "identity": ref(*key),
                "rows": [{
                    "id": m["id"],
                    "lowest_id": m["id"] == lowest,
                    "fingerprint_set": m["index_fingerprint"] is not None,
                    "digest_set": m["embedding_model_digest"] is not None,
                    "chunks": stats.get(m["id"], (0,))[0],
                    "malformed": primary[m["id"]] == "malformed",
                } for m in sorted(members, key=lambda m: m["id"])],
                "content_hashes_equal": len({h for h in hashes if h is not None}) <= 1 and None not in hashes,
                "content_hash_null": sum(h is None for h in hashes),
                "fingerprints_set": len(fingerprinted),
                "distinct_fingerprints": len({m["index_fingerprint"] for m in fingerprinted}),
                "digests_set": sum(m["embedding_model_digest"] is not None for m in members),
                "distinct_digests": len({m["embedding_model_digest"] for m in members if m["embedding_model_digest"]}),
                "chunk_counts_equal": len(set(chunk_counts)) == 1,
            })
        if len(fingerprinted) > 1:
            conflicts.append({"identity": ref(*key), "ids": sorted(m["id"] for m in fingerprinted)})

    anomalies = []
    for row in rows:
        count, null_embeddings, distinct, low, high = stats.get(row["id"], (0, 0, 0, None, None))
        found = []
        if count == 0:
            found.append("no_chunks")
        else:
            if null_embeddings:
                found.append("null_embeddings")
            if distinct != count:
                found.append("duplicate_chunk_index")
            if low != 0 or high != distinct - 1:
                found.append("chunk_index_gap")
        if found:
            anomalies.append({"id": row["id"], "anomalies": found, "class": primary.get(row["id"])})

    variants: dict[tuple, dict[str, list[int]]] = defaultdict(lambda: defaultdict(list))
    by_identity = {}
    for row in rows:
        if row["location"] is None or row["relative_path"] is None:
            continue
        variants[(row["user_id"], row["location"], _variant_key(row["relative_path"]))][row["relative_path"]].append(row["id"])
        by_identity.setdefault((row["user_id"], row["location"], row["relative_path"]), []).append(row["id"])
    near = []
    for key, spellings in variants.items():
        if len(spellings) > 1:
            near.append({"kind": "case_or_unicode_variant", "group": ref("variant", *key),
                         "ids": sorted(i for ids in spellings.values() for i in ids)})
    for (user_id, location, path), ids in by_identity.items():
        if location in ("documents", "downloads"):
            alias = (user_id, "this-mac", f"{location.capitalize()}/{path}")
            if alias in by_identity:
                near.append({"kind": f"{location}_alias", "group": ref("alias", user_id, location, path),
                             "ids": sorted(ids + by_identity[alias])})

    classes = defaultdict(int)
    for value in primary.values():
        classes[value] += 1
    return {
        "report": "arxship-index-duplicates",
        "version": 1,
        "snapshot": snapshot,
        "read_only_proof": proof,
        "summary": {
            "documents": len(rows),
            "classes": dict(sorted(classes.items())),
            "duplicate_groups": len(duplicates),
            "servability_conflicts": len(conflicts),
            "chunk_anomalies": len(anomalies),
            "near_duplicate_groups": len(near),
        },
        "duplicates": duplicates,
        "servability_conflicts": conflicts,
        "legacy_null": legacy,
        "malformed": malformed,
        "chunk_anomalies": anomalies,
        "near_duplicates_information_only": near,
        "unclassifiable": sorted(unclassifiable),
    }


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="Read-only duplicate report for the document index.")
    parser.add_argument("--confirm-read-only", action="store_true",
                        help="required: run the read-only report against DATABASE_URL")
    if not parser.parse_args(argv).confirm_read_only:
        parser.print_help()
        return 2
    from app.db.database import engine

    with engine.connect() as connection:
        report = build_report(connection)
    print(json.dumps(report, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
