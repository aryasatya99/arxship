"""scripts/arxship.sh and its bug report.

The report's redaction is checked against synthetic secrets of every kind
it must remove. start / status / stop run against the test database: the
API on a free port with this process's test settings (test_guard), a fake
app, and PostgreSQL and Ollama left out, so nothing touches the real
services. Logs and PID files live in a scratch folder.
"""

import test_guard as _guard  # first: refuses any database but the test one

import contextlib
import datetime as dt
import importlib.util
import os
import shutil
import signal
import socket
import stat
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts" / "arxship.sh"
spec = importlib.util.spec_from_file_location("bug_report", ROOT / "scripts" / "bug_report.py")
bug_report = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bug_report)

HOME = "/Users/somebody"
USER = "somebody"
SECRETS = {
    "session": "ses_" + "ab12" * 16,
    "bearer": "Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
    "anthropic": "sk-ant-api03-SYNTHETICKEY0123456789",
    "openai": "sk-SYNTHETICOPENAI0123456789abcd",
    "github": "ghp_" + "A1b2C3d4E5" * 4,
    "aws": "AKIAABCDEFGHIJKLMNOP",
    "google": "AIza" + "S" * 35,
    "dburl": "postgresql+psycopg://arxship_app:hunter2-synthetic@127.0.0.1:5432/vfs",
    "password": "password=correct-horse-battery",
    "json_password": '"password": "tr0ub4dor&3"',
    "recovery": "recovery_key: ABCD-EFGH-IJKL-MNOP",
    "email": "alice.private@example.com",
    "home": "/Users/somebody/ARXSHIP-Vault/drive/Projects/Q3",
    "document_name": "Q3 salaries.xlsx",
    "pdf": "Medical-results-2026.pdf",
    "sql_text": "'The patient was diagnosed with something private'",
    "detail": "DETAIL:  Key (content_hash)=(confidential body text) already exists.",
    "hex": "3f9a1c2b4d5e6f708192a3b4c5d6e7f80123456789abcdef",
    "argon": "$argon2id$v=19$m=65536,t=3,p=4$c2FsdHNhbHQ$aGFzaGhhc2g",
    "pem": "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n-----END PRIVATE KEY-----",
}
LEAKS = ["ab12ab12", "SflKxwRJ", "SYNTHETICKEY", "SYNTHETICOPENAI", "A1b2C3d4E5", "AKIAABCDEFGHIJKLMNOP", "SSSSSSSSSS",
         "hunter2", "correct-horse", "tr0ub4dor", "ABCD-EFGH", "alice.private", "somebody", "ARXSHIP-Vault/drive",
         "salaries", "Medical-results", "diagnosed", "confidential body", "3f9a1c2b4d5e6f70", "aGFzaGhhc2g",
         "MIIEvQIBADAN", "Projects/Q3", "brief.txt", "Diary", "Q3 ", "Lawyer", "Final plan"]


def synthetic_log() -> str:
    return "\n".join([
        f"2026-10-23T10:00:00+0700 INFO uvicorn.access: 127.0.0.1:5000 - \"GET /remote/drives/abc/files/Projects%2Fbrief.txt?token={SECRETS['session']} HTTP/1.1\" 200",
        "2026-10-23T10:00:01+0700 INFO uvicorn.access: 127.0.0.1:5000 - \"POST /chat/stream HTTP/1.1\" 200",
        "2026-10-23T10:00:02+0700 WARNING arxship.api: POST /chat failed with 503: ProviderUnavailable | at main.py:412:chat > rag_service.py:88:generate",
        f"Authorization: {SECRETS['bearer']}",
        f"keys {SECRETS['anthropic']} {SECRETS['openai']} {SECRETS['github']} {SECRETS['aws']} {SECRETS['google']}",
        f"connect {SECRETS['dburl']} with {SECRETS['password']} and {SECRETS['json_password']}, {SECRETS['recovery']}",
        f"mail {SECRETS['email']} home {SECRETS['home']} and {HOME}/Desktop/Diary 2026.txt",
        f"File \"{ROOT}/backend/app/main.py\", line 412, in chat",
        f"opened \"{SECRETS['document_name']}\" and {SECRETS['pdf']}",
        f"ERROR:  duplicate key at INSERT VALUES ({SECRETS['sql_text']})",
        SECRETS["detail"],
        "STATEMENT:  INSERT INTO documents VALUES ('secret')",
        f"digest {SECRETS['hex']} hash {SECRETS['argon']}",
        SECRETS["pem"],
        f"user {USER} did it, session {SECRETS['session']}",
        "renamed “Notes for Lawyer.docx” to `Final plan v2.pages`",
    ])


def test_redaction_removes_every_kind_of_secret_and_keeps_what_debugs():
    out = bug_report.redact(synthetic_log(), home=HOME, user=USER, root=str(ROOT))
    for leak in LEAKS:
        assert leak not in out, (leak, out)
    for kept in ["POST /chat/stream HTTP/1.1", "ProviderUnavailable", "main.py:412:chat", "rag_service.py:88:generate",
                 "<repo>/backend/app/main.py", "2026-10-23T10:00:02+0700", "GET /remote/drives/abc/files/[…]", "[USER]",
                 "[SESSION]", "[KEY]", "[REDACTED]@127.0.0.1", "[EMAIL]", "[FILE]", "[PRIVATE KEY]", "~/[PATH]"]:
        assert kept in out, (kept, out)


def test_since_parsing():
    now = dt.datetime(2026, 10, 23, 12, 0, tzinfo=dt.timezone(dt.timedelta(hours=7)))
    assert bug_report.since_time("10:30", now) == now.replace(hour=10, minute=30)
    assert bug_report.since_time("13:00", now) == now.replace(hour=13) - dt.timedelta(days=1), "a later time is yesterday"
    assert bug_report.since_time("", now) == now - dt.timedelta(hours=1)
    for bad in ["25:00", "10.30", "noon"]:
        try:
            bug_report.since_time(bad, now)
        except SystemExit:
            continue
        raise AssertionError(bad)
    assert bug_report.parse_time("2026-10-23T05:31:11.123Z") == dt.datetime(2026, 10, 23, 5, 31, 11, 123000, tzinfo=dt.timezone.utc)
    assert bug_report.parse_time("2026-10-23T12:31:11+0700").utcoffset() == dt.timedelta(hours=7)


def run_script(*args, env=None, timeout=120):
    return subprocess.run([str(SCRIPT), *args], capture_output=True, text=True, timeout=timeout,
                          env={**os.environ, **(env or {})})


def test_report_is_one_redacted_file_of_the_chosen_window():
    scratch = Path(tempfile.mkdtemp(prefix="arxship-report-"))
    try:
        logs = scratch / "var" / "logs"
        app_dir = scratch / "applogs"
        logs.mkdir(parents=True)
        app_dir.mkdir()
        local = dt.datetime.now().astimezone()
        old = (local - dt.timedelta(hours=3)).strftime("%Y-%m-%dT%H:%M:%S%z")
        recent = (local - dt.timedelta(minutes=1)).strftime("%Y-%m-%dT%H:%M:%S%z")
        (logs / "backend.log").write_text(
            f"{old} INFO uvicorn.access: OLDLINE-should-not-appear\n"
            + synthetic_log().replace("2026-10-23T10:00:00+0700", recent).replace("2026-10-23T10:00:01+0700", recent)
            .replace("2026-10-23T10:00:02+0700", recent) + "\n")
        utc_recent = (dt.datetime.now(dt.timezone.utc) - dt.timedelta(minutes=1)).strftime("%Y-%m-%dT%H:%M:%S.000Z")
        (app_dir / "arxship.log").write_text(
            f"{utc_recent} INFO app: started ARXSHIP 0.1.0 (pid 1)\n"
            f"{utc_recent} ERROR window: error TypeError: x is undefined at <app>/main.ts:10:5 token {SECRETS['session']}\n")
        (logs / "tauri.log").write_text(f"compiling... {HOME}/Projects/arxship\n")
        since = (local - dt.timedelta(minutes=30)).strftime("%H:%M")
        result = run_script("report", "--since", since, env={
            "ARXSHIP_VAR": str(scratch / "var"), "ARXSHIP_APP_LOG_DIR": str(app_dir),
            "ARXSHIP_PG_CONTAINER": "arxship-no-such-container", "ARXSHIP_OLLAMA_URL": "http://127.0.0.1:9",
            "ARXSHIP_API_PORT": str(free_port()), "HOME": HOME, "USER": USER, "LOGNAME": USER,
        })
        assert result.returncode == 0, result.stderr + result.stdout
        path = Path(result.stdout.split("Report: ", 1)[1].split("\n", 1)[0].strip())
        assert path.parent == scratch / "var" / "reports", path
        assert stat.S_IMODE(path.stat().st_mode) == 0o600, oct(path.stat().st_mode)
        text = path.read_text()
        for title in ["Versions", "Services", "Window errors (UI)", "App log", "App output", "API log", "PostgreSQL log"]:
            assert f"===== {title}" in text, (title, text)
        assert "OLDLINE" not in text, "a line before --since was included"
        assert "error TypeError: x is undefined at <app>/main.ts:10:5" in text, text
        assert "SERVICE" in text and "api" in text, text
        for leak in LEAKS:
            assert leak not in text, (leak, text)
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


def free_port() -> int:
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except OSError:
        return False
    return True


@contextlib.contextmanager
def always_stopped(env: dict):
    """Run arxship.sh starts inside this: whatever happens in the block, the
    processes they started (the PID files in ARXSHIP_VAR/run) are stopped
    with the script, then by signal if the script could not, and checked."""
    run_dir = Path(env["ARXSHIP_VAR"]) / "run"
    seen: set[int] = set()

    def started_pids() -> set[int]:
        pids = set()
        for pid_file in run_dir.glob("*.pid") if run_dir.is_dir() else []:
            with contextlib.suppress(ValueError, OSError):
                pids.add(int(pid_file.read_text().strip()))
        return pids

    try:
        yield
    finally:
        seen |= started_pids()
        with contextlib.suppress(Exception):
            run_script("stop", env=env)
        for pid in seen:
            for sent in (signal.SIGTERM, signal.SIGKILL):
                if not alive(pid):
                    break
                with contextlib.suppress(OSError):
                    os.killpg(pid, sent)
                deadline = time.monotonic() + 5
                while time.monotonic() < deadline and alive(pid):
                    time.sleep(0.1)
        left = sorted(pid for pid in seen if alive(pid))
        assert not left, f"processes started by this test are still running: {left}"


def test_start_status_and_stop_against_the_test_database():
    scratch = Path(tempfile.mkdtemp(prefix="arxship-sh-"))
    port = free_port()
    app_log = scratch / "applogs"
    env = {
        "ARXSHIP_VAR": str(scratch / "var"),
        "ARXSHIP_APP_LOG_DIR": str(app_log),
        "ARXSHIP_API_PORT": str(port),
        "ARXSHIP_SKIP": "postgres,ollama",
        "ARXSHIP_OLLAMA_URL": "http://127.0.0.1:9",
        "ARXSHIP_PG_CONTAINER": "arxship-no-such-container",
        "ARXSHIP_PYTHON": sys.executable,
        # A stand-in app: says it started, then waits like the real one.
        "ARXSHIP_APP_CMD": f'mkdir -p "{app_log}" && echo "$(date -u +%Y-%m-%dT%H:%M:%S.000Z) INFO app: started fake" >> "{app_log}/arxship.log" && exec sleep 300',
    }
    try:
        with always_stopped(env):
            check_start_status_and_stop(env, scratch, port)
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


def check_start_status_and_stop(env: dict, scratch: Path, port: int) -> None:
    started = run_script("start", "--any-branch", env=env)
    assert started.returncode == 0, started.stdout + started.stderr
    assert f"API ready on :{port}" in started.stdout and "app started" in started.stdout, started.stdout
    run_dir = scratch / "var" / "run"
    api_pid, app_pid = (int((run_dir / f"{name}.pid").read_text()) for name in ("api", "app"))
    assert alive(api_pid) and alive(app_pid)
    assert "started by arxship.sh" in (scratch / "var" / "logs" / "backend.log").read_text()

    again = run_script("start", "--any-branch", env=env)
    assert again.returncode == 0 and "API already running" in again.stdout and "app already running" in again.stdout, again.stdout

    status = run_script("status", env=env)
    assert status.returncode == 0, status.stderr
    rows = {line.split()[0]: line.split() for line in status.stdout.splitlines()[1:] if line.strip()}
    assert rows["api"][1:4] == ["running", str(port), str(api_pid)], status.stdout
    assert rows["app"][1] == "running" and rows["app"][3] == str(app_pid), status.stdout
    assert rows["ollama"][1] == "stopped", status.stdout

    logs = run_script("logs", "-n", "5", env=env)
    assert logs.returncode == 0 and "backend.log" in logs.stdout and "app: started fake" in logs.stdout, logs.stdout

    stopped = run_script("stop", env=env)
    assert stopped.returncode == 0, stopped.stdout + stopped.stderr
    assert "app stopped" in stopped.stdout and "API stopped" in stopped.stdout, stopped.stdout
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline and (alive(api_pid) or alive(app_pid)):
        time.sleep(0.1)
    assert not alive(api_pid) and not alive(app_pid), "SIGTERM did not end the process groups"
    assert "shutdown" in (scratch / "var" / "logs" / "backend.log").read_text().lower(), "the API shut down cleanly"
    assert not (run_dir / "api.pid").exists() and not (run_dir / "app.pid").exists()

    twice = run_script("stop", env=env)
    assert twice.returncode == 0 and "not running" in twice.stdout, twice.stdout


def test_a_failing_test_still_stops_the_api_it_started():
    """The guard every start here runs under: a test that fails after
    starting the API must not leave it running (it once left five)."""
    scratch = Path(tempfile.mkdtemp(prefix="arxship-sh-guard-"))
    port = free_port()
    env = {
        "ARXSHIP_VAR": str(scratch / "var"), "ARXSHIP_API_PORT": str(port),
        "ARXSHIP_SKIP": "postgres,ollama,app", "ARXSHIP_PG_CONTAINER": "arxship-no-such-container",
        "ARXSHIP_PYTHON": sys.executable,
    }
    api_pid = None
    try:
        with always_stopped(env):
            started = run_script("start", "--any-branch", env=env)
            assert started.returncode == 0, started.stdout + started.stderr
            api_pid = int((scratch / "var" / "run" / "api.pid").read_text())
            assert alive(api_pid)
            raise RuntimeError("a test failing after start")
    except RuntimeError as failure:
        assert str(failure) == "a test failing after start", "the test's own failure is not hidden"
    else:
        raise AssertionError("the failure was swallowed")
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
    assert api_pid is not None and not alive(api_pid), "the API outlived its failing test"
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", port))  # the port is free again


def test_start_fails_with_a_clear_message():
    scratch = Path(tempfile.mkdtemp(prefix="arxship-sh-fail-"))
    try:
        result = run_script("start", "--any-branch", env={
            "ARXSHIP_VAR": str(scratch), "ARXSHIP_SKIP": "postgres,ollama,app", "ARXSHIP_API_PORT": str(free_port()),
            "ARXSHIP_PYTHON": str(scratch / "no-python"),
        })
        assert result.returncode == 1, result
        assert "No backend virtualenv" in result.stderr, result.stderr

        # Without --any-branch: refused off main. On main it really starts
        # the API, so it runs under the guard like every start.
        env = {"ARXSHIP_VAR": str(scratch), "ARXSHIP_SKIP": "postgres,ollama,app",
               "ARXSHIP_API_PORT": str(free_port()), "ARXSHIP_PG_CONTAINER": "x"}
        with always_stopped(env):
            result = run_script("start", env=env)
        branch = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--abbrev-ref", "HEAD"], capture_output=True, text=True).stdout.strip()
        if branch != "main":
            assert result.returncode == 1 and "not main" in result.stderr, result.stderr

        assert run_script("frobnicate").returncode == 2
        assert run_script("stop", "--nope", env={"ARXSHIP_VAR": str(scratch)}).returncode == 1
    finally:
        shutil.rmtree(scratch, ignore_errors=True)


TESTS = [value for name, value in globals().items() if name.startswith("test_")]
for test in TESTS:
    test()
    print(f"ok {test.__name__}")
print(f"{len(TESTS)} passed")
