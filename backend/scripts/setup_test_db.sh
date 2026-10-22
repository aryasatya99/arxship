#!/usr/bin/env bash
# Create (or bring up to date) the disposable test database for backend tests.
#
# A separate container, arxship-test-pg, on 127.0.0.1:55433 with its own
# volume. It never touches the development container vfs-postgres or .env.
# Roles mirror production: the owner (superuser) runs migrations; the app
# role arxship_app has CONNECT, USAGE on public, SELECT/INSERT/UPDATE/DELETE
# on tables (INSERT/SELECT on remote_audit_events, SELECT on alembic_version)
# and SELECT/USAGE on sequences.
#
# Random passwords are written once to backend/.testdb/ (git-ignored, 0600).
# Afterwards: source backend/.testdb/env.sh, then run the tests from backend/.
set -euo pipefail

CONTAINER=arxship-test-pg
VOLUME=arxship-test-pg-data
PORT=55433
DB=arxship_test
OWNER=arxship_test_owner
APP=arxship_app
# Same image as docker-compose.yml (vfs-postgres).
IMAGE=pgvector/pgvector:pg16@sha256:7b822b0aac60967beb1ea5e576b8602c94c300a157d187f385ae3e0da199b90a

BACKEND="$(cd "$(dirname "$0")/.." && pwd)"
STATE="$BACKEND/.testdb"
ENV_SH="$STATE/env.sh"
CONTAINER_ENV="$STATE/container.env"

container_exists() { docker container inspect "$CONTAINER" >/dev/null 2>&1; }

umask 077
mkdir -p "$STATE"

if [ ! -f "$ENV_SH" ]; then
    if container_exists || docker volume inspect "$VOLUME" >/dev/null 2>&1; then
        echo "$CONTAINER or $VOLUME exists but $ENV_SH does not." >&2
        echo "Remove them (docker rm -f $CONTAINER; docker volume rm $VOLUME) and run again." >&2
        exit 1
    fi
    owner_pw="$(openssl rand -hex 24)"
    app_pw="$(openssl rand -hex 24)"
    cat > "$CONTAINER_ENV" <<EOF
POSTGRES_DB=$DB
POSTGRES_USER=$OWNER
POSTGRES_PASSWORD=$owner_pw
EOF
    cat > "$ENV_SH" <<EOF
# Test database for backend tests (backend/scripts/setup_test_db.sh). Git-ignored.
export ARXSHIP_TEST_DATABASE_URL='postgresql+psycopg://$APP:$app_pw@127.0.0.1:$PORT/$DB'
export ARXSHIP_TEST_MIGRATION_DATABASE_URL='postgresql+psycopg://$OWNER:$owner_pw@127.0.0.1:$PORT/$DB'
EOF
fi
app_pw="$(sed -n "s#.*postgresql+psycopg://$APP:\([^@]*\)@.*#\1#p" "$ENV_SH")"

if ! container_exists; then
    docker run -d --name "$CONTAINER" --restart unless-stopped \
        --env-file "$CONTAINER_ENV" \
        -p "127.0.0.1:$PORT:5432" \
        -v "$VOLUME:/var/lib/postgresql/data" \
        "$IMAGE" >/dev/null
else
    docker start "$CONTAINER" >/dev/null
fi

echo "Waiting for $CONTAINER ..."
for _ in $(seq 1 60); do
    docker exec "$CONTAINER" pg_isready -U "$OWNER" -d "$DB" >/dev/null 2>&1 && break
    sleep 1
done
docker exec "$CONTAINER" pg_isready -U "$OWNER" -d "$DB" >/dev/null

# The password travels on stdin, never on a command line.
docker exec -i "$CONTAINER" psql -q -U "$OWNER" -d "$DB" -v ON_ERROR_STOP=1 <<EOF
CREATE EXTENSION IF NOT EXISTS vector;
SELECT 'CREATE ROLE $APP LOGIN' WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '$APP')\gexec
ALTER ROLE $APP LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS PASSWORD '$app_pw';
REVOKE ALL ON DATABASE $DB FROM PUBLIC;
GRANT CONNECT ON DATABASE $DB TO $APP;
GRANT USAGE ON SCHEMA public TO $APP;
ALTER DEFAULT PRIVILEGES FOR ROLE $OWNER GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO $APP;
ALTER DEFAULT PRIVILEGES FOR ROLE $OWNER GRANT SELECT, USAGE ON SEQUENCES TO $APP;
EOF

# Migrations go through test_guard, so they can only reach this database.
(
    cd "$BACKEND"
    # shellcheck disable=SC1090
    source "$ENV_SH"
    env -i HOME="$HOME" PATH="$PATH" \
        ARXSHIP_TEST_DATABASE_URL="$ARXSHIP_TEST_DATABASE_URL" \
        ARXSHIP_TEST_MIGRATION_DATABASE_URL="$ARXSHIP_TEST_MIGRATION_DATABASE_URL" \
        .venv/bin/python -c 'import test_guard; from alembic.config import main; main(argv=["upgrade", "head"])'
)

# As in production, the app role only reads the migration version.
docker exec -i "$CONTAINER" psql -q -U "$OWNER" -d "$DB" -v ON_ERROR_STOP=1 <<EOF
REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON TABLE alembic_version FROM $APP;
EOF

echo "Test database ready: $DB on 127.0.0.1:$PORT (container $CONTAINER, volume $VOLUME)."
echo "Next: source backend/.testdb/env.sh"
