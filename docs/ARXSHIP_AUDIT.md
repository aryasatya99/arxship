# ARXSHIP — Project Audit & Technical Discovery

Audit date: 2026-10-20. Working tree: `~/Projects/arxship`, branch `main`, one commit (`3b3042c chore: establish ARXSHIP baseline`) plus **123 uncommitted changed or untracked paths**. Nearly all the current product lives only in the working tree.

Scope and method: source, config, migrations, tests, and docs were read. Every check in section H was actually run. Nothing in the project was changed except adding this file. The real vault (`~/ARXSHIP-Vault`), the Keychain, and the Postgres data were not touched. Secrets are named by file and type only.

How to read the statuses: **"Implemented and verified"** means automated tests run during this audit passed against the real code paths (Rust on temporary vaults, TS modules in Node, backend routes on in-memory SQLite). **Nothing was verified end-to-end through the running desktop window.** Postgres, Ollama, and the API were all offline, and launching the app touches the real Keychain and WebKit storage (see section H).

## Updates since the audit (2026-10-20)

- **Backend dependencies (F2):** `backend/requirements.in` (direct dependencies with ranges) and `backend/requirements.lock` (32 exact pins taken from `backend/.venv`, Python 3.14.8, macOS arm64, no hashes) were added. Checked: install into a new virtual environment on this machine, `pip check`, `app.main` import with a placeholder database URL, `alembic heads`, and the 10 backend test scripts that need no external service.
- **Still not verified:** the PostgreSQL/pgvector paths (8 test scripts), the Ollama path (`test_embedding`), migrations against a real database, Ask end to end, and the optional cloud providers (Claude, ChatGPT, Gemini). Their SDKs are not installed or pinned.
- **Old virtual environment:** the `uvicorn` and `alembic` scripts in `backend/.venv/bin` still point at a folder that no longer exists, so they do not start. `python -m uvicorn` and `python -m alembic` work.
- **Old development credential (G1):** a development database credential was found in tracked files of the baseline commit `3b3042c` (`docker-compose.yml`, `backend/app/db/database.py`, `backend/alembic.ini`), so it remains in the project's Git history. It needs separate security handling. No rotation or history change has been done.

---

## A. Executive Summary

**What it is.** ARXSHIP is a macOS desktop app (Tauri 2: Rust core plus TypeScript UI) that presents a Finder-like "Drive" stored in a local vault folder (`~/ARXSHIP-Vault`). It adds:

- local accounts and sessions
- per-file version history
- Trash, tags, and forks
- an "Ask ARXSHIP" panel that answers questions about selected files using RAG (FastAPI + Postgres/pgvector + Ollama)
- an AI action pipeline where model output can only become a typed proposal. That proposal is validated in Rust, accepted into an isolated Agent Workspace, and merged into the Drive only by the user.

There is also a separate HTTP "Remote Drive" and public API (`/api/v1`) with a TypeScript SDK. That remote side is a foundation, not wired into the UI. README (lines 1–35) calls it a *private-alpha prototype*, and the code agrees.

**Maturity: late prototype / private alpha.** The local Drive core is unusually defensive and heavily tested:

- Rust: 466 tests passing, 2 deliberately ignored.
- Frontend: 19 TS test files passing.
- SDK: 6 tests passing.
- Backend: 11 of 19 runnable backend scripts passing (the other 8 failed only because Postgres was down).

The project around that core is fragile: almost nothing is committed, there is no backend dependency manifest, there is no CI, the docs have drifted from the code, and two modules are very large (Rust `storage.rs` and TS `main.ts`).

**Strengths**
- A clear security model (UI → Rust is the authority; model output is untrusted data), enforced in code and covered by adversarial tests (e.g. 49 hostile proposals in `storage.rs`).
- Session tokens stay in Rust and the Keychain, never in the webview (`src-tauri/src/native_session.rs`, `api_proxy.rs`). The CSP is strict (`tauri.conf.json`).
- Every Finder mutation is session-gated and audited (`src-tauri/src/commands/mod.rs:68-500`).
- PDF/DOCX parsing runs in a sandboxed, resource-capped worker process (`extract_worker.rs`).

**Biggest risks**
1. **Work-loss risk:** about 70k lines of current work exist only as uncommitted files, with no remote and one baseline commit.
2. **Backend not reproducible:** there is no `requirements.txt`/`pyproject`. The only working environment is `backend/.venv` on this machine (README says so).
3. **Ask/RAG was not verifiable today:** Docker, Postgres, Ollama, and the API were down, so every DB-backed test failed on connection refused.
4. **Docs drift:** the README gives the wrong migration head and a stale security limitation, says "no cloud AI" while the code ships cloud providers, and the "Master Blueprint" doc holds no blueprint content.
5. **Maintainability:** `storage.rs` is 27,651 lines (about 10.8k production; one `impl` spans lines 1385–8781), `agent_action.rs` is 5,229, and `main.ts` is 5,542 lines with about 180 functions.

---

## B. Project Structure

```
arxship/
├── index.html                 Finder window markup (Vite entry)
├── src/                       TypeScript UI (no framework, DOM + innerHTML templates)
│   ├── main.ts                5.5k-line app controller: all UI wiring, ~180 functions
│   ├── navigation.ts drag.ts open.ts search.ts tags.ts versions.ts forks.ts
│   ├── inspector.ts           Inspector markup helpers, escapeHtml
│   ├── auth.ts authState.ts passwordPolicy.ts password-policy.json (+ .vectors.json)
│   ├── ask.ts askAction.ts agentAction.ts providers.ts workspaceReview.ts
│   ├── remote.ts              ORPHAN — imported only by remote.test.ts
│   ├── *.test.ts              19 Node-run test files (Node 26 strips types)
│   ├── styles.css             2.2k lines
│   └── *.backup*, styles-finder-v1-backup.css   stale backups (git-ignored)
├── src-tauri/                 Rust desktop core (crate arxship / arxship_lib)
│   ├── src/main.rs            entry: extract-worker mode, else lib::run()
│   ├── src/lib.rs             Tauri builder, plugin init, 94 registered commands
│   ├── src/commands/mod.rs    IPC boundary: session gate + audit wrapper (2.9k)
│   ├── src/storage.rs         vault engine: paths, Drive ops, versions, trash, forks,
│   │                          workspaces, merge journal, RAG source collection (27.6k)
│   │   ├── identity.rs        (#[path]) accounts, sessions, Keychain, rescue/recovery
│   │   ├── tags.rs            (#[path]) tags
│   │   └── agent_action.rs    (#[path]) typed proposals, accept state machine, automations
│   ├── src/native_session.rs  in-process session holder; token never reaches webview
│   ├── src/api_proxy.rs       Rust → FastAPI /chat, /chat/action-proposal (fixed URL)
│   ├── src/drive.rs           DriveService facade used by commands
│   ├── src/document_text.rs   PDF (lopdf) / DOCX (own ZIP reader) / text extraction
│   ├── src/extract_worker.rs  sandboxed subprocess for parsing
│   ├── src/open_policy.rs     which files may be opened with the OS
│   ├── src/owner_auth.rs      Touch ID / Mac password via LocalAuthentication
│   ├── src/password_policy.rs shared policy with TS
│   ├── src/remote.rs          Tauri commands for Remote Drive HTTP API
│   ├── src/mount.rs, mount/macos_mount.rs, cache.rs   NOT WIRED: no command uses them
│   ├── macos-fskit/           FSKit extension sources (Swift/C) + built .app (ignored)
│   ├── capabilities/default.json   window permissions only
│   ├── tauri.conf.json        CSP, window, bundle
│   └── src/lib.rs.backup-filesystem  stale backup
├── backend/                   FastAPI service (Python 3.14 venv, no manifest)
│   ├── app/main.py            app, middleware, /chat, /chat/action-proposal, /ai/providers
│   ├── app/routes/            documents.py (/documents/upload), remote_drive.py (/remote/*),
│   │                          public_api.py (/api/v1/*)
│   ├── app/services/          rag_service, document_service (indexing), embedding_service,
│   │                          rag_scope, ai_security (redaction), action_proposal,
│   │                          arxship_session (reads vault session files), remote_drive,
│   │                          storage_provider, file_parser, ai_providers/{ollama,claude,chatgpt,gemini}
│   ├── app/models/            User, Document, DocumentChunk (Vector(768)), Conversation,
│   │                          Message (orphaned), remote_drive models
│   ├── alembic/versions/      11 linear migrations, head e3b9f6c27a14
│   ├── test_*.py              20 script-style tests (no pytest), fixtures rag_/session_fixture.py
│   └── storage/uploads/       one leftover .txt (git-ignored)
├── sdk/                       @arxship/sdk — private TS client for /api/v1
├── docs/                      AI_ACTION_PIPELINE.md (accurate, detailed), ARXSHIP_MASTER_BLUEPRINT.md
│                              (contains a pasted .gitignore + tree, no blueprint), this file
├── app/services/chat_service.py   ORPHAN, tracked: old "VFS AI" chat service at repo root
├── docker-compose.yml         Postgres (pgvector:pg16) on 127.0.0.1:5432, external volume
├── .env (git-ignored, 0600) / .env.example
└── index-finder-v*.backup.html, index.html.backup, styles-finder-v2.backup.css   stale backups
```

**Dependency relationships (Rust):** `lib.rs` → `commands` → `drive` → `storage` (+ identity/tags/agent_action) → `document_text`/`extract_worker`/`owner_auth`/`password_policy`. `remote` is used by `drive`, `mount`, `native_session`, and `lib`. `mount` has **no dependents**, and `cache` is used only by `mount`, so both compile but are unreachable from the app.

**Frontend:** `main.ts` imports every module except `remote.ts`. `agentAction.ts` is used via `askAction.ts`.

---

## C. Technology Stack

| Technology | Purpose | Evidence |
|---|---|---|
| TypeScript ~6.0.3, Vite ^8 | UI language and bundler (dev server :1420) | `package.json`, `vite.config.ts` |
| No UI framework | Plain DOM + template strings + `escapeHtml` | `src/main.ts`, `src/inspector.ts:184` |
| Tauri 2 (`@tauri-apps/api`, plugins dialog, opener) | Desktop shell and IPC | `package.json`, `src-tauri/Cargo.toml`, `lib.rs` |
| Rust 2021 (rustc 1.99 per README) | Vault engine, auth, IPC commands | `src-tauri/Cargo.toml` |
| argon2, sha2, getrandom, zeroize | Password hashing, ids/tokens, wiping secrets | `Cargo.toml` |
| lopdf, miniz_oxide, quick-xml | PDF/DOCX text extraction | `Cargo.toml`, `document_text.rs` |
| ureq 2 | Rust HTTP client to local API | `api_proxy.rs`, `remote.rs` |
| objc2 + LocalAuthentication | Touch ID / Mac password for account rescue | `Cargo.toml`, `owner_auth.rs` |
| macOS `security` CLI | Keychain storage of the resume session | `identity.rs:1958-2060` |
| FSKit (Swift) | Native mount extension, **not wired** | `src-tauri/macos-fskit/`, `mount/macos_mount.rs` |
| Python 3.14, FastAPI 0.142, Uvicorn 0.54, Pydantic 2 | Local API | `backend/.venv` (`pip list`), `backend/app/main.py` |
| SQLAlchemy 2.1, Alembic 1.20, psycopg 3 | ORM and migrations | `.venv`, `backend/alembic/` |
| PostgreSQL 16 + pgvector (Docker) | Ask documents/chunks, remote drive | `docker-compose.yml`, `models/document_chunk.py:32` |
| Ollama `qwen3:4b`, `nomic-embed-text` (768-d) | Generation and embeddings | `ai_providers/ollama.py:10`, `embedding_service.py:9-17` |
| Claude / OpenAI / Gemini providers | Optional cloud generation | `ai_providers/*.py`. **SDK packages not installed**, so they report "Not installed" |
| pypdf, python-docx | Backend parsing for `/documents/upload` | `file_parser.py` |
| argon2-cffi | Remote/public API password hashing | `services/remote_drive.py:22` |
| Test tooling | Rust `#[test]`; Node scripts; Python scripts (no pytest); SDK node test | see H |
| Lint/format/CI | **None found** (no ESLint, Prettier, ruff, clippy config, CI workflow) | repo root |

---

## D. Feature Completion Matrix

| Feature | Evidence / Files | Current Implementation | Status | Verification | Missing Work |
|---|---|---|---|---|---|
| Vault init (`~/ARXSHIP-Vault`) | `commands/mod.rs:41`, `storage.rs:1385+` | Creates the vault folder and subfolders, confined paths | Implemented and verified | Rust tests (temp vault) | GUI run not done |
| Browse Drive / This Mac (Documents, Downloads) | `commands/mod.rs:53-66`, `storage.rs:1598-1731`, `navigation.ts` | Session-gated listing. Signed-out shows only 3 place names | Implemented and verified | Rust + `navigation.test.ts`, `finderLock.test.ts` | — |
| Create folder / rename / move / drag-drop / trash / restore | `commands/mod.rs:195-290`, `drag.ts` | Audited, session-gated mutations | Implemented and verified | Rust tests, `drag.test.ts` | GUI E2E |
| Import files (picker, native drop) | `commands/mod.rs:627-668` | Drop paths held in Rust, never in the webview | Implemented and verified | Rust tests | GUI E2E |
| Search (name, scopes, `tag:`) | `search.ts`, `storage.rs` | Session-gated search | Implemented and verified | `search.test.ts`, Rust | — |
| Tags | `tags.rs`, `tags.ts` | Per-item tags, tag map, filter | Implemented and verified | Rust, `tags.test.ts` (3) | — |
| Inspector / metadata / open with OS | `inspector.ts`, `open.ts`, `open_policy.rs` | Executable-safety policy on open | Implemented and verified | Rust (4 open_policy), `open.test.ts`, `inspector.test.ts` | — |
| Document text extraction (PDF/DOCX/TXT) | `document_text.rs`, `extract_worker.rs` | Sandboxed worker, sidecar with hashes | Implemented and verified | Rust (8+6 tests) | — |
| Version history (list, preview, restore) | `versions.ts`, `storage.rs` | Hash-checked restore, optional capture | Implemented and verified | Rust, `versions.test.ts` (10) | — |
| Forks (read-only snapshots) | `forks.ts`, `storage.rs` | Create, list, read, discard | Implemented and verified | Rust, `forks.test.ts` (4) | — |
| Local accounts: register, sign in/out, resume, lockout, 12h TTL | `identity.rs`, `native_session.rs`, `auth.ts`, `authState.ts` | Argon2, session hash in vault, token in Keychain | Implemented and verified (logic) | Rust (26 native_session + storage), `auth/authState` tests | Keychain path is `#[cfg(not(test))]`, so it is not covered by tests |
| Password policy shared TS↔Rust | `password-policy.json`, `.vectors.json` | Shared vectors | Implemented and verified | Rust (8), `passwordPolicy.test.ts` (9) | — |
| Recovery key / Mac-owner rescue | `identity.rs`, `owner_auth.rs` | LocalAuthentication prompt | Implemented, not verified | Logic tests only. The Touch ID path can't run in tests | Manual test on a scratch vault |
| Multi-account isolation | `commands/mod.rs:68-75` comment | **All accounts on a Mac share one Drive** by design | Partially implemented | Code comment | Product decision |
| Ask ARXSHIP (RAG Q&A) | `ask.ts`, `api_proxy.rs`, `backend/app/main.py:285`, `rag_service.py`, `document_service.py` | Scoped, redacted, fenced, per-request indexing | Implemented, not verified | DB-free tests pass (`test_rag_scope`, `test_index_limits`). DB tests **failed: Postgres refused connection**. Ollama down | Run with Postgres + Ollama up |
| AI provider choice | `providers.ts`, `ai_providers/` | Ollama default. Claude/OpenAI/Gemini code paths | Partially implemented | `test_ai_providers.py` (9) passes with stubs | Cloud SDKs not installed. README says no cloud AI (decision needed) |
| Action proposal → review → accept to workspace | `askAction.ts`, `agent_action.rs`, `/chat/action-proposal` | Typed schema, validation, CAS state machine | Implemented and verified (Rust/UI logic) | Rust adversarial tests, `askAction.test.ts` (45), `test_action_proposal.py` (8) | Model draft path needs Ollama. GUI E2E |
| Workspace review, diff, merge into Drive | `workspaceReview.ts`, `storage.rs` merge journal | Preflight, three-way merge, journal recovery | Implemented and verified | Rust, `workspaceReview.test.ts` (10) | GUI E2E |
| Automations (scheduled/change triggers) | `agent_action.rs`, commands `create/run_automation` | Rust engine. Inspector shows state only | Partially implemented (no UI to create/run) | Rust tests | README says it's not a Finder workflow |
| Audit log (vault) | `commands/mod.rs:79-190` | One line per mutation, append-only file | Implemented and verified | `commands::audit_tests` | Not tamper-proof (documented) |
| Remote Drive HTTP API (`/remote`) + Tauri `remote_*` commands | `routes/remote_drive.py`, `services/remote_drive.py`, `remote.rs` | Users, sessions, drives, versions, blobs | Implemented, not verified against Postgres | `test_remote_drive.py`, `test_sync.py` pass on SQLite | **No UI.** `remote.ts` is orphaned. `remote_list_changes` command referenced in `remote.ts:22,91` is not registered |
| Public API `/api/v1` + SDK | `routes/public_api.py`, `sdk/` | Idempotency keys, generations, ranges, pagination, rate limit | Implemented, not verified against Postgres | `test_public_api.py` (4), `test_byte_range.py`, SDK tests (6, mocked fetch) | Postgres run. Concurrency test |
| Storage providers (object storage) | `services/storage_provider.py` | Local blob root registry | Implemented, not verified | `test_storage_provider.py` (6) | Only local provider evident |
| `/documents/upload` | `routes/documents.py` | Parse upload, index for Ask | Implemented, not verified | No client calls it (grep of `src/`, `sdk/`, Rust) | Remove, or isolate the parser |
| Conversation history | `models/conversation.py`, `message.py`, `main.py:223` | Tables exist. `conversation_id` accepted and ignored | UI only / placeholder (data model only) | Grep: no reads/writes | Product decision |
| Native macOS mount (FSKit) | `mount.rs`, `cache.rs`, `macos-fskit/` | Read-only mount backend, range cache | Partially implemented, not wired | Rust tests pass. Real mount test ignored (FSKit disabled) | README: not in alpha, provisioning blocked |
| Backup / restore | README "Backup", "Restore" | None | Not found | — | Documented as out of scope |

---

## E. Architecture and Data Flow

Plain language: the **window** (HTML/TS) never touches files or tokens. It calls **Rust commands** over Tauri IPC. Rust checks the in-memory session, resolves the logical path inside the vault, does the operation, and writes an audit line.

For **Ask**, the window collects nothing itself. Rust gathers the allowed file text (`collect_rag_sources`), and the UI hands that payload to `ask_chat`. Rust adds the bearer token and POSTs to the fixed address `http://127.0.0.1:8000/chat`. FastAPI authenticates the token **by reading the vault's session files on disk** (`arxship_session.py`), indexes the sent text into Postgres/pgvector (Ollama embeddings), retrieves only those documents, and asks the chosen provider.

For **actions**, the model output is just text. The UI builds a typed proposal from the user's own words, Rust validates it, and changes go to an Agent Workspace first and reach the Drive only on the user's Merge.

The **Remote Drive / `/api/v1`** side is a separate account system (users, sessions, drives in Postgres, blobs in `backend/var/remote-blobs`) reachable via Rust `remote_*` commands and the SDK, but no window UI uses it.

```mermaid
flowchart LR
  subgraph Desktop["ARXSHIP.app (Tauri 2)"]
    UI["Webview UI<br/>src/main.ts + modules<br/>(CSP: self + localhost:8000)"]
    CMD["Rust commands<br/>commands/mod.rs<br/>session gate + audit"]
    SES["native_session.rs<br/>token in memory"]
    STO["storage.rs engine<br/>identity / tags / agent_action"]
    EXT["extract_worker<br/>(sandboxed child)"]
    PRX["api_proxy.rs<br/>fixed 127.0.0.1:8000"]
    REM["remote.rs<br/>(no UI)"]
    MNT["mount.rs + cache.rs<br/>(not wired)"]
  end
  KC[("macOS Keychain<br/>resume session")]
  V[("~/ARXSHIP-Vault<br/>documents, versions, trash,<br/>metadata/identity, audit")]
  API["FastAPI backend/app<br/>/chat /chat/action-proposal<br/>/documents/upload /remote /api/v1"]
  PG[("Postgres 16 + pgvector<br/>127.0.0.1:5432")]
  OL["Ollama :11434<br/>qwen3:4b, nomic-embed-text"]
  CLOUD["Claude / OpenAI / Gemini<br/>(SDKs not installed)"]
  SDK["sdk/ (TS client)"]

  UI -- invoke --> CMD
  UI -- "GET /ai/providers" --> API
  CMD --> SES
  SES <--> KC
  CMD --> STO --> V
  STO --> EXT
  CMD --> PRX -- "Bearer session" --> API
  CMD --> REM -- "remote session" --> API
  API -- "reads session records (read-only)" --> V
  API --> PG
  API --> OL
  API -.optional.-> CLOUD
  SDK --> API
  MNT -.-> REM
```

Execution paths traced:
- **Startup:** `main.rs` → `extract_worker_main()` (exits if worker) → `lib::run()` registers plugins, drop state, and 94 commands. UI `initializeVault()` → `initialize_vault` → `resume_session` (Keychain).
- **Mutation:** UI → e.g. `rename_item` → `authorized()` (native session) → `finder::rename` → `audited()` (session → audit log writable → op → audit line) → `storage`.
- **Ask:** UI → `collect_rag_sources` (session) → `ask_chat` → `api_proxy::post` → `/chat` → `require_session` (vault files) → `normalize_context`/`validate_source` → `index_sources` → `answer_with_rag` → provider.

---

## F. Bugs and Technical Findings

| # | Severity | Finding | Evidence | Impact | Recommendation |
|---|---|---|---|---|---|
| F1 | **High** | Almost all work is uncommitted. One baseline commit, no remote, and 123 modified/untracked paths, including whole subsystems (`agent_action.rs`, `identity.rs`, `remote.rs`, `sdk/`, 8 migrations) | `git status`, `git log` | A disk loss or a bad edit loses weeks of work. There is no history to bisect regressions | Owner's decision: commit to a branch, or at least keep a dated off-machine copy of the project folder (not the vault) |
| F2 | **High** | No backend dependency manifest | No `requirements.txt`/`pyproject.toml`. README line ~60 says setup is blocked without the existing venv | The backend cannot be rebuilt on another machine or after venv loss | `pip freeze > backend/requirements.lock` from the working venv. Add `pyproject.toml` with direct deps |
| F3 | Medium | README migration head is stale: says `a2c8e5f10b61`, actual head is `e3b9f6c27a14` (3 later migrations: `b7d2f4a9c1e3`, `c6e2d8a41f75`, `e3b9f6c27a14`) | `README.md:110,149,159,239,271`, `alembic/versions/*` | The operator's "expected output" check is wrong, and the rollback guidance points at the wrong head | Update the README. Better, have the docs say "run `alembic heads`" |
| F4 | Medium | README Known limitation #5 is stale: says Finder commands are not session-gated. The code gates every Finder read and mutation ("Partial Finder Lock") | `README.md:289` vs `commands/mod.rs:68-75, 293-480` | Testers and reviewers get a wrong picture of the security posture | Rewrite #5. Also update the "Account and session" section ("You can browse… without signing in") |
| F5 | Medium | README says "no cloud model". The code includes Claude/OpenAI/Gemini providers selectable by id (enabled by env keys and installed SDKs) | `README.md:33,165`, `ai_providers/registry.py:13-15` | Scope/privacy drift: sending files to a cloud provider is a product decision | Decide. Either document the providers with their privacy implications or remove them from the registry for the alpha |
| F6 | Medium | `docs/ARXSHIP_MASTER_BLUEPRINT.md` contains a pasted `.gitignore` and a tree, not a blueprint | file (26 lines) | The product source of truth is missing. README tells people not to edit it | Recover the real blueprint, or mark the file as a placeholder |
| F7 | Medium | Backend DB tests run against the shared dev database `vfs` (fixtures create and clean up rows). No isolated test DB | `backend/rag_fixture.py`, `session_fixture.py`, `database.py` | Tests can leave or remove dev rows. They cannot run in CI | Add a `TEST_DATABASE_URL` pointing at a separate DB, created by migration in setup |
| F8 | Medium | Very large modules: `storage.rs` 27,651 lines (one `impl` 1385–8781), `agent_action.rs` 5,229, `commands/mod.rs` 2,966, `main.ts` 5,542 (~180 functions, 31 `innerHTML` sites) | `wc -l` | Slow comprehension, merge conflicts, risky edits. Tests are mixed in the same files (storage tests start at line 10782) | Incremental extraction: move `storage.rs` tests to `storage/tests.rs`, split `impl` by domain (paths, versions, trash, forks, workspaces, merge). Split `main.ts` by panel |
| F9 | Medium | Remote/public API concurrency: the generation/version check reads, then writes, with no row lock or atomic compare | `services/remote_drive.py` `_expect_generation` (~1095), `write_file` (~513-560). No `with_for_update` | Two concurrent writers may both pass the check (lost update) on Postgres READ COMMITTED. **Potential, untested** | Add `SELECT … FOR UPDATE` on the drive row, or a conditional `UPDATE … WHERE generation = :expected`. Add a concurrent-write test on Postgres |
| F10 | Low | Orphan and dead code: `src/remote.ts` (only its test imports it) references unregistered command `remote_list_changes`. Rust `RemoteChanges`/`list_changes`/`change_from_json` are dead (`cargo check`: 6 dead-code warnings in `remote.rs:270,421,434,475,628`, `native_session.rs:61`). Conversation/Message models unused. `conversation_id` ignored (`main.py:223`). `app/services/chat_service.py` at repo root is tracked and unused. `mount.rs`/`cache.rs` unreachable from the app | grep, `cargo check` | Noise and confusion about what's live | Delete or quarantine. Either register `remote_list_changes` or drop it |
| F11 | Low | README says `cargo check` shows 4 warnings in `remote.rs`. There are now 6 (5 in `remote.rs`, 1 in `native_session.rs`). The test build shows 1 more (`identity.rs:1959 SERVICE`, test-only cfg) | `cargo check` output | Doc drift | Fix the warnings, then remove the README line |
| F12 | Low | `/chat` maps `ValueError` to HTTP 404 without `db.rollback()` | `backend/app/main.py:384-388` | The session may stay dirty until close. The 404 status is misleading | Roll back, and return 400/500 consistently |
| F13 | Low | Stale backup files in the tree: `index.html.backup`, `index-finder-v1-backup.html`, `index-finder-v2.backup.html`, `styles-finder-v2.backup.css`, `src/main.ts.backup*`, `src/styles*.backup*`, `src-tauri/src/lib.rs.backup-filesystem`, `backend/test_upload.txt`, `backend/storage/uploads/*.txt` | `find` | Clutter | Delete after confirming they are not needed |
| F14 | Low | No linting, formatting, or CI, and no single test command (19 TS files run one by one, Python scripts with no runner) | repo | Regressions caught only by manual discipline | Add `npm test` (loop over `src/*.test.ts`), a `backend/run_tests.sh`, and `cargo clippy` |
| F15 | Low | Cargo metadata placeholder: `description = "A Tauri App"`, `authors = ["you"]` | `src-tauri/Cargo.toml:4-5` | Cosmetic | Fill in |

---

## G. Security Findings

**Confirmed (from source)**

| # | Severity | Finding | Evidence | Notes / Fix |
|---|---|---|---|---|
| G1 | Medium | A dev Postgres password is hardcoded in the **baseline commit** (`3b3042c`): `docker-compose.yml` and `backend/app/db/database.py` (DB credential, type: password in URL/env) | `git show 3b3042c:<file>` | The current `.env` values differ (checked without printing). Whether the role password was actually rotated inside the existing Docker volume is **unverified** (DB was down). There is no remote, so it has not been pushed. Treat it as burned. Rewrite history before ever pushing |
| G2 | Medium | Remote/public API bearer tokens are stored **in plaintext** as the `remote_sessions.session_id` primary key | `backend/app/models/remote_drive.py:21`, `services/remote_drive.py:373-379, 984-990` | Anyone who can read the DB (backups, dumps) gets live sessions. The local vault does this correctly (stores only `sha256(token)`). Store a hash and look up by hash |
| G3 | Low–Medium | `/documents/upload` parses untrusted PDF/DOCX **in-process** with pypdf/python-docx. No client uses the route | `routes/documents.py`, `services/file_parser.py` | Parser bugs or zip bombs hit the API process. The Rust side isolates parsing in a sandboxed worker. Remove the route, or cap and isolate it |
| G4 | Low | `ARXSHIP_REMOTE_API` env var redirects the Rust remote client (including username/password at login) to any URL over plain HTTP | `src-tauri/src/remote.rs:76-79` | Needs control of the app's environment. Restrict it to loopback or require https for non-loopback |
| G5 | Low | `GET /ai/providers` is unauthenticated | `backend/app/main.py:248` | Returns provider id, model, and status only (no keys). Acceptable on loopback |

**Strengths confirmed in code:** strict CSP (`tauri.conf.json`), session token never in the webview (`api_proxy.rs`, `native_session.rs`), session-gated and audited Finder commands, path confinement and symlink tests (`storage.rs` `symlink_confinement`), secret redaction before model and index (`ai_security.py`), sandboxed extraction (`extract_worker.rs`), Postgres on loopback, least-privilege app role and a separate migration role (`.env.example`, `alembic/env.py`), append-only audit grants (`b7d2f4a9c1e3`), and consistent `escapeHtml` on interpolated user data in `main.ts`. A scan found no unescaped user-controlled interpolation.

**Potential risks needing more verification**
- **Large IPC surface:** 94 commands are exposed to the webview, and 40 are never referenced by the UI (e.g. `create_automation`, `run_automation`, `write_workspace_file`, `accept_workspace`, `remote_*`). All except register/login/rescue/recover/resume are session-gated. Even so, any script execution in the webview would hold the full user authority, including granting workspace permissions (`grant_workspace_permission` is UI-callable). Mitigated by the CSP. Consider removing unused commands from `generate_handler!`.
- **Backend trusts vault files for auth** (`arxship_session.py`). Any process able to write `~/ARXSHIP-Vault/metadata/identity/` can mint API sessions. This is consistent with the README's "vault is trusted local storage", but it should be stated as an explicit assumption.
- **Remote write races** (F9).
- **Rate limiting** is per-process and in memory (`RequestLimiter`). It resets on restart and doesn't share across workers.
- **Dependency vulnerabilities:** not checked (no `npm audit`/`cargo audit`/`pip-audit` run, to avoid network installs).
- **Secrets in the working tree:** `.env` has real local credentials (git-ignored, mode 0600). Every other key-like string found is a test fixture inside `storage.rs` tests.

---

## H. Testing and Build Results

| Command | Run? | Result | What it proves | Not proven |
|---|---|---|---|---|
| `npm run typecheck` | Yes | **Pass** | UI TS compiles in strict mode | Runtime behavior |
| `npm run build` (writes `dist/`) | Yes | **Pass** (29 modules, JS 147 kB) | Production frontend bundle builds | Tauri bundle |
| `node src/<x>.test.ts` × 19 | Yes | **All pass**, about 240 checks | UI logic modules behave as specified | `main.ts` wiring (only `finderLock`/`nativeSession` tests inspect wiring by source text) |
| `cd src-tauri && cargo test --lib` | Yes | **Pass: 466 passed, 0 failed, 2 ignored**, 93.5 s | Vault engine, auth, agent pipeline, merge, extraction on temp vaults | Keychain (cfg-gated), real FSKit, GUI |
| ignored: `drive::tests::ask_e2e_collects_controlled_drive_markers` | No (intentionally) | — | — | Writes to the **real** Drive. Must not be run |
| ignored: `mount::tests::native_macos_mount_is_a_filesystem` | No | — | — | Needs FSKit enabled |
| `cargo check` | Yes | Pass, 6 dead-code warnings | Production crate compiles | — |
| `cd sdk && npm test` | Yes | **Pass, 6** | SDK request shaping, retries, errors (mocked transport) | Against a live API |
| `npx tsc --noEmit -p sdk/tsconfig.json` | Yes | Pass | SDK types | — |
| Backend scripts (`ARXSHIP_VAULT_ROOT=<empty scratch> .venv/bin/python test_x.py`) | Yes | **Pass:** action_proposal (8), ai_providers (9), byte_range (2), index_limits (31), public_api (4), rag_scope (7), remote_drive (4), session_revocation (8), storage_provider (6), sync (1). **Fail (environment):** ai_security, document_index, index_budget, index_duplicate_report, ingestion, p2_auth, rag, rag_generation, all with `psycopg.OperationalError … 127.0.0.1:5432 Connection refused` (some printed partial `ok` lines first). embedding: `ProviderUnavailable` (Ollama down) | Routes and services work on SQLite. Redaction and scope logic hold | Postgres/pgvector behavior, retrieval quality, migrations on the real DB |
| `backend/test_ask_e2e.py` | No (intentionally) | — | — | Depends on the real-Drive Rust test |
| Docker / Postgres | Checked | **Docker daemon not running** | — | DB schema state. `alembic current` not run |
| Ollama `:11434` | Checked | **Not reachable** | — | Models present? |
| API `:8000` | Checked | Not running | — | — |
| `npm run tauri dev` / release binary smoke test | **Not run** | — | — | A native launch uses the real login Keychain and real WebKit storage (`~/Library/WebKit/com.naufalaryasatya.arxship`) even with `HOME` overridden. Skipped to avoid touching real data |
| Lint / clippy / audit tools | Not run | No configs exist | — | — |

---

## I. Missing Features and Incomplete Work

- **UI not connected:** Remote Drive (Rust commands and backend exist, `src/remote.ts` orphaned), automation create/run (engine only, state shown in Inspector), workspace permission management beyond what Ask auto-grants, forks of remote drives.
- **Disconnected integration:** `remote_list_changes` (in `remote.ts`, missing from `lib.rs` and Rust). Rust `RemoteChanges` client is dead code even though the backend `GET /drives/{id}/changes` exists.
- **Not wired:** native mount (`mount.rs`, `cache.rs`, `macos-fskit/`). The README says it is blocked on provisioning.
- **Data model without feature:** conversations/messages (chat history).
- **Unused endpoint:** `/documents/upload`.
- **Cloud providers:** code exists, SDK packages absent, and they contradict the README.
- **Product-level gaps documented in README:** backup/restore, per-account Drive isolation, tamper-proof audit, public Agent/Automation API.
- **Undocumented requirements:** backend Python dependencies (no manifest), exact Xcode/macOS version, Ollama version (`embedding_service.py:28` requires ≥ 0.3.4 for `/api/embed`).

---

## J. Development Roadmap

Items marked *(product decision)* are optional suggestions, not required fixes.

### 1. Immediate blockers and critical fixes
| Task | Priority | Rationale | Depends on | Files | Size | Acceptance criteria |
|---|---|---|---|---|---|---|
| J1.1 Protect the uncommitted work | P0 | F1 | Owner decision on Git policy | whole repo | S | The current tree exists somewhere besides this disk (a commit on a branch, or a dated archive) |
| J1.2 Capture backend dependencies | P0 | F2 | — | `backend/requirements.lock` (new), `pyproject.toml` (new), README | S | A fresh venv from the lock imports `app.main` and passes the 10 DB-free backend tests |
| J1.3 Bring up Postgres + Ollama and verify Ask E2E | P0 | Ask unverified | Docker, Ollama | README startup | S | `alembic current` = `e3b9f6c27a14`. All 19 runnable backend scripts pass. Alpha tester checklist (README) completed on a test folder |

### 2. Stabilization and bug fixes
| Task | Priority | Rationale | Depends on | Files | Size | Acceptance criteria |
|---|---|---|---|---|---|---|
| J2.1 Fix README drift (head, limitation #5, warnings, cloud providers, blueprint note) | P1 | F3–F6, F11 | J1.3 | `README.md`, `docs/ARXSHIP_MASTER_BLUEPRINT.md` | S | Every command and expected output in the README matches a real run |
| J2.2 Hash remote session tokens | P1 | G2 | migration | `models/remote_drive.py`, `services/remote_drive.py`, new Alembic revision | M | DB holds only `sha256(token)`. Existing tests pass. A test asserts no raw token is in the table |
| J2.3 Atomic generation check for remote writes | P1 | F9 | Postgres test DB | `services/remote_drive.py` | M | A concurrent-writer test on Postgres yields exactly one success and one 409 |
| J2.4 Isolated backend test database | P1 | F7 | J1.3 | `database.py`, fixtures, README | M | Tests never connect to `vfs`. One command runs the backend suite |
| J2.5 Remove or isolate `/documents/upload` | P2 | G3 | — | `routes/documents.py`, `file_parser.py` | S | Route removed (or sandboxed with caps), with a test |
| J2.6 `/chat` error mapping and rollback | P2 | F12 | — | `backend/app/main.py` | S | `ValueError` path rolls back. Status documented |
| J2.7 Single test entry points + clippy | P2 | F14 | — | `package.json`, `backend/run_tests.sh`, CI optional | S | `npm test` and one backend command run everything. Clippy is clean, or the warnings are listed |

### 3. Completion of existing features
| Task | Priority | Rationale | Depends on | Files | Size | Acceptance criteria |
|---|---|---|---|---|---|---|
| J3.1 Resolve Remote Drive client state: register `remote_list_changes` or delete `remote.ts` + dead Rust | P2 | F10 | — | `src/remote.ts`, `src-tauri/src/remote.rs`, `lib.rs` | S | `cargo check` shows no dead-code warnings. No orphan TS module |
| J3.2 Trim IPC surface to what the UI uses (or document why each stays) | P2 | G (IPC surface) | — | `src-tauri/src/lib.rs` | S | Every registered command has a UI caller or a documented reason |
| J3.3 Decide on cloud providers *(product decision)* | P2 | F5 | — | `ai_providers/`, README | S | README and registry agree |
| J3.4 Conversation history *(product decision)*: implement or drop the tables | P3 | orphan models | — | `models/conversation.py`, `message.py`, `main.py` | M | Either working history with tests, or a migration that drops the tables |

### 4. Missing core functionality *(product decisions, required only if they are alpha goals)*
- Automation UI (create/enable/run) on top of the existing engine — M/L.
- Remote Drive UI — L.
- Native mount (blocked on the FSKit entitlement) — L.
- Per-account Drive isolation — L, touches the vault layout.
- Backup/export of vault plus DB — M.

### 5. Improvements
- Split `storage.rs` (move tests out first, then domains) and `main.ts` (per panel). Behavior-preserving, guarded by the existing tests — L, incremental.
- Delete stale backups and root `app/` — S.
- Fill in Cargo metadata — S.
- `cargo audit` / `npm audit` / `pip-audit` once the dependency files exist — S.

---

## K. Developer Handover

**Purpose & verified capabilities.** Local-first AI Drive for macOS. Verified by automated tests in this audit: vault file operations, search, tags, versions, forks, trash, extraction, local accounts and sessions, the agent proposal → workspace → merge pipeline, the remote and public API logic on SQLite, and SDK request handling. **Not verified:** anything requiring Postgres or Ollama (Ask answers, indexing), the GUI end-to-end, Keychain resume, and Touch ID rescue.

**Stack.** Tauri 2 · Rust · TypeScript/Vite (no framework) · FastAPI (Python 3.14) · SQLAlchemy/Alembic · Postgres 16 + pgvector · Ollama.

**Key files.** `src-tauri/src/lib.rs` (command list) · `commands/mod.rs` (IPC gate/audit) · `storage.rs` (+ `identity.rs`, `agent_action.rs`, `tags.rs`) · `native_session.rs` · `api_proxy.rs` · `src/main.ts` · `backend/app/main.py` · `backend/app/services/{arxship_session,rag_service,document_service,ai_security,remote_drive}.py` · `docs/AI_ACTION_PIPELINE.md` (accurate design doc).

**Local setup.**
```sh
npm install && npm run typecheck && npm run build
cd src-tauri && cargo check && cargo test --lib     # ~95 s, temp vaults only
cp .env.example .env                                # then fill values locally
docker compose up -d postgres
cd backend && ./.venv/bin/python3.14 -m alembic upgrade head && ./.venv/bin/python3.14 -m alembic current   # expect e3b9f6c27a14
ollama pull qwen3:4b && ollama pull nomic-embed-text
./.venv/bin/python3.14 -m uvicorn app.main:app --port 8000
npm run tauri dev                                   # from repo root
```

**Environment variables (names only).** `POSTGRES_DB`, `POSTGRES_USER`, `POSTGRES_PASSWORD`, `ARXSHIP_DB_APP_USER`, `ARXSHIP_DB_APP_PASSWORD`, `DATABASE_URL`, `MIGRATION_DATABASE_URL`, `ARXSHIP_VAULT_ROOT` (backend), `ARXSHIP_CHAT_MAX_BODY_BYTES`, (the Claude key is in the macOS keychain, not the environment), `OPENAI_API_KEY`, `ARXSHIP_OPENAI_MODEL`, `GEMINI_API_KEY`, `ARXSHIP_GEMINI_MODEL`, `ARXSHIP_REMOTE_API` (Rust), `TAURI_DEV_HOST`. Test-only: `ARXSHIP_LOCK_*`, `ARXSHIP_TEST_*`.

**Tests.** Frontend: `for f in src/*.test.ts; do node "$f"; done`. Rust: see above. SDK: `cd sdk && npm test`. Backend: `ARXSHIP_VAULT_ROOT=<empty scratch dir> backend/.venv/bin/python backend/test_<name>.py` (DB tests need Postgres and **currently use the dev DB**).

**Known bugs and limitations.** See F1–F15 and G1–G5. Accounts share one Drive. The vault is trusted storage. There is no backup product.

**Next recommended task.** J1.2 (freeze backend dependencies), together with J1.1 (protect the work). Both are small and cut the largest continuity risks. Then J1.3 to get Ask verified.

**Conventions and constraints.**
- Never run the ignored `drive.rs` test or `backend/test_ask_e2e.py`. They write the real `~/ARXSHIP-Vault`.
- Do not modify the real vault, run `alembic downgrade`, or remove the `vfs-ai_postgres_data` volume (README).
- Do not read Keychain secrets.
- Logical paths cross every boundary. Rust resolves and confines host paths. Model output is data, never authority (`docs/AI_ACTION_PIPELINE.md`).
- Every new Finder mutation must go through `finder::audited` and a session check, and get a test that asserts Primary is unchanged on failure.
- TS password policy stays in lockstep with Rust through `src/password-policy.vectors.json`.
- Code style: plain-language comments that explain *why*, and errors with stable codes (`StorageError::code`).
