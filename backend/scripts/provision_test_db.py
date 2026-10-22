"""Give the test database the roles, privileges, and schema of production.

Run by scripts/setup_test_db.sh (local container) and by CI (service
container). It goes through test_guard, so it can only reach a test
database, and it needs both ARXSHIP_TEST_DATABASE_URL (the app role) and
ARXSHIP_TEST_MIGRATION_DATABASE_URL (the owner). Idempotent.

As in production, the app role has CONNECT, USAGE on public,
SELECT/INSERT/UPDATE/DELETE on tables (INSERT/SELECT on remote_audit_events,
set by migration b7d2f4a9c1e3; SELECT on alembic_version) and SELECT/USAGE
on sequences. The owner runs the migrations.
"""

import os
import sys
from pathlib import Path

BACKEND = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(BACKEND))

import test_guard  # noqa: E402  (refuses anything but the test database)

import psycopg  # noqa: E402
from alembic.config import main as alembic  # noqa: E402
from psycopg import sql  # noqa: E402
from sqlalchemy.engine import make_url  # noqa: E402


def libpq(url: str) -> str:
    return url.replace("postgresql+psycopg://", "postgresql://", 1)


def main() -> None:
    owner_url = os.environ.get("MIGRATION_DATABASE_URL")
    if not owner_url:
        test_guard.refuse("ARXSHIP_TEST_MIGRATION_DATABASE_URL is needed to set up the test database.")
    app = make_url(os.environ["DATABASE_URL"])
    owner = make_url(owner_url)
    role, owner_role, database = sql.Identifier(app.username), sql.Identifier(owner.username), sql.Identifier(app.database)

    with psycopg.connect(libpq(owner_url), autocommit=True) as conn:
        conn.execute("CREATE EXTENSION IF NOT EXISTS vector")
        if not conn.execute("SELECT 1 FROM pg_roles WHERE rolname = %s", (app.username,)).fetchone():
            conn.execute(sql.SQL("CREATE ROLE {} LOGIN").format(role))
        conn.execute(sql.SQL("ALTER ROLE {} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS PASSWORD {}")
                     .format(role, sql.Literal(app.password)))
        conn.execute(sql.SQL("REVOKE ALL ON DATABASE {} FROM PUBLIC").format(database))
        conn.execute(sql.SQL("GRANT CONNECT ON DATABASE {} TO {}").format(database, role))
        conn.execute(sql.SQL("GRANT USAGE ON SCHEMA public TO {}").format(role))
        conn.execute(sql.SQL("ALTER DEFAULT PRIVILEGES FOR ROLE {} GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO {}")
                     .format(owner_role, role))
        conn.execute(sql.SQL("ALTER DEFAULT PRIVILEGES FOR ROLE {} GRANT SELECT, USAGE ON SEQUENCES TO {}")
                     .format(owner_role, role))

    os.chdir(BACKEND)
    alembic(argv=["upgrade", "head"])

    with psycopg.connect(libpq(owner_url), autocommit=True) as conn:
        conn.execute(sql.SQL("REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON TABLE alembic_version FROM {}").format(role))
        head = conn.execute("SELECT version_num FROM alembic_version").fetchone()[0]
    print(f"Test database {app.database} on {app.host}:{app.port}: roles set, migrations at {head}.")


if __name__ == "__main__":
    main()
