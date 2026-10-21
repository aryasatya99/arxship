# ARXSHIP AI action pipeline (V0.5.1 — AI Task Reliability)

This document describes how an AI task becomes a change in ARXSHIP Drive,
and every check on the way. It covers the code in
`src-tauri/src/agent_action.rs` (authority), `src-tauri/src/storage.rs`
(workspaces, merge, versions), `backend/app/services/action_proposal.py`
(model draft), and `src/askAction.ts` / `src/agentAction.ts` (UI).

The rule that everything below serves: **model output never mutates the
Primary Drive.** It is untrusted text. The only way a change reaches Primary
is a typed proposal, validated by Rust, reviewed and accepted by the user in
an Agent Workspace, and then merged by the user.

## Lifecycle

```
select file/folder → Ask → user request
  → classify the request (UI, deterministic)          src/askAction.ts classifyAsk
  → optional model draft (backend, redacted)          /chat/action-proposal
  → draft checked against the typed request; on any
    mismatch it is discarded, never "repaired"         validateModelProposal
  → typed proposal JSON (built from the request and
    the vault-issued workspace binding, not the draft)
  → submit_agent_action (Rust)
      parse (strict schema) → path + text validation
      → content secret check → workspace/agent binding
      → permission check → version check → limits
      → record "proposed" (+ audit)                    Primary untouched
  → Review card (full path, result path, agent,
    workspace, expected version, risk, request)
  → Accept → re-validate everything → apply to the
    Agent Workspace only (journaled state machine)     Primary untouched
  → Merge (user) → three-way merge journal → Primary
    → new version (older versions kept) → audit
```

Reject at review writes a `rejected` record and an audit line, and changes
no file.

## Typed actions

Only these action types exist (`required_operations`): `read`,
`read_metadata`, `search`, `request_merge` (read), `write` (write),
`create_file`, `create_folder` (create), `rename`, `move` (delete +
create), `delete` (delete). Ask proposes only rename, move, delete,
create_file, and create_folder.

Not supported, and refused as an unknown action type: shell, exec, any
subprocess, network/URL actions, permission changes, copy, patch, restore,
direct Primary writes. Restore stays a user action in the version UI.

A proposal is one JSON object with exactly these fields: `action_type`,
`workspace_id`, `agent_id`, `relative_path`, `expected_version`,
`operation_id`, `parameters` (`content_utf8`, `new_name`, `destination`,
`query` only). Any other field, at either level, refuses the proposal.
Prose, prose followed by JSON, arrays, and truncated JSON are refused.
`content_utf8` is accepted only for `write` and `create_file`.

## Path and text validation

Every path is a logical ARXSHIP path. Rust refuses, independently of the UI:

- absolute and host paths (`/…`, `~…`, `C:…`, `\\…`), `..` segments;
- percent-encoded sequences (`%2e`, `%2f`, double encoding) and backslashes;
- NUL, control characters, and invisible format characters (bidi
  overrides such as U+202E, zero-width marks, U+FEFF) in paths and names —
  these could make the path shown in Review differ from the one changed;
- leading/trailing spaces in a path segment;
- paths over 1024 bytes, names over 255 bytes, more than 32 levels.

Storage then normalizes and confines the path again (`normalize_logical`,
fork/workspace view, symlink-safe confinement), so a symlink inside the
Drive that points outside it cannot be read or written.

## Permissions and workspace boundary

The workspace binding (agent id, workspace id, Drive scope) is allocated by
the vault and bound to the signed-in principal. A proposal must name its own
workspace and that workspace's agent; another user's workspace, another
agent's workspace, or a mismatched pair is refused. Each operation is
checked against the workspace's grants (`authorize_workspace_operation`);
rename and move need delete on the source and create on the destination.
A mutation additionally needs the workspace to be `active` (V0.5.1: refused
at proposal time and at Accept, not left pending).

Grants are made by the UI from the user's own typed request
(`requiredGrants`), never from model output or document text. No action
type can change permissions.

## Content safety

Document text and generated content are data. `document_is_not_an_action`
is the explicit boundary; a document containing JSON or "ignore previous
instructions" is never parsed as a proposal, and content written by an
accepted action is stored, never executed or interpreted. The model prompt
fences file text in `<untrusted>` (fence markers inside the text are
neutralized), caps each source at 2000 characters and at most 8 sources,
and redacts secrets from both the request and the sources.

Secrets:

- before context: `model_input_text` (backend `ai_security.py`) on every
  document text, the user's question, and action-draft sources before they
  reach the model, the embedding model, or the index: secrets become
  `[REDACTED]`, and host or vault-internal paths written inside documents
  (`/Users/…`, `/etc/…`, `/private/var/…`, `~/…`, `C:\…`, `C:/…`,
  `\\server\share\…`, `file://…`, `ARXSHIP-Vault/metadata/…`,
  `metadata/identity/…`) become `[PATH_REDACTED]`. Only the copy sent to the
  model is changed; files are never modified. Ordinary slashes in prose
  (`and/or`, `24/7`, URLs) are kept;
- before output: the draft is redacted (secrets, host and vault-internal
  paths) and bounded to 16 KiB before it leaves the backend (V0.5.1);
- before a proposal: Rust refuses `write`/`create_file` content that looks
  like a credential (private keys, provider API keys, ARXSHIP session tokens
  and recovery keys, Argon2 hashes, bearer tokens, JWTs, connection strings
  with a password, `PASSWORD=`-style assignments) with code
  `secret_content`. This errs toward refusing.

Audit lines never contain file bytes, prompts, or secrets.

## Audit

- every proposal, Accept, Reject, conflict, and denial: one `agent_action`
  line with `principal`, `agent`, `workspace`, `action`, `op` (operation id,
  V0.5.1), `type`, `path`, `expected`, `result`, `version`, and for a stale
  conflict `current` (V0.5.1);
- every Merge/Accept of an Agent Workspace into Primary: one
  `drive_mutation` line (V0.5.1 — previously not audited) with `op`,
  `actor`, `mutation=merge_workspace|accept_workspace`, `workspace`,
  `agent`, `status` (`applied`, `conflicts`, …), and the `applied` and
  `conflicts` path lists. The log must be writable before the merge runs
  (no audit, no merge); a refused merge without a session is recorded as
  `denied`.

## Stale versions

A mutating proposal records `expected_version` (the version id the agent
read; empty for an unrecorded file). At proposal time and again at Accept,
Rust compares it with the workspace snapshot and with Primary's current
head. If either moved:

- the action becomes `conflict` / `version_stale`, nothing is written;
- the record stores `current_version` (V0.5.1);
- the error is structured: `Version is stale: expected=v3 current=v4`;
- the audit line carries `result=conflict … current=v4`;
- the Review card shows "Conflict — not applied, nothing was overwritten"
  and no longer offers Accept.

Merge independently refuses conflicting changes (three-way rules; no silent
overwrite, no guessing on renames).

## Idempotency

Every proposal has a caller-chosen `operation_id` (`op_` + 32 hex). The same
id with the same proposal returns the existing record; the same id with a
different proposal is a conflict. Accept is a compare-and-swap state machine
(`proposed → claimed → prepared → applying → applied → completed`) with a
durable phase in the vault, so a retry, a second caller, or a restarted
process finishes the one apply instead of repeating it; a completed or
closed action is never applied again. Merge is journaled; a second merge of
the same workspace adds no version. Automations keep their own durable
idempotency records and chain-depth limit (3).

## Limits

| Limit | Value |
| --- | --- |
| Actions per proposal | 1 (the schema has no batch) |
| Proposal JSON | 16 KiB |
| `content_utf8` | 4096 bytes |
| Path / name / depth | 1024 B / 255 B / 32 |
| Search query | 256 B |
| Pending proposals per principal | 16 (V0.5.1) |
| Action records scanned | 256 |
| Automation chain depth | 3 |
| Model draft returned | 16 KiB (V0.5.1) |
| Sources per draft | 8, 2000 chars each |

Oversized input is refused before anything is written; executable payloads
are never truncated.

## Failure behavior

Every failure fails closed: no Primary change, no partial file.

| Case | Result |
| --- | --- |
| malformed / extra / missing fields | refused at parse, no record |
| bad path, host path, traversal, hidden characters | refused at parse |
| unknown action (shell, exec, network, grant) | refused at parse |
| wrong workspace / agent / user | refused (`unauthorized` / `invalid_path`) |
| permission missing or revoked before Accept | `denied` record at proposal; at Accept the action is sealed, nothing applied |
| workspace closed | refused at proposal and at Accept |
| target missing | refused |
| stale version | `conflict` with expected/current |
| replayed operation | existing record returned; no second apply |
| too many pending proposals | refused before writing |
| crash before/during workspace apply | Primary untouched; the next Accept finishes exactly once |
| crash before/during merge | merge journal recovery restores or completes Primary; no partial state |

## Tests

V0.5.1 adds, in `src-tauri/src/storage.rs`:
`a_compromised_model_cannot_get_any_hostile_action_proposed` (49 hostile
proposals), `document_text_and_generated_content_never_gain_authority`,
`a_stale_agent_write_reports_expected_and_current_and_never_overwrites`,
`a_replayed_operation_mutates_once_through_accept_and_merge`,
`pending_proposals_are_capped_before_anything_is_written`,
`closed_workspaces_disabled_agents_and_missing_targets_fail_closed`,
`interrupted_accepts_never_reach_primary_and_finish_once`,
`the_secret_detector_flags_credentials_but_not_ordinary_text`. Each asserts
the Primary Drive (documents, versions, Trash, tags) is byte-identical.
Backend: `backend/test_action_proposal.py` (draft firewall, source cap).
UI: `src/askAction.test.ts` (review details, hidden characters).

## Review & Diff (V0.5.2)

Review is presentation over the same authority; nothing in it can change a
file, and Merge still re-checks everything in Rust.

- `workspace_merge_preflight` (read-only): runs the same review diff and
  three-way classification as Merge, without journal, recovery, or writes.
  Status: `ready`, `conflicts`, `no_changes` (including "Primary already has
  these changes"), `not_open`, or `recovery_required`. Each conflict names the
  agent's base revision (`expected`) and Primary's revision (`current`): a
  recorded version id (`v3`), else `sha:<12 hex>`, `absent`, or `unknown`.
  It may create the empty merge-journal folder and lock file, as every
  merge-related call does; no record or file is written.
- `workspace_change_diff` (read-only): a bounded before/after for one change.
  Text only when both sides are UTF-8 without NUL and at most 64 KiB; else
  `binary` or `too_large` (size and content hash only). A side whose content
  cannot be read, or whose bytes do not match the recorded hash, is
  `unavailable` and no diff is shown. Renames/moves are `same_content`.
- UI (`src/workspaceReview.ts`): status from the existing lifecycle —
  ACTIVE, CHANGES PENDING, CONFLICT, READY TO MERGE, MERGED, REJECTED,
  CLOSED; a change summary (Added, Modified, Renamed, Moved, Deleted —
  a rename into another folder is shown as Moved); a line diff capped at 400
  lines per side; and a timeline built from the existing action records
  (no records are written for the UI; Merge has no recorded time, so none is
  shown).
- Merge in the app runs the preflight first. On `conflicts` it shows
  Expected/Current, disables Merge, and never calls Merge; otherwise the
  confirmation lists exactly what enters Primary.
- The Review card also shows the permission Rust checked and whether Primary
  moved since the proposal (version id, or a SHA-256 fingerprint of the base
  for files without history). Accept still re-checks.

## Document Intelligence (V0.6.1)

Extraction (`src-tauri/src/document_text.rs`) is pure and read-only: bytes in,
text or a typed failure out. It never writes the source, runs macros or
scripts, opens embedded objects, follows links, or reads metadata as
instructions.

| Format | How | Notes |
| --- | --- | --- |
| PDF | `lopdf`, page text only | up to 500 pages; page errors are counted, never stored as text; all pages failing is a failure; encrypted PDFs are refused |
| DOCX | own bounded ZIP reader + `miniz_oxide` + `quick-xml` | only `word/document.xml` text runs, tabs, breaks, paragraphs; field codes, macros (`vbaProject.bin`), headers, comments, properties are never read; `.docm` is not accepted; encrypted entries, ZIP64, and inflate past 16 MiB (zip bombs) are refused |
| TXT / Markdown (and the other text types Ask already read) | read directly | must be UTF-8 (a BOM is fine); invalid UTF-8 or NUL is a failure, never guessed |

All text gets one normalization: no BOM, `\n` line ends, control characters
removed (tab kept), trailing spaces trimmed, at most one blank line in a row.
Limits: 32 MiB input (read bounded, so a larger file is never loaded), 512 KiB
extracted text (cut on a character boundary and marked `truncated`).

Failures are distinct codes: `no_text` (a valid document with no text, such
as an image-only PDF or an empty DOCX), `extraction_failed` (damaged or not
the claimed format), `too_large`, `encrypted`. A failure writes nothing.

`extract_document_text` (session required, audited as `document_extract`,
never logging text) extracts and stores the sidecar in one Rust call; the
text never round-trips through the page. The sidecar (`extracted/…txt`) and
its metadata are each written through a temporary file and a rename. The
metadata records the SHA-256 of the source and of the text: Ask uses a
sidecar only when the source still has that hash and the text matches, so a
changed file or a torn write is refused ("extract it again"). Older sidecars
without hashes are used only while the file size is unchanged.

The backend indexer is all-or-nothing: every source is validated first, all
new chunks are embedded before old ones are deleted, and any failure rolls
the transaction back, leaving the previous chunks and hash in place. The
content hash covers the sanitized text, so a document indexed under an older
redaction rule is re-indexed (and its old chunks deleted) the next time it is
asked about. All text reaching the index, the embedder, or the model passes
`model_input_text()` (secrets, host and vault-internal paths), and model
input stays fenced as `<untrusted>`.

### Hardening (V0.6.1.1)

- **Parser isolation.** PDF and DOCX bytes are parsed in a short-lived
  worker (`src-tauri/src/extract_worker.rs`): the app runs its own executable
  with a hidden `--arxship-extract-worker <pdf|docx>` argument, checked in
  `main.rs` before the app starts. The worker gets the bytes on stdin, never
  a path; its environment is empty and its working folder is `/`. On macOS it
  enters a deny-everything sandbox before reading or parsing: no file system,
  no network, no new processes. CPU time is capped at 30 s, and file writes
  and core dumps are disabled. The parent kills it after 20 s and reads at
  most about 1 MiB of output. A crash, signal, non-zero exit, or output it
  cannot parse is an ordinary `extraction_failed`. Its text is checked and
  normalized again, and failure reasons are whitelisted. The release
  `panic = "abort"` setting is unchanged; a parser panic now aborts only the
  worker.
- **Sidecar names.** `extracted/<location>__<hash>.txt` and
  `metadata/<location>__<hash>.json`, where the hash is SHA-256 of the
  location and the full logical path, extension included. `atlas.pdf` and
  `atlas.docx` in one folder no longer share a sidecar. The metadata must
  name the exact file and sidecar, or the sidecar is not used. Sidecars under
  the older extension-less names are still read, with the same checks. Each
  one is removed when its own file is extracted again. A pair that belongs
  to a sibling file is left alone, and links are never followed.
- **Sidecar writes.** Each write goes to a randomly named temporary file
  created exclusively (`O_CREAT|O_EXCL|O_NOFOLLOW`, mode 0600) and synced. A
  rename then replaces the target, or replaces a link at the target without
  writing through it. The temporary file is removed on any failure.
- **Legacy `extract_pdf_text`.** The app's UI no longer calls it. It now
  requires a session, and it goes through the same confinement, 32 MiB
  check, and worker as `extract_document_text`. The size is checked before
  any byte is read. It stores nothing.
