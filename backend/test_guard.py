"""Refuse to run a backend test against anything but the test database.

Every test script and fixture imports this module first, before anything
from `app`. It reads ARXSHIP_TEST_DATABASE_URL (and, for the tests that need
the schema owner, ARXSHIP_TEST_MIGRATION_DATABASE_URL), checks them without
opening a connection, and only then points DATABASE_URL and
MIGRATION_DATABASE_URL at them. The git-ignored .env is never read in a test
process, so nothing falls back to the development database `vfs`.

Set up the test database with backend/scripts/setup_test_db.sh.
"""

import atexit
import json
import os
import re
import shutil
import sys
import tempfile
import urllib.request
from pathlib import Path
from urllib.parse import unquote, urlsplit

TEST_URL = "ARXSHIP_TEST_DATABASE_URL"
TEST_OWNER_URL = "ARXSHIP_TEST_MIGRATION_DATABASE_URL"
PRODUCTION_NAME = "vfs"
PRODUCTION_PORT = 5432
LOCAL_HOSTS = {"localhost", "127.0.0.1", "::1", "0.0.0.0", ""}
SAFE_NAME = re.compile(r"test|t3", re.IGNORECASE)


def refuse(reason: str) -> None:
    print(f"TEST GUARD: refused. {reason}", file=sys.stderr)
    print("TEST GUARD: set up the test database with backend/scripts/setup_test_db.sh,", file=sys.stderr)
    print("TEST GUARD: then `source backend/.testdb/env.sh` and run the test again.", file=sys.stderr)
    sys.exit(2)


def checked(name: str, url: str):
    """(host, port, database, user, password) of a URL that is safe to test against."""
    parts = urlsplit(url)
    if not parts.scheme.startswith("postgresql"):
        refuse(f"{name} must be a postgresql URL.")
    try:
        port = parts.port or PRODUCTION_PORT
    except ValueError:
        refuse(f"{name} has an invalid port.")
    host = (parts.hostname or "").lower()
    database = unquote(parts.path.lstrip("/"))
    if not database:
        refuse(f"{name} names no database.")
    if database.lower() == PRODUCTION_NAME:
        refuse(f"{name} points at the development database `{PRODUCTION_NAME}`.")
    if host in LOCAL_HOSTS and port == PRODUCTION_PORT:
        refuse(f"{name} points at the development server 127.0.0.1:{PRODUCTION_PORT}.")
    if not SAFE_NAME.search(database):
        refuse(f"{name}: the database name must contain `test` or `t3`.")
    return host, port, database, unquote(parts.username or ""), unquote(parts.password or "")


def require_test_database() -> None:
    url = os.environ.get(TEST_URL, "").strip()
    if not url:
        refuse(f"{TEST_URL} is not set. Backend tests never use DATABASE_URL or .env.")
    host, port, database, user, password = checked(TEST_URL, url)

    # Never read the git-ignored .env in a test process (see app/db/database.py).
    os.environ["ARXSHIP_NO_DOTENV"] = "1"
    os.environ["DATABASE_URL"] = url
    os.environ["ARXSHIP_DB_APP_USER"] = user
    os.environ["ARXSHIP_DB_APP_PASSWORD"] = password

    owner_url = os.environ.get(TEST_OWNER_URL, "").strip()
    if owner_url:
        owner_host, owner_port, owner_database, _, owner_password = checked(TEST_OWNER_URL, owner_url)
        if (owner_host, owner_port, owner_database) != (host, port, database):
            refuse(f"{TEST_OWNER_URL} must name the same server and database as {TEST_URL}.")
        os.environ["MIGRATION_DATABASE_URL"] = owner_url
        os.environ["POSTGRES_PASSWORD"] = owner_password
    else:
        os.environ.pop("MIGRATION_DATABASE_URL", None)
        os.environ.pop("POSTGRES_PASSWORD", None)

    # The real Drive vault is never a test vault.
    real_vault = (Path.home() / "ARXSHIP-Vault").resolve()
    vault = os.environ.get("ARXSHIP_VAULT_ROOT", "").strip()
    if not vault:
        scratch = tempfile.mkdtemp(prefix="arxship-test-vault-")
        atexit.register(shutil.rmtree, scratch, ignore_errors=True)
        os.environ["ARXSHIP_VAULT_ROOT"] = scratch
    elif Path(vault).expanduser().resolve() == real_vault:
        refuse("ARXSHIP_VAULT_ROOT points at the real vault ~/ARXSHIP-Vault.")


SKIPPED = 77  # exit code scripts/test_all.sh reports as SKIPPED, not passed


def require_ollama(*models: str) -> None:
    """Skip the script, loudly, unless local Ollama answers and has `models`."""
    base = os.environ.get("OLLAMA_BASE_URL", "").strip().rstrip("/") or "http://localhost:11434"
    try:
        with urllib.request.urlopen(f"{base}/api/tags", timeout=3) as response:
            installed = {model.get("name", "") for model in json.load(response).get("models", [])}
    except (OSError, ValueError):
        print(f"SKIPPED: butuh Ollama ({base} tidak menjawab)")
        sys.exit(SKIPPED)
    names = installed | {name.removesuffix(":latest") for name in installed}
    missing = [model for model in models if model not in names]
    if missing:
        print(f"SKIPPED: butuh Ollama dengan model {', '.join(missing)}")
        sys.exit(SKIPPED)


require_test_database()
