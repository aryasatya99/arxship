"""One redacted diagnostic file for a bug report (scripts/arxship.sh report).

Collects versions and the commit, the service status, and the API, app, and
PostgreSQL log lines since a given time, then redacts everything before
writing: tokens and keys, passwords, credentials in URLs, quoted SQL values
(document text), user file names and paths, the home folder, the macOS user
name, and e-mail addresses. Standard library only: this never imports the
app, so it never reads .env. See docs/BUG_REPORT.md.
"""

from __future__ import annotations

import argparse
import datetime as dt
import getpass
import json
import os
import re
import subprocess
from pathlib import Path

MAX_LINES = 400
MAX_LINE_CHARS = 600
CODE_EXTENSIONS = {"py", "rs", "ts", "tsx", "js", "mjs", "cjs", "json", "toml", "sh", "html", "css", "sql"}
DOCUMENT_EXTENSIONS = (
    "txt|md|markdown|pdf|docx?|xlsx?|pptx?|csv|tsv|rtf|odt|ods|pages|numbers|key|png|jpe?g|heic|gif|webp|tiff?|"
    "svg|mov|mp4|m4a|mp3|wav|zip|tar|gz|7z|arxbackup|epub|eml|ics|vcf|log|ya?ml|xml|ini|conf|env"
)

# ---- redaction ----

_SECRET_PATTERNS = [
    (re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\Z)", re.S), "[PRIVATE KEY]"),
    (re.compile(r"\bBearer\s+[^\s\"',;]+", re.I), "Bearer [REDACTED]"),
    (re.compile(r"\bses_[0-9A-Za-z]{8,}"), "[SESSION]"),
    (re.compile(r"\bsk-(?:ant-)?[A-Za-z0-9_-]{8,}"), "[KEY]"),
    (re.compile(r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b"), "[KEY]"),
    (re.compile(r"\bgh[pousr]_[A-Za-z0-9]{20,}\b"), "[KEY]"),
    (re.compile(r"\bxox[abpr]-[A-Za-z0-9-]{10,}"), "[KEY]"),
    (re.compile(r"\bAIza[0-9A-Za-z_-]{20,}"), "[KEY]"),
    (re.compile(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}"), "[TOKEN]"),
    (re.compile(r"\$argon2(?:id|i|d)\$[^\s'\"]+"), "[HASH]"),
    # Credentials inside a URL: scheme://user:password@host
    (re.compile(r"\b([a-z][a-z0-9+.-]*://)[^\s:/@]+:[^\s@/]*@", re.I), r"\1[REDACTED]@"),
    # key = value, key: value, "key": "value"
    (re.compile(
        r"(?i)\b(password|passwd|pwd|passphrase|secret|token|api[_-]?key|access[_-]?key|authorization|cookie|"
        r"session(?:_id)?|recovery[_-]?key)(\"?'?\s*[:=]\s*)(\"[^\"]*\"|'[^']*'|[^\s,;&}]+)"
    ), r"\1\2[REDACTED]"),
    (re.compile(r"\b[0-9a-f]{32,}\b", re.I), "[HEX]"),
    (re.compile(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b"), "[EMAIL]"),
]
# A request line in an access log: keep the route, drop what names files.
_REQUEST = re.compile(r'"(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS) ([^" ]*) (HTTP/[0-9.]+)"')
_PLAIN_SEGMENT = re.compile(r"^[a-z][a-z0-9_-]{0,31}$")
_QUOTED_SQL = re.compile(r"'(?:[^']|'')*'")
_PG_DETAIL = re.compile(r"\b(DETAIL|STATEMENT|CONTEXT|QUERY):(.*)$")
_DOCUMENT = re.compile(rf"[^\s/\\\"'`<>()\[\]{{}}=:,;|]+\.(?:{DOCUMENT_EXTENSIONS})\b", re.I)
_PERCENT = re.compile(r"[^\s/\"']*%[0-9A-Fa-f]{2}[^\s/\"']*")
# A quoted file name may hold spaces: the whole quoted text goes.
_QUOTED_DOCUMENT = re.compile(rf"([\"“`])[^\"”`\n]*\.(?:{DOCUMENT_EXTENSIONS})([\"”`])", re.I)


def _route(path: str) -> str:
    """Keep the plain route segments of a URL path; replace the rest."""
    path = path.split("?", 1)[0]
    kept = []
    for segment in path.strip("/").split("/"):
        if not segment:
            continue
        if not _PLAIN_SEGMENT.match(segment):
            kept.append("[…]")
            break
        kept.append(segment)
    return "/" + "/".join(kept) + ("?[…]" if "?" in path else "")


def redact(text: str, *, home: str | None = None, user: str | None = None, root: str | None = None) -> str:
    """Everything a bug report must not carry, replaced by a marker."""
    home = home if home is not None else str(Path.home())
    user = user if user is not None else getpass.getuser()
    root = root if root is not None else ""
    for pattern, replacement in _SECRET_PATTERNS:
        text = pattern.sub(replacement, text)
    text = _REQUEST.sub(lambda m: f'"{m.group(1)} {_route(m.group(2))} {m.group(3)}"', text)
    lines = []
    for line in text.splitlines():
        detail = _PG_DETAIL.search(line)
        if detail:
            line = line[: detail.start(2)] + " [REDACTED]"
        line = _QUOTED_SQL.sub("'[REDACTED]'", line)
        lines.append(line)
    text = "\n".join(lines)
    # The repository's own code paths stay readable; the rest of home does not.
    if root:
        text = text.replace(root.rstrip("/") + "/", "<repo>/")
    if home and home != "/":
        text = re.sub(re.escape(home.rstrip("/")) + r"(?:/[^\s\"'`<>:,;)]*)?", "~/[PATH]", text)
    text = re.sub(r"/(?:Users|home)/[^/\s\"'`<>]+(?:/[^\s\"'`<>:,;)]*)?", "~/[PATH]", text)
    text = _PERCENT.sub("[…]", text)
    text = _QUOTED_DOCUMENT.sub(r"\1[FILE]\2", text)
    text = _DOCUMENT.sub(lambda m: m.group(0) if m.group(0).rsplit(".", 1)[-1].lower() in CODE_EXTENSIONS else "[FILE]", text)
    if user and len(user) >= 3:
        text = re.sub(rf"(?<![A-Za-z0-9_]){re.escape(user)}(?![A-Za-z0-9_])", "[USER]", text)
    return "\n".join(line if len(line) <= MAX_LINE_CHARS else line[:MAX_LINE_CHARS] + " […]" for line in text.splitlines())


# ---- collecting ----

_BACKEND_TIME = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d[+-]\d{4}) ")
_APP_TIME = re.compile(r"^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?Z) ")


def since_time(value: str, now: dt.datetime) -> dt.datetime:
    """HH:MM today (yesterday if that is still ahead); the last hour if empty."""
    if not value:
        return now - dt.timedelta(hours=1)
    match = re.fullmatch(r"([01]?\d|2[0-3]):([0-5]\d)", value.strip())
    if not match:
        raise SystemExit(f"--since must be HH:MM, not {value!r}")
    moment = now.replace(hour=int(match.group(1)), minute=int(match.group(2)), second=0, microsecond=0)
    return moment - dt.timedelta(days=1) if moment > now else moment


def parse_time(value: str) -> dt.datetime:
    """2026-10-23T05:31:11.123Z or 2026-10-23T12:31:11+0700 (any Python 3)."""
    if value.endswith("Z"):
        value = value[:-1] + "+0000"
    for layout in ("%Y-%m-%dT%H:%M:%S.%f%z", "%Y-%m-%dT%H:%M:%S%z"):
        try:
            return dt.datetime.strptime(value, layout)
        except ValueError:
            continue
    raise ValueError(value)


def lines_since(paths: list[Path], since: dt.datetime, stamp: re.Pattern) -> list[str]:
    """Lines at or after `since`. Untimed lines (a traceback) go with the
    timed line before them."""
    kept: list[str] = []
    for path in paths:
        if not path.is_file():
            continue
        keep = False
        for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
            match = stamp.match(line)
            if match:
                keep = parse_time(match.group(1)) >= since
            if keep:
                kept.append(line)
    return kept[-MAX_LINES:]


def run(command: list[str]) -> str:
    try:
        result = subprocess.run(command, capture_output=True, text=True, timeout=20)
    except (OSError, subprocess.TimeoutExpired):
        return ""
    return (result.stdout + result.stderr).strip() if result.returncode == 0 else ""


def section(title: str, body: str) -> str:
    return f"\n===== {title} =====\n{body.strip() or '(nothing)'}\n"


def build(since_arg: str) -> str:
    root = Path(os.environ.get("ARXSHIP_ROOT", Path(__file__).resolve().parents[1]))
    logs = Path(os.environ.get("ARXSHIP_LOGS", root / "backend" / "var" / "logs"))
    app_log = Path(os.environ.get("ARXSHIP_APP_LOG", Path.home() / "Library/Logs/com.naufalaryasatya.arxship/arxship.log"))
    container = os.environ.get("ARXSHIP_PG_CONTAINER", "vfs-postgres")
    now = dt.datetime.now().astimezone()
    since = since_time(since_arg, now)

    config = json.loads((root / "src-tauri" / "tauri.conf.json").read_text(encoding="utf-8"))
    changed = run(["git", "-C", str(root), "status", "--porcelain", "--untracked-files=no"])
    header = "\n".join([
        f"generated: {now.isoformat(timespec='seconds')}",
        f"since:     {since.isoformat(timespec='seconds')}",
        f"app:       {config.get('productName', 'ARXSHIP')} {config.get('version', '?')}",
        f"commit:    {run(['git', '-C', str(root), 'rev-parse', '--short', 'HEAD']) or '?'}"
        f" on {run(['git', '-C', str(root), 'rev-parse', '--abbrev-ref', 'HEAD']) or '?'}"
        f" ({len(changed.splitlines())} changed files)",
        f"macOS:     {run(['sw_vers', '-productVersion']) or '-'}",
    ])

    app_lines = lines_since([app_log.with_name(app_log.name + ".2"), app_log.with_name(app_log.name + ".1"), app_log],
                            since, _APP_TIME)
    window = [line for line in app_lines if " window: " in line]
    stdout_tail = []
    tauri = logs / "tauri.log"
    if tauri.is_file():
        stdout_tail = tauri.read_text(encoding="utf-8", errors="replace").splitlines()[-80:]
    postgres = run(["docker", "logs", "--timestamps", "--since", since.isoformat(timespec="seconds"), container])

    body = "".join([
        "ARXSHIP bug report (redacted). Check it before sharing.\n",
        section("Versions", header),
        section("Services", os.environ.get("ARXSHIP_STATUS", "")),
        section("Window errors (UI)", "\n".join(window)),
        section("App log", "\n".join(app_lines)),
        section("App output (last 80 lines)", "\n".join(stdout_tail)),
        section("API log", "\n".join(lines_since([logs / "backend.log.1", logs / "backend.log"], since, _BACKEND_TIME))),
        section(f"PostgreSQL log ({container})", "\n".join(postgres.splitlines()[-MAX_LINES:]) if postgres else "(not available)"),
    ])
    return redact(body, root=str(root))


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--since", default="")
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(build(args.since), encoding="utf-8")
    out.chmod(0o600)


if __name__ == "__main__":
    main()
