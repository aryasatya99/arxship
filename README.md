# ARXSHIP

ARXSHIP is an AI-native filesystem where files and AI can work together.

This repository is a private-alpha prototype. It is a local desktop app plus a local API. It is not a public beta, a hosted service, or a production deployment.

## Current prototype

A tester can:

- open a local ARXSHIP Drive
- create folders, import files, rename, move, trash, restore, search, and inspect files

Search matches item names only, like Finder (not the folders above an item, and not a path). Trash lists items whose name starts with a dot, marked "hidden name": they come back only with Restore As… under a name without the dot, or are deleted permanently after a confirmation. A restore onto a name that is taken offers Keep Both ("name 2.ext"). Before ARXSHIP opens a Drive file in another app it saves a version first (an APFS clone) and does not open the file if that fails; old versions are removed only by Settings → Version History → Clean up old versions… after a preview and a confirmation (automatic clean-up is off by default). Several items can be selected (⌘-click, ⇧-click, ⌘A) and tagged together, and a listing can be grouped by Kind, Date Modified, Tags, or Folder, kept per folder. See [CHANGELOG.md](CHANGELOG.md).
- extract text from a PDF in the Inspector
- sign in, ask a question about the selected file, folder, or Drive
- turn one clear file request into a typed proposal
- reject that proposal, or accept it into an Agent Workspace
- merge a reviewed Agent Workspace into the Drive
- read version history for a Drive file

The public HTTP API under `/api/v1`, the local SDK, remote Drive, and byte-range reads exist as foundations. They are not the normal Finder workflow.

## Alpha limitations

Read [Known limitations](#known-limitations) before testing. In short: the local vault is trusted storage, automation is not a button in the window, and the in-app backup covers the vault but not Postgres.

## Not in this build

These are not available in this private alpha:

- a public Agent API or a public Automation API
- an Automation screen for creating or running automations
- a native macOS filesystem mount
- a tested cloud AI setup. The code includes optional cloud model integrations, but their SDKs are not in the backend dependency files and have not been tested against a real cloud service. See [Optional cloud model providers](#optional-cloud-model-providers).
- multi-region hosting or a production service level
- a backup of the Postgres data (the in-app backup covers the vault; see [Backup](#backup))

# System requirements

Validated on this machine. The repository does not pin these with an `engines` field or a Rust toolchain file.

| Requirement | What this workspace uses | Required for alpha? |
| --- | --- | --- |
| Desktop | macOS. This private alpha was checked on macOS. Other operating systems are not documented here. | Yes for this alpha |
| Node.js | 26.10.0, with npm 11.19.1 | Yes |
| Rust | rustc and cargo 1.99.0, edition 2021 | Yes |
| Tauri | CLI and libraries at major version 2. The window loads the frontend from port 1420. | Yes |
| Python | 3.14.8. Backend packages are pinned in `backend/requirements.lock` | Yes for Ask and the API |
| Docker | `docker compose` and the Postgres service in `docker-compose.yml` | Yes for Ask and the API |
| PostgreSQL | Image `pgvector/pgvector:pg16`, database `vfs`, published on `127.0.0.1:5432` only | Yes for Ask and the API |
| Ollama | Local server at `http://localhost:11434` | Yes for questions and embeddings |
| Redis | Not used and not defined in Compose | No |
| Xcode | Not pinned in this repository | Tauri on macOS uses the system WebKit. If `npm run tauri dev` reports a missing SDK, follow that message. |

## Backend Python dependencies

`backend/requirements.in` lists the backend's direct dependencies with version ranges. `backend/requirements.lock` pins every package to one exact version. Install from the lock, not from `requirements.in`. The Office template packages (openpyxl, python-pptx and their dependencies) are pinned with hashes in `backend/requirements-office.lock`; install them with `pip install --require-hashes -r requirements-office.lock`.

The commands below create a new virtual environment and install the lock into it. If the target folder already exists, they stop and install nothing. They never change or delete an existing environment.

From `backend`:

```sh
VENV=.venv
if [ -e "$VENV" ]; then
  echo "$VENV already exists. Nothing was installed."
else
  python3.14 -m venv "$VENV" &&
  "$VENV/bin/python" -m pip install --no-deps -r requirements.lock &&
  "$VENV/bin/python" -m pip check
fi
```

- If `backend/.venv` already exists, keep it. To build a second environment from the lock, set `VENV` to a folder that does not exist yet, for example `VENV="$HOME/arxship-venv-lock"`, and run the same block. Then use `"$VENV/bin/python"` wherever this README says `./.venv/bin/python3.14`.
- If a step fails, a partly created folder may be left behind. These commands do not delete it. Either run the block again with a new `VENV` folder that does not exist yet, or inspect the partial folder yourself before you decide what to do with it.
- Start backend tools with `python -m`, as the commands in this README do. The `uvicorn` and `alembic` scripts inside the existing `backend/.venv/bin` point at a folder that no longer exists, so they do not start.

About the lock:

- It was taken from the working environment on this machine: Python 3.14.8 on macOS arm64.
- On 2026-10-20 it was installed into a new virtual environment on that same machine, and `pip check` reported no broken requirements.
- It has not been tested on any other platform or Python version.
- It is not the output of a dependency resolver.
- It has no package hashes, so download integrity relies on HTTPS to PyPI.
- Optional cloud provider SDKs are in neither file. See [Optional cloud model providers](#optional-cloud-model-providers).

## Backend tests

Backend tests never use the development database `vfs` and never read `.env`. Every test script and fixture imports `backend/test_guard.py` first. The guard reads only `ARXSHIP_TEST_DATABASE_URL` (and `ARXSHIP_TEST_MIGRATION_DATABASE_URL` for the owner role) and stops the script, before any connection, when:

- `ARXSHIP_TEST_DATABASE_URL` is not set;
- the database is named `vfs`, or the server is the development server `127.0.0.1:5432`;
- the database name does not contain `test` or `t3`;
- `ARXSHIP_VAULT_ROOT` is the real vault `~/ARXSHIP-Vault`. When it is unset, each run gets an empty temporary vault.

Set up the test database once, from the repository root:

```sh
backend/scripts/setup_test_db.sh
```

It starts a separate container `arxship-test-pg` (same pgvector image) on `127.0.0.1:55433` with its own volume `arxship-test-pg-data`, creates the database `arxship_test` with an owner role and the app role `arxship_app` with the same privileges as in development, and runs `alembic upgrade head`. Random passwords go to `backend/.testdb/` (git-ignored, mode 0600). Running it again is safe: it starts the container and applies new migrations.

Run every suite (backend, frontend, the window in Playwright, SDK, `tsc`, `cargo test --lib`, and the linters) from the repository root. It starts the test container when it is stopped, prints one table, and exits non-zero when a suite fails:

```sh
npm run test:all            # or: scripts/test_all.sh
npm run test:quick          # everything but cargo and clippy
scripts/test_all.sh --only backend
```

The linters, with pinned versions: ESLint (`eslint.config.js`: the recommended JavaScript and typescript-eslint rules), Ruff for the backend (`backend/ruff.toml`, installed from `backend/requirements-dev.lock`: `pip install -r backend/requirements-dev.lock`), and Clippy, where correctness and suspicious lints fail the suite and the rest only show in its log.

`test_ai_security`, `test_embedding`, `test_ingestion`, `test_p2_auth`, and `test_rag` need Ollama with `nomic-embed-text`; `test_rag_generation` also needs `qwen3:4b`. Without them each prints `SKIPPED: butuh Ollama` and the table counts it as skipped, not passed. CI (`.github/workflows/ci.yml`, Ubuntu) runs the same script with a Postgres service container, so these six are skipped there.

To start over, remove the test database and run the setup again: `docker rm -f arxship-test-pg && docker volume rm arxship-test-pg-data && rm -r backend/.testdb`.

What was checked on 2026-10-22: migrations from empty to `e3b9f6c27a14` on the test database, and all 23 backend test scripts pass against it. These results do not show that Ask works end to end against a real vault.

# Project structure

- `src/` is the Finder window: navigation, Inspector, search, Ask, and the merge control.
- `src-tauri/` is the Rust app: the vault, accounts, versions, agent workspace, and automation execution.
- `backend/` is the FastAPI process: Ask, retrieval, `/api/v1`, and remote Drive.
- `sdk/` is a local TypeScript client for `/api/v1`. It is not published.
- `docs/` holds the AI action pipeline design (`AI_ACTION_PIPELINE.md`) and the project audit (`ARXSHIP_AUDIT.md`). `docs/ARXSHIP_MASTER_BLUEPRINT.md` currently contains `.gitignore` rules and a folder sketch, not a product blueprint. Do not edit it as part of setup.
- The Drive vault is the folder `ARXSHIP-Vault` in the signed-in user's home directory. It is not a directory inside this repository.

# First-time setup

Open this project directory locally. The repository has one Git remote, `origin`, a PRIVATE GitHub repository. Keep it private. Its history must not contain secrets (passwords, keys, tokens, `.env` values) or AI-assistant attribution (for example `Co-Authored-By` trailers). Check a commit for both before you push it.

From the repository root:

```sh
npm install
npm run typecheck
npm run build
```

Rust checks, from `src-tauri`:

```sh
cargo check
cargo test --lib
```

Start PostgreSQL from the repository root. This starts only the database service:

```sh
docker compose up -d postgres
```

The Compose service is named `postgres`. The container name is `vfs-postgres`. The image is `pgvector/pgvector:pg16`. The database name is `vfs`. It listens on `127.0.0.1` only and keeps its data in the existing Docker volume `vfs-ai_postgres_data`.

Credentials live only in `.env` at the repository root. That file is git-ignored. Copy `.env.example` to `.env` and fill it in before the first `docker compose up`. Do not copy the values into notes, tickets, or chat.

- `POSTGRES_USER` / `POSTGRES_PASSWORD`: the owner role. Alembic uses it through `MIGRATION_DATABASE_URL`.
- `ARXSHIP_DB_APP_USER` / `ARXSHIP_DB_APP_PASSWORD`: a non-superuser role with row access only. The API uses it through `DATABASE_URL`. It cannot create, alter, or drop tables.

`POSTGRES_PASSWORD` in `.env` only initializes an empty volume. To rotate a password on an existing database, run `ALTER ROLE ... PASSWORD ...` as the owner, then update `.env`.

Apply migrations from `backend`, using the project virtualenv:

```sh
./.venv/bin/python3.14 -m alembic upgrade head
./.venv/bin/python3.14 -m alembic current
```

`alembic current` should print:

```text
e3b9f6c27a14 (head)
```

Do not run `alembic downgrade`. Do not drop or recreate the database.

Ollama is a separate local program. This repository does not install it. The code calls `http://localhost:11434`. The generation model is `qwen3:4b`. The embedding model is `nomic-embed-text`. When the `ollama` command is available:

```sh
ollama pull qwen3:4b
ollama pull nomic-embed-text
ollama list
```

`ollama list` should show both names. If the `ollama` command is missing, the model step is not done.

Start the API from `backend`:

```sh
./.venv/bin/python3.14 -m uvicorn app.main:app --port 8000
```

Leave that process running. The Finder calls `http://localhost:8000/chat` and `http://localhost:8000/chat/action-proposal`.

Launch the desktop app from the repository root, in another terminal:

```sh
npm run tauri dev
```

Tauri runs `npm run dev` first and opens the window against `http://localhost:1420`.

# Database

Ask ARXSHIP and `/api/v1` use PostgreSQL. The Finder Drive itself is the local vault and does not read Postgres to list files.

- Host and port: `127.0.0.1:5432` (loopback only)
- Database: `vfs`
- User: `vfs`
- Migration tool: Alembic, configured by `backend/alembic.ini`
- Head: `e3b9f6c27a14`

Check the connection and the revision without printing the connection string. From `backend`:

```sh
./.venv/bin/python3.14 -c 'from sqlalchemy import text; from app.db.database import engine
with engine.connect() as conn:
    print(conn.execute(text("SELECT version_num FROM alembic_version")).scalar())'
```

Expected output: `e3b9f6c27a14`.

The current database already has local development rows. Do not reset it to "fix" a test.

# Models: Ollama and optional cloud providers

Ollama is the default provider. It is the only provider that has been run with this build.

| Use | Where the code calls | Model |
| --- | --- | --- |
| Answers (Ollama) | `http://localhost:11434/api/generate` | `qwen3:4b` |
| Action draft (Ollama) | the same generate URL | `qwen3:4b` |
| Embeddings for documents | `http://localhost:11434/api/embed` (needs Ollama 0.3.4 or later) | `nomic-embed-text` |
| Embeddings for questions | `http://localhost:11434/api/embeddings` | `nomic-embed-text` |

If Ollama is down or a model is missing:

- A question fails. If the API on port 8000 is still up, the panel says the AI request failed. If port 8000 is down, the panel says the backend is not reachable and names FastAPI, Postgres, and Ollama.
- An explicit single action can still become a proposal from the sentence you typed. The model draft is optional for that path. Accept still writes only the Agent Workspace until you merge.

With Ollama, inference stays on this Mac. It is not a production inference service.

## Optional cloud model providers

The code includes optional integrations for three cloud providers. The Ask panel has a provider menu: Ollama Local (the default), Claude, ChatGPT, and Gemini. The window remembers the last choice. A cloud provider is available only when the API process finds both its Python SDK and its settings. Otherwise the menu shows "Not installed" or "Not configured".

| Provider | Python package | Settings |
| --- | --- | --- |
| Claude | `anthropic` | API key entered in Settings → AI Providers and kept in the macOS keychain (never in `.env`); the app sends it only with requests that choose Claude. Model `claude-sonnet-5-5`. See [docs/F4_CLAUDE.md](docs/F4_CLAUDE.md) |
| ChatGPT | `openai` | `OPENAI_API_KEY` and `ARXSHIP_OPENAI_MODEL` (no default) |
| Gemini | `google-genai` | `GEMINI_API_KEY` and `ARXSHIP_GEMINI_MODEL` (no default) |

- These SDKs are not in `requirements.in` or `requirements.lock`, and they are not installed. No version has been chosen. Choosing compatible versions needs its own review and test.
- These integrations have not been tested against a real cloud service.
- Retrieval always uses Ollama embeddings, so Ask needs Ollama even when a cloud provider writes the answer.

What a cloud provider receives, according to the code path:

- For an answer: your question and up to five retrieved passages from the files in scope.
- For an action draft: your request and up to eight file excerpts of at most 2,000 characters each.

Before sending, the API replaces text that matches its secret and host-path patterns (`backend/app/services/ai_security.py`). This is pattern matching. It does not guarantee that all sensitive information is removed, and it has not been checked end to end with a cloud provider. Other sensitive text in your files is sent as it is. Do not choose a cloud provider for files you would not send to that company.

# Vault

On launch, the app creates `ARXSHIP-Vault` in the home directory if that folder is missing. The Drive files you create live under `documents` inside that folder. The same folder also holds trash, version history, extracted PDF text, forks, agent workspace records, automation records, and the local account session.

Launch creates the folder. It does not restore a folder you deleted. Deleting `ARXSHIP-Vault` drops the Drive files and the local account records that were in it.

Back up that whole folder if you need to keep a private-alpha Drive. Do not hand-edit the JSON records inside it. A partial edit can make a workspace, an action, or a version history unreadable.

The local vault is trusted local storage. It is not cryptographically tamper-proof. Copying the folder is not a tested production backup.

# Account and session

The Sign in button in the window registers and signs in a local account stored with the vault. That account is not a row you create by hand in Postgres.

- Register in the account panel, then the app signs you in.
- Sign out from the same panel.
- The next launch resumes a session that is still valid.
- A session lasts 12 hours. An expired or unknown session is rejected with "Session is not valid". Sign in again.
- Several failed sign-in attempts are briefly blocked. Wait and try again. The app does not show the session token.

In the code, reading and changing Drive files needs a signed-in session: listings, search, metadata, tags, Trash, opening files, version history, text extraction, and creating, renaming, moving, importing, deleting, and restoring items. Signed out, the code lists only the names of the This Mac places: ARXSHIP Vault, Documents, and Downloads. Ask, workspace review, and merge also need a session. Rust and frontend tests check this. How the window behaves signed out has not been checked end to end in the running app. All accounts on this Mac share one Drive. Signing in unlocks the window; it does not give each account its own files.

# Startup

One command starts everything, in order, and waits until each part is healthy:

```sh
npm run app:start      # scripts/arxship.sh start
npm run app:status     # one row per service: state, port, PID, version, Alembic revision
npm run app:stop       # the app and the API (SIGTERM); add --all for Ollama and PostgreSQL
scripts/arxship.sh logs        # the latest API and app log lines
scripts/arxship.sh report --since 14:00   # a redacted file for a bug report (docs/BUG_REPORT.md)
```

`start` starts the `vfs-postgres` container (and Docker Desktop if needed), Ollama, the API on port 8000 from the `main` checkout (log: `backend/var/logs/backend.log`), then the app with `npm run tauri dev` (`--release` runs `src-tauri/target/release/arxship` instead). What already runs is left alone. A step that fails says why and stops. `stop --all` stops Ollama only if `start` started it, and never removes a container or volume. The script never reads `.env`.

To start the parts by hand instead, use separate terminals, in this order.

1. PostgreSQL, from the repository root: `docker compose up -d postgres`
2. Ollama, if it is not already running, with `qwen3:4b` and `nomic-embed-text` present
3. FastAPI, from `backend`: `./.venv/bin/python3.14 -m uvicorn app.main:app --port 8000`
4. The app, from the repository root: `npm run tauri dev`

There is no Redis service. The current Ask and Drive paths do not use it.

The Drive window can open when only step 4 succeeds. Ask needs steps 1 through 3 as well.

# Private alpha quick start

1. Start Postgres, Ollama, and FastAPI as above, then launch ARXSHIP.
2. Register and sign in.
3. Open ARXSHIP Drive.
4. Create a test folder.
5. Import a small PDF into that folder.
6. Search for the file name.
7. Select the PDF, choose Extract Text in the Inspector (Ask uses a PDF's text only after extraction), then Ask a question about that file. A `.txt` or Markdown file needs no extraction; Ask reads it directly.
8. Ask for one rename, with the new name in the sentence.
9. Reject the proposal. The Drive file stays as it was.
10. Ask again and Accept. The status line says the change is in the agent workspace. The Drive file is still unchanged.
11. Open the Inspector. The Agent Workspace section should say changes are pending review.
12. Choose Merge into Primary and confirm Merge.
13. The file now has the new name. Open Version History for it: the history moved with the rename and still lists the import version, marked current. A rename adds no version, because the file's bytes did not change.

Use a test folder. Do not merge a workspace you do not intend to apply.

Steps 4–7 (folder, import, Ask, for a `.txt`) run automatically in `backend/test_ask_e2e.py` against a scratch vault. What only a person can check (the window, sign-in, Keychain, the PDF dialog) is in [docs/ALPHA_MANUAL_CHECKLIST.md](docs/ALPHA_MANUAL_CHECKLIST.md).

# Troubleshooting

| Symptom | Likely cause | Safe action |
| --- | --- | --- |
| Ask says the backend is not reachable at localhost:8000 | FastAPI is not running | From `backend`, start Uvicorn on port 8000. Leave it running. |
| Ask says the AI request failed | Ollama is down, a model is missing, or Postgres is down while the API is up | Check `ollama list` for `qwen3:4b` and `nomic-embed-text`. Check that `vfs-postgres` is running. Read the API terminal. Do not delete the vault. |
| `alembic current` is not `e3b9f6c27a14` | Migrations were not applied | From `backend`, run `./.venv/bin/python3.14 -m alembic upgrade head`, then `alembic current` again. Do not downgrade. |
| The API cannot connect on port 5432 | Postgres is stopped | `docker compose up -d postgres`, then retry. Do not remove the Docker volume. |
| The status line says the vault does not exist, or launch reports a vault error | The home `ARXSHIP-Vault` folder is missing or is not a directory | Launch again so the app can create it. A newly created vault is empty. It does not bring back deleted files. |
| "Session is not valid" | The session expired or was signed out | Sign in again. Reading Drive files needs a session. |
| Accept or an automation reports a version conflict | The Drive file changed after the proposal was captured | Reject or leave the proposal. Ask again so the new version is captured. The app does not overwrite the newer file. |
| Agent Workspace says a proposal is already pending, or refresh is blocked | A proposal or an unmerged workspace change is still open | Reject the pending proposal, or review and merge, before starting another workspace refresh. |
| Merge conflict. Primary was not changed. | The Drive and the workspace disagree | Stop. Do not retry against a guessed version. Inspect Version History. Ask for a new proposal if you still want the change. |
| Remote Drive or `/api/v1` calls fail | The API or Postgres is down, or the caller is not the Drive owner | Start the API. Sign in through the API with that Drive's account. An agent actor header is rejected on purpose. |

# Backup

**In the app:** ⋯ → Settings… → Backup.

- **Back Up…** saves the whole vault to one encrypted `.arxbackup` file (age, passphrase with scrypt) where you choose. The password must pass the account password rules, must not be a recovery key, and cannot be recovered: you confirm that before it starts. A backup saved on this Mac's own disk shows a warning; keep a copy on an external disk or in iCloud too. Links inside the vault are kept. A link that points outside the vault (a Python `.venv` or `node_modules` keeps such links) is left out: the backup still runs, and says afterwards how many links it skipped (the count is in the manifest, never their names). Restore never creates a link that points outside the vault.
- **Verify Backup…** opens a backup with its password and checks every file against its manifest, without unpacking or changing anything. It shows the date, file count, size, version, format, search model, and how many links out of the vault were skipped.
- What is in it: Drive files, versions, Trash, tags, accounts (password hashes, recovery-key hashes), agent and workspace records. Not in it: sessions, sign-in attempts, lock files, the merge journal, Keychain entries, and the Postgres data (Ask's index is rebuilt from the files).
- **Restore…** checks the password and shows the backup's date, file count, size, and app version, then, after you confirm, verifies every file, replaces the vault, and signs you out. The vault it replaced is kept beside it as `ARXSHIP-Vault.before-restore-<UTC time>` until you delete it in Settings. Cancel works until the vault is being replaced. A restore interrupted mid-way is finished or undone the next time ARXSHIP starts.
- Settings shows "Last backup: …" and a reminder when the last backup is more than 7 days old, or there is none.
- Without ARXSHIP: `AGE_PASSPHRASE=… age -d -j batchpass backup.arxbackup | tar x` (age 1.3+), or `age -d` and type the password.

What the app does not back up: the Postgres data described below. After a restore, Ask's index may still hold documents of accounts that only existed after the backup; ARXSHIP offers to remove them once you sign in again, and Settings → **Clean up search index…** counts and removes them on request (see Known limitations #11).

**Operator copies.** Beyond the in-app backup, an operator may also keep:

- the home folder `ARXSHIP-Vault`
- the Postgres data for database `vfs`

Those copies can disagree. The vault is the Drive. Postgres holds Ask documents, chunks, conversations, and remote-drive rows. Copying files, or taking a database dump, is an operator action. It is not a tested production backup, and this repository does not ship a backup script.

# Restore

The vault restore is covered by automated tests (round trip, interrupted restores, hostile archives) and by steps 15–22 of [docs/ALPHA_MANUAL_CHECKLIST.md](docs/ALPHA_MANUAL_CHECKLIST.md). A full restore of the vault together with Postgres has not been validated.

The in-app restore (Settings → Restore…) restores the vault from a `.arxbackup`. There is no in-app restore for a lost database. Putting an old `ARXSHIP-Vault` folder back in the home directory, and restoring a Postgres dump into `vfs`, are manual and independent. This alpha does not promise that those two copies match, and it does not provide point-in-time recovery.

Version History inside the app restores an older revision of a file that is still in the vault. That is file history, not a backup of the machine.

# Rollback

For this alpha, database migrations are applied forward only. Do not run `alembic downgrade`. Do not drop `vfs` to return to an older schema.

A code rollback is returning the project directory to an older copy of the source. Do that only if you know the database head still matches that source. The expected head for this tree is `e3b9f6c27a14`.

Do not reset local data as a rollback.

# Development data reset

There is no supported reset command.

DEVELOPMENT ONLY — THIS DESTROYS LOCAL DATA.

Deleting the home folder `ARXSHIP-Vault`, or removing the Docker volume with a command such as `docker compose down -v`, destroys the Drive and or the database. Neither command is a troubleshooting step. Do not run them against this private-alpha machine. The current database is already in use.

# Known limitations

1. The local vault is trusted local storage.
2. Vault JSON is not cryptographically tamper-proof.
3. Scheduled automation uses one `last_trigger_key` slot.
4. Automation chain depth remains 3.
5. Finder commands that read or change Drive files check the signed-in session in Rust. All local accounts on this Mac share one Drive, so a session shows that someone is signed in, not that the files belong to that account.
6. Audit lines longer than 480 characters may be dropped.
7. Agent and Automation are not public API resources.
8. A native macOS filesystem mount is not part of this alpha. Provisioning for that mount remains blocked.
9. On 2026-10-20, `cargo check` reported six unused-code warnings: five in `src-tauri/src/remote.rs` and one in `src-tauri/src/native_session.rs`. They do not block the window.
10. Automation is not a Finder workflow. The Inspector can show the last automation state. It cannot create or run one.
11. The in-app backup covers the vault only, not Postgres. After restoring an older backup, Postgres can keep Ask index rows (including text excerpts) of accounts created after that backup. Nobody can reach them. They are removed only when you choose to: after the restore, signing in again offers it, and Settings → Clean up search index… does it at any time. Both show the counts first and remove exactly those rows (users, documents, document chunks of accounts the vault no longer has); remote drive tables and other users are never touched, and if the vault's accounts cannot all be read nothing is removed.

Local recovery of an agent mutation is single-vault behavior for that operation record. It is not a distributed exactly-once guarantee.

# Private alpha tester guide

Work in a test folder on ARXSHIP Drive.

- [ ] Register and sign in. Quit and reopen. The account should resume.
- [ ] Create a folder and a file. Rename, move, and search them.
- [ ] Import a PDF. Extract text in the Inspector.
- [ ] Ask a question about the selected file. The answer should not change the file.
- [ ] Ask for one rename. Reject it. Confirm the file name is unchanged.
- [ ] Ask again and Accept. The status should say the agent workspace changed, and the Drive name should stay the same until merge.
- [ ] Open the Inspector and read the Agent Workspace status.
- [ ] Merge into Primary and confirm Merge.
- [ ] Open Version History and confirm the new current version.
- [ ] Change the file in the Drive, then try to accept an older proposal. Expect a conflict, not a silent overwrite.
- [ ] Quit and reopen. The folder and the signed-in session should still be there.

Automation and Remote Drive are advanced operator scenarios. They are not started from the normal Finder menus. Use them only if you are already running those Rust or API paths on purpose.

# Security notes

Sign-in is the authority for agent actions. The window does not let you type another person's identity and have the app honor it.

An action is checked against the signed-in account, the Drive, the workspace, and the granted capability. A stale version conflicts instead of overwriting. Agent changes reach the Drive only through Review and Merge.

Text inside a file, including instructions to ignore rules or to delete everything, is data for the answer. It does not grant a capability and it does not merge into the Drive.

This alpha does not claim a tamper-proof vault, a cryptographic audit log, enterprise compliance, a production service level, distributed exactly-once execution, or public-cloud security.
