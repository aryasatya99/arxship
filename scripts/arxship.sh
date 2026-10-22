#!/bin/bash
# ARXSHIP on this Mac: start, stop, and look at the services it needs, and
# collect a bug report (docs/BUG_REPORT.md).
#
#   scripts/arxship.sh start [--release] [--any-branch]
#       PostgreSQL (Docker), Ollama, the API on :8000 (from main), then the app.
#       What already runs is left alone; each step waits until it is healthy.
#       --release runs the built app (src-tauri/target/release/arxship)
#       instead of `npm run tauri dev`.
#   scripts/arxship.sh stop [--all]
#       Stops the app and the API (SIGTERM). --all also stops Ollama (only if
#       this script started it) and the PostgreSQL container.
#   scripts/arxship.sh status
#   scripts/arxship.sh logs [-n LINES]
#   scripts/arxship.sh report [--since HH:MM]
#       One redacted text file: versions, status, and log lines since then.
#
# Nothing here reads .env, the vault, or the Keychain: the API and the
# container read their own settings. Everything below can be pointed
# elsewhere through the ARXSHIP_* variables; ARXSHIP_SKIP=postgres,ollama,app
# leaves those out of start (backend/test_arxship_sh.py runs it against the
# test database that way).
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VAR="${ARXSHIP_VAR:-$ROOT/backend/var}"
LOGS="$VAR/logs"
RUN="$VAR/run"
REPORTS="$VAR/reports"
PG_CONTAINER="${ARXSHIP_PG_CONTAINER:-vfs-postgres}"
API_PORT="${ARXSHIP_API_PORT:-8000}"
OLLAMA_URL="${ARXSHIP_OLLAMA_URL:-http://127.0.0.1:11434}"
APP_LOG_DIR="${ARXSHIP_APP_LOG_DIR:-$HOME/Library/Logs/com.naufalaryasatya.arxship}"
APP_LOG="$APP_LOG_DIR/arxship.log"
PYTHON="${ARXSHIP_PYTHON:-$ROOT/backend/.venv/bin/python3.14}"
API_WAIT="${ARXSHIP_API_WAIT:-45}"
SKIP=",${ARXSHIP_SKIP:-},"
MAX_LOG_BYTES=$((5 * 1024 * 1024))

ok() { printf '  ✓ %s\n' "$1"; }
note() { printf '  · %s\n' "$1"; }
fail() {
    printf '  ✗ %s\n' "$1" >&2
    [ $# -gt 1 ] && printf '    %s\n' "${@:2}" >&2
    exit 1
}

# ---- processes started here: one process group each, PID in $RUN ----

pid_of() { # name -> pid if alive
    local file="$RUN/$1.pid" pid
    [ -f "$file" ] || return 1
    pid="$(cat "$file")"
    if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
        echo "$pid"
        return 0
    fi
    rm -f "$file"
    return 1
}

rotate() { # log file: keep one older copy past MAX_LOG_BYTES
    if [ -f "$1" ] && [ "$(wc -c < "$1" | tr -d ' ')" -gt "$MAX_LOG_BYTES" ]; then
        mv -f "$1" "$1.1"
    fi
}

start_detached() { # name logfile dir command...
    local name="$1" log="$2" dir="$3"
    shift 3
    mkdir -p "$LOGS" "$RUN"
    rotate "$log"
    printf '\n==== %s started by arxship.sh at %s ====\n' "$name" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" >> "$log"
    # Its own process group, so stop can end the whole tree with one signal.
    (cd "$dir" && exec perl -e 'setpgrp(0, 0); exec @ARGV or die "cannot start $ARGV[0]\n"' -- "$@") >> "$log" 2>&1 < /dev/null &
    echo $! > "$RUN/$name.pid"
}

wait_until() { # seconds check-command...
    local limit="$1" waited=0
    shift
    while ! "$@" 2>/dev/null; do
        [ "$waited" -ge $((limit * 2)) ] && return 1
        sleep 0.5
        waited=$((waited + 1))
    done
}

stop_group() { # name label
    local pid
    if ! pid="$(pid_of "$1")"; then
        note "$2 is not running (not started here)"
        return 0
    fi
    kill -TERM "-$pid" 2>/dev/null || kill -TERM "$pid" 2>/dev/null
    if wait_until 15 gone "$pid"; then
        rm -f "$RUN/$1.pid"
        ok "$2 stopped"
    else
        printf '  ✗ %s (process group %s) did not stop within 15 s. Run stop again, or: kill -KILL -%s\n' "$2" "$pid" "$pid" >&2
        return 1
    fi
}

gone() { ! kill -0 "$1" 2>/dev/null; }

listening_pid() { lsof -nP -iTCP:"$1" -sTCP:LISTEN -t 2>/dev/null | head -1; }

# ---- health checks ----

docker_up() { docker info > /dev/null 2>&1; }
pg_exists() { docker inspect "$PG_CONTAINER" > /dev/null 2>&1; }
pg_running() { [ "$(docker inspect -f '{{.State.Running}}' "$PG_CONTAINER" 2>/dev/null)" = true ]; }
pg_ready() { docker exec "$PG_CONTAINER" sh -c 'pg_isready -q -U "$POSTGRES_USER" -d "$POSTGRES_DB"' > /dev/null 2>&1; }
pg_sql() { docker exec "$PG_CONTAINER" sh -c "psql -X -q -t -A -U \"\$POSTGRES_USER\" -d \"\$POSTGRES_DB\" -c \"$1\"" 2>/dev/null; }
ollama_up() { curl -sf -m 2 "$OLLAMA_URL/api/version" > /dev/null; }
api_up() { curl -sf -m 2 "http://127.0.0.1:$API_PORT/" 2>/dev/null | grep -q '"service":"ARXSHIP"'; }
app_starts() { grep -c " app: started" "$APP_LOG" 2>/dev/null || echo 0; }
app_started_since() { [ "$(app_starts)" -gt "$1" ]; }

# ---- start ----

start_postgres() {
    command -v docker > /dev/null || fail "Docker is not installed." "Install Docker Desktop, then run start again."
    if ! docker_up; then
        [ -d /Applications/Docker.app ] || fail "Docker is not running and Docker Desktop was not found."
        note "starting Docker Desktop"
        open -a Docker
        wait_until 120 docker_up || fail "Docker did not start within 120 s." "Open Docker Desktop and check its status."
    fi
    pg_exists || fail "The container $PG_CONTAINER does not exist." "Create it once from the repository root: docker compose up -d postgres (README, Startup)."
    if pg_running && pg_ready; then
        ok "PostgreSQL ($PG_CONTAINER) already running"
        return
    fi
    pg_running || docker start "$PG_CONTAINER" > /dev/null || fail "docker start $PG_CONTAINER failed."
    wait_until 60 pg_ready || fail "PostgreSQL did not become ready within 60 s." "See: docker logs --tail 30 $PG_CONTAINER"
    ok "PostgreSQL ($PG_CONTAINER) ready"
}

start_ollama() {
    if ollama_up; then
        ok "Ollama already running"
    elif command -v ollama > /dev/null; then
        start_detached ollama "$LOGS/ollama.log" "$ROOT" ollama serve
        wait_until 30 ollama_up || fail "Ollama did not answer within 30 s." "See: $LOGS/ollama.log"
        ok "Ollama started"
    elif [ -d /Applications/Ollama.app ]; then
        open -a Ollama
        wait_until 30 ollama_up || fail "Ollama did not answer within 30 s."
        ok "Ollama started (Ollama.app)"
    else
        fail "Ollama is not installed." "Ask needs it; the Drive window works without it."
    fi
    local models
    models="$(curl -sf -m 2 "$OLLAMA_URL/api/tags" 2>/dev/null || true)"
    for model in qwen3:4b nomic-embed-text; do
        printf '%s' "$models" | grep -q "\"$model" || note "model $model is missing: ollama pull $model"
    done
}

start_api() {
    local any_branch="$1" branch
    if api_up; then
        ok "API already running on :$API_PORT"
        return
    fi
    [ -z "$(listening_pid "$API_PORT")" ] || fail "Port $API_PORT is in use by something that is not the ARXSHIP API (pid $(listening_pid "$API_PORT"))."
    branch="$(git -C "$ROOT" rev-parse --abbrev-ref HEAD 2>/dev/null)"
    if [ "$branch" != main ] && [ "$any_branch" != 1 ]; then
        fail "The checkout is on '$branch', not main." "Switch to main, or pass --any-branch."
    fi
    [ -z "$(git -C "$ROOT" status --porcelain --untracked-files=no 2>/dev/null)" ] || note "the checkout has uncommitted changes; the API runs them too"
    [ -x "$PYTHON" ] || fail "No backend virtualenv at $PYTHON." "See README, Backend."
    start_detached api "$LOGS/backend.log" "$ROOT/backend" \
        "$PYTHON" -m uvicorn app.main:app --host 127.0.0.1 --port "$API_PORT" --log-config "$ROOT/scripts/uvicorn_log.json"
    if ! wait_until "$API_WAIT" api_up; then
        tail -n 15 "$LOGS/backend.log" | sed 's/^/    | /' >&2
        fail "The API did not answer on :$API_PORT within $API_WAIT s." "Full log: $LOGS/backend.log"
    fi
    ok "API ready on :$API_PORT ($(git -C "$ROOT" rev-parse --short HEAD))"
}

start_app() {
    local release="$1" before wait
    if pid_of app > /dev/null; then
        ok "app already running"
        return
    fi
    before="$(app_starts)"
    if [ -n "${ARXSHIP_APP_CMD:-}" ]; then
        start_detached app "$LOGS/tauri.log" "$ROOT" /bin/sh -c "$ARXSHIP_APP_CMD"
        wait=30
    elif [ "$release" = 1 ]; then
        [ -x "$ROOT/src-tauri/target/release/arxship" ] || fail "No release build." "Build it once: npx tauri build --no-bundle"
        start_detached app "$LOGS/tauri.log" "$ROOT" "$ROOT/src-tauri/target/release/arxship"
        wait=30
    else
        note "building and starting the app (npm run tauri dev); the first build takes a few minutes"
        start_detached app "$LOGS/tauri.log" "$ROOT" npm run tauri dev
        wait=900
    fi
    if ! wait_until "$wait" app_started_since "$before"; then
        tail -n 15 "$LOGS/tauri.log" | sed 's/^/    | /' >&2
        fail "The app did not start within $wait s." "Full log: $LOGS/tauri.log"
    fi
    ok "app started (log: $APP_LOG)"
}

cmd_start() {
    local release=0 any_branch=0
    for arg in "$@"; do
        case "$arg" in
            --release) release=1 ;;
            --any-branch) any_branch=1 ;;
            *) fail "unknown option: $arg" ;;
        esac
    done
    echo "Starting ARXSHIP"
    case "$SKIP" in *,postgres,*) note "PostgreSQL skipped" ;; *) start_postgres ;; esac
    case "$SKIP" in *,ollama,*) note "Ollama skipped" ;; *) start_ollama ;; esac
    start_api "$any_branch"
    case "$SKIP" in *,app,*) note "app skipped" ;; *) start_app "$release" ;; esac
}

cmd_stop() {
    local all=0 failed=0
    for arg in "$@"; do
        case "$arg" in
            --all) all=1 ;;
            *) fail "unknown option: $arg" ;;
        esac
    done
    echo "Stopping ARXSHIP"
    stop_group app "app" || failed=1
    stop_group api "API" || failed=1
    if ! pid_of api > /dev/null && [ -n "$(listening_pid "$API_PORT")" ]; then
        note "something else still listens on :$API_PORT (pid $(listening_pid "$API_PORT")); it was not started here"
    fi
    if [ "$all" = 1 ]; then
        stop_group ollama "Ollama" || failed=1
        if command -v docker > /dev/null && docker_up && pg_running; then
            docker stop "$PG_CONTAINER" > /dev/null && ok "PostgreSQL ($PG_CONTAINER) stopped" || failed=1
        else
            note "PostgreSQL ($PG_CONTAINER) is not running"
        fi
    fi
    return $failed
}

# ---- status ----

row() { printf '%-10s %-9s %-6s %-7s %s\n' "$@"; }

status_rows() {
    local state pid version port
    row SERVICE STATE PORT PID VERSION
    if command -v docker > /dev/null && docker_up && pg_exists; then
        if pg_running && pg_ready; then
            state=ready
            version="PostgreSQL $(pg_sql 'SHOW server_version' | cut -d' ' -f1), alembic $(pg_sql 'SELECT version_num FROM alembic_version' | tr '\n' ' ' | sed 's/ $//')"
        elif pg_running; then state=starting; version=-; else state=stopped; version=-; fi
        port="$(docker port "$PG_CONTAINER" 5432/tcp 2>/dev/null | head -1 | sed 's/.*://')"
        pid="$(docker inspect -f '{{.State.Pid}}' "$PG_CONTAINER" 2>/dev/null)"
        [ "$pid" = 0 ] && pid=-
        row postgres "$state" "${port:--}" "${pid:--}" "$version"
    else
        row postgres "-" - - "Docker is not running, or no container $PG_CONTAINER"
    fi
    port="${OLLAMA_URL##*:}"
    if ollama_up; then
        version="$(curl -sf -m 2 "$OLLAMA_URL/api/version" | sed -E 's/.*"version":"([^"]*)".*/\1/')"
        row ollama running "$port" "$(listening_pid "$port" || true)" "Ollama $version"
    else
        row ollama stopped "$port" - -
    fi
    if api_up; then
        pid="$(pid_of api || listening_pid "$API_PORT")"
        version="$(git -C "$ROOT" rev-parse --abbrev-ref HEAD)@$(git -C "$ROOT" rev-parse --short HEAD)"
        pid_of api > /dev/null || version="$version (not started here)"
        row api running "$API_PORT" "${pid:--}" "$version"
    else
        row api stopped "$API_PORT" - -
    fi
    version="$(sed -nE 's/^ *"version": *"([^"]*)".*/\1/p' "$ROOT/src-tauri/tauri.conf.json" | head -1)"
    if pid="$(pid_of app)"; then
        row app running - "$pid" "ARXSHIP $version"
    elif pid="$(pgrep -f 'src-tauri/target/(debug|release)/arxship$|ARXSHIP.app/Contents/MacOS' | head -1)" && [ -n "$pid" ]; then
        row app running - "$pid" "ARXSHIP $version (not started here)"
    else
        row app stopped - - "ARXSHIP $version"
    fi
}

# ---- logs ----

cmd_logs() {
    local lines=40
    while [ $# -gt 0 ]; do
        case "$1" in
            -n) shift; lines="${1:-40}" ;;
            *) fail "unknown option: $1" ;;
        esac
        shift
    done
    for file in "$LOGS/backend.log" "$APP_LOG" "$LOGS/tauri.log"; do
        echo "==== $file"
        if [ -f "$file" ]; then tail -n "$lines" "$file"; else echo "(none yet)"; fi
    done
}

# ---- report ----

cmd_report() {
    local since="" out
    while [ $# -gt 0 ]; do
        case "$1" in
            --since) shift; since="${1:-}" ;;
            *) fail "unknown option: $1" ;;
        esac
        shift
    done
    mkdir -p "$REPORTS"
    out="$REPORTS/arxship-report-$(date +%Y%m%d-%H%M%S).txt"
    ARXSHIP_ROOT="$ROOT" ARXSHIP_LOGS="$LOGS" ARXSHIP_APP_LOG="$APP_LOG" ARXSHIP_PG_CONTAINER="$PG_CONTAINER" \
        ARXSHIP_STATUS="$(status_rows 2>&1)" \
        python3 -I "$ROOT/scripts/bug_report.py" --since "$since" --out "$out" || fail "the report could not be written"
    echo "Report: $out"
    echo "Check it before sharing it; then attach it to docs/BUG_REPORT.md's template."
}

case "${1:-}" in
    start) shift; cmd_start "$@" ;;
    stop) shift; cmd_stop "$@" ;;
    status) shift; status_rows ;;
    logs) shift; cmd_logs "$@" ;;
    report) shift; cmd_report "$@" ;;
    -h|--help|help) sed -n '2,20p' "$0" ;;
    *) sed -n '2,20p' "$0" >&2; exit 2 ;;
esac
