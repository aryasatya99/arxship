# Reporting a bug

Write down what happened while it is fresh, then attach one diagnostic file.

## Template

```text
BUG:      what went wrong, in one line
Langkah:  1. …
          2. …
          3. …
Harusnya: what should have happened instead
Kapan:    the time it happened (HH:MM), and whether it happens every time
Lampiran: backend/var/reports/arxship-report-YYYYMMDD-HHMMSS.txt
```

Example:

```text
BUG:      Stop does nothing while Ask is "Thinking…"
Langkah:  1. Ask "summarize this folder" on Projects
          2. Press Stop while it says Thinking…
Harusnya: the card says Stopped. and the answer never appears
Kapan:    14:05, twice out of three tries
```

## The diagnostic file

From the repository root, soon after the bug, with the time it happened (or a little before):

```sh
scripts/arxship.sh report --since 14:00
```

Without `--since` it covers the last hour. A time later than now means yesterday. It prints the path of one text file in `backend/var/reports/` (readable by you only). It holds:

- the app version, the commit and branch, and how many files are changed (not which);
- the service table of `scripts/arxship.sh status` (PostgreSQL and its Alembic revision, Ollama, the API, the app);
- the app log since then (`~/Library/Logs/com.naufalaryasatya.arxship/arxship.log`), with errors in the window listed first;
- the last 80 lines the app printed (`backend/var/logs/tauri.log`);
- the API log since then (`backend/var/logs/backend.log`);
- the PostgreSQL container's log since then.

Everything is redacted before it is written: session ids and bearer tokens, API keys, password, secret, token, cookie and recovery-key values, credentials in URLs, quoted SQL values and `DETAIL`/`STATEMENT` lines (they can hold document text), user file names and quoted names with spaces, request paths past their route, paths under your home folder (the repository's own code paths stay, as `<repo>/…`), your macOS user name, e-mail addresses, and long hex strings. Nothing reads `.env`, the vault, or the Keychain. Still, read the file before you share it.

## Where the logs come from

- The app writes its own log at `~/Library/Logs/com.naufalaryasatya.arxship/arxship.log`: start and stop, panics, and errors in the window (uncaught errors, rejected promises, `console.error`). Levels: refusals a person causes and sees (an invalid or taken name, a wrong password) are INFO, an ended session or a busy vault WARN, real failures ERROR. A window error is logged with its name, message and place only, never the data around it, and its message is scrubbed again in Rust (quoted text, paths, file names, e-mail addresses, tokens). At most 30 window lines a minute. At 1 MiB the file moves to `arxship.log.1` (then `.2`); older lines are dropped.
- The API logs to `backend/var/logs/backend.log` when started with `scripts/arxship.sh start` (timestamped; one older copy is kept past 5 MiB). Ask logs event types, phase durations and error codes only.
- `scripts/arxship.sh logs` shows the latest lines of each.
