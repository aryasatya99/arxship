#!/usr/bin/env bash
# Run every ARXSHIP test suite and print one summary table.
#
#   scripts/test_all.sh                 backend, frontend, ui, sdk, tsc, cargo, eslint, ruff, clippy
#   scripts/test_all.sh --quick         everything but cargo and clippy (MacBook Air)
#   scripts/test_all.sh --only backend  one suite (comma-separated for several)
#
# Backend tests only ever reach the test database (backend/test_guard.py).
# Locally, when ARXSHIP_TEST_DATABASE_URL is not set, this starts the test
# container arxship-test-pg through backend/scripts/setup_test_db.sh. In CI
# the workflow sets the variables itself. A test that needs Ollama exits 77
# and is reported as SKIPPED, never as passed. Exit status is 1 when any
# suite fails.
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SUITES="backend frontend ui sdk tsc cargo eslint ruff clippy"
while [ $# -gt 0 ]; do
    case "$1" in
        --quick) SUITES="backend frontend ui sdk tsc eslint ruff" ;;
        --only) shift; SUITES="$(echo "${1:-}" | tr ',' ' ')" ;;
        -h|--help) sed -n '2,13p' "$0"; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done

LOGS="$(mktemp -d "${TMPDIR:-/tmp}/arxship-tests.XXXXXX")"
ROWS=()
FAILED=0

record() { # suite status detail seconds
    ROWS+=("$(printf '%-9s %-8s %-46s %5ss' "$1" "$2" "$3" "$4")")
    [ "$2" = FAIL ] && FAILED=1
    return 0
}

run_backend() {
    local start=$SECONDS py pass=0 fail=0 skip=0 failed="" skipped="" t rc
    py="$ROOT/backend/.venv/bin/python"
    [ -x "$py" ] || py="$(command -v python3)"
    if [ -z "${ARXSHIP_TEST_DATABASE_URL:-}" ]; then
        if ! "$ROOT/backend/scripts/setup_test_db.sh" > "$LOGS/setup_test_db.log" 2>&1; then
            echo "  test database setup failed, see $LOGS/setup_test_db.log"
            record backend FAIL "test database setup failed" $((SECONDS - start)); return
        fi
        # shellcheck disable=SC1091
        source "$ROOT/backend/.testdb/env.sh"
    fi
    cd "$ROOT/backend" || return
    for t in $(git ls-files 'test_*.py'); do
        [ "$t" = test_guard.py ] && continue
        env -i HOME="$HOME" PATH="$PATH" \
            ARXSHIP_TEST_DATABASE_URL="$ARXSHIP_TEST_DATABASE_URL" \
            ARXSHIP_TEST_MIGRATION_DATABASE_URL="${ARXSHIP_TEST_MIGRATION_DATABASE_URL:-}" \
            ${OLLAMA_BASE_URL:+OLLAMA_BASE_URL="$OLLAMA_BASE_URL"} \
            "$py" "$t" > "$LOGS/backend-$t.log" 2>&1
        rc=$?
        case $rc in
            0) pass=$((pass + 1)) ;;
            77) skip=$((skip + 1)); skipped="$skipped ${t%.py}"
                echo "  SKIPPED ${t%.py}: $(grep -m1 '^SKIPPED:' "$LOGS/backend-$t.log" | sed 's/^SKIPPED: //')" ;;
            *) fail=$((fail + 1)); failed="$failed ${t%.py}"
               echo "  FAIL ${t%.py} (log: $LOGS/backend-$t.log)"; tail -5 "$LOGS/backend-$t.log" | sed 's/^/    /' ;;
        esac
    done
    cd "$ROOT" || return
    local status=PASS; [ $fail -gt 0 ] && status=FAIL
    record backend $status "$pass lulus, $fail gagal, $skip skipped" $((SECONDS - start))
}

run_frontend() {
    local start=$SECONDS pass=0 fail=0 f
    for f in "$ROOT"/src/*.test.ts; do
        if node "$f" > "$LOGS/frontend-$(basename "$f").log" 2>&1; then
            pass=$((pass + 1))
        else
            fail=$((fail + 1)); echo "  FAIL $(basename "$f")"; tail -5 "$LOGS/frontend-$(basename "$f").log" | sed 's/^/    /'
        fi
    done
    local status=PASS; [ $fail -gt 0 ] && status=FAIL
    record frontend $status "$pass lulus, $fail gagal" $((SECONDS - start))
}

# The window in a browser with Tauri's IPC mocked (tests/ui). Without a
# Playwright browser the suite is SKIPPED, never passed.
run_ui() {
    local start=$SECONDS
    if (cd "$ROOT" && npx playwright test --reporter=line) > "$LOGS/ui.log" 2>&1; then
        record ui PASS "$(grep -oE '[0-9]+ passed' "$LOGS/ui.log" | tail -1) (Playwright)" $((SECONDS - start))
    elif grep -qE "Executable doesn't exist|npx playwright install" "$LOGS/ui.log"; then
        echo "  SKIPPED ui: butuh browser Playwright (npx playwright install chromium)"
        record ui SKIP "browser Playwright belum terpasang" $((SECONDS - start))
    else
        echo "  FAIL ui (log: $LOGS/ui.log)"; tail -25 "$LOGS/ui.log" | sed 's/^/    /'
        record ui FAIL "lihat $LOGS/ui.log" $((SECONDS - start))
    fi
}

run_simple() { # suite dir command...
    local suite=$1 dir=$2 start=$SECONDS; shift 2
    if (cd "$dir" && "$@") > "$LOGS/$suite.log" 2>&1; then
        record "$suite" PASS "${DETAIL:-ok}" $((SECONDS - start))
    else
        echo "  FAIL $suite (log: $LOGS/$suite.log)"; tail -15 "$LOGS/$suite.log" | sed 's/^/    /'
        record "$suite" FAIL "lihat $LOGS/$suite.log" $((SECONDS - start))
    fi
}

for suite in $SUITES; do
    echo "== $suite"
    case $suite in
        backend) run_backend ;;
        frontend) run_frontend ;;
        ui) run_ui ;;
        sdk) DETAIL="sdk/test" run_simple sdk "$ROOT/sdk" npm test --silent ;;
        tsc) DETAIL="tsc --noEmit" run_simple tsc "$ROOT" npm run -s typecheck ;;
        eslint) DETAIL="eslint ." run_simple eslint "$ROOT" npx eslint . ;;
        ruff)
            py="$ROOT/backend/.venv/bin/python"
            [ -x "$py" ] || py="$(command -v python3)"
            DETAIL="ruff check (backend/ruff.toml)" run_simple ruff "$ROOT/backend" "$py" -m ruff check . --no-cache ;;
        # Correctness and suspicious lints fail; the rest are shown in the log only.
        clippy) DETAIL="clippy -D correctness,suspicious" run_simple clippy "$ROOT/src-tauri" \
            cargo clippy --lib --tests -- -D clippy::correctness -D clippy::suspicious ;;
        cargo)
            DETAIL="cargo test --lib" run_simple cargo "$ROOT/src-tauri" cargo test --lib
            result="$(grep -m1 '^test result:' "$LOGS/cargo.log" 2>/dev/null | sed -E 's/^test result: (ok|FAILED)\. ([0-9]+) passed; ([0-9]+) failed; ([0-9]+) ignored.*/\2 lulus, \3 gagal, \4 ignored/')"
            [ -n "$result" ] && ROWS[${#ROWS[@]}-1]="$(echo "${ROWS[${#ROWS[@]}-1]}" | sed "s/cargo test --lib */$(printf '%-46s' "$result")/")"
            # Ignored tests are named with their reason, never counted as passed.
            grep -E '^test .* \.\.\. ignored' "$LOGS/cargo.log" 2>/dev/null | sed -E 's/^test (.*) \.\.\. ignored,? ?(.*)$/  SKIPPED \1: \2/'
            # The backup opens with the age CLI: run that check when it is installed.
            if command -v age >/dev/null && command -v age-plugin-batchpass >/dev/null; then
                # Both: a password backup (batchpass) and a recovery phrase backup (-i).
                AGE_TEST=storage::backup::tests::the_age_cli_opens_a
                DETAIL="age CLI membuka .arxbackup (password dan recovery phrase)" run_simple age-cli "$ROOT/src-tauri" cargo test --lib "$AGE_TEST" -- --ignored
            else
                echo "  SKIPPED age-cli: butuh CLI age dengan age-plugin-batchpass (brew install age)"
            fi ;;
        *) echo "unknown suite: $suite" >&2; record "$suite" FAIL "suite tidak dikenal" 0 ;;
    esac
done

echo
printf '%-9s %-8s %-46s %6s\n' SUITE STATUS DETAIL WAKTU
for row in "${ROWS[@]}"; do echo "$row"; done
echo "log: $LOGS"
exit $FAILED
