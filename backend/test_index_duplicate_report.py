"""V0.6.2 M2b-1: the read-only duplicate report.

Static checks need no database. The rest uses the configured database (a
disposable one only) with synthetic rows for synthetic users, removed at the
end. The report itself never writes; only this test's fixture setup and
cleanup do.
Run: .venv/bin/python test_index_duplicate_report.py
"""

import test_guard as _guard  # first: refuses any database but the test one

import ast
import json
import os
import re
import secrets
import unicodedata

from sqlalchemy import create_engine, text
from sqlalchemy.exc import DBAPIError

import index_duplicate_report as report_tool
from app.db.database import engine
from app.services.rag_scope import logical_identity

SOURCE_PATH = report_tool.__file__
SOURCE = open(SOURCE_PATH, encoding="utf-8").read()
RUN = secrets.token_hex(4)
checks = 0


def check(name, body):
    global checks
    body()
    checks += 1
    print(f"ok {name}")


# ---- Static: the tool can only read ----

FORBIDDEN_SQL = re.compile(
    r"\b(INSERT|UPDATE|DELETE|MERGE|UPSERT|TRUNCATE|CREATE|ALTER|DROP|GRANT|REVOKE|COPY|CALL|DO|LOCK|"
    r"VACUUM|ANALYZE|REINDEX|CLUSTER|COMMENT|REFRESH|NOTIFY|LISTEN|PREPARE|EXECUTE|DISCARD|RESET|"
    r"nextval|setval|set_config|pg_advisory\w*|lo_\w+|dblink\w*|pg_terminate\w*|pg_cancel\w*|pg_reload\w*|"
    r"pg_rotate\w*|pg_switch\w*|pg_create\w*|pg_drop\w*|txid_current|pg_current_xact_id)\b(?!_if_assigned)",
    re.IGNORECASE,
)


def without_literals(sql):
    return re.sub(r"'[^']*'", "''", sql)


def every_statement_is_a_select():
    assert report_tool.QUERIES["begin_read_only"] == "SET TRANSACTION READ ONLY"
    for name, sql in report_tool.QUERIES.items():
        if name == "begin_read_only":
            continue
        body = without_literals(sql)
        assert re.match(r"^\s*SELECT\b", body, re.IGNORECASE), name
        found = FORBIDDEN_SQL.search(body)
        assert found is None, f"{name}: {found.group(0)}"
        assert ";" not in body, f"{name}: one statement only"


def no_other_way_to_run_sql_or_write():
    tree = ast.parse(SOURCE)
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and getattr(node.func, "id", None) == "text":
            argument = node.args[0]
            assert (isinstance(argument, ast.Subscript) and getattr(argument.value, "id", None) == "QUERIES"), (
                f"text() with something other than QUERIES[...] at line {node.lineno}")
        if isinstance(node, ast.Attribute) and node.attr in {
            "commit", "add", "add_all", "delete", "merge", "flush", "begin", "begin_nested", "exec_driver_sql",
            "executemany", "copy", "bulk_save_objects", "bulk_insert_mappings", "bulk_update_mappings",
        }:
            raise AssertionError(f".{node.attr} at line {node.lineno}")
    for name in ("SessionLocal", "Session(", "sessionmaker", "cursor("):
        assert name not in SOURCE, name
    executes = re.findall(r"\.execute\(([^)]*\))", SOURCE)
    assert executes and all(call.startswith("text(QUERIES[") for call in executes), executes


def forbidden_sql_is_detected():
    # The static check itself is not toothless.
    for bad in ("DELETE FROM documents", "SELECT 1; DROP TABLE documents", "SELECT setval('x', 1)",
                "SELECT * FROM documents FOR UPDATE", "SELECT pg_advisory_lock(1)", "COPY documents TO stdout"):
        body = without_literals(bad)
        assert FORBIDDEN_SQL.search(body) or ";" in body or not body.upper().startswith("SELECT"), bad


# ---- Fixtures (synthetic; the only writes, all by this test) ----

SECRET = f"SECRET{RUN}"
VEC = "[" + ",".join(["0.1"] * 768) + "]"
CREATED = {"users": [], "documents": []}


def make_user(label):
    with engine.begin() as c:
        uid = c.execute(text("INSERT INTO users (email, name, created_at) VALUES (:e, :n, now()) RETURNING id"),
                        {"e": f"{SECRET}-{label}@principal.arxship", "n": f"{SECRET}-{label}"}).scalar()
    CREATED["users"].append(uid)
    return uid


def make_document(uid, location, path, *, content_hash=None, fingerprint=None, digest=None, file_path=None,
                  chunks=(0,), null_embedding_at=None):
    content_hash = content_hash if content_hash is not None else secrets.token_hex(32)
    if file_path is None:
        file_path = logical_identity(location, path) if location is not None and path is not None else f"/Users/{SECRET}/legacy.pdf"
    with engine.begin() as c:
        did = c.execute(text(
            "INSERT INTO documents (user_id, filename, content_type, file_path, location, relative_path, file_type, "
            "source_type, content_hash, index_fingerprint, embedding_model_digest, created_at, indexed_at) "
            "VALUES (:u, :f, 'txt', :fp, :l, :p, 'txt', 'plain_text', :h, :x, :d, now(), now()) RETURNING id"),
            {"u": uid, "f": f"{SECRET}-file.txt", "fp": file_path, "l": location, "p": path, "h": content_hash,
             "x": fingerprint, "d": digest}).scalar()
        for index in chunks:
            c.execute(text("INSERT INTO document_chunks (document_id, chunk_index, content, embedding, created_at) "
                           "VALUES (:d, :i, :t, CAST(:v AS vector), now())"),
                      {"d": did, "i": index, "t": f"{SECRET} private chunk text {index}",
                       "v": None if index == null_embedding_at else VEC})
    CREATED["documents"].append(did)
    return did


def fixture():
    a, b = make_user("a"), make_user("b")
    fp1, fp2 = secrets.token_hex(32), secrets.token_hex(32)
    dg = "sha256:" + secrets.token_hex(32)
    same = secrets.token_hex(32)
    f = {}
    f["unique"] = make_document(a, "drive", f"{SECRET}/unique.txt", fingerprint=fp1, chunks=(0, 1))
    # Exact duplicates, different content hashes, no fingerprints (pre-M1 race).
    f["dupA"] = [make_document(a, "drive", f"{SECRET}/dupA.txt", chunks=(0,)),
                 make_document(a, "drive", f"{SECRET}/dupA.txt", chunks=(0, 1))]
    # Exact duplicates, same hash, only the lowest id fingerprinted (normal after M2a-2).
    f["dupB"] = [make_document(a, "drive", f"{SECRET}/dupB.txt", content_hash=same, fingerprint=fp1, digest=dg),
                 make_document(a, "drive", f"{SECRET}/dupB.txt", content_hash=same),
                 make_document(a, "drive", f"{SECRET}/dupB.txt", content_hash=same)]
    # Servability conflict: two fingerprinted rows for one identity.
    f["conflict"] = [make_document(a, "drive", f"{SECRET}/conflict.txt", fingerprint=fp1),
                     make_document(a, "drive", f"{SECRET}/conflict.txt", fingerprint=fp2)]
    # Same path, different user: not a duplicate.
    f["other_user"] = make_document(b, "drive", f"{SECRET}/dupA.txt", fingerprint=fp1)
    # Legacy NULL identities: one with a host path in file_path.
    f["legacy_host"] = make_document(a, None, None)
    f["legacy_logical"] = make_document(a, "drive", None, file_path=f"logical://drive/{SECRET}")
    # Malformed identities.
    f["bad_location"] = make_document(a, "Drive", f"{SECRET}/x.txt", file_path=f"logical://Drive/{SECRET}/x.txt")
    f["not_normalized"] = make_document(a, "drive", f"{SECRET}//a/./b.txt", file_path=f"logical://drive/{SECRET}//a/./b.txt")
    f["too_long"] = make_document(a, "drive", f"{SECRET}/" + "é" * 600)
    f["file_path_mismatch"] = make_document(a, "drive", f"{SECRET}/m.txt", file_path=f"/Users/{SECRET}/m.txt")
    f["empty_path"] = make_document(a, "drive", "", file_path="logical://drive/")
    # Chunk anomalies.
    f["no_chunks"] = make_document(a, "drive", f"{SECRET}/empty.txt", fingerprint=fp1, chunks=())
    f["null_embedding"] = make_document(a, "drive", f"{SECRET}/nullemb.txt", fingerprint=fp1, chunks=(0, 1), null_embedding_at=1)
    f["dup_chunk_index"] = make_document(a, "drive", f"{SECRET}/dupidx.txt", fingerprint=fp1, chunks=(0, 0, 1))
    f["gap"] = make_document(a, "drive", f"{SECRET}/gap.txt", fingerprint=fp1, chunks=(0, 2))
    # Near-duplicates (information only): case, Unicode form, and the Documents alias.
    f["case"] = [make_document(a, "drive", f"{SECRET}/Report.PDF", fingerprint=fp1),
                 make_document(a, "drive", f"{SECRET}/report.pdf", fingerprint=fp1)]
    nfc = unicodedata.normalize("NFC", f"{SECRET}/café.txt")
    nfd = unicodedata.normalize("NFD", f"{SECRET}/café.txt")
    f["unicode"] = [make_document(a, "drive", nfc, fingerprint=fp1), make_document(a, "drive", nfd, fingerprint=fp1)]
    f["alias"] = [make_document(a, "documents", f"{SECRET}/plan.txt", fingerprint=fp1),
                  make_document(a, "this-mac", f"Documents/{SECRET}/plan.txt", fingerprint=fp1)]
    f["secrets"] = {"fp1": fp1, "fp2": fp2, "digest": dg, "hash": same}
    return f


def cleanup():
    # Fixture rows only, by the ids this test created (cascade removes chunks).
    with engine.begin() as c:
        if CREATED["users"]:
            c.execute(text("DELETE FROM users WHERE id = ANY(:ids)"), {"ids": CREATED["users"]})


def run_report(**kwargs):
    with engine.connect() as connection:
        return report_tool.build_report(connection, **kwargs)


def ids_in(section):
    return {i for entry in section for i in (entry.get("ids") or [r["id"] for r in entry.get("rows", [])] or [entry.get("id")])}


# ---- Database tests ----

F = {}
REPORT = {}


def every_class_is_found():
    report = REPORT["main"]
    mine = set(CREATED["documents"])
    by_id = {}
    for group in report["duplicates"]:
        for row in group["rows"]:
            by_id.setdefault(row["id"], []).append(group)
    dupA, dupB, conflict = (set(F[k]) for k in ("dupA", "dupB", "conflict"))
    groups = [g for g in report["duplicates"] if {r["id"] for r in g["rows"]} <= mine]
    assert sorted(sorted(r["id"] for r in g["rows"]) for g in groups) == sorted(
        [sorted(dupA), sorted(dupB), sorted(conflict)]), groups
    gA = by_id[F["dupA"][0]][0]
    assert gA["content_hashes_equal"] is False and gA["fingerprints_set"] == 0 and gA["chunk_counts_equal"] is False
    assert [r["lowest_id"] for r in gA["rows"]] == [True, False]
    gB = by_id[F["dupB"][0]][0]
    assert gB["content_hashes_equal"] is True and gB["fingerprints_set"] == 1 and gB["digests_set"] == 1
    assert [r["fingerprint_set"] for r in gB["rows"]] == [True, False, False]
    gC = by_id[F["conflict"][0]][0]
    assert gC["fingerprints_set"] == 2 and gC["distinct_fingerprints"] == 2
    conflicts = [c for c in report["servability_conflicts"] if set(c["ids"]) <= mine]
    assert [sorted(c["ids"]) for c in conflicts] == [sorted(F["conflict"])], conflicts
    assert F["other_user"] not in by_id, "the same path for another user is not a duplicate"

    legacy = {e["id"]: e for e in report["legacy_null"]}
    assert legacy[F["legacy_host"]]["missing"] == ["location", "relative_path"]
    assert legacy[F["legacy_host"]]["file_path_is_logical"] is False
    assert legacy[F["legacy_logical"]]["missing"] == ["relative_path"] and legacy[F["legacy_logical"]]["file_path_is_logical"]

    malformed = {e["id"]: e for e in report["malformed"]}
    assert "unknown_location" in malformed[F["bad_location"]]["reasons"]
    assert "not_normalized" in malformed[F["not_normalized"]]["reasons"]
    long_entry = malformed[F["too_long"]]
    assert "too_long" in long_entry["reasons"] and long_entry["path_bytes"] > 1024 and long_entry["path_chars"] < 1024
    assert malformed[F["file_path_mismatch"]]["reasons"] == ["file_path_mismatch"]
    assert "empty_path" in malformed[F["empty_path"]]["reasons"]
    assert F["unique"] not in malformed and F["alias"][1] not in malformed, "valid identities are not malformed"

    anomalies = {e["id"]: e["anomalies"] for e in report["chunk_anomalies"]}
    assert anomalies[F["no_chunks"]] == ["no_chunks"]
    assert anomalies[F["null_embedding"]] == ["null_embeddings"]
    assert "duplicate_chunk_index" in anomalies[F["dup_chunk_index"]]
    assert anomalies[F["gap"]] == ["chunk_index_gap"]
    assert F["unique"] not in anomalies

    near = [n for n in report["near_duplicates_information_only"] if set(n["ids"]) <= mine]
    kinds = sorted((n["kind"], tuple(sorted(n["ids"]))) for n in near)
    assert kinds == sorted([
        ("case_or_unicode_variant", tuple(sorted(F["case"]))),
        ("case_or_unicode_variant", tuple(sorted(F["unicode"]))),
        ("documents_alias", tuple(sorted(F["alias"]))),
    ]), kinds
    # Near-duplicates and aliases stay separate identities: each is unique.
    for i in F["case"] + F["unicode"] + F["alias"]:
        assert i not in by_id

    totals = report["summary"]["classes"]
    assert sum(totals.values()) == report["summary"]["documents"]


def unclassifiable_rows_are_set_apart():
    target = F["unique"]

    def classify(row):
        if row["id"] == target:
            raise ValueError("cannot place this row")
        return report_tool._malformed_reasons(row)
    report = run_report(classify=classify)
    assert report["unclassifiable"] == [target] or target in report["unclassifiable"]
    assert report["summary"]["classes"].get("unclassifiable", 0) >= 1


def nothing_private_is_printed():
    report = REPORT["main"]
    output = json.dumps(report)
    secrets_ = F["secrets"]
    with engine.connect() as c:
        stored = c.execute(text("SELECT content_hash, relative_path, file_path, filename FROM documents WHERE id = ANY(:ids)"),
                           {"ids": CREATED["documents"]}).all()
        emails = [r[0] for r in c.execute(text("SELECT email FROM users WHERE id = ANY(:ids)"), {"ids": CREATED["users"]})]
    forbidden = [SECRET, secrets_["fp1"], secrets_["fp2"], secrets_["digest"], secrets_["digest"][7:], secrets_["hash"],
                 "private chunk text", "@principal.arxship", "/Users/", "logical://", "café", "Report.PDF", "plan.txt"]
    forbidden += [h for h, *_ in stored if h] + emails
    for value in forbidden:
        assert value not in output, f"leaked: {value[:12]}…"
    # Identity references are salted per run: same group, different runs, different refs.
    other = run_report()
    refs = {g["identity"] for g in report["duplicates"]}
    assert refs and refs.isdisjoint({g["identity"] for g in other["duplicates"]})
    for group in report["duplicates"]:
        assert re.fullmatch(r"[0-9a-f]{16}", group["identity"])


def the_report_proves_it_only_read():
    proof = REPORT["main"]["read_only_proof"]
    assert proof == {"transaction_read_only": True, "role_is_superuser": False, "transaction_id_assigned": False,
                     "statements": "SELECT only (see QUERIES)", "ended_with": "ROLLBACK"}, proof
    # PostgreSQL itself refuses a write inside the report's transaction.
    with engine.connect() as connection:
        with report_tool.read_only(connection):
            try:
                connection.execute(text("UPDATE documents SET content_hash = content_hash WHERE id = :i"), {"i": F["unique"]})
            except DBAPIError as error:
                assert getattr(error.orig, "sqlstate", None) == "25006", error.orig
            else:
                raise AssertionError("a write succeeded in the read-only transaction")
    # A superuser connection is refused before anything is read.
    owner_url = os.environ.get("MIGRATION_DATABASE_URL")
    assert owner_url, "the owner URL of the disposable database is needed for this check"
    owner = create_engine(owner_url)
    try:
        with owner.connect() as connection:
            try:
                report_tool.build_report(connection)
            except report_tool.ReportRefused as error:
                assert "superuser" in str(error)
            else:
                raise AssertionError("the report ran as a superuser")
    finally:
        owner.dispose()


def the_report_changes_nothing_and_is_bound_to_its_data():
    def state():
        with engine.connect() as c:
            return c.execute(text(
                "SELECT (SELECT md5(string_agg(t::text, '|' ORDER BY id)) FROM documents t), "
                "(SELECT md5(string_agg(t::text, '|' ORDER BY id)) FROM document_chunks t), "
                "(SELECT count(*) FROM users)")).one()
    before = state()
    first = run_report()
    second = run_report()
    assert state() == before, "data changed while reporting"
    assert first["snapshot"]["id"] == second["snapshot"]["id"], "same data, same identifier"
    for field in ("documents", "document_chunks"):
        assert first["snapshot"]["fields"][field]["count"] >= 1
    with engine.connect() as connection:
        assert report_tool.verify_snapshot(connection, first["snapshot"]["id"]) is True
    # Any change makes the identifier stale; later steps must refuse.
    extra = make_document(CREATED["users"][0], "drive", f"{SECRET}/later.txt", chunks=(0,))
    with engine.connect() as connection:
        assert report_tool.verify_snapshot(connection, first["snapshot"]["id"]) is False
    with engine.begin() as c:
        c.execute(text("UPDATE documents SET index_fingerprint = :f WHERE id = :i"), {"f": "0" * 64, "i": extra})
    changed = run_report()
    assert changed["snapshot"]["id"] not in (first["snapshot"]["id"],)
    with engine.begin() as c:
        c.execute(text("UPDATE document_chunks SET content = content || ' edited' WHERE document_id = :i"), {"i": extra})
    assert run_report()["snapshot"]["id"] != changed["snapshot"]["id"], "chunk text changes are covered"


def the_command_needs_explicit_confirmation():
    assert report_tool.main([]) == 2


check("every statement is a SELECT", every_statement_is_a_select)
check("no other way to run SQL or write", no_other_way_to_run_sql_or_write)
check("forbidden SQL is detected", forbidden_sql_is_detected)
check("the command needs explicit confirmation", the_command_needs_explicit_confirmation)
try:
    F.update(fixture())
    REPORT["main"] = run_report()
    for test in (every_class_is_found, unclassifiable_rows_are_set_apart, nothing_private_is_printed,
                 the_report_proves_it_only_read, the_report_changes_nothing_and_is_bound_to_its_data):
        check(test.__name__, test)
finally:
    cleanup()
print(f"duplicate report tests passed ({checks} checks)")
