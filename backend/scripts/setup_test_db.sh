#!/usr/bin/env bash
# Create (or bring up to date) the disposable test database for backend tests.
#
# A separate container, arxship-test-pg, on 127.0.0.1:55433 with its own
# volume. It never touches the development container vfs-postgres or .env.
# Roles, privileges, and migrations come from scripts/provision_test_db.py
# (shared with CI) and mirror production.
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
    docker exec "$CONTAINER" pg_isready -h 127.0.0.1 -U "$OWNER" -d "$DB" >/dev/null 2>&1 && break
    sleep 1
done
docker exec "$CONTAINER" pg_isready -h 127.0.0.1 -U "$OWNER" -d "$DB" >/dev/null

# Roles, privileges, and migrations: the same script CI runs. It goes
# through test_guard, so it can only reach this test database.
(
    cd "$BACKEND"
    # shellcheck disable=SC1090
    source "$ENV_SH"
    env -i HOME="$HOME" PATH="$PATH" \
        ARXSHIP_TEST_DATABASE_URL="$ARXSHIP_TEST_DATABASE_URL" \
        ARXSHIP_TEST_MIGRATION_DATABASE_URL="$ARXSHIP_TEST_MIGRATION_DATABASE_URL" \
        .venv/bin/python scripts/provision_test_db.py
)

echo "Test database ready: $DB on 127.0.0.1:$PORT (container $CONTAINER, volume $VOLUME)."
echo "Next: source backend/.testdb/env.sh"
