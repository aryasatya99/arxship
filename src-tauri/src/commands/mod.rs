use std::path::PathBuf;
use std::sync::Mutex;

use tauri_plugin_dialog::DialogExt;

pub mod backup;

use crate::drive::DriveService;
use crate::native_session;
use crate::storage::{
    AccountCreated, AgentActionInfo, AgentInfo, AutomationInfo, AutomationState, LocalStorageBackend,
    DriveWorkspace, DriveWorkspaceContext, FileSystemItem, FileVersion, ForkInfo, ForkRead,
    LogicalChangeEvent, MergeResult, RagSource, RestoreOutcome, StorageError, TrashItem,
    TriggerOutcome, VersionStatus, WorkspaceActivity, WorkspaceInfo, WorkspacePermission,
    WorkspaceReview,
};

/// Paths from the latest native Finder drop. The webview never supplies them.
pub struct PendingNativeDrop {
    paths: Mutex<Vec<PathBuf>>,
}

impl PendingNativeDrop {
    pub fn new() -> Self {
        Self {
            paths: Mutex::new(Vec::new()),
        }
    }

    pub fn store(&self, paths: Vec<PathBuf>) {
        *self.paths.lock().expect("native drop lock") = paths;
    }

    pub fn take(&self) -> Vec<PathBuf> {
        std::mem::take(&mut *self.paths.lock().expect("native drop lock"))
    }
}

// Tauri command layer. Logical relative paths cross this boundary.
// Rust resolves and confines real filesystem paths.

#[tauri::command]
pub fn initialize_vault() -> Result<String, StorageError> {
    DriveService::local()?.initialize()
}

#[tauri::command]
pub fn list_documents() -> Result<Vec<String>, StorageError> {
    authorized(|token| {
        finder::list_documents(&DriveService::local()?, token)
    })
}

#[tauri::command]
pub fn list_directory(
    location: String,
    relative_path: String,
) -> Result<Vec<FileSystemItem>, StorageError> {
    let drive = DriveService::local()?;
    if native_session::ACTIVE.is_active() {
        authorized(|token| finder::list_directory(&drive, token, &location, &relative_path))
    } else {
        // Signed out: only the approved This Mac exception can answer.
        finder::list_directory(&drive, "", &location, &relative_path)
    }
}

/// Every state-changing Finder command runs only for a signed-in principal.
/// Rust checks the session on each call; the webview is not the boundary.
/// Finder reads of private file information need a session too (Partial
/// Finder Lock, V0.6.1.2 phases 3–4; see `finder::private_read`): listings,
/// metadata, search, tags, Trash, opening, Ask sources, and version history. Accounts on
/// this Mac share one Drive: a session says someone is signed in, not that
/// the files are theirs.
pub(crate) fn signed_in(drive: &DriveService, session_token: &str) -> Result<String, StorageError> {
    drive.principal_for_session(session_token)
}

/// The command bodies, taking the Drive so tests can run them on a scratch vault.
///
/// Every state-changing Finder command runs through `audited`, which writes
/// exactly one `drive_mutation` line per attempt to the vault audit log (the
/// same append-only log as agent and auth events):
/// - one server-generated operation id per mutation (the client sends none);
/// - the actor is the session's principal, or `unknown` when refused;
/// - the line is written after the outcome is known, so `success` is never
///   claimed for a mutation that did not happen;
/// - only logical paths, version ids, and tag ids: never file bytes, text,
///   host paths, or session tokens.
pub(crate) mod finder {
    use super::{signed_in, DriveService, FileSystemItem, RagSource, StorageError, TrashItem, VersionStatus};
    use crate::storage::{FileVersion, RestoreOutcome};
    use std::path::PathBuf;

    type Fields = Vec<(&'static str, String)>;

    /// JSON-quoted so a path or name cannot forge another field.
    pub(crate) fn quoted(value: &str) -> String {
        serde_json::to_string(value).unwrap_or_else(|_| "\"?\"".to_string())
    }

    fn quoted_list(values: &[String]) -> String {
        serde_json::to_string(values).unwrap_or_else(|_| "[]".to_string())
    }

    fn operation_id() -> Result<String, StorageError> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|_| StorageError::io("Failed to start the change"))?;
        Ok(format!("op_{}", bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>()))
    }

    fn line(op: &str, actor: &str, mutation: &str, location: &str, result: &str, fields: &[(&'static str, String)]) -> String {
        let drive = if location == "drive" { "drive" } else { "-" };
        let mut body = format!(
            "op={op} actor={actor} drive={drive} location={} mutation={mutation} result={result}",
            quoted(location)
        );
        for (key, value) in fields {
            body.push(' ');
            body.push_str(key);
            body.push('=');
            body.push_str(value);
        }
        body
    }

    /// A Drive change ARXSHIP noticed rather than made (an app saved a file
    /// it opened): one audit line, actor `external_app`, so it is a block in
    /// the audit chain like every other Drive change.
    pub(crate) fn external_change_line(fields: Fields) -> Option<String> {
        let op = operation_id().ok()?;
        Some(line(&op, "external_app", "external_change", "drive", "success", &fields))
    }

    /// Records a refusal when there is no signed-in principal. The actor is
    /// `unknown`, as for failed sign-ins; nothing changed.
    pub(crate) fn authorize(
        drive: &DriveService,
        token: &str,
        mutation: &str,
        location: &str,
        target: Fields,
    ) -> Result<String, StorageError> {
        match signed_in(drive, token) {
            Ok(principal) => Ok(principal),
            Err(err) => {
                if let Ok(op) = operation_id() {
                    let mut fields = target;
                    fields.push(("code", err.code.to_string()));
                    let _ = drive.audit_drive_mutation(&line(&op, "unknown", mutation, location, "denied", &fields));
                }
                Err(err)
            }
        }
    }

    /// A whole-vault operation (backup, restore, deleting an old vault):
    /// session check and one audit line, like every Drive mutation.
    pub(crate) fn audited_vault<T>(
        drive: &DriveService,
        token: &str,
        mutation: &str,
        target: Fields,
        run: impl FnOnce() -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        audited(drive, token, mutation, "drive", target, run, |_| Vec::new())
    }

    fn audited<T>(
        drive: &DriveService,
        token: &str,
        mutation: &str,
        location: &str,
        target: Fields,
        run: impl FnOnce() -> Result<T, StorageError>,
        outcome: impl FnOnce(&T) -> Fields,
    ) -> Result<T, StorageError> {
        audited_with(drive, token, mutation, location, target, run, outcome, Vec::new)
    }

    /// `failure` adds what is known after a failed attempt (one line still).
    #[allow(clippy::too_many_arguments)]
    fn audited_with<T>(
        drive: &DriveService,
        token: &str,
        mutation: &str,
        location: &str,
        target: Fields,
        run: impl FnOnce() -> Result<T, StorageError>,
        outcome: impl FnOnce(&T) -> Fields,
        failure: impl FnOnce() -> Fields,
    ) -> Result<T, StorageError> {
        let actor = authorize(drive, token, mutation, location, target.clone())?;
        // No audit, no mutation: refuse before anything changes.
        drive.audit_log_available()?;
        let op = operation_id()?;

        match run() {
            Ok(value) => {
                let mut fields = target;
                fields.extend(outcome(&value));
                // The change is already on disk. A failed audit write is
                // reported to the user rather than hidden; nothing is undone.
                drive.audit_drive_mutation(&line(&op, &actor, mutation, location, "success", &fields))?;
                Ok(value)
            }
            Err(err) => {
                let mut fields = target;
                fields.push(("code", err.code.to_string()));
                fields.extend(failure());
                let _ = drive.audit_drive_mutation(&line(&op, &actor, mutation, location, "failed", &fields));
                Err(err)
            }
        }
    }

    pub fn create_folder(drive: &DriveService, token: &str, location: &str, path: &str, name: &str) -> Result<String, StorageError> {
        audited(
            drive, token, "create_folder", location,
            vec![("parent", quoted(path)), ("name", quoted(name))],
            || drive.create_folder(location, path, name),
            |created| vec![("path", quoted(created))],
        )
    }

    pub fn rename(drive: &DriveService, token: &str, location: &str, path: &str, new_name: &str) -> Result<String, StorageError> {
        audited(
            drive, token, "rename", location,
            vec![("from", quoted(path)), ("name", quoted(new_name))],
            || drive.rename(location, path, new_name),
            |renamed| vec![("to", quoted(renamed))],
        )
    }

    /// Review → Merge (or Accept) of an Agent Workspace into the Primary
    /// Drive: one line naming the workspace, its agent, the result, and the
    /// paths applied or in conflict. No file bytes. A merge with conflicts
    /// changes nothing and is recorded with `status="conflicts"`.
    pub fn integrate_workspace(
        drive: &DriveService,
        token: &str,
        mutation: &'static str,
        workspace_id: &str,
    ) -> Result<crate::storage::MergeResult, StorageError> {
        let agent = std::cell::RefCell::new(String::from("-"));
        let agent_after = || vec![("agent", agent.borrow().clone())];
        audited_with(
            drive, token, mutation, "drive",
            vec![("workspace", quoted(workspace_id))],
            || {
                let principal = signed_in(drive, token)?;
                if let Ok(workspace) = drive.get_workspace(&principal, workspace_id) {
                    *agent.borrow_mut() = workspace.agent_id;
                }
                if mutation == "merge_workspace" {
                    drive.merge_workspace(&principal, workspace_id)
                } else {
                    drive.accept_workspace(&principal, workspace_id)
                }
            },
            |result| {
                let applied: Vec<String> = result.applied_changes.iter().map(|change| change.path.clone()).collect();
                let conflicts: Vec<String> = result.conflicts.iter().map(|conflict| conflict.path.clone()).collect();
                vec![
                    ("agent", agent.borrow().clone()),
                    ("status", quoted(&result.status)),
                    ("applied", quoted_list(&applied)),
                    ("conflicts", quoted_list(&conflicts)),
                ]
            },
            agent_after,
        )
    }

    /// Menu Move and drag & drop are the same command: one move, one line.
    pub fn move_item(drive: &DriveService, token: &str, location: &str, source: &str, destination: &str) -> Result<String, StorageError> {
        audited(
            drive, token, "move", location,
            vec![("from", quoted(source)), ("into", quoted(destination))],
            || drive.move_item(location, source, destination),
            |moved| vec![("to", quoted(moved))],
        )
    }

    pub fn delete_to_trash(drive: &DriveService, token: &str, location: &str, path: &str) -> Result<String, StorageError> {
        audited(
            drive, token, "trash", location,
            vec![("path", quoted(path))],
            || drive.delete_to_trash(location, path),
            |trash_name| vec![("trash", quoted(trash_name))],
        )
    }

    pub fn restore_from_trash(drive: &DriveService, token: &str, trash_name: &str) -> Result<String, StorageError> {
        restore_from_trash_with(drive, token, trash_name, crate::storage::RestoreChoice::Original)
    }

    /// Where a Trash item came from (the audit line names it).
    fn trash_origin(drive: &DriveService, trash_name: &str) -> String {
        drive
            .list_trash()
            .ok()
            .and_then(|items| items.into_iter().find(|item| item.name == trash_name))
            .map(|item| item.location)
            .unwrap_or_else(|| "trash".to_string())
    }

    pub fn restore_from_trash_with(
        drive: &DriveService,
        token: &str,
        trash_name: &str,
        choice: crate::storage::RestoreChoice,
    ) -> Result<String, StorageError> {
        // The line names where the item returns to (its original location).
        let location = trash_origin(drive, trash_name);
        let mut target = vec![("trash", quoted(trash_name))];
        match &choice {
            crate::storage::RestoreChoice::Original => {}
            crate::storage::RestoreChoice::KeepBoth => target.push(("choice", "keep_both".to_string())),
            crate::storage::RestoreChoice::As(_) => target.push(("choice", "as".to_string())),
        }
        audited(
            drive, token, "trash_restore", &location,
            target,
            || drive.restore_from_trash_with(trash_name, choice),
            |restored| vec![("path", quoted(restored))],
        )
    }

    /// Read-only: the space versions use and what a clean-up would remove.
    pub fn version_retention(drive: &DriveService, token: &str) -> Result<crate::storage::VersionRetention, StorageError> {
        private_read(drive, token, || drive.version_retention())
    }

    /// The explicit clean-up. The line holds counts only.
    pub fn clean_up_versions(
        drive: &DriveService,
        token: &str,
        expected_versions: usize,
        expected_bytes: u64,
    ) -> Result<crate::storage::VersionCleanup, StorageError> {
        audited(
            drive, token, "version_cleanup", "drive",
            vec![("expected_versions", expected_versions.to_string()), ("expected_bytes", expected_bytes.to_string())],
            || drive.clean_up_versions(expected_versions, expected_bytes),
            |done| vec![
                ("removed_versions", done.removed_versions.to_string()),
                ("removed_blobs", done.removed_blobs.to_string()),
                ("removed_bytes", done.removed_bytes.to_string()),
            ],
        )
    }

    pub fn set_version_auto_cleanup(drive: &DriveService, token: &str, enabled: bool) -> Result<(), StorageError> {
        audited(
            drive, token, "version_auto_cleanup", "drive",
            vec![("enabled", enabled.to_string())],
            || drive.set_version_auto_cleanup(enabled),
            |_| Vec::new(),
        )
    }

    pub fn delete_from_trash(drive: &DriveService, token: &str, trash_name: &str) -> Result<(), StorageError> {
        let location = trash_origin(drive, trash_name);
        audited(
            drive, token, "trash_delete", &location,
            vec![("trash", quoted(trash_name))],
            || drive.delete_from_trash(trash_name),
            |_| Vec::new(),
        )
    }

    /// A native drop: one import operation for the dropped files.
    pub fn import_files(drive: &DriveService, token: &str, location: &str, destination: &str, paths: &[PathBuf]) -> Result<Vec<String>, StorageError> {
        audited(
            drive, token, "import", location,
            vec![("into", quoted(destination)), ("files", paths.len().to_string())],
            || drive.import_dropped_files(location, destination, paths),
            |imported| vec![("paths", quoted_list(imported))],
        )
    }

    /// Files chosen in the picker: one import operation. Each file is copied
    /// in turn; on a failure the line names the files that did arrive.
    pub fn import_picked(drive: &DriveService, token: &str, location: &str, destination: &str, sources: &[String]) -> Result<Vec<String>, StorageError> {
        let imported = std::cell::RefCell::new(Vec::new());
        audited_with(
            drive, token, "import", location,
            vec![("into", quoted(destination)), ("files", sources.len().to_string())],
            || {
                for source in sources {
                    let path = drive.import_file(location, source, destination)?;
                    imported.borrow_mut().push(path);
                }
                Ok(imported.borrow().clone())
            },
            |paths| vec![("paths", quoted_list(paths))],
            // Files copied before the failure stay; the same line names them.
            || vec![("paths", quoted_list(&imported.borrow()))],
        )
    }

    pub fn save_extracted_text(drive: &DriveService, token: &str, location: &str, file_name: &str, text: &str) -> Result<String, StorageError> {
        // The text itself is never logged, only its size.
        audited(
            drive, token, "extracted_text_write", location,
            vec![("path", quoted(file_name)), ("chars", text.chars().count().to_string())],
            || drive.save_extracted_text(location, file_name, text),
            |saved| vec![("sidecar", quoted(saved))],
        )
    }

    /// A private Finder read (Partial Finder Lock, phase 3). The session is
    /// checked first, before the location or path is even parsed, so every
    /// refusal is the same `unauthorized` "Session is not valid" whether the
    /// path exists or not. The check finishes (and drops the identity lock)
    /// before the read starts, so it never nests inside a storage lock.
    /// Refusals are not audited: reads are frequent and change nothing.
    fn private_read<T>(
        drive: &DriveService,
        token: &str,
        read: impl FnOnce() -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        signed_in(drive, token)?;
        read()
    }

    /// The general places of This Mac, by name only: no sizes, dates, or
    /// whether a folder exists. All a signed-out window may list.
    pub(crate) fn this_mac_places() -> Vec<FileSystemItem> {
        [("ARXSHIP Vault", "ARXSHIP-Vault"), ("Documents", "Documents"), ("Downloads", "Downloads")]
            .into_iter()
            .map(|(name, relative_path)| FileSystemItem {
                name: name.to_string(),
                relative_path: relative_path.to_string(),
                kind: "folder".to_string(),
                size_bytes: 0,
                extension: String::new(),
                modified_unix: 0,
                created_unix: None,
            })
            .collect()
    }

    /// Signed out, only the exact top of This Mac answers, and only with the
    /// three general names (no file system access). Any other location or
    /// path, including spellings of the same top, is refused.
    pub fn list_directory(drive: &DriveService, token: &str, location: &str, path: &str) -> Result<Vec<FileSystemItem>, StorageError> {
        match signed_in(drive, token) {
            Ok(_) => drive.list_directory(location, path),
            Err(_) if location == "this-mac" && path.is_empty() => Ok(this_mac_places()),
            Err(err) => Err(err),
        }
    }

    pub fn list_documents(drive: &DriveService, token: &str) -> Result<Vec<String>, StorageError> {
        private_read(drive, token, || drive.list_documents())
    }

    pub fn item_metadata(drive: &DriveService, token: &str, location: &str, path: &str) -> Result<FileSystemItem, StorageError> {
        private_read(drive, token, || drive.metadata(location, path))
    }

    pub fn search(drive: &DriveService, token: &str, location: &str, path: &str, query: &str, scope: &str) -> Result<Vec<FileSystemItem>, StorageError> {
        private_read(drive, token, || drive.search(location, path, query, scope))
    }

    pub fn item_tags(drive: &DriveService, token: &str, location: &str, path: &str) -> Result<Vec<String>, StorageError> {
        private_read(drive, token, || drive.item_tags(location, path))
    }

    pub fn drive_tag_map(drive: &DriveService, token: &str) -> Result<std::collections::BTreeMap<String, Vec<String>>, StorageError> {
        private_read(drive, token, || drive.drive_tag_map())
    }

    pub fn tagged_drive_items(drive: &DriveService, token: &str, tag: &str) -> Result<Vec<FileSystemItem>, StorageError> {
        private_read(drive, token, || drive.tagged_drive_items(tag))
    }

    pub fn list_trash(drive: &DriveService, token: &str) -> Result<Vec<TrashItem>, StorageError> {
        private_read(drive, token, || drive.list_trash())
    }

    /// Ask's sources (phase 4): file text and extracted text. Refused before
    /// the scope, location, or path is looked at.
    pub fn collect_rag_sources(drive: &DriveService, token: &str, location: &str, path: &str, scope: &str) -> Result<Vec<RagSource>, StorageError> {
        private_read(drive, token, || drive.collect_rag_sources(location, path, scope))
    }

    pub fn unextracted_documents(
        drive: &DriveService,
        token: &str,
        location: &str,
        path: &str,
        scope: &str,
    ) -> Result<Vec<crate::storage::UnextractedDocument>, StorageError> {
        private_read(drive, token, || drive.unextracted_documents(location, path, scope))
    }

    /// Version history (phase 4): ids, hashes, sizes, and times. Refused
    /// alike whether the file or its history exists.
    pub fn list_versions(drive: &DriveService, token: &str, location: &str, path: &str) -> Result<Vec<FileVersion>, StorageError> {
        private_read(drive, token, || drive.list_versions(location, path))
    }

    /// Historical bytes (phase 4). Refused alike for any version id.
    pub fn read_version(drive: &DriveService, token: &str, location: &str, path: &str, version_id: &str) -> Result<Vec<u8>, StorageError> {
        private_read(drive, token, || drive.read_version(location, path, version_id))
    }

    /// The live file against its newest version (phase 4). The session is
    /// checked, and the identity lock released, before the Drive takes the
    /// primary storage lock, so the two locks are never held together here.
    pub fn version_status(drive: &DriveService, token: &str, location: &str, path: &str) -> Result<VersionStatus, StorageError> {
        private_read(drive, token, || drive.version_status(location, path))
    }

    /// Refused before the item is resolved or anything is opened. A file
    /// opens only if it passes the executable-safety policy (phase 5).
    pub fn open_item(drive: &DriveService, token: &str, location: &str, path: &str) -> Result<crate::drive::OpenResult, StorageError> {
        private_read(drive, token, || drive.open_item(location, path))
    }

    pub fn open_with_apps(
        drive: &DriveService,
        token: &str,
        location: &str,
        path: &str,
        catalog: &dyn crate::apps::AppCatalog,
    ) -> Result<Vec<crate::apps::AppChoice>, StorageError> {
        private_read(drive, token, || drive.open_with_apps(location, path, catalog))
    }

    pub fn open_item_with_app(
        drive: &DriveService,
        token: &str,
        location: &str,
        path: &str,
        bundle_id: &str,
        catalog: &dyn crate::apps::AppCatalog,
    ) -> Result<crate::drive::OpenResult, StorageError> {
        private_read(drive, token, || drive.open_item_with_app(location, path, bundle_id, catalog))
    }

    /// One line per share, with no path: which file left is not recorded,
    /// only that one was offered to the share sheet.
    pub fn share_item(
        drive: &DriveService,
        token: &str,
        location: &str,
        path: &str,
        presenter: &dyn crate::apps::SharePresenter,
    ) -> Result<(), StorageError> {
        audited(
            drive, token, "share", location,
            vec![("items", "1".to_string())],
            || drive.share_item(location, path, presenter),
            |_| Vec::new(),
        )
    }

    /// The request to fill an Office file: its bytes are read here, in Rust,
    /// from the Drive (never by the window), at most 10 MB, never from Trash.
    pub fn office_fill_payload(
        drive: &DriveService,
        token: &str,
        location: &str,
        path: &str,
        prompt: &str,
        provider: Option<String>,
    ) -> Result<serde_json::Value, StorageError> {
        private_read(drive, token, || {
            let host = drive.backend().item_host_path(location, path)?;
            let kind = crate::office::office_extension(path)
                .ok_or_else(|| crate::office::refused("only .xlsx, .docx and .pptx files can be filled"))?;
            if !host.is_file() {
                return Err(StorageError::not_a_file("Choose a file to fill"));
            }
            let size = std::fs::metadata(&host).map_err(|_| StorageError::io("Failed to read file"))?.len();
            if size > crate::office::MAX_OFFICE_BYTES as u64 {
                return Err(crate::office::refused("it is larger than 10 MB"));
            }
            let bytes = std::fs::read(&host).map_err(|_| StorageError::io("Failed to read file"))?;
            Ok(serde_json::json!({
                "kind": kind,
                "file_base64": crate::apps::base64(&bytes),
                "prompt": prompt,
                "provider": provider,
            }))
        })
    }

    /// Saving or removing a provider key: one line naming the provider only.
    pub fn change_provider_key(
        drive: &DriveService,
        token: &str,
        provider: &str,
        change: impl FnOnce() -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        audited(drive, token, "ai_provider_key", "drive", vec![("provider", quoted(provider))], change, |_| Vec::new())
    }

    /// B2: a drag out of ARXSHIP. One audit line with the logical path and
    /// the version (or "-"), never the host path of a copy.
    pub fn drag_out(
        drive: &DriveService,
        token: &str,
        location: &str,
        path: &str,
        version_id: Option<&str>,
        cache: &std::path::Path,
        now: i64,
    ) -> Result<crate::drive::DragOutFile, StorageError> {
        audited(
            drive, token, "drag_out", location,
            vec![("path", quoted(path)), ("version", quoted(version_id.unwrap_or("-")))],
            || drive.prepare_drag_out(location, path, version_id, cache, now),
            |out| vec![("kind", out.kind.to_string())],
        )
    }

    /// L1: the recovery phrase ceremony. The phrase lives only in this
    /// process while it is being created (per vault), and is wiped when the
    /// ceremony ends or is cancelled. Only the result is kept: the keyring
    /// (verifier, wrapped data keys, public keys) and this Mac's data keys
    /// in the keychain. The audit line names the verifier's first 8 digits.
    pub fn recovery_status(
        drive: &DriveService,
        vault: &crate::storage::LocalStorageBackend,
        token: &str,
    ) -> Result<crate::storage::RecoveryStatus, StorageError> {
        private_read(drive, token, || {
            Ok(vault.keyring()?.map(|keyring| keyring.status()).unwrap_or_else(crate::storage::RecoveryStatus::none))
        })
    }

    pub fn begin_recovery_phrase(
        drive: &DriveService,
        vault: &crate::storage::LocalStorageBackend,
        token: &str,
    ) -> Result<Vec<String>, StorageError> {
        signed_in(drive, token)?;
        if vault.keyring()?.is_some() {
            return Err(StorageError::conflict("This vault already has a recovery phrase."));
        }
        let phrase = crate::seed::Phrase::generate().map_err(|error| StorageError::io(&error.0))?;
        let words = phrase.words();
        let mut positions: Vec<usize> = Vec::new();
        while positions.len() < 4 {
            let mut byte = [0u8; 1];
            getrandom::fill(&mut byte).map_err(|_| StorageError::io("No randomness is available"))?;
            let position = usize::from(byte[0] % 24) + 1;
            if !positions.contains(&position) {
                positions.push(position);
            }
        }
        positions.sort_unstable();
        pending_phrases().insert(vault.ceremony_vault()?, PendingPhrase { phrase, positions });
        Ok(words)
    }

    /// The word numbers to type back (1-based, ascending).
    pub fn recovery_quiz(vault: &crate::storage::LocalStorageBackend) -> Result<Vec<usize>, StorageError> {
        pending_phrases()
            .get(&vault.ceremony_vault()?)
            .map(|pending| pending.positions.clone())
            .ok_or_else(|| StorageError::not_found("No recovery phrase is being created."))
    }

    pub fn cancel_recovery_phrase(vault: &crate::storage::LocalStorageBackend) {
        if let Ok(root) = vault.ceremony_vault() {
            pending_phrases().remove(&root);
        }
    }

    pub fn confirm_recovery_phrase(
        drive: &DriveService,
        vault: &crate::storage::LocalStorageBackend,
        token: &str,
        answers: &[String],
        passphrase: &str,
    ) -> Result<crate::storage::RecoveryStatus, StorageError> {
        audited(
            drive, token, "recovery_phrase", "drive", Vec::new(),
            || {
                let root_path = vault.ceremony_vault()?;
                let mut pending = pending_phrases();
                let current = pending.get(&root_path).ok_or_else(|| StorageError::not_found("No recovery phrase is being created."))?;
                let words = current.phrase.words();
                if answers.len() != current.positions.len() {
                    return Err(StorageError::invalid_name("Type each of the asked words."));
                }
                for (position, answer) in current.positions.iter().zip(answers) {
                    if answer.trim().to_lowercase() != words[position - 1] {
                        return Err(StorageError::invalid_name(&format!("Word {position} does not match. Look at your paper again.")));
                    }
                }
                if !passphrase.is_empty() && passphrase.chars().count() < 12 {
                    return Err(StorageError::invalid_name("A passphrase needs at least 12 characters (leave it empty for none)."));
                }
                let root = crate::seed::Root::derive(&current.phrase, passphrase).map_err(|error| StorageError::io(&error.0))?;
                let (keyring, keys) = crate::storage::Keyring::create(&root, !passphrase.is_empty(), chrono::Utc::now().timestamp())?;
                vault.store_data_keys(&keys)?;
                vault.save_keyring(&keyring)?;
                // L1-3: the audit chain continues with the phrase's key (cross-signed).
                vault.switch_chain_key(&root.chain_signing_key())?;
                // L1-5: this account now recovers with the phrase (the old key stops working).
                let (_, canonical) = root.account_recovery_key();
                drive.backend().use_phrase_recovery(token, &canonical)?;
                // The ceremony is over: the phrase is dropped (and wiped) here.
                pending.remove(&root_path);
                Ok(keyring.status())
            },
            |status| vec![("verifier", quoted(&status.verifier))],
        )
    }

    struct PendingPhrase {
        phrase: crate::seed::Phrase,
        positions: Vec<usize>,
    }

    fn pending_phrases() -> std::sync::MutexGuard<'static, std::collections::HashMap<PathBuf, PendingPhrase>> {
        static PENDING: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, PendingPhrase>>> = std::sync::OnceLock::new();
        PENDING.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// B3 stage 2: anchoring in Bitcoin. Reading needs a session; turning
    /// it on or off and exporting are audited (no host paths).
    pub fn anchor_status(
        drive: &DriveService,
        vault: &crate::storage::LocalStorageBackend,
        token: &str,
        config: &crate::storage::anchor::AnchorConfig,
    ) -> Result<crate::storage::anchor::AnchorReport, StorageError> {
        private_read(drive, token, || vault.anchor_report(config, String::new()))
    }

    pub fn set_anchoring(
        drive: &DriveService,
        vault: &crate::storage::LocalStorageBackend,
        token: &str,
        enabled: bool,
    ) -> Result<crate::storage::anchor::AnchorReport, StorageError> {
        audited(drive, token, "anchoring", "drive", vec![("enabled", enabled.to_string())], || vault.set_anchoring(enabled), |_| Vec::new())?;
        let config = crate::storage::anchor::AnchorConfig::production();
        vault.anchor_report(&config, if enabled { "Anchoring is on.".into() } else { "Anchoring is off.".into() })
    }

    /// Anchor now, then do whatever else is due (upgrades, checks).
    pub fn anchor_now(
        drive: &DriveService,
        vault: &crate::storage::LocalStorageBackend,
        token: &str,
        config: &crate::storage::anchor::AnchorConfig,
        now: i64,
    ) -> Result<crate::storage::anchor::AnchorReport, StorageError> {
        signed_in(drive, token)?;
        let report = vault.anchor_head(crate::storage::anchor::AnchorReason::Manual, config, now)?;
        vault.anchor_maintenance(config, now);
        vault.anchor_report(config, report.message)
    }

    /// The exported folder's name; it is written outside the vault.
    pub fn export_chain_proof(
        drive: &DriveService,
        vault: &crate::storage::LocalStorageBackend,
        token: &str,
        destination: &std::path::Path,
        include_events: bool,
        now: i64,
    ) -> Result<String, StorageError> {
        audited(
            drive, token, "chain_export", "drive",
            vec![("events", include_events.to_string())],
            || vault.export_chain_proof(destination, include_events, now),
            |_| Vec::new(),
        )
        .map(|folder| folder.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default())
    }

    /// The audit chain (B3): read-only, so not audited; a session is needed
    /// because events name Drive paths.
    pub fn chain_view(drive: &DriveService, token: &str, path: Option<&str>) -> Result<Vec<crate::storage::ChainEntry>, StorageError> {
        private_read(drive, token, || drive.backend().chain_view(path))
    }

    pub fn verify_chain(drive: &DriveService, token: &str) -> Result<crate::storage::ChainReport, StorageError> {
        private_read(drive, token, || drive.backend().verify_chain())
    }

    /// The Claude limits, model and this month's spending (Settings).
    pub fn ai_budget(drive: &DriveService, token: &str) -> Result<crate::storage::AiBudget, StorageError> {
        private_read(drive, token, || drive.backend().ai_budget())
    }

    /// Changing the Claude limits or model: one line with the new values
    /// (numbers and a model id, nothing private).
    pub fn set_ai_budget(
        drive: &DriveService,
        token: &str,
        per_request_usd: f64,
        monthly_usd: f64,
        model: &str,
    ) -> Result<crate::storage::AiBudget, StorageError> {
        audited(
            drive, token, "ai_budget", "drive",
            vec![
                ("per_request_usd", format!("{per_request_usd:.2}")),
                ("monthly_usd", format!("{monthly_usd:.2}")),
                ("model", quoted(model)),
            ],
            || drive.backend().set_ai_budget(per_request_usd, monthly_usd, model),
            |_| Vec::new(),
        )?;
        drive.backend().ai_budget()
    }

    /// A checked Office file kept for a proposal: one line with its type and
    /// size, never its name or contents.
    pub fn stage_office_file(drive: &DriveService, token: &str, relative_path: &str, bytes: &[u8]) -> Result<String, StorageError> {
        let extension = crate::office::office_extension(relative_path).unwrap_or("other");
        audited(
            drive, token, "office_stage", "drive",
            vec![("type", quoted(extension)), ("bytes", bytes.len().to_string())],
            || drive.backend().stage_office_file(relative_path, bytes),
            |_| Vec::new(),
        )
    }

    pub fn list_launch_sets(drive: &DriveService, token: &str) -> Result<Vec<crate::storage::LaunchSet>, StorageError> {
        private_read(drive, token, || drive.backend().list_launch_sets())
    }

    /// Launch Sets as the window shows them: app names, and whether each app is installed.
    pub fn launch_sets(
        drive: &DriveService,
        token: &str,
        catalog: &dyn crate::apps::AppCatalog,
    ) -> Result<Vec<crate::drive::LaunchSetView>, StorageError> {
        private_read(drive, token, || drive.launch_sets(catalog))
    }

    /// Launch Set changes: the set id and counts, never item paths or the
    /// set's name (it is the person's text).
    pub fn create_launch_set(drive: &DriveService, token: &str, name: &str) -> Result<String, StorageError> {
        audited(drive, token, "launch_set_create", "drive", Vec::new(), || drive.backend().create_launch_set(name), |id| {
            vec![("set", quoted(id))]
        })
    }

    pub fn rename_launch_set(drive: &DriveService, token: &str, id: &str, name: &str) -> Result<(), StorageError> {
        audited(drive, token, "launch_set_rename", "drive", vec![("set", quoted(id))], || drive.backend().rename_launch_set(id, name), |_| Vec::new())
    }

    pub fn delete_launch_set(drive: &DriveService, token: &str, id: &str) -> Result<(), StorageError> {
        audited(drive, token, "launch_set_delete", "drive", vec![("set", quoted(id))], || drive.backend().delete_launch_set(id), |_| Vec::new())
    }

    pub fn add_launch_items(drive: &DriveService, token: &str, id: &str, paths: &[String]) -> Result<(), StorageError> {
        audited(
            drive, token, "launch_set_add", "drive",
            vec![("set", quoted(id)), ("count", paths.len().to_string())],
            || drive.backend().add_launch_items(id, paths),
            |_| Vec::new(),
        )
    }

    pub fn remove_launch_items(drive: &DriveService, token: &str, id: &str, paths: &[String]) -> Result<(), StorageError> {
        audited(
            drive, token, "launch_set_remove", "drive",
            vec![("set", quoted(id)), ("count", paths.len().to_string())],
            || drive.backend().remove_launch_items(id, paths),
            |_| Vec::new(),
        )
    }

    pub fn set_launch_item_app(drive: &DriveService, token: &str, id: &str, path: &str, bundle_id: &str) -> Result<(), StorageError> {
        audited(
            drive, token, "launch_set_app", "drive",
            vec![("set", quoted(id)), ("app", quoted(bundle_id))],
            || drive.backend().set_launch_item_app(id, path, bundle_id),
            |_| Vec::new(),
        )
    }

    /// `open_item` with the launcher passed in, for tests.
    #[cfg(test)]
    pub fn open_item_with(
        drive: &DriveService,
        token: &str,
        location: &str,
        path: &str,
        launch: impl FnOnce(&std::path::Path) -> Result<(), StorageError>,
    ) -> Result<crate::drive::OpenResult, StorageError> {
        private_read(drive, token, || drive.open_item_with(location, path, launch))
    }

    /// Extract a PDF or DOCX without storing anything (the legacy
    /// `extract_pdf_text` command). Read-only, so not audited, but it reads
    /// Drive content and needs a session.
    pub fn preview_document_text(drive: &DriveService, token: &str, location: &str, path: &str) -> Result<String, StorageError> {
        super::signed_in(drive, token)?;
        drive.extract_pdf_text(location, path)
    }

    /// Extract a PDF or DOCX and store its text sidecar (V0.6.1). The
    /// line names the file, the extractor, and the size; never the text.
    pub fn extract_document(drive: &DriveService, token: &str, location: &str, path: &str) -> Result<crate::storage::DocumentExtraction, StorageError> {
        audited(
            drive, token, "document_extract", location,
            vec![("path", quoted(path))],
            || drive.extract_document(location, path),
            |done| vec![
                ("sidecar", quoted(&done.saved_path)),
                ("extractor", quoted(&done.extractor)),
                ("chars", done.text.chars().count().to_string()),
                ("truncated", done.truncated.to_string()),
            ],
        )
    }

    pub fn record_version(drive: &DriveService, token: &str, location: &str, path: &str) -> Result<FileVersion, StorageError> {
        audited(
            drive, token, "version_record", location,
            vec![("path", quoted(path))],
            || drive.record_version(location, path),
            |version| vec![("version", quoted(&version.id))],
        )
    }

    pub fn set_item_tag(drive: &DriveService, token: &str, location: &str, path: &str, tag: &str, enabled: bool) -> Result<Vec<String>, StorageError> {
        audited(
            drive, token, if enabled { "tag_add" } else { "tag_remove" }, location,
            vec![("path", quoted(path)), ("tag", quoted(tag))],
            || drive.set_item_tag(location, path, tag, enabled),
            |_| Vec::new(),
        )
    }

    /// One line for the whole change: the tag and how many items, never
    /// their paths (a selection can be long).
    pub fn set_items_tag(
        drive: &DriveService,
        token: &str,
        location: &str,
        paths: &[String],
        tag: &str,
        enabled: bool,
    ) -> Result<std::collections::BTreeMap<String, Vec<String>>, StorageError> {
        audited(
            drive, token, if enabled { "tag_add_many" } else { "tag_remove_many" }, location,
            vec![("tag", quoted(tag)), ("count", paths.len().to_string())],
            || drive.set_items_tag(location, paths, tag, enabled),
            |tagged| vec![("items", tagged.len().to_string())],
        )
    }

    pub fn view_group_by(drive: &DriveService, token: &str, location: &str, path: &str) -> Result<String, StorageError> {
        private_read(drive, token, || drive.view_group_by(location, path))
    }

    /// A display setting: kept in the vault so it follows the folder, and
    /// audited like any other vault write.
    pub fn set_view_group_by(drive: &DriveService, token: &str, location: &str, path: &str, group_by: &str) -> Result<(), StorageError> {
        audited(
            drive, token, "view_group_by", location,
            vec![("path", quoted(path)), ("group_by", quoted(group_by))],
            || drive.set_view_group_by(location, path, group_by),
            |_| Vec::new(),
        )
    }

    /// One restore operation. "Save Current & Restore" also saves the file as
    /// it was first; that capture is named in the same line (`captured`),
    /// apart from the requested and resulting versions.
    pub fn restore_version(
        drive: &DriveService,
        token: &str,
        location: &str,
        path: &str,
        version_id: &str,
        expected_current_sha256: &str,
        capture_current: bool,
    ) -> Result<RestoreOutcome, StorageError> {
        audited(
            drive, token, "version_restore", location,
            vec![
                ("path", quoted(path)),
                ("requested", quoted(version_id)),
                ("capture_current", capture_current.to_string()),
            ],
            || drive.restore_version(location, path, version_id, expected_current_sha256, capture_current),
            |outcome| {
                vec![
                    ("status", quoted(&outcome.status)),
                    ("captured", outcome.captured.as_ref().map(|v| quoted(&v.id)).unwrap_or_else(|| "-".to_string())),
                    ("result_version", quoted(&outcome.version.id)),
                ]
            },
        )
    }
}

#[tauri::command]
pub fn create_folder(
    location: String,
    relative_path: String,
    name: String,
) -> Result<String, StorageError> {
    authorized(|token| {
        finder::create_folder(&DriveService::local()?, token, &location, &relative_path, &name)
    })
}

#[tauri::command]
pub fn rename_item(
    location: String,
    relative_path: String,
    new_name: String,
) -> Result<String, StorageError> {
    authorized(|token| {
        finder::rename(&DriveService::local()?, token, &location, &relative_path, &new_name)
    })
}

#[tauri::command]
pub fn move_item(
    location: String,
    source_relative_path: String,
    destination_relative_path: String,
) -> Result<String, StorageError> {
    authorized(|token| {
        finder::move_item(
            &DriveService::local()?,
            token,
            &location,
            &source_relative_path,
            &destination_relative_path,
        )
    })
}

#[tauri::command]
pub fn delete_item(
    location: String,
    relative_path: String,
) -> Result<String, StorageError> {
    authorized(|token| {
        finder::delete_to_trash(&DriveService::local()?, token, &location, &relative_path)
    })
}

#[tauri::command]
pub fn list_trash() -> Result<Vec<TrashItem>, StorageError> {
    authorized(|token| {
        finder::list_trash(&DriveService::local()?, token)
    })
}

/// Restore a Trash item. `choice`: none or "original" (refused when the
/// name is taken or hidden), "keep_both" ("name 2.ext"), or "as" with
/// `new_name` (Restore As…, never a name starting with a dot).
#[tauri::command]
pub fn restore_item(trash_name: String, choice: Option<String>, new_name: Option<String>) -> Result<String, StorageError> {
    let choice = match choice.as_deref() {
        None | Some("original") => crate::storage::RestoreChoice::Original,
        Some("keep_both") => crate::storage::RestoreChoice::KeepBoth,
        Some("as") => crate::storage::RestoreChoice::As(new_name.unwrap_or_default()),
        Some(_) => return Err(StorageError::invalid_path("Restore choice is invalid")),
    };
    authorized(|token| {
        finder::restore_from_trash_with(&DriveService::local()?, token, &trash_name, choice)
    })
}

/// Delete one Trash item permanently (the window asks first).
#[tauri::command]
pub fn delete_trash_item(trash_name: String) -> Result<(), StorageError> {
    authorized(|token| {
        finder::delete_from_trash(&DriveService::local()?, token, &trash_name)
    })
}

#[tauri::command]
pub fn search_drive(
    location: String,
    relative_path: String,
    query: String,
    scope: String,
) -> Result<Vec<FileSystemItem>, StorageError> {
    authorized(|token| {
        finder::search(&DriveService::local()?, token, &location, &relative_path, &query, &scope)
    })
}

/// Ask's sources: file text, so a session is required (phase 4). Scope
/// rules are unchanged and still applied by the Drive.
#[tauri::command]
pub fn collect_rag_sources(
    location: String,
    relative_path: String,
    scope: String,
) -> Result<Vec<RagSource>, StorageError> {
    authorized(|token| {
        finder::collect_rag_sources(&DriveService::local()?, token, &location, &relative_path, &scope)
    })
}

/// PDF and DOCX files in an Ask scope that still need text extraction.
#[tauri::command]
pub fn unextracted_documents(
    location: String,
    relative_path: String,
    scope: String,
) -> Result<Vec<crate::storage::UnextractedDocument>, StorageError> {
    authorized(|token| {
        finder::unextracted_documents(&DriveService::local()?, token, &location, &relative_path, &scope)
    })
}

#[tauri::command]
pub fn get_item_metadata(
    location: String,
    relative_path: String,
) -> Result<FileSystemItem, StorageError> {
    authorized(|token| {
        finder::item_metadata(&DriveService::local()?, token, &location, &relative_path)
    })
}

/// Opening needs a session (phase 3). What may be opened, and how, is
/// unchanged: executable handling is a later phase.
#[tauri::command]
pub fn open_item(
    location: String,
    relative_path: String,
) -> Result<crate::drive::OpenResult, StorageError> {
    authorized(|token| {
        finder::open_item(&DriveService::local()?, token, &location, &relative_path)
    })
}

/// Picks files with the native dialog in this process, then copies them
/// into the Drive. The webview never supplies a source path.
#[tauri::command]
pub async fn import_document(app: tauri::AppHandle) -> Result<Vec<String>, StorageError> {
    let token = native_session::ACTIVE.token()?;
    let result = import_picked_files(app, &token, "drive", "").await;
    after_session_use(&token, result)
}

/// Import the files from the most recent native drop. Source paths stay in Rust.
#[tauri::command]
pub fn import_native_drop(
    drop_state: tauri::State<PendingNativeDrop>,
    location: String,
    destination_relative_path: String,
) -> Result<Vec<String>, StorageError> {
    // Taken first, before the session check, so a refused drop is
    // discarded and never replayed later.
    let paths = drop_state.take();
    authorized(|token| {
        finder::import_files(
            &DriveService::local()?,
            token,
            &location,
            &destination_relative_path,
            &paths,
        )
    })
}

#[tauri::command]
pub async fn import_document_to_folder(
    app: tauri::AppHandle,
    location: String,
    destination_relative_path: String,
) -> Result<Vec<String>, StorageError> {
    let token = native_session::ACTIVE.token()?;
    let result = import_picked_files(app, &token, &location, &destination_relative_path).await;
    after_session_use(&token, result)
}

/// Legacy preview: extract a PDF or DOCX without storing it. No longer used
/// by the app's own UI (which calls `extract_document_text`); kept so older
/// callers keep working, but it now requires a session like every other
/// command that reads Drive content.
#[tauri::command]
pub fn extract_pdf_text(
    location: String,
    file_name: String,
) -> Result<String, StorageError> {
    authorized(|token| {
        finder::preview_document_text(&DriveService::local()?, token, &location, &file_name)
    })
}

/// Extract a PDF or DOCX in Rust and store its sidecar. Requires a session;
/// the text never comes from the caller.
#[tauri::command]
pub fn extract_document_text(
    location: String,
    relative_path: String,
) -> Result<crate::storage::DocumentExtraction, StorageError> {
    authorized(|token| {
        finder::extract_document(&DriveService::local()?, token, &location, &relative_path)
    })
}

#[tauri::command]
pub fn save_extracted_text(
    location: String,
    file_name: String,
    text: String,
) -> Result<String, StorageError> {
    authorized(|token| {
        finder::save_extracted_text(&DriveService::local()?, token, &location, &file_name, &text)
    })
}

async fn import_picked_files(
    app: tauri::AppHandle,
    session_token: &str,
    location: &str,
    destination_relative_path: &str,
) -> Result<Vec<String>, StorageError> {
    let drive = DriveService::local()?;
    // Refuse (and record the refusal) before the file picker opens.
    finder::authorize(
        &drive,
        session_token,
        "import",
        location,
        vec![("into", finder::quoted(destination_relative_path))],
    )?;

    if matches!(location, "recents" | "trash") {
        return Err(StorageError::unsupported(
            "Import into ARXSHIP Drive, Documents, or Downloads",
        ));
    }

    if location == "this-mac" && destination_relative_path.trim().is_empty() {
        return Err(StorageError::unsupported(
            "Open Documents, Downloads, or ARXSHIP Vault before importing",
        ));
    }

    // Reject an illegal destination before asking the user to pick files.
    drive.list_directory(location, destination_relative_path)?;

    let picked = app
        .dialog()
        .file()
        .add_filter("Documents", &["pdf", "txt", "docx", "md"])
        .blocking_pick_files();

    let Some(picked) = picked else {
        return Ok(Vec::new());
    };

    let mut sources = Vec::new();

    for file in picked {
        let path = file
            .into_path()
            .map_err(|_| StorageError::invalid_path("Selected item is not a local file"))?;
        let source = path
            .to_str()
            .ok_or_else(|| StorageError::invalid_path("Selected path is not valid Unicode"))?;
        sources.push(source.to_string());
    }

    // The session is checked again: it may have ended while the picker was open.
    finder::import_picked(&drive, session_token, location, destination_relative_path, &sources)
}

#[tauri::command]
pub fn record_file_version(
    location: String,
    relative_path: String,
) -> Result<FileVersion, StorageError> {
    authorized(|token| {
        finder::record_version(&DriveService::local()?, token, &location, &relative_path)
    })
}

#[tauri::command]
pub fn list_file_versions(
    location: String,
    relative_path: String,
) -> Result<Vec<FileVersion>, StorageError> {
    authorized(|token| {
        finder::list_versions(&DriveService::local()?, token, &location, &relative_path)
    })
}

#[tauri::command]
pub fn read_file_version(
    location: String,
    relative_path: String,
    version_id: String,
) -> Result<Vec<u8>, StorageError> {
    authorized(|token| {
        finder::read_version(&DriveService::local()?, token, &location, &relative_path, &version_id)
    })
}

#[tauri::command]
pub fn item_tags(
    location: String,
    relative_path: String,
) -> Result<Vec<String>, StorageError> {
    authorized(|token| {
        finder::item_tags(&DriveService::local()?, token, &location, &relative_path)
    })
}

#[tauri::command]
pub fn set_item_tag(
    location: String,
    relative_path: String,
    tag: String,
    enabled: bool,
) -> Result<Vec<String>, StorageError> {
    authorized(|token| {
        finder::set_item_tag(&DriveService::local()?, token, &location, &relative_path, &tag, enabled)
    })
}

#[tauri::command]
pub fn set_items_tag(
    location: String,
    relative_paths: Vec<String>,
    tag: String,
    enabled: bool,
) -> Result<std::collections::BTreeMap<String, Vec<String>>, StorageError> {
    authorized(|token| {
        finder::set_items_tag(&DriveService::local()?, token, &location, &relative_paths, &tag, enabled)
    })
}

#[tauri::command]
pub fn view_group_by(location: String, relative_path: String) -> Result<String, StorageError> {
    authorized(|token| finder::view_group_by(&DriveService::local()?, token, &location, &relative_path))
}

#[tauri::command]
pub fn set_view_group_by(location: String, relative_path: String, group_by: String) -> Result<(), StorageError> {
    authorized(|token| {
        finder::set_view_group_by(&DriveService::local()?, token, &location, &relative_path, &group_by)
    })
}

#[tauri::command]
pub fn drive_tag_map(
) -> Result<std::collections::BTreeMap<String, Vec<String>>, StorageError> {
    authorized(|token| {
        finder::drive_tag_map(&DriveService::local()?, token)
    })
}

#[tauri::command]
pub fn tagged_drive_items(tag: String) -> Result<Vec<FileSystemItem>, StorageError> {
    authorized(|token| {
        finder::tagged_drive_items(&DriveService::local()?, token, &tag)
    })
}

#[tauri::command]
pub fn version_retention() -> Result<crate::storage::VersionRetention, StorageError> {
    authorized(|token| finder::version_retention(&DriveService::local()?, token))
}

#[tauri::command]
pub fn clean_up_versions(expected_versions: usize, expected_bytes: u64) -> Result<crate::storage::VersionCleanup, StorageError> {
    authorized(|token| finder::clean_up_versions(&DriveService::local()?, token, expected_versions, expected_bytes))
}

#[tauri::command]
pub fn set_version_auto_cleanup(enabled: bool) -> Result<(), StorageError> {
    authorized(|token| finder::set_version_auto_cleanup(&DriveService::local()?, token, enabled))
}

#[tauri::command]
pub fn share_item(window: tauri::WebviewWindow, location: String, relative_path: String) -> Result<(), StorageError> {
    authorized(|token| {
        finder::share_item(&DriveService::local()?, token, &location, &relative_path, &crate::apps::WindowShare(window))
    })
}

#[tauri::command]
pub fn list_launch_sets() -> Result<Vec<crate::drive::LaunchSetView>, StorageError> {
    authorized(|token| finder::launch_sets(&DriveService::local()?, token, &crate::apps::SystemApps))
}

#[tauri::command]
pub fn create_launch_set(name: String) -> Result<String, StorageError> {
    authorized(|token| finder::create_launch_set(&DriveService::local()?, token, &name))
}

#[tauri::command]
pub fn rename_launch_set(id: String, name: String) -> Result<(), StorageError> {
    authorized(|token| finder::rename_launch_set(&DriveService::local()?, token, &id, &name))
}

#[tauri::command]
pub fn delete_launch_set(id: String) -> Result<(), StorageError> {
    authorized(|token| finder::delete_launch_set(&DriveService::local()?, token, &id))
}

#[tauri::command]
pub fn add_launch_items(id: String, relative_paths: Vec<String>) -> Result<(), StorageError> {
    authorized(|token| finder::add_launch_items(&DriveService::local()?, token, &id, &relative_paths))
}

#[tauri::command]
pub fn remove_launch_items(id: String, relative_paths: Vec<String>) -> Result<(), StorageError> {
    authorized(|token| finder::remove_launch_items(&DriveService::local()?, token, &id, &relative_paths))
}

#[tauri::command]
pub fn set_launch_item_app(id: String, relative_path: String, bundle_id: String) -> Result<(), StorageError> {
    authorized(|token| finder::set_launch_item_app(&DriveService::local()?, token, &id, &relative_path, &bundle_id))
}

#[tauri::command]
pub fn open_with_apps(location: String, relative_path: String) -> Result<Vec<crate::apps::AppChoice>, StorageError> {
    authorized(|token| finder::open_with_apps(&DriveService::local()?, token, &location, &relative_path, &crate::apps::SystemApps))
}

#[tauri::command]
pub fn open_item_with_app(
    location: String,
    relative_path: String,
    bundle_id: String,
) -> Result<crate::drive::OpenResult, StorageError> {
    authorized(|token| {
        finder::open_item_with_app(&DriveService::local()?, token, &location, &relative_path, &bundle_id, &crate::apps::SystemApps)
    })
}

#[tauri::command]
pub fn file_version_status(
    location: String,
    relative_path: String,
) -> Result<VersionStatus, StorageError> {
    authorized(|token| {
        finder::version_status(&DriveService::local()?, token, &location, &relative_path)
    })
}

#[tauri::command]
pub fn restore_file_version(
    location: String,
    relative_path: String,
    version_id: String,
    expected_current_sha256: String,
    capture_current: bool,
) -> Result<RestoreOutcome, StorageError> {
    authorized(|token| {
        finder::restore_version(
            &DriveService::local()?,
            token,
            &location,
            &relative_path,
            &version_id,
            &expected_current_sha256,
            capture_current,
        )
    })
}

/// Ask ARXSHIP with progress (streaming M2): each checked event of the
/// API's stream reaches the window through `on_event`. A newer question
/// cancels this one. Runs off the main thread.
#[tauri::command]
pub async fn ask_chat_stream(
    payload: serde_json::Value,
    id: u64,
    on_event: tauri::ipc::Channel<crate::ask_stream::AskEvent>,
) -> Result<crate::ask_stream::StreamEnd, StorageError> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::ask_stream::stream(
            &native_session::ACTIVE,
            crate::api_proxy::API_BASE,
            id,
            &payload,
            crate::ask_stream::Limits::DEFAULT,
            &mut |event| on_event.send(event).is_ok(),
        )
    })
    .await
    .map_err(|_| StorageError::io("ARXSHIP API is not reachable"))?
}

/// Stop: cancels question `id` if it is still the one in flight.
#[tauri::command]
pub fn ask_cancel(id: u64) -> bool {
    crate::ask_stream::cancel(id)
}

/// The optional model draft of an agent action proposal (phase 6).
#[tauri::command]
pub async fn ask_action_draft(payload: serde_json::Value) -> Result<crate::api_proxy::ApiReply, StorageError> {
    ask_api(crate::api_proxy::ApiRoute::ActionProposal, payload).await
}

/// F4: draft an Office file with the chosen AI provider. The API returns the
/// file (base64) and a review summary; nothing is written to the vault.
#[tauri::command]
pub async fn office_draft(payload: serde_json::Value) -> Result<crate::api_proxy::ApiReply, StorageError> {
    ask_api(crate::api_proxy::ApiRoute::OfficeDraft, payload).await
}

/// F4-M5: fill the safe places of an Office file in the Drive with the
/// chosen AI provider. Rust reads the file; the API returns the filled file
/// (base64) and a review; nothing is written to the vault.
#[tauri::command]
pub async fn office_fill_draft(
    location: String,
    relative_path: String,
    prompt: String,
    provider: Option<String>,
) -> Result<crate::api_proxy::ApiReply, StorageError> {
    let payload = tauri::async_runtime::spawn_blocking(move || {
        authorized(|token| finder::office_fill_payload(&DriveService::local()?, token, &location, &relative_path, &prompt, provider))
    })
    .await
    .map_err(|_| StorageError::io("Failed to read file"))??;
    ask_api(crate::api_proxy::ApiRoute::OfficeFill, payload).await
}

/// F4-M1: whether a cloud provider's key is saved (and its last four
/// characters). The key itself never leaves Rust.
#[tauri::command]
pub fn provider_key_status(provider: String) -> Result<crate::provider_keys::KeyStatus, StorageError> {
    authorized(|token| {
        signed_in(&DriveService::local()?, token)?;
        crate::provider_keys::status(&provider)
    })
}

/// Save a provider key in the keychain. Audited by provider only.
#[tauri::command]
pub fn save_provider_key(provider: String, key: String) -> Result<crate::provider_keys::KeyStatus, StorageError> {
    // Wiped when this command returns.
    let key = zeroize::Zeroizing::new(key);
    authorized(|token| {
        let drive = DriveService::local()?;
        finder::change_provider_key(&drive, token, &provider, || crate::provider_keys::save(&provider, &key))?;
        crate::provider_keys::status(&provider)
    })
}

#[tauri::command]
pub fn clear_provider_key(provider: String) -> Result<crate::provider_keys::KeyStatus, StorageError> {
    authorized(|token| {
        let drive = DriveService::local()?;
        finder::change_provider_key(&drive, token, &provider, || crate::provider_keys::clear(&provider))?;
        crate::provider_keys::status(&provider)
    })
}

/// B3: the audit chain of the Drive, or of one Drive item.
#[tauri::command]
pub async fn chain_view(relative_path: Option<String>) -> Result<Vec<crate::storage::ChainEntry>, StorageError> {
    tauri::async_runtime::spawn_blocking(move || {
        authorized(|token| finder::chain_view(&DriveService::local()?, token, relative_path.as_deref()))
    })
    .await
    .map_err(|_| StorageError::io("The audit chain cannot be read"))?
}

/// B3: check every block's link, hash, signature and event, and the audit log.
#[tauri::command]
pub async fn verify_chain() -> Result<crate::storage::ChainReport, StorageError> {
    tauri::async_runtime::spawn_blocking(|| authorized(|token| finder::verify_chain(&DriveService::local()?, token)))
        .await
        .map_err(|_| StorageError::io("The audit chain cannot be read"))?
}

/// B2: the drag in the window left it; continue as a native drag of the
/// file (a version first) or of a read-only copy of a version. "file" or
/// "version" tells the window which.
#[tauri::command]
pub async fn start_drag_out(
    window: tauri::WebviewWindow,
    relative_path: String,
    version_id: Option<String>,
) -> Result<String, StorageError> {
    let cache = drag_out_cache();
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        authorized(|token| {
            finder::drag_out(&DriveService::local()?, token, "drive", &relative_path, version_id.as_deref(), &cache, chrono::Utc::now().timestamp())
        })
    })
    .await
    .map_err(|_| StorageError::io("The drag could not start"))??;
    crate::drag_out::start(&window, &prepared.path)?;
    Ok(prepared.kind.to_string())
}

/// Read-only copies of versions being dragged out (app cache, not the vault).
fn drag_out_cache() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("com.naufalaryasatya.arxship")
        .join("drag-out")
}

/// L1: whether this vault has a recovery phrase (never the phrase).
#[tauri::command]
pub async fn recovery_phrase_status() -> Result<crate::storage::RecoveryStatus, StorageError> {
    tauri::async_runtime::spawn_blocking(|| {
        authorized(|token| finder::recovery_status(&DriveService::local()?, &LocalStorageBackend::new()?, token))
    })
    .await
    .map_err(|_| StorageError::io("The recovery phrase status cannot be read"))?
}

/// L1: make a phrase and show its words once. While they are on screen the
/// window is left out of screenshots and screen recording.
#[tauri::command]
pub fn begin_recovery_phrase(window: tauri::WebviewWindow) -> Result<Vec<String>, StorageError> {
    let _ = window.set_content_protected(true);
    let result = authorized(|token| finder::begin_recovery_phrase(&DriveService::local()?, &LocalStorageBackend::new()?, token));
    if result.is_err() {
        let _ = window.set_content_protected(false);
    }
    result
}

#[tauri::command]
pub fn recovery_phrase_quiz() -> Result<Vec<usize>, StorageError> {
    finder::recovery_quiz(&LocalStorageBackend::new()?)
}

#[tauri::command]
pub async fn confirm_recovery_phrase(
    window: tauri::WebviewWindow,
    answers: Vec<String>,
    passphrase: String,
) -> Result<crate::storage::RecoveryStatus, StorageError> {
    let passphrase = zeroize::Zeroizing::new(passphrase);
    let answers = zeroize::Zeroizing::new(answers);
    let status = tauri::async_runtime::spawn_blocking(move || {
        authorized(|token| {
            finder::confirm_recovery_phrase(&DriveService::local()?, &LocalStorageBackend::new()?, token, &answers, &passphrase)
        })
    })
    .await
    .map_err(|_| StorageError::io("The recovery phrase could not be confirmed"))??;
    let _ = window.set_content_protected(false);
    Ok(status)
}

#[tauri::command]
pub fn cancel_recovery_phrase(window: tauri::WebviewWindow) {
    if let Ok(vault) = LocalStorageBackend::new() {
        finder::cancel_recovery_phrase(&vault);
    }
    let _ = window.set_content_protected(false);
}

/// B3 stage 2: anchoring status for Settings and the chain panel.
#[tauri::command]
pub async fn anchor_status() -> Result<crate::storage::anchor::AnchorReport, StorageError> {
    tauri::async_runtime::spawn_blocking(|| {
        authorized(|token| {
            finder::anchor_status(&DriveService::local()?, &LocalStorageBackend::new()?, token, &crate::storage::anchor::AnchorConfig::production())
        })
    })
    .await
    .map_err(|_| StorageError::io("Anchoring cannot be read"))?
}

#[tauri::command]
pub async fn set_anchoring(enabled: bool) -> Result<crate::storage::anchor::AnchorReport, StorageError> {
    tauri::async_runtime::spawn_blocking(move || {
        authorized(|token| finder::set_anchoring(&DriveService::local()?, &LocalStorageBackend::new()?, token, enabled))
    })
    .await
    .map_err(|_| StorageError::io("Anchoring cannot be changed"))?
}

/// "Anchor now": contacts only the calendars and explorers in anchoring.json.
#[tauri::command]
pub async fn anchor_now() -> Result<crate::storage::anchor::AnchorReport, StorageError> {
    tauri::async_runtime::spawn_blocking(|| {
        authorized(|token| {
            finder::anchor_now(
                &DriveService::local()?,
                &LocalStorageBackend::new()?,
                token,
                &crate::storage::anchor::AnchorConfig::production(),
                chrono::Utc::now().timestamp(),
            )
        })
    })
    .await
    .map_err(|_| StorageError::io("Anchoring did not finish"))?
}

/// Export proof: a folder picked here (the window never sees the path).
#[tauri::command]
pub async fn export_chain_proof(app: tauri::AppHandle, include_events: bool) -> Result<Option<String>, StorageError> {
    let token = native_session::ACTIVE.token()?;
    finder::authorize(&DriveService::local()?, &token, "chain_export", "drive", Vec::new())?;
    let mut dialog = app.dialog().file().set_title("Export the audit chain proof to…");
    if let Some(folder) = dirs::document_dir() {
        dialog = dialog.set_directory(folder);
    }
    let Some(picked) = dialog.blocking_pick_folder() else {
        return Ok(None);
    };
    let destination = picked.into_path().map_err(|_| StorageError::invalid_path("Choose a folder on this Mac"))?;
    tauri::async_runtime::spawn_blocking(move || {
        authorized(|token| {
            finder::export_chain_proof(
                &DriveService::local()?,
                &LocalStorageBackend::new()?,
                token,
                &destination,
                include_events,
                chrono::Utc::now().timestamp(),
            )
        })
    })
    .await
    .map_err(|_| StorageError::io("The proof could not be exported"))?
    .map(Some)
}

/// The anchoring schedule: every 10 minutes while the app runs and someone
/// is signed in, do what is due (the daily anchor, upgrades, checks). Off
/// unless the person turned anchoring on.
pub fn start_anchor_scheduler() {
    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(600));
        if native_session::ACTIVE.is_active() {
            if let Ok(vault) = LocalStorageBackend::new() {
                vault.anchor_maintenance(&crate::storage::anchor::AnchorConfig::production(), chrono::Utc::now().timestamp());
            }
        }
    });
}

/// After a backup: anchor the head that records it (when anchoring is on).
pub(crate) fn anchor_after_backup() {
    std::thread::spawn(|| {
        if native_session::ACTIVE.is_active() {
            if let Ok(vault) = LocalStorageBackend::new() {
                let config = crate::storage::anchor::AnchorConfig::production();
                let _ = vault.anchor_head(crate::storage::anchor::AnchorReason::Backup, &config, chrono::Utc::now().timestamp());
            }
        }
    });
}

/// F4-M2: the Claude limits, model and this month's spending.
#[tauri::command]
pub fn ai_budget_status() -> Result<crate::storage::AiBudget, StorageError> {
    authorized(|token| finder::ai_budget(&DriveService::local()?, token))
}

#[tauri::command]
pub fn set_ai_budget(per_request_usd: f64, monthly_usd: f64, model: String) -> Result<crate::storage::AiBudget, StorageError> {
    authorized(|token| finder::set_ai_budget(&DriveService::local()?, token, per_request_usd, monthly_usd, &model))
}

/// F4: check a drafted Office file in Rust and keep it for a proposal. The
/// proposal then names it by the returned sha256.
#[tauri::command]
pub fn stage_office_file(relative_path: String, file_base64: String) -> Result<String, StorageError> {
    authorized(|token| {
        let bytes = crate::office::base64_decode(&file_base64)?;
        finder::stage_office_file(&DriveService::local()?, token, &relative_path, &bytes)
    })
}

/// Settings → Clean up search index, step 1: how many Ask index rows
/// belong to accounts this vault no longer has. Deletes nothing.
#[tauri::command]
pub async fn index_orphans_count() -> Result<crate::api_proxy::ApiReply, StorageError> {
    ask_api(crate::api_proxy::ApiRoute::IndexOrphansCount, serde_json::json!({})).await
}

/// Step 2, after the user confirmed those counts: the API deletes exactly
/// them, or nothing if the index changed meanwhile.
#[tauri::command]
pub async fn index_orphans_cleanup(users: u64, documents: u64, chunks: u64) -> Result<crate::api_proxy::ApiReply, StorageError> {
    let expected = serde_json::json!({ "users": users, "documents": documents, "chunks": chunks });
    ask_api(crate::api_proxy::ApiRoute::IndexOrphansCleanup, expected).await
}

async fn ask_api(
    route: crate::api_proxy::ApiRoute,
    payload: serde_json::Value,
) -> Result<crate::api_proxy::ApiReply, StorageError> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::api_proxy::post(&native_session::ACTIVE, crate::api_proxy::API_BASE, route, &payload)
    })
    .await
    .map_err(|_| StorageError::io("ARXSHIP API is not reachable"))?
}

/// Run `body` with the native session (phase 6). Commands never take a
/// session from the window; see `native_session`.
fn authorized<T>(body: impl FnOnce(&str) -> Result<T, StorageError>) -> Result<T, StorageError> {
    native_session::authorized(&native_session::ACTIVE, body)
}

/// After an async use of the session: its own refusal clears it.
fn after_session_use<T>(token: &str, result: Result<T, StorageError>) -> Result<T, StorageError> {
    if let Err(error) = &result {
        if native_session::is_session_refusal(error) {
            native_session::end_after_refusal(&native_session::ACTIVE, token);
        }
    }
    result
}

fn drive_for_session(session_token: &str) -> Result<(DriveService, String), StorageError> {
    let drive = DriveService::local()?;
    let principal_id = drive.principal_for_session(session_token)?;
    Ok((drive, principal_id))
}

/// Rescue a local account whose password is lost. macOS verifies the Mac's
/// owner (Touch ID or login password); ARXSHIP never receives that
/// credential. Runs off the main thread so the system prompt is not blocked.
/// Returns the new recovery key once. No session is created: sign in after.
#[tauri::command]
pub async fn rescue_account(
    username: String,
    new_password: String,
) -> Result<crate::storage::AccountRescued, StorageError> {
    tauri::async_runtime::spawn_blocking(move || {
        DriveService::local()?.rescue_account(
            &username,
            &new_password,
            &crate::owner_auth::MacOwnerVerifier,
        )
    })
    .await
    .map_err(|_| StorageError::io("Account rescue did not finish"))?
}

/// Reset a lost password with the account's recovery key. Every failure is
/// one generic answer. Returns a new recovery key once (the used key stops
/// working). No session is created: sign in after. Runs off the main thread
/// because Argon2id verification is deliberately slow.
#[tauri::command]
pub async fn recover_with_key(
    username: String,
    recovery_key: String,
    new_password: String,
) -> Result<crate::storage::AccountRescued, StorageError> {
    tauri::async_runtime::spawn_blocking(move || {
        DriveService::local()?.recover_with_key(&username, &recovery_key, &new_password)
    })
    .await
    .map_err(|_| StorageError::io("Account recovery did not finish"))?
}

/// L1-5: reset a lost password with the recovery phrase (+ passphrase).
/// Same limits and generic refusals as a recovery key; the phrase keeps
/// working afterwards. Off the main thread (Argon2id is slow on purpose).
#[tauri::command]
pub async fn recover_with_phrase(
    username: String,
    phrase: String,
    passphrase: String,
    new_password: String,
) -> Result<crate::storage::AccountRescued, StorageError> {
    let phrase = zeroize::Zeroizing::new(phrase);
    let passphrase = zeroize::Zeroizing::new(passphrase);
    tauri::async_runtime::spawn_blocking(move || {
        DriveService::local()?.recover_with_phrase(&username, &phrase, &passphrase, &new_password)
    })
    .await
    .map_err(|_| StorageError::io("Account recovery did not finish"))?
}

#[tauri::command]
pub fn register_account(username: String, password: String) -> Result<AccountCreated, StorageError> {
    DriveService::local()?.register_account(&username, &password)
}

/// Sign in (phase 6): the session stays in Rust; the window gets only the
/// account name and expiry.
#[tauri::command]
pub fn login(username: String, password: String) -> Result<native_session::SessionStatus, StorageError> {
    native_session::sign_in(&native_session::ACTIVE, &DriveService::local()?, &username, &password)
}

/// Sign out the native session (phase 6): no token crosses from the window.
#[tauri::command]
pub fn logout() -> Result<(), StorageError> {
    // A question in flight belongs to this session: stop it now.
    crate::ask_stream::cancel_active();
    native_session::sign_out(&native_session::ACTIVE, &DriveService::local()?)
}

/// Restore the Keychain session into Rust (phase 6); the window gets only
/// the account name and expiry.
#[tauri::command]
pub fn resume_session() -> Result<native_session::SessionStatus, StorageError> {
    native_session::resume(&native_session::ACTIVE, &DriveService::local()?)
}

#[tauri::command]
pub fn claim_legacy_principal(legacy_principal_id: String) -> Result<(), StorageError> {
    authorized(|token| DriveService::local()?.claim_legacy_principal(token, &legacy_principal_id))
}

#[tauri::command]
pub fn create_fork(
    location: String,
    relative_path: String,
    version_id: String,
) -> Result<ForkInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.create_fork(&principal_id, &location, &relative_path, &version_id)
    })
}

#[tauri::command]
pub fn list_forks() -> Result<Vec<ForkInfo>, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.list_forks(&principal_id)
    })
}

#[tauri::command]
pub fn get_fork(fork_id: String) -> Result<ForkInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.get_fork(&principal_id, &fork_id)
    })
}

#[tauri::command]
pub fn read_fork_item(
    fork_id: String,
    relative_path: String,
) -> Result<ForkRead, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.read_fork_item(&principal_id, &fork_id, &relative_path)
    })
}

#[tauri::command]
pub fn delete_fork(fork_id: String) -> Result<(), StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.delete_fork(&principal_id, &fork_id)
    })
}

#[tauri::command]
pub fn create_agent() -> Result<AgentInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.create_agent(&principal_id)
    })
}

#[tauri::command]
pub fn get_agent(agent_id: String) -> Result<AgentInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.get_agent(&principal_id, &agent_id)
    })
}

#[tauri::command]
pub fn drive_workspace_context(
    drive_scope: String,
) -> Result<DriveWorkspaceContext, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.drive_workspace_context(&principal_id, &drive_scope)
    })
}

#[tauri::command]
pub fn drive_workspace_activity(
    drive_scope: String,
) -> Result<WorkspaceActivity, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.drive_workspace_activity(&principal_id, &drive_scope)
    })
}

#[tauri::command]
pub fn ensure_drive_workspace(
    drive_scope: String,
    relative_path: String,
) -> Result<DriveWorkspace, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.ensure_drive_workspace(&principal_id, &drive_scope, &relative_path)
    })
}

#[tauri::command]
pub fn create_workspace(
    agent_id: String,
    source_fork_id: String,
) -> Result<WorkspaceInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.create_workspace(&principal_id, &agent_id, &source_fork_id)
    })
}

#[tauri::command]
pub fn get_workspace(
    workspace_id: String,
) -> Result<WorkspaceInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.get_workspace(&principal_id, &workspace_id)
    })
}

#[tauri::command]
pub fn grant_workspace_permission(
    workspace_id: String,
    scope: String,
    operation: String,
    location: String,
    relative_path: String,
) -> Result<WorkspacePermission, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.grant_workspace_permission(
            &principal_id,
            &workspace_id,
            &scope,
            &operation,
            &location,
            &relative_path,
        )
    })
}

#[tauri::command]
pub fn revoke_workspace_permission(
    workspace_id: String,
    scope: String,
    operation: String,
    location: String,
    relative_path: String,
) -> Result<(), StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.revoke_workspace_permission(
            &principal_id,
            &workspace_id,
            &scope,
            &operation,
            &location,
            &relative_path,
        )
    })
}

#[tauri::command]
pub fn list_workspace_permissions(
    workspace_id: String,
) -> Result<Vec<WorkspacePermission>, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.list_workspace_permissions(&principal_id, &workspace_id)
    })
}

#[tauri::command]
pub fn authorize_workspace_operation(
    workspace_id: String,
    location: String,
    relative_path: String,
    operation: String,
) -> Result<(), StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.authorize_workspace_operation(
            &principal_id,
            &workspace_id,
            &location,
            &relative_path,
            &operation,
        )
    })
}

#[tauri::command]
pub fn read_workspace_item(
    workspace_id: String,
    relative_path: String,
) -> Result<ForkRead, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.read_workspace_item(&principal_id, &workspace_id, &relative_path)
    })
}

#[tauri::command]
pub fn workspace_item_exists(
    workspace_id: String,
    relative_path: String,
) -> Result<bool, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.workspace_item_exists(&principal_id, &workspace_id, &relative_path)
    })
}

#[tauri::command]
pub fn write_workspace_file(
    workspace_id: String,
    relative_path: String,
    bytes: Vec<u8>,
) -> Result<ForkRead, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.write_workspace_file(&principal_id, &workspace_id, &relative_path, &bytes)
    })
}

#[tauri::command]
pub fn create_workspace_file(
    workspace_id: String,
    relative_path: String,
    bytes: Vec<u8>,
) -> Result<ForkRead, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.create_workspace_file(&principal_id, &workspace_id, &relative_path, &bytes)
    })
}

#[tauri::command]
pub fn create_workspace_folder(
    workspace_id: String,
    relative_path: String,
) -> Result<ForkRead, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.create_workspace_folder(&principal_id, &workspace_id, &relative_path)
    })
}

#[tauri::command]
pub fn delete_workspace_item(
    workspace_id: String,
    relative_path: String,
) -> Result<ForkRead, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.delete_workspace_item(&principal_id, &workspace_id, &relative_path)
    })
}

#[tauri::command]
pub fn rename_workspace_item(
    workspace_id: String,
    relative_path: String,
    new_name: String,
) -> Result<ForkRead, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.rename_workspace_item(&principal_id, &workspace_id, &relative_path, &new_name)
    })
}

#[tauri::command]
pub fn move_workspace_item(
    workspace_id: String,
    relative_path: String,
    destination_directory: String,
) -> Result<ForkRead, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.move_workspace_item(
            &principal_id,
            &workspace_id,
            &relative_path,
            &destination_directory,
        )
    })
}

#[tauri::command]
pub fn review_workspace(
    workspace_id: String,
) -> Result<WorkspaceReview, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.review_workspace(&principal_id, &workspace_id)
    })
}

#[tauri::command]
pub fn accept_workspace(
    workspace_id: String,
) -> Result<MergeResult, StorageError> {
    authorized(|token| {
        finder::integrate_workspace(&DriveService::local()?, token, "accept_workspace", &workspace_id)
    })
}

#[tauri::command]
pub fn reject_workspace(
    workspace_id: String,
) -> Result<MergeResult, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.reject_workspace(&principal_id, &workspace_id)
    })
}

/// Read-only: what Merge would do now (ready, conflicts with expected and
/// current revisions, nothing to merge, or not open). Writes nothing.
#[tauri::command]
pub fn workspace_merge_preflight(
    workspace_id: String,
) -> Result<crate::storage::MergePreflight, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.workspace_merge_preflight(&principal_id, &workspace_id)
    })
}

/// Read-only, bounded before/after content of one reviewed change.
#[tauri::command]
pub fn workspace_change_diff(
    workspace_id: String,
    relative_path: String,
) -> Result<crate::storage::WorkspaceChangeDiff, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.workspace_change_diff(&principal_id, &workspace_id, &relative_path)
    })
}

#[tauri::command]
pub fn merge_workspace(
    workspace_id: String,
) -> Result<MergeResult, StorageError> {
    authorized(|token| {
        finder::integrate_workspace(&DriveService::local()?, token, "merge_workspace", &workspace_id)
    })
}

#[tauri::command]
pub fn reopen_workspace(
    workspace_id: String,
) -> Result<WorkspaceInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.reopen_workspace(&principal_id, &workspace_id)
    })
}

#[tauri::command]
pub fn close_workspace(
    workspace_id: String,
) -> Result<WorkspaceInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.close_workspace(&principal_id, &workspace_id)
    })
}

#[tauri::command]
pub fn submit_agent_action(
    proposal_json: String,
) -> Result<AgentActionInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.submit_agent_action(&principal_id, &proposal_json)
    })
}

#[tauri::command]
pub fn accept_agent_action(
    action_id: String,
) -> Result<AgentActionInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.accept_agent_action(&principal_id, &action_id)
    })
}

#[tauri::command]
pub fn reject_agent_action(
    action_id: String,
) -> Result<AgentActionInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.reject_agent_action(&principal_id, &action_id)
    })
}

#[tauri::command]
pub fn create_automation(
    definition_json: String,
) -> Result<AutomationInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.create_automation(&principal_id, &definition_json)
    })
}

#[tauri::command]
pub fn run_automation(
    automation_id: String,
    operation_id: String,
) -> Result<AgentActionInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.run_automation(&principal_id, &automation_id, &operation_id)
    })
}

#[tauri::command]
pub fn set_automation_enabled(
    automation_id: String,
    enabled: bool,
) -> Result<AutomationInfo, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.set_automation_enabled(&principal_id, &automation_id, enabled)
    })
}

#[tauri::command]
pub fn drive_automation_state(
    drive_scope: String,
) -> Result<AutomationState, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.drive_automation_state(&principal_id, &drive_scope)
    })
}

#[tauri::command]
pub fn run_due_automations(
    drive_scope: String,
    now_unix: u64,
) -> Result<Vec<TriggerOutcome>, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.run_due_automations(&principal_id, &drive_scope, now_unix)
    })
}

#[tauri::command]
pub fn evaluate_change_automations(
    drive_scope: String,
    event: LogicalChangeEvent,
) -> Result<Vec<TriggerOutcome>, StorageError> {
    authorized(|token| {
        let (drive, principal_id) = drive_for_session(token)?;
        drive.evaluate_change_automations(&principal_id, &drive_scope, &event)
    })
}


#[cfg(test)]
mod tests {
    use super::finder;
    use crate::drive::DriveService;
    use crate::storage::LocalStorageBackend;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn scratch() -> (PathBuf, DriveService) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir().join(format!(
            "arxship-cmd-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&base).unwrap();
        for child in ["vault", "Documents", "Downloads"] {
            fs::create_dir(base.join(child)).unwrap();
        }
        let backend = LocalStorageBackend::with_local_roots(
            base.join("vault"),
            base.join("Documents"),
            base.join("Downloads"),
        );
        let drive = DriveService::new(Box::new(backend));
        drive.initialize().unwrap();
        (base, drive)
    }

    fn tree(root: &Path) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let name = path.strip_prefix(root).unwrap().to_string_lossy().to_string();
                // Drive state only: sign-in and logout legitimately change identity
                // records, and refusals are recorded in the audit log and its chain.
                if name.starts_with("metadata/identity") || name.starts_with("metadata/chain") {
                    continue;
                }
                if path.is_dir() {
                    out.push((name, Vec::new()));
                    stack.push(path);
                } else {
                    out.push((name, fs::read(&path).unwrap()));
                }
            }
        }
        out.sort();
        out
    }

    fn denied<T>(result: Result<T, crate::storage::StorageError>, what: &str) {
        match result {
            Err(err) => assert_eq!(err.code, "unauthorized", "{what}: {}", err.message),
            Ok(_) => panic!("{what} ran without a session"),
        }
    }

    #[test]
    fn finder_mutations_require_a_session_and_change_nothing_without_one() {
        let (base, drive) = scratch();
        let documents = base.join("vault/documents");
        fs::create_dir_all(documents.join("Folder")).unwrap();
        fs::write(documents.join("a.txt"), b"ALPHA").unwrap();
        let outside = base.join("outside.txt");
        fs::write(&outside, b"OUTSIDE").unwrap();

        drive.register_account("finder-owner", "Vx12#Harbor-Quill-12").unwrap();
        let session = drive.login("finder-owner", "Vx12#Harbor-Quill-12").unwrap().session_id;
        let version = finder::record_version(&drive, &session, "drive", "a.txt").unwrap();
        finder::set_item_tag(&drive, &session, "drive", "a.txt", "red", true).unwrap();
        finder::delete_to_trash(&drive, &session, "drive", "Folder").unwrap();
        let trash = drive.list_trash().unwrap()[0].name.clone();
        let current = drive.version_status("drive", "a.txt").unwrap().current_sha256;
        let before = tree(&base.join("vault"));

        let forged = format!("ses_{}", "ab".repeat(32));
        // A real session from another vault is not a session here.
        let (other_base, other) = scratch();
        other.register_account("elsewhere", "Vx10#Harbor-Quill-10").unwrap();
        let foreign = other.login("elsewhere", "Vx10#Harbor-Quill-10").unwrap().session_id;
        for token in ["", "not-a-session", forged.as_str(), foreign.as_str()] {
            denied(finder::create_folder(&drive, token, "drive", "", "New"), "create folder");
            denied(finder::rename(&drive, token, "drive", "a.txt", "b.txt"), "rename");
            denied(finder::move_item(&drive, token, "drive", "a.txt", "Folder"), "move / drag and drop");
            denied(finder::delete_to_trash(&drive, token, "drive", "a.txt"), "trash");
            denied(finder::restore_from_trash(&drive, token, &trash), "trash restore");
            denied(finder::import_files(&drive, token, "drive", "", std::slice::from_ref(&outside)), "import / native drop");
            denied(finder::save_extracted_text(&drive, token, "drive", "a.txt", "x"), "save extracted text");
            denied(finder::preview_document_text(&drive, token, "drive", "a.txt"), "legacy extract preview");
            denied(finder::record_version(&drive, token, "drive", "a.txt"), "record version");
            denied(finder::set_item_tag(&drive, token, "drive", "a.txt", "blue", true), "tag");
            denied(finder::set_item_tag(&drive, token, "drive", "a.txt", "red", false), "untag");
            denied(
                finder::restore_version(&drive, token, "drive", "a.txt", &version.id, &current, false),
                "version restore",
            );
            denied(finder::create_folder(&drive, token, "documents", "", "New"), "This Mac create");
        }
        assert_eq!(tree(&base.join("vault")), before, "no Drive state changed without a session");
        assert!(fs::read_dir(base.join("Documents")).unwrap().next().is_none());

        // After logout the same token is refused, and still nothing changes.
        drive.logout(&session).unwrap();
        denied(finder::rename(&drive, &session, "drive", "a.txt", "b.txt"), "rename after logout");
        denied(finder::set_item_tag(&drive, &session, "drive", "a.txt", "blue", true), "tag after logout");
        assert_eq!(tree(&base.join("vault")), before);

        // Signed in, every operation works as before.
        let session = drive.login("finder-owner", "Vx12#Harbor-Quill-12").unwrap().session_id;
        finder::restore_from_trash(&drive, &session, &trash).unwrap();
        finder::create_folder(&drive, &session, "drive", "", "New").unwrap();
        finder::set_item_tag(&drive, &session, "drive", "a.txt", "blue", true).unwrap();
        assert_eq!(drive.item_tags("drive", "a.txt").unwrap(), vec!["red", "blue"]);
        fs::write(documents.join("a.txt"), b"CHANGED").unwrap();
        let changed = drive.version_status("drive", "a.txt").unwrap().current_sha256;
        finder::restore_version(&drive, &session, "drive", "a.txt", &version.id, &changed, true).unwrap();
        assert_eq!(fs::read(documents.join("a.txt")).unwrap(), b"ALPHA");
        finder::rename(&drive, &session, "drive", "a.txt", "b.txt").unwrap();
        finder::move_item(&drive, &session, "drive", "b.txt", "Folder").unwrap();
        assert_eq!(drive.item_tags("drive", "Folder/b.txt").unwrap(), vec!["red", "blue"]);
        let imported = finder::import_files(&drive, &session, "drive", "New", std::slice::from_ref(&outside)).unwrap();
        assert_eq!(imported.len(), 1);
        finder::delete_to_trash(&drive, &session, "drive", "Folder/b.txt").unwrap();
        assert_eq!(fs::read(&outside).unwrap(), b"OUTSIDE");
        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&other_base);
    }

    // ---- Partial Finder Lock, phase 3: private Finder reads need a session ----

    /// Every phase-3 read through the command bodies, rendered for comparison.
    /// `open_item` only ever gets a folder or a missing path, so a test can
    /// never launch a file, even if the gate were broken.
    fn phase3_reads(
        drive: &DriveService,
        token: &str,
        location: &str,
        path: &str,
        open_path: &str,
    ) -> Vec<(&'static str, Result<String, crate::storage::StorageError>)> {
        fn shown<T: serde::Serialize>(result: Result<T, crate::storage::StorageError>) -> Result<String, crate::storage::StorageError> {
            result.map(|value| serde_json::to_string(&value).unwrap())
        }
        vec![
            ("list_directory", shown(finder::list_directory(drive, token, location, path))),
            ("list_documents", shown(finder::list_documents(drive, token))),
            ("get_item_metadata", shown(finder::item_metadata(drive, token, location, path))),
            ("search_drive folder", shown(finder::search(drive, token, location, path, "plan", "folder"))),
            ("search_drive drive", shown(finder::search(drive, token, location, path, "plan", "drive"))),
            ("item_tags", shown(finder::item_tags(drive, token, location, path))),
            ("drive_tag_map", shown(finder::drive_tag_map(drive, token))),
            ("tagged_drive_items", shown(finder::tagged_drive_items(drive, token, "red"))),
            ("list_trash", shown(finder::list_trash(drive, token))),
            ("open_item", shown(finder::open_item(drive, token, location, open_path))),
        ]
    }

    /// A scratch Drive, Documents, and Downloads with private-looking content,
    /// a tag, a Trash item, and a signed-in owner.
    fn phase3_fixture() -> (PathBuf, DriveService, String) {
        let (base, drive) = scratch();
        let documents = base.join("vault/documents");
        fs::create_dir_all(documents.join("Plans/sub")).unwrap();
        fs::write(documents.join("Plans/plan.txt"), b"PHASE3-DRIVE-SECRET").unwrap();
        fs::write(documents.join("old-plan.txt"), b"PHASE3-TRASHED").unwrap();
        fs::write(base.join("Documents/letter.txt"), b"PHASE3-DOCUMENTS-SECRET").unwrap();
        fs::write(base.join("Downloads/tax.txt"), b"PHASE3-DOWNLOADS-SECRET").unwrap();
        drive.register_account("phase3-owner", "Vx12#Harbor-Quill-12").unwrap();
        let session = drive.login("phase3-owner", "Vx12#Harbor-Quill-12").unwrap().session_id;
        finder::set_item_tag(&drive, &session, "drive", "Plans/plan.txt", "red", true).unwrap();
        finder::delete_to_trash(&drive, &session, "drive", "old-plan.txt").unwrap();
        (base, drive, session)
    }

    fn session_file(base: &Path, token: &str) -> PathBuf {
        use sha2::{Digest, Sha256};
        let key: String = Sha256::digest(token.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
        base.join("vault/metadata/identity/sessions").join(format!("{key}.json"))
    }

    const PHASE3_PLACES: &[(&str, &str)] = &[
        ("drive", ""),
        ("drive", "Plans"),
        ("drive", "Plans/plan.txt"),
        ("drive", "Plans/missing.txt"),
        ("drive", "Nope/never"),
        ("drive", "../outside"),
        ("drive", "Plans/../Plans"),
        ("drive", "/etc"),
        ("drive", "~"),
        ("documents", ""),
        ("documents", "letter.txt"),
        ("downloads", ""),
        ("downloads", "tax.txt"),
        ("this-mac", "Documents"),
        ("this-mac", "Downloads"),
        ("this-mac", "ARXSHIP-Vault"),
        ("this-mac", "ARXSHIP-Vault/Plans"),
        ("this-mac", "/"),
        ("this-mac", "."),
        ("this-mac", "./"),
        ("This-Mac", ""),
        ("this-mac ", ""),
        ("THIS-MAC", ""),
        ("recents", ""),
        ("trash", ""),
        ("vault", ""),
        ("", ""),
        ("/", ""),
    ];

    #[test]
    fn phase3_private_reads_refuse_every_invalid_session_alike() {
        let (base, drive, owner) = phase3_fixture();

        // Expired: a second session of the owner, ended by its record.
        let expiring = drive.login("phase3-owner", "Vx12#Harbor-Quill-12").unwrap().session_id;
        let record_path = session_file(&base, &expiring);
        let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        record["expires_unix"] = serde_json::json!(1);
        fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
        // Revoked by sign-out.
        let signed_out = drive.login("phase3-owner", "Vx12#Harbor-Quill-12").unwrap().session_id;
        drive.logout(&signed_out).unwrap();
        // Revoked by a password reset of that account.
        let created = drive.register_account("phase3-reset", "Vx13#Harbor-Quill-13").unwrap();
        let reset = drive.login("phase3-reset", "Vx13#Harbor-Quill-13").unwrap().session_id;
        drive.recover_with_key("phase3-reset", &created.recovery_key, "Vx14#Harbor-Quill-14").unwrap();
        // A valid session of another vault.
        let (other_base, other) = scratch();
        other.register_account("elsewhere", "Vx10#Harbor-Quill-10").unwrap();
        let foreign = other.login("elsewhere", "Vx10#Harbor-Quill-10").unwrap().session_id;

        let before = tree(&base.join("vault"));
        let forged = format!("ses_{}", "ab".repeat(32));
        let upper = format!("ses_{}", "AB".repeat(32));
        let tokens: Vec<(&str, String)> = vec![
            ("empty", String::new()),
            ("malformed", "not-a-session".to_string()),
            ("path-like", "../../metadata/identity/sessions/x".to_string()),
            ("forged", forged),
            ("uppercase", upper),
            ("owner token with spaces", format!(" {owner} ")),
            ("expired", expiring.clone()),
            ("signed out", signed_out),
            ("reset", reset),
            ("foreign vault", foreign),
        ];

        let mut messages = std::collections::BTreeSet::new();
        for (label, token) in &tokens {
            for (location, path) in PHASE3_PLACES {
                for (command, result) in phase3_reads(&drive, token, location, path, path) {
                    match result {
                        Err(err) => {
                            assert_eq!(err.code, "unauthorized", "{label}: {command} {location}:{path} -> {}", err.message);
                            messages.insert(err.message);
                        }
                        Ok(data) => panic!("{label}: {command} {location}:{path} answered without a session: {data}"),
                    }
                }
            }
        }
        // One message for every token, place, and command: nothing says
        // whether a path exists, is outside the Drive, or is malformed.
        assert_eq!(messages.into_iter().collect::<Vec<_>>(), ["Session is not valid"]);
        // Refused reads change nothing (sign-in records aside).
        assert_eq!(tree(&base.join("vault")), before, "a refused read changed the vault");
        assert!(!record_path.exists(), "the expired session was removed");

        // The owner's own session still works.
        assert!(finder::list_directory(&drive, &owner, "drive", "Plans").is_ok());
        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&other_base);
    }

    #[test]
    fn signed_out_this_mac_lists_only_the_three_general_names() {
        let (base, drive, owner) = phase3_fixture();
        let names = |items: &[crate::storage::FileSystemItem]| items.iter().map(|item| item.name.clone()).collect::<Vec<_>>();

        let places = finder::list_directory(&drive, "", "this-mac", "").unwrap();
        assert_eq!(names(&places), ["ARXSHIP Vault", "Documents", "Downloads"]);
        for place in &places {
            assert_eq!(place.kind, "folder");
            assert_eq!((place.size_bytes, place.modified_unix, place.created_unix), (0, 0, None), "no metadata");
            assert!(place.extension.is_empty());
        }
        assert_eq!(
            places.iter().map(|place| place.relative_path.as_str()).collect::<Vec<_>>(),
            ["ARXSHIP-Vault", "Documents", "Downloads"]
        );
        // The names are constant: they do not reveal whether a folder exists.
        fs::remove_dir_all(base.join("Downloads")).unwrap();
        assert_eq!(names(&finder::list_directory(&drive, "", "this-mac", "").unwrap()), names(&places));
        assert_eq!(names(&finder::list_directory(&drive, "forged", "this-mac", "").unwrap()), names(&places));

        // Signed in, This Mac is listed by the Drive as before (with metadata).
        let signed_in = finder::list_directory(&drive, &owner, "this-mac", "").unwrap();
        assert_eq!(
            serde_json::to_string(&signed_in).unwrap(),
            serde_json::to_string(&drive.list_directory("this-mac", "").unwrap()).unwrap()
        );
        assert_eq!(names(&signed_in), ["ARXSHIP Vault", "Documents"], "the missing Downloads is not listed");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn phase3_reads_with_a_valid_session_answer_as_before() {
        let (base, drive, owner) = phase3_fixture();
        // A second account sees the same shared Drive: a session is not ownership.
        drive.register_account("phase3-second", "Vx15#Harbor-Quill-15").unwrap();
        let second = drive.login("phase3-second", "Vx15#Harbor-Quill-15").unwrap().session_id;

        let direct = |location: &str, path: &str| -> Vec<(&'static str, String)> {
            fn shown<T: serde::Serialize>(result: Result<T, crate::storage::StorageError>) -> String {
                match result {
                    Ok(value) => format!("ok {}", serde_json::to_string(&value).unwrap()),
                    Err(err) => format!("err {} {}", err.code, err.message),
                }
            }
            vec![
                ("list_directory", shown(drive.list_directory(location, path))),
                ("list_documents", shown(drive.list_documents())),
                ("get_item_metadata", shown(drive.metadata(location, path))),
                ("search_drive folder", shown(drive.search(location, path, "plan", "folder"))),
                ("search_drive drive", shown(drive.search(location, path, "plan", "drive"))),
                ("item_tags", shown(drive.item_tags(location, path))),
                ("drive_tag_map", shown(drive.drive_tag_map())),
                ("tagged_drive_items", shown(drive.tagged_drive_items("red"))),
                ("list_trash", shown(drive.list_trash())),
            ]
        };

        for token in [&owner, &second] {
            for (location, path) in PHASE3_PLACES {
                let gated: Vec<(&'static str, String)> = phase3_reads(&drive, token, location, path, "Plans")
                    .into_iter()
                    .filter(|(command, _)| *command != "open_item")
                    .map(|(command, result)| {
                        (command, match result {
                            Ok(value) => format!("ok {value}"),
                            Err(err) => format!("err {} {}", err.code, err.message),
                        })
                    })
                    .collect();
                assert_eq!(gated, direct(location, path), "{location}:{path}");
            }
        }

        // Real content is reached with a session.
        let plans = finder::list_directory(&drive, &owner, "drive", "Plans").unwrap();
        assert!(plans.iter().any(|item| item.name == "plan.txt"));
        assert!(finder::list_directory(&drive, &owner, "documents", "").unwrap().iter().any(|item| item.name == "letter.txt"));
        assert!(finder::list_directory(&drive, &owner, "downloads", "").unwrap().iter().any(|item| item.name == "tax.txt"));
        assert_eq!(finder::item_tags(&drive, &owner, "drive", "Plans/plan.txt").unwrap(), ["red"]);
        assert_eq!(finder::list_trash(&drive, &owner).unwrap().len(), 1);
        // Opening a folder navigates (nothing is launched).
        let opened = finder::open_item(&drive, &owner, "drive", "Plans").unwrap();
        assert_eq!((opened.action.as_str(), opened.relative_path.as_str()), ("navigate", "Plans"));
        // Mutations still need their own session check, as before.
        assert_eq!(
            finder::create_folder(&drive, "", "drive", "", "Blocked").unwrap_err().code,
            "unauthorized"
        );
        let _ = fs::remove_dir_all(&base);
    }

    /// A vault lock that stays taken past its 2 s wait answers "busy"; under
    /// this test's deliberate tight loops that can happen. Busy is not a
    /// deadlock: retry it, and count it.
    fn retry_busy<T>(busy: &std::sync::atomic::AtomicUsize, mut call: impl FnMut() -> Result<T, crate::storage::StorageError>) -> T {
        for _ in 0..100 {
            match call() {
                Err(err) if err.message == "Vault operation is busy" => {
                    busy.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                other => return other.unwrap(),
            }
        }
        panic!("still busy after 100 tries");
    }

    #[test]
    fn phase3_session_checks_never_deadlock_with_storage_locks() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc;
        use std::sync::Arc;
        use std::time::Duration;
        let (base, drive, owner) = phase3_fixture();
        let busy = Arc::new(AtomicUsize::new(0));
        let drive = Arc::new(drive);
        let (done, finished) = mpsc::channel::<&'static str>();
        let mut workers = Vec::new();

        for reader in 0..3 {
            let (drive, owner, done) = (Arc::clone(&drive), owner.clone(), done.clone());
            workers.push(std::thread::spawn(move || {
                for _ in 0..25 {
                    let _ = finder::list_directory(&drive, &owner, "drive", "Plans");
                    let _ = finder::search(&drive, &owner, "drive", "", "plan", "drive");
                    let _ = finder::item_tags(&drive, &owner, "drive", "Plans/plan.txt");
                    let _ = finder::drive_tag_map(&drive, &owner);
                    let _ = finder::list_trash(&drive, &owner);
                    let _ = finder::list_directory(&drive, "", "drive", "Plans");
                    // Takes the primary lock (phase 4 will gate it).
                    let _ = drive.version_status("drive", "Plans/plan.txt");
                }
                let _ = reader;
                done.send("reader").unwrap();
            }));
        }
        {
            let (drive, owner, done, busy) = (Arc::clone(&drive), owner.clone(), done.clone(), Arc::clone(&busy));
            workers.push(std::thread::spawn(move || {
                for index in 0..15 {
                    let name = format!("F{index}");
                    retry_busy(&busy, || finder::create_folder(&drive, &owner, "drive", "", &name));
                    retry_busy(&busy, || finder::rename(&drive, &owner, "drive", &name, &format!("G{index}")));
                    retry_busy(&busy, || finder::set_item_tag(&drive, &owner, "drive", "Plans/plan.txt", "blue", index % 2 == 0));
                }
                done.send("writer").unwrap();
            }));
        }
        {
            let (drive, done, busy) = (Arc::clone(&drive), done.clone(), Arc::clone(&busy));
            workers.push(std::thread::spawn(move || {
                for _ in 0..5 {
                    let token = retry_busy(&busy, || drive.login("phase3-owner", "Vx12#Harbor-Quill-12")).session_id;
                    let _ = finder::list_directory(&drive, &token, "drive", "");
                    retry_busy(&busy, || drive.logout(&token));
                }
                done.send("sessions").unwrap();
            }));
        }
        drop(done);

        for _ in 0..workers.len() {
            finished
                .recv_timeout(Duration::from_secs(120))
                .expect("a worker did not finish: possible lock-order deadlock");
        }
        for worker in workers {
            worker.join().unwrap();
        }
        // Every write landed: nothing was lost to contention.
        let names: Vec<String> = drive.list_directory("drive", "").unwrap().into_iter().map(|item| item.name).collect();
        assert!((0..15).all(|index| names.contains(&format!("G{index}"))), "{names:?}");
        println!("phase3 lock stress: {} busy retries", busy.load(std::sync::atomic::Ordering::Relaxed));
        let _ = fs::remove_dir_all(&base);
    }

    /// The body of a `#[tauri::command]` in this file (production part).
    fn command_body(name: &str) -> (String, String) {
        let commands = include_str!("mod.rs");
        let production = commands.split("\n#[cfg(test)]\nmod tests").next().unwrap();
        let start = production
            .find(&format!("#[tauri::command]\npub fn {name}("))
            .or_else(|| production.find(&format!("#[tauri::command]\npub async fn {name}(")))
            .unwrap_or_else(|| panic!("{name} missing"));
        let signature_end = start + production[start..].find('{').unwrap();
        let body_end = signature_end + production[signature_end..].find("\n}").unwrap();
        (production[start..signature_end].to_string(), production[signature_end..body_end].to_string())
    }

    #[test]
    fn phase3_commands_authorize_with_the_native_session() {
        for (command, finder_fn) in [
            ("list_documents", "finder::list_documents("),
            ("get_item_metadata", "finder::item_metadata("),
            ("search_drive", "finder::search("),
            ("item_tags", "finder::item_tags("),
            ("drive_tag_map", "finder::drive_tag_map("),
            ("tagged_drive_items", "finder::tagged_drive_items("),
            ("list_trash", "finder::list_trash("),
            ("open_item", "finder::open_item("),
        ] {
            let (signature, body) = command_body(command);
            assert!(!signature.contains("session_token"), "{command} takes no session from the window");
            assert!(body.contains("authorized(|token|") && body.contains(finder_fn), "{command} checks the native session");
        }
        // Listing: the native session when there is one, else only the This Mac exception.
        let (signature, body) = command_body("list_directory");
        assert!(!signature.contains("session_token"));
        assert!(body.contains("native_session::ACTIVE.is_active()") && body.contains("authorized(|token| finder::list_directory("));
        assert!(body.contains("finder::list_directory(&drive, \"\", &location, &relative_path)"));
    }

    // ---- Partial Finder Lock, phase 4: Ask sources and version history ----

    /// The phase-3 fixture plus two recorded versions of `Plans/plan.txt`.
    fn phase4_fixture() -> (PathBuf, DriveService, String) {
        let (base, drive, owner) = phase3_fixture();
        let plan = base.join("vault/documents/Plans/plan.txt");
        finder::record_version(&drive, &owner, "drive", "Plans/plan.txt").unwrap();
        fs::write(&plan, b"PHASE4-SECOND-VERSION-SECRET").unwrap();
        finder::record_version(&drive, &owner, "drive", "Plans/plan.txt").unwrap();
        fs::write(&plan, b"PHASE4-LIVE-SECRET").unwrap();
        (base, drive, owner)
    }

    const PHASE4_SCOPES: &[&str] = &["file", "folder", "current_folder", "drive", "", "everything"];
    const PHASE4_VERSION_IDS: &[&str] = &["v1", "v2", "v999", "x", "", "../v1"];

    /// Every phase-4 read through the command bodies, as the window gets it.
    fn phase4_reads(
        drive: &DriveService,
        token: &str,
        location: &str,
        path: &str,
    ) -> Vec<(String, Result<String, crate::storage::StorageError>)> {
        fn shown<T: serde::Serialize>(result: Result<T, crate::storage::StorageError>) -> Result<String, crate::storage::StorageError> {
            result.map(|value| serde_json::to_string(&value).unwrap())
        }
        let mut reads = vec![
            ("list_file_versions".to_string(), shown(finder::list_versions(drive, token, location, path))),
            ("file_version_status".to_string(), shown(finder::version_status(drive, token, location, path))),
        ];
        for scope in PHASE4_SCOPES {
            reads.push((format!("collect_rag_sources {scope}"), shown(finder::collect_rag_sources(drive, token, location, path, scope))));
        }
        for version in PHASE4_VERSION_IDS {
            reads.push((format!("read_file_version {version}"), shown(finder::read_version(drive, token, location, path, version))));
        }
        reads
    }

    #[test]
    fn phase4_reads_refuse_every_invalid_session_alike() {
        let (base, drive, owner) = phase4_fixture();

        let expiring = drive.login("phase3-owner", "Vx12#Harbor-Quill-12").unwrap().session_id;
        let record_path = session_file(&base, &expiring);
        let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        record["expires_unix"] = serde_json::json!(1);
        fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
        let signed_out = drive.login("phase3-owner", "Vx12#Harbor-Quill-12").unwrap().session_id;
        drive.logout(&signed_out).unwrap();
        let created = drive.register_account("phase4-reset", "Vx13#Harbor-Quill-13").unwrap();
        let reset = drive.login("phase4-reset", "Vx13#Harbor-Quill-13").unwrap().session_id;
        drive.recover_with_key("phase4-reset", &created.recovery_key, "Vx14#Harbor-Quill-14").unwrap();
        let (other_base, other) = scratch();
        other.register_account("elsewhere", "Vx10#Harbor-Quill-10").unwrap();
        let foreign = other.login("elsewhere", "Vx10#Harbor-Quill-10").unwrap().session_id;

        // What an answer could leak: ids, hashes, contents, paths.
        let history = drive.list_versions("drive", "Plans/plan.txt").unwrap();
        assert_eq!(history.len(), 2);
        let mut secrets: Vec<String> = history.iter().flat_map(|version| [version.id.clone(), version.sha256.clone()]).collect();
        secrets.extend(["PHASE3-DRIVE-SECRET", "PHASE4-SECOND-VERSION-SECRET", "PHASE4-LIVE-SECRET", "PHASE3-DOCUMENTS-SECRET", "PHASE3-DOWNLOADS-SECRET", "plan.txt", "Plans"].map(String::from));
        secrets.push(base.to_string_lossy().to_string());

        let before = tree(&base.join("vault"));
        let tokens: Vec<(&str, String)> = vec![
            ("empty", String::new()),
            ("malformed", "not-a-session".to_string()),
            ("path-like", "../../metadata/identity/sessions/x".to_string()),
            ("forged", format!("ses_{}", "ab".repeat(32))),
            ("uppercase", format!("ses_{}", "AB".repeat(32))),
            ("owner token with spaces", format!(" {owner} ")),
            ("expired", expiring.clone()),
            ("signed out", signed_out),
            ("reset", reset),
            ("foreign vault", foreign),
        ];
        let mut messages = std::collections::BTreeSet::new();
        for (label, token) in &tokens {
            for (location, path) in PHASE3_PLACES.iter().chain([("drive", "Plans/plan.txt"), ("documents", "letter.txt")].iter()) {
                for (command, result) in phase4_reads(&drive, token, location, path) {
                    match result {
                        Err(err) => {
                            assert_eq!(err.code, "unauthorized", "{label}: {command} {location}:{path} -> {}", err.message);
                            for secret in &secrets {
                                assert!(!err.message.contains(secret.as_str()), "{label}: {command} leaked {secret}");
                            }
                            messages.insert(err.message);
                        }
                        Ok(data) => panic!("{label}: {command} {location}:{path} answered without a session: {data}"),
                    }
                }
            }
        }
        assert_eq!(messages.into_iter().collect::<Vec<_>>(), ["Session is not valid"]);
        assert_eq!(tree(&base.join("vault")), before, "a refused read changed the vault");
        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&other_base);
    }

    #[test]
    fn phase4_reads_with_a_valid_session_answer_as_before() {
        let (base, drive, owner) = phase4_fixture();
        drive.register_account("phase4-second", "Vx15#Harbor-Quill-15").unwrap();
        let second = drive.login("phase4-second", "Vx15#Harbor-Quill-15").unwrap().session_id;

        let direct = |location: &str, path: &str| -> Vec<(String, String)> {
            fn shown<T: serde::Serialize>(result: Result<T, crate::storage::StorageError>) -> String {
                match result {
                    Ok(value) => format!("ok {}", serde_json::to_string(&value).unwrap()),
                    Err(err) => format!("err {} {}", err.code, err.message),
                }
            }
            let mut reads = vec![
                ("list_file_versions".to_string(), shown(drive.list_versions(location, path))),
                ("file_version_status".to_string(), shown(drive.version_status(location, path))),
            ];
            for scope in PHASE4_SCOPES {
                reads.push((format!("collect_rag_sources {scope}"), shown(drive.collect_rag_sources(location, path, scope))));
            }
            for version in PHASE4_VERSION_IDS {
                reads.push((format!("read_file_version {version}"), shown(drive.read_version(location, path, version))));
            }
            reads
        };
        for token in [&owner, &second] {
            for (location, path) in PHASE3_PLACES.iter().chain([("drive", "Plans/plan.txt"), ("documents", "letter.txt")].iter()) {
                let gated: Vec<(String, String)> = phase4_reads(&drive, token, location, path)
                    .into_iter()
                    .map(|(command, result)| {
                        (command, match result {
                            Ok(value) => format!("ok {value}"),
                            Err(err) => format!("err {} {}", err.code, err.message),
                        })
                    })
                    .collect();
                assert_eq!(gated, direct(location, path), "{location}:{path}");
            }
        }

        // Version history: list, read, status, and restore as before.
        let versions = finder::list_versions(&drive, &owner, "drive", "Plans/plan.txt").unwrap();
        assert_eq!(versions.iter().map(|version| version.id.as_str()).collect::<Vec<_>>(), ["v1", "v2"]);
        assert_eq!(finder::read_version(&drive, &owner, "drive", "Plans/plan.txt", "v1").unwrap(), b"PHASE3-DRIVE-SECRET");
        let status = finder::version_status(&drive, &owner, "drive", "Plans/plan.txt").unwrap();
        assert_eq!((status.state.as_str(), status.latest_id.as_str()), ("modified_outside", "v2"));
        let restored = finder::restore_version(&drive, &owner, "drive", "Plans/plan.txt", "v1", &status.current_sha256, true).unwrap();
        assert_eq!(restored.status, "restored");
        assert_eq!(fs::read(base.join("vault/documents/Plans/plan.txt")).unwrap(), b"PHASE3-DRIVE-SECRET");
        assert_eq!(finder::list_versions(&drive, &owner, "drive", "Plans/plan.txt").unwrap().len(), 4, "captured + restored");
        assert_eq!(finder::version_status(&drive, &owner, "drive", "Plans/plan.txt").unwrap().state, "current");

        // Ask sources: scoped, logical, as before.
        let file = finder::collect_rag_sources(&drive, &owner, "drive", "Plans/plan.txt", "file").unwrap();
        assert_eq!(file.len(), 1);
        assert!(file[0].text.contains("PHASE3-DRIVE-SECRET") && file[0].relative_path == "Plans/plan.txt");
        let folder = finder::collect_rag_sources(&drive, &owner, "drive", "Plans", "folder").unwrap();
        assert!(folder.iter().all(|source| source.relative_path.starts_with("Plans/")), "folder scope stays in the folder");
        let documents = finder::collect_rag_sources(&drive, &owner, "documents", "letter.txt", "file").unwrap();
        assert_eq!(documents[0].text, "PHASE3-DOCUMENTS-SECRET");
        // Sources name logical places only, never a host path.
        let host = base.to_string_lossy().to_string();
        for source in folder.iter().chain(file.iter()).chain(documents.iter()) {
            for field in [&source.location, &source.relative_path, &source.filename] {
                assert!(!field.contains(&host) && !field.starts_with('/'), "host path in {field}");
            }
        }
        // Scope rules still refuse what they refused (now behind the session).
        assert_eq!(finder::collect_rag_sources(&drive, &owner, "drive", "", "").unwrap_err().message, "Ask scope is invalid");
        assert_eq!(finder::collect_rag_sources(&drive, &owner, "trash", "", "folder").unwrap_err().code, "unsupported");
        assert_eq!(finder::collect_rag_sources(&drive, &owner, "drive", "../outside", "folder").unwrap_err().code, "path_traversal");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn file_version_status_checks_the_session_before_the_primary_lock() {
        use std::os::unix::io::AsRawFd;
        use std::time::{Duration, Instant};
        let (base, drive, owner) = phase4_fixture();
        // Hold the vault's primary storage lock, as a long write would.
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(base.join("vault/metadata/locks/primary.lock"))
            .unwrap();
        assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }, 0);

        // Refused as unauthorized, not "busy": the session is checked before
        // the primary lock is wanted. Had the check come after the lock, the
        // call would wait out the 2 s lock wait and fail as busy instead.
        // (No timing bound: the session check itself shares a process-wide
        // identity mutex with whatever else runs, so its speed varies.)
        for token in ["", "forged", &format!("ses_{}", "ab".repeat(32))] {
            let err = finder::version_status(&drive, token, "drive", "Plans/plan.txt").unwrap_err();
            assert_eq!((err.code, err.message.as_str()), ("unauthorized", "Session is not valid"));
        }
        // With a session the read does wait for the lock (it is really held).
        let started = Instant::now();
        let busy = finder::version_status(&drive, &owner, "drive", "Plans/plan.txt").unwrap_err();
        assert_eq!(busy.message, "Vault operation is busy");
        assert!(started.elapsed() >= Duration::from_millis(1900), "the lock was not held");

        drop(lock);
        assert_eq!(finder::version_status(&drive, &owner, "drive", "Plans/plan.txt").unwrap().latest_id, "v2");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn phase4_session_checks_never_deadlock_with_storage_locks() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc;
        use std::sync::Arc;
        use std::time::Duration;
        let (base, drive, owner) = phase4_fixture();
        let drive = Arc::new(drive);
        let busy = Arc::new(AtomicUsize::new(0));
        let (done, finished) = mpsc::channel::<&'static str>();
        let mut workers = Vec::new();

        for _ in 0..3 {
            let (drive, owner, done) = (Arc::clone(&drive), owner.clone(), done.clone());
            workers.push(std::thread::spawn(move || {
                for _ in 0..25 {
                    let _ = finder::list_directory(&drive, &owner, "drive", "Plans");
                    let _ = finder::collect_rag_sources(&drive, &owner, "drive", "", "drive");
                    let _ = finder::list_versions(&drive, &owner, "drive", "Plans/plan.txt");
                    let _ = finder::read_version(&drive, &owner, "drive", "Plans/plan.txt", "v1");
                    // Session, then the primary lock.
                    let _ = finder::version_status(&drive, &owner, "drive", "Plans/plan.txt");
                    let _ = finder::version_status(&drive, "", "drive", "Plans/plan.txt");
                }
                done.send("reader").unwrap();
            }));
        }
        {
            let (drive, owner, done, busy) = (Arc::clone(&drive), owner.clone(), done.clone(), Arc::clone(&busy));
            let plan = base.join("vault/documents/Plans/plan.txt");
            workers.push(std::thread::spawn(move || {
                for index in 0..10 {
                    fs::write(&plan, format!("WRITE-{index}")).unwrap();
                    retry_busy(&busy, || finder::record_version(&drive, &owner, "drive", "Plans/plan.txt"));
                    let name = format!("V{index}");
                    retry_busy(&busy, || finder::create_folder(&drive, &owner, "drive", "", &name));
                }
                done.send("writer").unwrap();
            }));
        }
        {
            let (drive, done, busy) = (Arc::clone(&drive), done.clone(), Arc::clone(&busy));
            workers.push(std::thread::spawn(move || {
                for _ in 0..5 {
                    let token = retry_busy(&busy, || drive.login("phase3-owner", "Vx12#Harbor-Quill-12")).session_id;
                    let _ = finder::list_versions(&drive, &token, "drive", "Plans/plan.txt");
                    retry_busy(&busy, || drive.logout(&token));
                }
                done.send("sessions").unwrap();
            }));
        }
        drop(done);

        for _ in 0..workers.len() {
            finished
                .recv_timeout(Duration::from_secs(120))
                .expect("a worker did not finish: possible lock-order deadlock");
        }
        for worker in workers {
            worker.join().unwrap();
        }
        assert!(drive.list_versions("drive", "Plans/plan.txt").unwrap().len() >= 12, "every recorded version landed");
        println!("phase4 lock stress: {} busy retries", busy.load(Ordering::Relaxed));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn phase4_commands_authorize_with_the_native_session() {
        for (command, finder_fn) in [
            ("collect_rag_sources", "finder::collect_rag_sources("),
            ("list_file_versions", "finder::list_versions("),
            ("read_file_version", "finder::read_version("),
            ("file_version_status", "finder::version_status("),
        ] {
            let (signature, body) = command_body(command);
            assert!(!signature.contains("session_token"), "{command} takes no session from the window");
            assert!(body.contains("authorized(|token|") && body.contains(finder_fn), "{command} checks the native session");
        }
    }

    // ---- Phase 5: executable safety on ARXSHIP's own Open ----

    /// Open through the command body with a recording launcher: nothing is
    /// ever handed to macOS in these tests.
    fn open_recorded(
        drive: &DriveService,
        token: &str,
        location: &str,
        path: &str,
    ) -> (Result<crate::drive::OpenResult, crate::storage::StorageError>, Vec<PathBuf>) {
        let mut launched = Vec::new();
        let result = finder::open_item_with(drive, token, location, path, |target| {
            launched.push(target.to_path_buf());
            Ok(())
        });
        (result, launched)
    }

    /// LaunchServices stand-in: every app opens every item; opens are recorded.
    struct FakeCatalog {
        apps: Vec<crate::apps::AppEntry>,
        opened: std::cell::RefCell<Vec<(PathBuf, String)>>,
    }

    impl FakeCatalog {
        fn new() -> Self {
            let app = |name: &str, bundle_id: &str, is_default: bool| crate::apps::AppEntry {
                name: name.to_string(),
                bundle_id: bundle_id.to_string(),
                app_path: PathBuf::from(format!("/Applications/{name}.app")),
                is_default,
            };
            Self {
                apps: crate::apps::offered(vec![
                    app("Preview", "com.apple.Preview", true),
                    app("Visual Studio Code", "com.microsoft.VSCode", false),
                    app("Terminal", "com.apple.Terminal", false),
                ]),
                opened: std::cell::RefCell::new(Vec::new()),
            }
        }
    }

    impl crate::apps::AppCatalog for FakeCatalog {
        fn apps_for(&self, _target: &Path) -> Vec<crate::apps::AppEntry> {
            self.apps.clone()
        }
        fn icon_png(&self, _app_path: &Path) -> Option<Vec<u8>> {
            Some(vec![0x89, b'P', b'N', b'G'])
        }
        fn app_for_bundle(&self, bundle_id: &str) -> Option<crate::apps::AppEntry> {
            self.apps.iter().find(|app| app.bundle_id == bundle_id).cloned()
        }
        fn open(&self, target: &Path, app_path: &Path) -> Result<(), crate::storage::StorageError> {
            self.opened.borrow_mut().push((target.to_path_buf(), app_path.display().to_string()));
            Ok(())
        }
    }

    #[test]
    fn open_with_lists_apps_and_opens_only_a_listed_allowed_one_after_a_version() {
        let (base, drive, owner) = phase3_fixture();
        let documents = fs::canonicalize(base.join("vault/documents")).unwrap();
        fs::write(documents.join("Plans/site.dwg"), b"AC1032 drawing").unwrap();
        fs::write(documents.join("Plans/run.command"), b"#!/bin/sh").unwrap();
        fs::write(documents.join("Plans/tool"), [0xcf, 0xfa, 0xed, 0xfe, 0]).unwrap();
        let catalog = FakeCatalog::new();

        // Listed: the default first, never a runner, with an icon.
        let apps = finder::open_with_apps(&drive, &owner, "drive", "Plans/site.dwg", &catalog).unwrap();
        let ids: Vec<&str> = apps.iter().map(|app| app.bundle_id.as_str()).collect();
        assert_eq!(ids, ["com.apple.Preview", "com.microsoft.VSCode"]);
        assert!(apps[0].is_default && apps[0].icon_png_base64 == "iVBORw==");
        assert!(apps.iter().all(|app| !app.uploads_online), "none of these is an online app");
        let json = serde_json::to_string(&apps).unwrap();
        assert!(!json.contains("/Applications") && !json.contains(base.to_str().unwrap()), "no host paths");

        // Opened in the chosen app, after a version was saved.
        let opened = finder::open_item_with_app(&drive, &owner, "drive", "Plans/site.dwg", "com.microsoft.VSCode", &catalog).unwrap();
        assert_eq!((opened.action.as_str(), opened.relative_path.as_str()), ("open", "Plans/site.dwg"));
        assert_eq!(
            catalog.opened.borrow().as_slice(),
            [(documents.join("Plans/site.dwg"), "/Applications/Visual Studio Code.app".to_string())]
        );
        let versions = drive.list_versions("drive", "Plans/site.dwg").unwrap();
        assert_eq!((versions.len(), versions[0].origin.as_str()), (1, "open"));
        // Plain Open still refuses a drawing.
        let (result, launched) = open_recorded(&drive, &owner, "drive", "Plans/site.dwg");
        assert!(result.is_err() && launched.is_empty());

        // Refused: an app not listed, a runner, a program, a script type, Trash, signed out.
        for (path, bundle) in [
            ("Plans/site.dwg", "com.example.NotListed"),
            ("Plans/site.dwg", "com.apple.Terminal"),
            ("Plans/tool", "com.microsoft.VSCode"),
            ("Plans/run.command", "com.microsoft.VSCode"),
        ] {
            let err = finder::open_item_with_app(&drive, &owner, "drive", path, bundle, &catalog).unwrap_err();
            assert_eq!(err.message, crate::open_policy::NOT_OPENABLE_WITH, "{path} {bundle}");
        }
        assert!(finder::open_item_with_app(&drive, &owner, "trash", "old-plan.txt", "com.apple.Preview", &catalog).is_err());
        assert!(finder::open_item_with_app(&drive, "not-a-session", "drive", "Plans/site.dwg", "com.apple.Preview", &catalog).is_err());
        assert_eq!(catalog.opened.borrow().len(), 1, "nothing else was opened");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn launch_sets_list_with_app_names_and_whether_each_app_is_installed() {
        let (base, drive, owner) = phase3_fixture();
        let catalog = FakeCatalog::new();
        let set = drive.backend().create_launch_set("Plans").unwrap();
        drive.backend().add_launch_items(&set, &["Plans/plan.txt".to_string(), "Plans".to_string()]).unwrap();
        drive.backend().set_launch_item_app(&set, "Plans/plan.txt", "com.microsoft.VSCode").unwrap();
        drive.backend().set_launch_item_app(&set, "Plans", "com.example.Uninstalled").unwrap();
        let sets = finder::launch_sets(&drive, &owner, &catalog).unwrap();
        let items = &sets[0].items;
        assert_eq!((items[0].name.as_str(), items[0].kind.as_str(), items[0].status.as_str()), ("plan.txt", "file", "available"));
        assert_eq!((items[0].app_name.as_str(), items[0].app_installed), ("Visual Studio Code", true));
        assert_eq!((items[1].app_name.as_str(), items[1].app_installed), ("", false));
        assert!(!items[0].app_uploads_online);
        drive.backend().set_launch_item_app(&set, "Plans", "com.anthropic.claudefordesktop").unwrap();
        assert!(finder::launch_sets(&drive, &owner, &catalog).unwrap()[0].items[1].app_uploads_online);
        let json = serde_json::to_string(&sets).unwrap();
        assert!(!json.contains("/Applications") && !json.contains(base.to_str().unwrap()), "no host paths");
        assert!(finder::launch_sets(&drive, "not-a-session", &catalog).is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn drive_changes_form_a_chain_that_is_shown_and_verified_only_in_a_session() {
        let (base, drive, owner) = phase3_fixture();
        finder::create_folder(&drive, &owner, "drive", "", "ChainTest").unwrap();
        finder::rename(&drive, &owner, "drive", "ChainTest", "ChainDone").unwrap();
        let all = finder::chain_view(&drive, &owner, None).unwrap();
        let mutations: Vec<&str> = all.iter().map(|entry| entry.mutation.as_str()).collect();
        assert!(mutations.starts_with(&["rename", "create_folder"]), "{mutations:?}");
        assert!(all.iter().all(|entry| entry.anchor == "Local only"));
        let folder = finder::chain_view(&drive, &owner, Some("ChainDone")).unwrap();
        assert_eq!(folder.iter().map(|entry| entry.mutation.as_str()).collect::<Vec<_>>(), vec!["rename", "create_folder"]);
        let report = finder::verify_chain(&drive, &owner).unwrap();
        assert!(report.ok, "{report:?}");
        assert!(finder::chain_view(&drive, "not-a-session", None).is_err());
        assert!(finder::verify_chain(&drive, "not-a-session").is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn the_recovery_phrase_ceremony_stores_keys_but_never_the_words() {
        let (base, drive, owner) = phase3_fixture();
        let vault = LocalStorageBackend::with_root(base.join("vault"));
        assert!(!finder::recovery_status(&drive, &vault, &owner).unwrap().configured);
        assert!(finder::begin_recovery_phrase(&drive, &vault, "not-a-session").is_err());

        let words = finder::begin_recovery_phrase(&drive, &vault, &owner).unwrap();
        assert_eq!(words.len(), 24);
        let quiz = finder::recovery_quiz(&vault).unwrap();
        assert_eq!(quiz.len(), 4);
        assert!(quiz.windows(2).all(|pair| pair[0] < pair[1]) && quiz.iter().all(|n| (1..=24).contains(n)), "{quiz:?}");
        let right: Vec<String> = quiz.iter().map(|n| words[n - 1].clone()).collect();

        // A wrong word, or a weak passphrase, changes nothing.
        let mut wrong = right.clone();
        wrong[2] = if wrong[2] == "zoo" { "abandon".into() } else { "zoo".into() };
        let refused = finder::confirm_recovery_phrase(&drive, &vault, &owner, &wrong, "").unwrap_err();
        assert!(refused.message.contains(&format!("Word {}", quiz[2])), "{}", refused.message);
        assert!(finder::confirm_recovery_phrase(&drive, &vault, &owner, &right, "short").unwrap_err().message.contains("12"));
        assert!(!finder::recovery_status(&drive, &vault, &owner).unwrap().configured);

        let status = finder::confirm_recovery_phrase(&drive, &vault, &owner, &right, "").unwrap();
        assert!(status.configured && !status.passphrase);
        // The stored verifier and wrapped keys belong to exactly this phrase.
        let root = crate::seed::Root::derive(&crate::seed::Phrase::parse(&words.join(" ")).unwrap(), "").unwrap();
        let keyring = vault.keyring().unwrap().unwrap();
        assert_eq!(keyring.verifier, root.verifier());
        assert_eq!(keyring.backup_recipient, root.backup_identity().unwrap().to_public().to_string());
        let private = root.unwrap(&keyring.private_vault).unwrap();
        let blocks = root.unwrap(&keyring.blocks).unwrap();
        assert_ne!(*private, *blocks, "independent random data keys");
        assert_eq!(*vault.data_keys().unwrap().private_vault, *private, "this Mac keeps the data keys in the keychain");
        // L1-3: the audit chain now signs with the phrase's key, cross-signed.
        let report = crate::storage::StorageBackend::verify_chain(&vault).unwrap();
        assert!(report.ok && !report.cross_signed.is_empty() && report.cross_signed == report.key_changes, "{report:?}");
        let last_key = fs::read_to_string(base.join("vault/metadata/chain/blocks.jsonl")).unwrap().lines().last().unwrap().to_string();
        assert!(last_key.contains(&format!("\"key\":\"{}\"", &keyring.chain_public_key[..16])), "{last_key}");

        // Nowhere in the vault: not the phrase, not three words in a row.
        let three = words[5..8].join(" ");
        for entry in walk(&base.join("vault")) {
            let text = String::from_utf8_lossy(&fs::read(&entry).unwrap_or_default()).to_string();
            assert!(!text.contains(&words.join(" ")) && !text.contains(&three), "{entry:?} holds the phrase");
        }
        let audit = fs::read_to_string(base.join("vault/metadata/identity/audit.log")).unwrap();
        assert!(audit.contains("mutation=recovery_phrase") && audit.contains(&format!("verifier=\"{}\"", &root.verifier()[..8])), "{audit}");
        assert!(finder::recovery_quiz(&vault).is_err(), "the ceremony is over: nothing pending");
        assert!(finder::begin_recovery_phrase(&drive, &vault, &owner).unwrap_err().message.contains("already"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn the_recovery_phrase_recovers_the_account_and_retires_the_old_key() {
        let (base, drive) = scratch();
        let created = drive.register_account("phrase-owner", "Vx12#Harbor-Quill-12").unwrap();
        let owner = drive.login("phrase-owner", "Vx12#Harbor-Quill-12").unwrap().session_id;
        let vault = LocalStorageBackend::with_root(base.join("vault"));
        let words = finder::begin_recovery_phrase(&drive, &vault, &owner).unwrap();
        let quiz = finder::recovery_quiz(&vault).unwrap();
        let answers: Vec<String> = quiz.iter().map(|n| words[n - 1].clone()).collect();
        finder::confirm_recovery_phrase(&drive, &vault, &owner, &answers, "").unwrap();
        let phrase = words.join(" ");

        // The random recovery key shown at creation no longer works.
        assert!(drive.recover_with_key("phrase-owner", &created.recovery_key, "Nw34#Lantern-Ridge-34").is_err());
        // A wrong phrase gets the same generic refusal.
        let other = "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo vote";
        assert!(drive.recover_with_phrase("phrase-owner", other, "", "Nw34#Lantern-Ridge-34").is_err());

        let rescued = drive.recover_with_phrase("phrase-owner", &phrase, "", "Nw34#Lantern-Ridge-34").unwrap();
        assert!(rescued.phrase && rescued.recovery_key.is_empty(), "no new key to show: the phrase still recovers");
        assert!(drive.login("phrase-owner", "Nw34#Lantern-Ridge-34").is_ok());
        // And again: the phrase was not used up.
        assert!(drive.recover_with_phrase("phrase-owner", &format!("  {}  ", phrase.to_uppercase()), "", "Ab56#Meadow-Signal-56").is_ok());
        assert!(drive.login("phrase-owner", "Ab56#Meadow-Signal-56").is_ok());
        let audit = fs::read_to_string(base.join("vault/metadata/identity/audit.log")).unwrap();
        assert!(audit.contains("recovery_key_from_phrase"), "{audit}");
        assert!(!audit.contains(&words[3..6].join(" ")));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_new_mac_recovers_everything_from_the_phrase_alone() {
        use crate::storage::{BackupKey, StorageBackend};
        // Mac A: an account, a phrase (with a passphrase), some work, a backup to the phrase.
        let (base, drive) = scratch();
        drive.register_account("traveller", "Vx12#Harbor-Quill-12").unwrap();
        let owner = drive.login("traveller", "Vx12#Harbor-Quill-12").unwrap().session_id;
        let vault_a = LocalStorageBackend::with_root(base.join("vault"));
        let words = finder::begin_recovery_phrase(&drive, &vault_a, &owner).unwrap();
        let quiz = finder::recovery_quiz(&vault_a).unwrap();
        let answers: Vec<String> = quiz.iter().map(|n| words[n - 1].clone()).collect();
        let passphrase = "correct horse battery staple 2026";
        finder::confirm_recovery_phrase(&drive, &vault_a, &owner, &answers, passphrase).unwrap();
        finder::create_folder(&drive, &owner, "drive", "", "Travel").unwrap();
        let keys_a = vault_a.data_keys().unwrap();
        let chain_a = vault_a.verify_chain().unwrap();
        let backup = base.join("phrase.arxbackup");
        vault_a.create_backup_to(&backup, &BackupKey::phrase(&vault_a).unwrap()).unwrap();

        // Mac B: another vault path (so another keychain entry), nothing but the backup and the words.
        let other = std::env::temp_dir().join(format!("arxship-newmac-{}-{}", std::process::id(), chain_a.blocks));
        let vault_b = LocalStorageBackend::with_root(other.join("vault"));
        vault_b.initialize().unwrap();
        let phrase = words.join(" ");
        assert!(vault_b.restore_backup_to(&backup, &BackupKey::typed_phrase(&phrase, "wrong passphrase!!").unwrap()).is_err());
        vault_b.restore_backup_to(&backup, &BackupKey::typed_phrase(&phrase, passphrase).unwrap()).unwrap();
        assert!(vault_b.install_keys_from_phrase(&phrase, "not the passphrase").is_err(), "the verifier refuses a wrong passphrase");
        vault_b.install_keys_from_phrase(&phrase, passphrase).unwrap();

        // The same data keys and the same chain key: the chain continues, no new key.
        let keys_b = vault_b.data_keys().unwrap();
        assert_eq!((*keys_b.private_vault, *keys_b.blocks), (*keys_a.private_vault, *keys_a.blocks));
        let drive_b = DriveService::new(Box::new(LocalStorageBackend::with_root(other.join("vault"))));
        let session_b = drive_b.login("traveller", "Vx12#Harbor-Quill-12").unwrap().session_id;
        finder::create_folder(&drive_b, &session_b, "drive", "", "Arrived").unwrap();
        let chain_b = vault_b.verify_chain().unwrap();
        assert!(chain_b.ok, "{chain_b:?}");
        assert_eq!(chain_b.key_changes, chain_a.key_changes, "no new device key on the new Mac");
        assert!(chain_b.blocks > chain_a.blocks);
        // The account recovers with the phrase on the new Mac, and new backups go to the same phrase.
        assert!(drive_b.recover_with_phrase("traveller", &phrase, passphrase, "Nw34#Lantern-Ridge-34").unwrap().phrase);
        let again = other.join("again.arxbackup");
        vault_b.create_backup_to(&again, &BackupKey::phrase(&vault_b).unwrap()).unwrap();
        assert!(crate::storage::verify_backup_with_key(&again, &BackupKey::typed_phrase(&phrase, passphrase).unwrap()).is_ok());
        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&other);
    }

    fn walk(root: &std::path::Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() { stack.push(path) } else { found.push(path) }
            }
        }
        found
    }

    #[test]
    fn a_drive_file_is_dragged_out_only_after_a_version_and_a_version_as_a_read_only_copy() {
        use std::os::unix::fs::PermissionsExt;
        let (base, drive, owner) = phase3_fixture();
        let cache = base.join("drag-cache");
        let before = drive.list_versions("drive", "Plans/plan.txt").unwrap().len();
        let out = finder::drag_out(&drive, &owner, "drive", "Plans/plan.txt", None, &cache, 1_800_000_000).unwrap();
        assert_eq!(out.kind, "file");
        assert_eq!(fs::canonicalize(&out.path).unwrap(), fs::canonicalize(base.join("vault/documents/Plans/plan.txt")).unwrap(), "the real file, dragged as a copy");
        assert_eq!(drive.list_versions("drive", "Plans/plan.txt").unwrap().len(), before + 1, "a version first");

        // A version: a read-only copy outside the vault, never the blob.
        fs::write(base.join("vault/documents/Plans/plan.txt"), b"CHANGED").unwrap();
        let versions = drive.list_versions("drive", "Plans/plan.txt").unwrap();
        let oldest = versions.iter().min_by_key(|version| version.created_unix).unwrap();
        let copy = finder::drag_out(&drive, &owner, "drive", "Plans/plan.txt", Some(&oldest.id), &cache, 1_800_000_000).unwrap();
        assert_eq!(copy.kind, "version");
        assert!(copy.path.starts_with(&cache), "{:?}", copy.path);
        assert!(copy.path.file_name().unwrap().to_string_lossy().starts_with("plan (version "), "{:?}", copy.path);
        assert!(copy.path.to_string_lossy().ends_with(".txt"));
        assert_eq!(fs::read(&copy.path).unwrap(), b"PHASE3-DRIVE-SECRET");
        assert_eq!(fs::metadata(&copy.path).unwrap().permissions().mode() & 0o222, 0, "read-only");
        assert!(!copy.path.starts_with(base.join("vault")));

        for (location, path, why) in [("trash", "old-plan.txt", "Trash"), ("drive", "Plans", "folder"), ("documents", "letter.txt", "ARXSHIP Drive")] {
            let refused = finder::drag_out(&drive, &owner, location, path, None, &cache, 1_800_000_000).unwrap_err();
            assert!(refused.message.contains(why), "{location}/{path}: {}", refused.message);
        }
        assert!(finder::drag_out(&drive, "not-a-session", "drive", "Plans/plan.txt", None, &cache, 1_800_000_000).is_err());
        let audit = fs::read_to_string(base.join("vault/metadata/identity/audit.log")).unwrap();
        assert!(audit.contains("mutation=drag_out") && audit.contains("version="), "{audit}");
        assert!(!audit.contains(cache.to_str().unwrap()), "no host path in the audit log");

        // Old copies are swept: older than a day, only in the drag cache.
        let stale = cache.join("old0000");
        fs::create_dir_all(&stale).unwrap();
        fs::write(stale.join("x.txt"), b"x").unwrap();
        finder::drag_out(&drive, &owner, "drive", "Plans/plan.txt", Some(&oldest.id), &cache, 1_800_000_000 + 2 * 86_400).unwrap();
        assert!(!stale.exists(), "a day-old drag copy is removed");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn anchoring_is_turned_on_and_exported_only_in_a_session_and_audited() {
        use crate::storage::anchor::AnchorConfig;
        let (base, drive, owner) = phase3_fixture();
        let vault = LocalStorageBackend::with_root(base.join("vault"));
        let offline = AnchorConfig {
            calendars: vec!["http://127.0.0.1:9".into(), "http://127.0.0.1:10".into()],
            explorers: vec!["http://127.0.0.1:11".into(), "http://127.0.0.1:12".into()],
            min_calendars: 2,
            loopback_http: true,
        };
        assert!(!finder::anchor_status(&drive, &vault, &owner, &offline).unwrap().enabled, "off by default");
        let off = finder::anchor_now(&drive, &vault, &owner, &offline, 1_800_000_000).unwrap_err();
        assert!(off.message.contains("Anchoring is off"), "{}", off.message);
        assert!(finder::set_anchoring(&drive, &vault, "not-a-session", true).is_err());
        assert!(finder::set_anchoring(&drive, &vault, &owner, true).unwrap().enabled);
        let queued = finder::anchor_now(&drive, &vault, &owner, &offline, 1_800_000_000).unwrap();
        assert!(queued.message.contains("queued"), "offline: queued, {}", queued.message);

        let outside = base.join("Documents");
        let folder = finder::export_chain_proof(&drive, &vault, &owner, &outside, false, 1_800_000_100).unwrap();
        assert!(folder.starts_with("ARXSHIP-chain-proof-"), "{folder}");
        assert!(finder::export_chain_proof(&drive, &vault, "not-a-session", &outside, false, 1_800_000_200).is_err());
        let audit = fs::read_to_string(base.join("vault/metadata/identity/audit.log")).unwrap();
        assert!(audit.contains("mutation=anchoring") && audit.contains("enabled=true"), "{audit}");
        assert!(audit.contains("mutation=chain_export") && audit.contains("events=false"));
        assert!(!audit.contains(base.to_str().unwrap()), "no host path in the audit log");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn the_claude_budget_is_read_and_changed_only_in_a_session_and_changes_are_audited() {
        let (base, drive, owner) = phase3_fixture();
        let budget = finder::ai_budget(&drive, &owner).unwrap();
        assert_eq!((budget.per_request_usd, budget.monthly_usd, budget.model.as_str()), (0.50, 10.0, "claude-sonnet-5-5"));
        let changed = finder::set_ai_budget(&drive, &owner, 1.0, 25.0, "claude-opus-5-5").unwrap();
        assert_eq!((changed.per_request_usd, changed.monthly_usd, changed.model.as_str()), (1.0, 25.0, "claude-opus-5-5"));
        assert!(finder::set_ai_budget(&drive, &owner, 0.0, 25.0, "claude-opus-5-5").is_err(), "a zero limit is refused");
        assert!(finder::set_ai_budget(&drive, &owner, 1.0, 25.0, "gpt-9").is_err(), "unknown model");
        assert!(finder::set_ai_budget(&drive, &owner, 30.0, 25.0, "claude-opus-5-5").is_err(), "per request above monthly");
        assert!(finder::ai_budget(&drive, "not-a-session").is_err());
        assert!(finder::set_ai_budget(&drive, "not-a-session", 1.0, 2.0, "claude-sonnet-5-5").is_err());
        let audit = fs::read_to_string(base.join("vault/metadata/identity/audit.log")).unwrap();
        assert!(audit.contains("ai_budget") && audit.contains("monthly_usd=25.00"), "{audit}");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn an_office_file_is_read_in_rust_for_filling_and_nothing_else_is() {
        let (base, drive, owner) = phase3_fixture();
        let documents = base.join("vault/documents");
        let letter = crate::office::tests::zip_with(&[("[Content_Types].xml", b"x"), ("word/document.xml", b"{{nama}}")]);
        fs::write(documents.join("Plans/letter.docx"), &letter).unwrap();
        let payload = finder::office_fill_payload(&drive, &owner, "drive", "Plans/letter.docx", "Isi nama", Some("ollama".into())).unwrap();
        assert_eq!(payload["kind"], "docx");
        assert_eq!(payload["provider"], "ollama");
        assert_eq!(crate::office::base64_decode(payload["file_base64"].as_str().unwrap()).unwrap(), letter);
        let text = payload.to_string();
        assert!(!text.contains(base.to_str().unwrap()), "no host path is sent");

        fs::write(documents.join("Plans/big.xlsx"), vec![0u8; crate::office::MAX_OFFICE_BYTES + 1]).unwrap();
        for (location, path) in [("drive", "Plans/plan.txt"), ("drive", "Plans/big.xlsx"), ("trash", "old-plan.txt"), ("drive", "Plans")] {
            assert!(finder::office_fill_payload(&drive, &owner, location, path, "x", None).is_err(), "{location} {path}");
        }
        assert!(finder::office_fill_payload(&drive, "not-a-session", "drive", "Plans/letter.docx", "x", None).is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_folder_opened_with_an_app_is_a_project_and_is_never_versioned() {
        let (base, drive, owner) = phase3_fixture();
        let documents = fs::canonicalize(base.join("vault/documents")).unwrap();
        let catalog = FakeCatalog::new();
        let opened = finder::open_item_with_app(&drive, &owner, "drive", "Plans", "com.microsoft.VSCode", &catalog).unwrap();
        assert_eq!(opened.action, "open_project");
        assert!(crate::watcher::global().is_project(&documents.join("Plans/plan.txt")));
        assert!(drive.list_versions("drive", "Plans/plan.txt").unwrap().is_empty(), "no version for a project");
        crate::watcher::global().stop();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn open_saves_a_version_first_and_is_refused_without_one() {
        use std::os::unix::fs::PermissionsExt;
        let (base, drive, owner) = phase3_fixture();
        let file = base.join("vault/documents/Plans/brief.pdf");
        fs::write(&file, b"%PDF-1.7\nfirst\n").unwrap();
        let (result, launched) = open_recorded(&drive, &owner, "drive", "Plans/brief.pdf");
        result.unwrap();
        assert_eq!(launched.len(), 1);
        let versions = drive.list_versions("drive", "Plans/brief.pdf").unwrap();
        assert_eq!((versions.len(), versions[0].origin.as_str()), (1, "open"));

        // Another app changed it, and the version store cannot be written.
        fs::write(&file, b"%PDF-1.7\nsecond\n").unwrap();
        let blobs = base.join("vault/versions/blobs");
        let set_mode = |mode: u32| {
            for dir in std::iter::once(blobs.clone()).chain(fs::read_dir(&blobs).unwrap().flatten().map(|entry| entry.path())) {
                fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
            }
        };
        set_mode(0o500);
        let (result, launched) = open_recorded(&drive, &owner, "drive", "Plans/brief.pdf");
        set_mode(0o700);
        let err = result.unwrap_err();
        assert_eq!(err.message, crate::storage::OPEN_WITHOUT_SNAPSHOT);
        assert!(launched.is_empty(), "nothing opens without a version");
        assert_eq!(drive.list_versions("drive", "Plans/brief.pdf").unwrap().len(), 1);

        // Once a version can be saved, it opens again.
        let (result, launched) = open_recorded(&drive, &owner, "drive", "Plans/brief.pdf");
        result.unwrap();
        assert_eq!(launched.len(), 1);
        assert_eq!(drive.list_versions("drive", "Plans/brief.pdf").unwrap().len(), 2);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn open_launches_ordinary_documents_after_sign_in() {
        let (base, drive, owner) = phase3_fixture();
        let documents = fs::canonicalize(base.join("vault/documents")).unwrap();
        fs::write(base.join("vault/documents/Plans/brief.pdf"), b"%PDF-1.7\n").unwrap();

        let (result, launched) = open_recorded(&drive, &owner, "drive", "Plans/brief.pdf");
        let opened = result.unwrap();
        assert_eq!((opened.action.as_str(), opened.relative_path.as_str()), ("open", "Plans/brief.pdf"));
        assert_eq!(launched, [documents.join("Plans/brief.pdf")], "launched once, the resolved file");
        // Recorded in Recents, as before.
        let recents = finder::list_directory(&drive, &owner, "recents", "").unwrap();
        assert_eq!(recents.iter().map(|item| item.relative_path.as_str()).collect::<Vec<_>>(), ["Plans/brief.pdf"]);

        let (result, launched) = open_recorded(&drive, &owner, "documents", "letter.txt");
        assert_eq!(result.unwrap().action, "open");
        assert_eq!(launched, [fs::canonicalize(base.join("Documents/letter.txt")).unwrap()]);
        // A folder still navigates without launching.
        let (result, launched) = open_recorded(&drive, &owner, "drive", "Plans");
        assert_eq!(result.unwrap().action, "navigate");
        assert!(launched.is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn open_never_launches_programs_scripts_or_disguised_files() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (base, drive, owner) = phase3_fixture();
        let drive_dir = base.join("vault/documents");
        // Harmless bytes throughout: nothing here could run even if launched,
        // and nothing is launched (the launcher only records).
        fs::write(drive_dir.join("run.command"), b"true\n").unwrap();
        fs::set_permissions(drive_dir.join("run.command"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(drive_dir.join("setup.sh"), b"true\n").unwrap();
        fs::write(drive_dir.join("binary"), [0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1]).unwrap();
        fs::write(drive_dir.join("invoice.pdf"), [0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1]).unwrap();
        fs::write(drive_dir.join("notes.txt"), b"#!/bin/sh\ntrue\n").unwrap();
        fs::write(drive_dir.join("site.webloc"), b"<plist/>").unwrap();
        fs::write(drive_dir.join("macro.docm"), b"PK\x03\x04").unwrap();
        fs::write(drive_dir.join("page.html"), b"<script></script>").unwrap();
        fs::write(drive_dir.join("report.pdf.command"), b"true\n").unwrap();
        fs::write(drive_dir.join("report.pdf "), b"%PDF").unwrap();
        symlink(drive_dir.join("run.command"), drive_dir.join("innocent.pdf")).unwrap();
        fs::create_dir_all(drive_dir.join("Viewer.app/Contents/MacOS")).unwrap();
        fs::write(drive_dir.join("Viewer.app/Contents/MacOS/Viewer"), [0xcf, 0xfa, 0xed, 0xfe]).unwrap();
        fs::write(base.join("Downloads/installer.pkg"), b"xar!").unwrap();
        fs::write(base.join("Downloads/disk.dmg"), b"koly").unwrap();
        fs::write(base.join("outside.pdf"), b"%PDF").unwrap();
        symlink(base.join("outside.pdf"), drive_dir.join("escape.pdf")).unwrap();
        let recents_before = finder::list_directory(&drive, &owner, "recents", "").unwrap().len();
        let host = base.to_string_lossy().to_string();

        for (location, path) in [
            ("drive", "run.command"),
            ("drive", "setup.sh"),
            ("drive", "binary"),
            ("drive", "invoice.pdf"),
            ("drive", "notes.txt"),
            ("drive", "site.webloc"),
            ("drive", "macro.docm"),
            ("drive", "page.html"),
            ("drive", "report.pdf.command"),
            ("drive", "report.pdf "),
            ("drive", "innocent.pdf"),
            ("drive", "Viewer.app/Contents/MacOS/Viewer"),
            ("this-mac", "ARXSHIP-Vault/run.command"),
            ("recents", "run.command"),
            ("downloads", "installer.pkg"),
            ("downloads", "disk.dmg"),
        ] {
            let (result, launched) = open_recorded(&drive, &owner, location, path);
            let err = result.err().unwrap_or_else(|| panic!("{location}:{path} was opened"));
            assert_eq!((err.code, err.message.as_str()), ("unsupported", crate::open_policy::NOT_LAUNCHABLE), "{location}:{path}");
            assert!(!err.message.contains(&host) && !err.message.contains(path), "no path in the refusal");
            assert!(launched.is_empty(), "{location}:{path} reached the launcher");
        }
        // A link out of the Drive is refused by confinement, before the policy.
        let (result, launched) = open_recorded(&drive, &owner, "drive", "escape.pdf");
        assert_eq!(result.err().expect("escape was opened").code, "outside_root");
        assert!(launched.is_empty());
        // An app bundle is a folder: it is browsed, never launched.
        let (result, launched) = open_recorded(&drive, &owner, "drive", "Viewer.app");
        assert_eq!(result.unwrap().action, "navigate");
        assert!(launched.is_empty());
        // Refusals are not recorded in Recents.
        assert_eq!(finder::list_directory(&drive, &owner, "recents", "").unwrap().len(), recents_before);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn open_still_needs_a_session_before_anything_is_resolved() {
        let (base, drive, _owner) = phase3_fixture();
        fs::write(base.join("vault/documents/brief.pdf"), b"%PDF").unwrap();
        fs::write(base.join("vault/documents/run.command"), b"true\n").unwrap();
        for token in ["", "forged", &format!("ses_{}", "ab".repeat(32))] {
            for path in ["brief.pdf", "run.command", "missing.pdf", "Plans"] {
                let (result, launched) = open_recorded(&drive, token, "drive", path);
                let err = result.err().expect("opened without a session");
                assert_eq!((err.code, err.message.as_str()), ("unauthorized", "Session is not valid"), "{path}");
                assert!(launched.is_empty());
            }
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn the_policy_guards_arxships_only_launch_path() {
        // The one call that hands a file to macOS lives in `open_item`, which
        // routes through `open_item_with`, where the policy runs first.
        let sources = [
            ("commands/mod.rs", include_str!("mod.rs")),
            ("drive.rs", include_str!("../drive.rs")),
            ("storage.rs", include_str!("../storage.rs")),
            ("lib.rs", include_str!("../lib.rs")),
            ("remote.rs", include_str!("../remote.rs")),
            ("identity.rs", include_str!("../identity.rs")),
            ("agent_action.rs", include_str!("../agent_action.rs")),
            ("mount.rs", include_str!("../mount.rs")),
        ];
        let mut launches = Vec::new();
        for (name, text) in sources {
            // Production code only: each file's test module comes last.
            let text = text.split("\n#[cfg(test)]\nmod tests").next().unwrap();
            for (index, line) in text.lines().enumerate() {
                if line.contains("tauri_plugin_opener::open_") || line.contains("open_url(") || line.contains("reveal_item_in_dir") {
                    launches.push(format!("{name}:{}", index + 1));
                }
            }
        }
        assert_eq!(launches.len(), 1, "launch calls: {launches:?}");
        assert!(launches[0].starts_with("drive.rs:"));
        let drive = include_str!("../drive.rs");
        let open_item = &drive[drive.find("pub fn open_item(").unwrap()..drive.find("pub fn open_item_with(").unwrap()];
        assert!(open_item.contains("tauri_plugin_opener::open_path") && open_item.contains("self.open_item_with("));
        let with = &drive[drive.find("pub fn open_item_with(").unwrap()..];
        let policy = with.find("crate::open_policy::check_launchable(&path)?").expect("policy runs");
        assert!(policy < with.find("launch(&path)?").unwrap(), "policy before launch");
        // "Open With…" launches through NSWorkspace in one place, reached only
        // from `open_item_with_app`, after its policy, the app check, and the version.
        let apps = include_str!("../apps.rs");
        let apps = apps.split("\n#[cfg(test)]\nmod tests").next().unwrap();
        assert_eq!(apps.matches("openURLs_withApplicationAtURL").count(), 1);
        let mut workspace_opens = Vec::new();
        for (name, text) in sources {
            let text = text.split("\n#[cfg(test)]\nmod tests").next().unwrap();
            if text.contains("openURLs_withApplicationAtURL") || text.contains("NSWorkspace::sharedWorkspace().open") {
                workspace_opens.push(name);
            }
        }
        assert!(workspace_opens.is_empty(), "NSWorkspace opens outside apps.rs: {workspace_opens:?}");
        let with_app = &drive[drive.find("pub fn open_item_with_app(").unwrap()..drive.find("pub fn backend(").unwrap()];
        let policy = with_app.find("check_open_with(&path, bundle_id)?").expect("policy runs");
        let listed = with_app.find(".find(|app| app.bundle_id == bundle_id)").expect("the app must be listed");
        let snapshot = with_app.find("snapshot_opened_file(&path)").expect("a version first");
        let file_open = with_app.rfind("catalog.open(&path, &app.app_path)?").unwrap();
        assert!(policy < listed && listed < snapshot && snapshot < file_open, "policy, app, version, then open");
        // The window cannot call the opener plugin itself: no capability grants it.
        let capabilities = include_str!("../../capabilities/default.json");
        assert!(!capabilities.contains("opener"), "a window capability grants the opener plugin");
    }

    // ---- Phase 6: the session stays native ----

    use crate::native_session::{self, NativeSession};

    /// The active token, read inside Rust (as a test may): never printed.
    fn native_token(session: &NativeSession) -> String {
        session.token().unwrap().to_string()
    }

    #[test]
    fn sign_in_keeps_the_token_native_and_returns_only_the_account() {
        let (base, drive, _) = phase3_fixture();
        let session = NativeSession::new();
        let status = native_session::sign_in(&session, &drive, "phase3-owner", "Vx12#Harbor-Quill-12").unwrap();
        let json = serde_json::to_string(&status).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value.as_object().unwrap().keys().cloned().collect::<Vec<_>>(), ["expires_unix", "username"]);
        assert_eq!(status.username, "phase3-owner");
        let token = native_token(&session);
        assert!(!json.contains(&token) && !json.contains("ses_"), "no credential in the answer");
        // Protected reads run on the native session.
        let listed = native_session::authorized(&session, |token| finder::list_directory(&drive, token, "drive", "Plans")).unwrap();
        assert!(listed.iter().any(|item| item.name == "plan.txt"));
        // A wrong password: refused, nothing becomes active.
        let other = NativeSession::new();
        assert!(native_session::sign_in(&other, &drive, "phase3-owner", "Vx12#Wrong-Quill-12").is_err());
        assert!(!other.is_active());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn restart_restores_the_keychain_session_and_none_fails_closed() {
        let (base, drive, _) = phase3_fixture();
        let before = NativeSession::new();
        native_session::sign_in(&before, &drive, "phase3-owner", "Vx12#Harbor-Quill-12").unwrap();

        // A new process: empty native state, the (test) Keychain still holds it.
        let after = NativeSession::new();
        assert!(!after.is_active());
        let status = native_session::resume(&after, &drive).unwrap();
        assert_eq!(status.username, "phase3-owner");
        assert!(native_session::authorized(&after, |token| finder::list_trash(&drive, token)).is_ok());

        // No stored credential (another vault, nothing in its Keychain entry):
        // resume is refused and nothing becomes active.
        let (empty_base, empty) = scratch();
        let fresh = NativeSession::new();
        let error = native_session::resume(&fresh, &empty).unwrap_err();
        assert_eq!(error.code, "unauthorized");
        assert!(!fresh.is_active());
        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&empty_base);
    }

    #[test]
    fn sign_out_revokes_the_session_and_a_replay_is_refused() {
        let (base, drive, _) = phase3_fixture();
        let session = NativeSession::new();
        native_session::sign_in(&session, &drive, "phase3-owner", "Vx12#Harbor-Quill-12").unwrap();
        let old = native_token(&session);

        native_session::sign_out(&session, &drive).unwrap();
        assert!(!session.is_active());
        let mut ran = false;
        let refused = native_session::authorized(&session, |_| {
            ran = true;
            Ok(())
        });
        assert_eq!(refused.unwrap_err().code, "unauthorized");
        assert!(!ran, "nothing runs without a session");
        assert_eq!(drive.principal_for_session(&old).unwrap_err().code, "unauthorized", "revoked in the vault");
        assert_eq!(native_session::resume(&NativeSession::new(), &drive).unwrap_err().code, "unauthorized", "Keychain cleared");

        // Even put back natively, the old session is refused, and cleared again.
        native_session::tests_support::begin(&session, &old);
        let replay = native_session::authorized(&session, |token| finder::list_directory(&drive, token, "drive", ""));
        assert_eq!(replay.err().map(|error| error.code), Some("unauthorized"));
        assert!(!session.is_active());
        // Signing out again is harmless.
        native_session::sign_out(&session, &drive).unwrap();
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn an_expired_session_refuses_and_is_forgotten() {
        let (base, drive, _) = phase3_fixture();
        let session = NativeSession::new();
        native_session::sign_in(&session, &drive, "phase3-owner", "Vx12#Harbor-Quill-12").unwrap();
        let record_path = session_file(&base, &native_token(&session));
        let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        record["expires_unix"] = serde_json::json!(1);
        fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();

        for read in [
            native_session::authorized(&session, |token| finder::list_directory(&drive, token, "drive", "").map(|_| ())),
            native_session::authorized(&session, |token| finder::list_trash(&drive, token).map(|_| ())),
        ] {
            assert_eq!(read.unwrap_err().code, "unauthorized");
        }
        assert!(!session.is_active(), "the expired session left native state");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn switching_accounts_acts_only_as_the_new_account() {
        let (base, drive, _) = phase4_fixture();
        drive.register_account("phase6-second", "Vx16#Harbor-Quill-16").unwrap();
        let session = NativeSession::new();
        native_session::sign_in(&session, &drive, "phase3-owner", "Vx12#Harbor-Quill-12").unwrap();
        let first = native_token(&session);
        let first_principal = drive.principal_for_session(&first).unwrap();
        let fork = native_session::authorized(&session, |token| {
            let (principal, location) = (drive.principal_for_session(token)?, "drive");
            let version = drive.list_versions(location, "Plans/plan.txt")?.remove(0).id;
            drive.create_fork(&principal, location, "Plans/plan.txt", &version)
        })
        .unwrap();

        native_session::sign_in(&session, &drive, "phase6-second", "Vx16#Harbor-Quill-16").unwrap();
        let now = native_session::authorized(&session, |token| drive.principal_for_session(token)).unwrap();
        assert_ne!(now, first_principal, "commands act as the new account");
        let denied = native_session::authorized(&session, |token| {
            let principal = drive.principal_for_session(token)?;
            drive.get_fork(&principal, &fork.fork_id)
        });
        assert_eq!(denied.err().map(|error| error.code), Some("unauthorized"), "the first account's fork is not reachable");
        // Existing policy: the replaced session is not revoked by switching.
        assert_eq!(drive.principal_for_session(&first).unwrap(), first_principal);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn concurrent_reads_during_sign_out_never_outlive_it() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let (base, drive, _) = phase3_fixture();
        let drive = Arc::new(drive);
        let session = Arc::new(NativeSession::new());
        native_session::sign_in(&session, &drive, "phase3-owner", "Vx12#Harbor-Quill-12").unwrap();
        let signed_out = Arc::new(AtomicBool::new(false));
        let mut readers = Vec::new();
        for _ in 0..3 {
            let (drive, session, signed_out) = (Arc::clone(&drive), Arc::clone(&session), Arc::clone(&signed_out));
            readers.push(std::thread::spawn(move || {
                let mut after = 0;
                for _ in 0..40 {
                    let done = signed_out.load(Ordering::SeqCst);
                    let result = native_session::authorized(&session, |token| finder::list_directory(&drive, token, "drive", "Plans"));
                    match result {
                        Ok(_) => assert!(!done, "a read succeeded after sign-out finished"),
                        Err(error) => {
                            assert!(error.code == "unauthorized" || error.message == "Vault operation is busy", "{}", error.message);
                            if done {
                                after += 1;
                            }
                        }
                    }
                }
                after
            }));
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        native_session::sign_out(&session, &drive).unwrap();
        signed_out.store(true, Ordering::SeqCst);
        for reader in readers {
            reader.join().unwrap();
        }
        assert!(!session.is_active());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn every_protected_read_needs_the_native_session() {
        let (base, drive, _) = phase4_fixture();
        let session = NativeSession::new();
        type Read<'a> = Box<dyn Fn(&str) -> Result<(), crate::storage::StorageError> + 'a>;
        let reads: Vec<(&str, Read)> = vec![
            ("list_directory", Box::new(|t| finder::list_directory(&drive, t, "drive", "Plans").map(|_| ()))),
            ("documents", Box::new(|t| finder::list_directory(&drive, t, "documents", "").map(|_| ()))),
            ("metadata", Box::new(|t| finder::item_metadata(&drive, t, "drive", "Plans/plan.txt").map(|_| ()))),
            ("tags", Box::new(|t| finder::item_tags(&drive, t, "drive", "Plans/plan.txt").map(|_| ()))),
            ("tag map", Box::new(|t| finder::drive_tag_map(&drive, t).map(|_| ()))),
            ("search", Box::new(|t| finder::search(&drive, t, "drive", "", "plan", "drive").map(|_| ()))),
            ("trash", Box::new(|t| finder::list_trash(&drive, t).map(|_| ()))),
            ("ask sources", Box::new(|t| finder::collect_rag_sources(&drive, t, "drive", "Plans/plan.txt", "file").map(|_| ()))),
            ("versions", Box::new(|t| finder::list_versions(&drive, t, "drive", "Plans/plan.txt").map(|_| ()))),
            ("version bytes", Box::new(|t| finder::read_version(&drive, t, "drive", "Plans/plan.txt", "v1").map(|_| ()))),
            ("version status", Box::new(|t| finder::version_status(&drive, t, "drive", "Plans/plan.txt").map(|_| ()))),
        ];
        for (name, read) in &reads {
            let mut ran = false;
            let refused = native_session::authorized(&session, |token| {
                ran = true;
                read(token)
            });
            assert_eq!(refused.unwrap_err().code, "unauthorized", "{name}");
            assert!(!ran, "{name} ran without a session");
        }
        native_session::sign_in(&session, &drive, "phase3-owner", "Vx12#Harbor-Quill-12").unwrap();
        for (name, read) in &reads {
            native_session::authorized(&session, |token| read(token)).unwrap_or_else(|error| panic!("{name}: {}", error.message));
        }
        // Executable safety is unchanged: a program is refused, never launched.
        fs::write(base.join("vault/documents/run.command"), b"true\n").unwrap();
        let mut launched = false;
        let blocked = native_session::authorized(&session, |token| {
            finder::open_item_with(&drive, token, "drive", "run.command", |_| {
                launched = true;
                Ok(())
            })
        });
        assert_eq!(blocked.err().map(|error| error.code), Some("unsupported"));
        assert!(!launched);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn no_command_takes_or_returns_the_session_token() {
        let commands = include_str!("mod.rs");
        let production = commands.split("\n#[cfg(test)]\nmod tests").next().unwrap();
        let mut names = Vec::new();
        for part in production.split("#[tauri::command]").skip(1) {
            let signature = &part[..part.find('{').unwrap()];
            let name = signature.split("fn ").nth(1).unwrap().split('(').next().unwrap().to_string();
            assert!(!signature.contains("session_token") && !signature.contains("token:"), "{name} takes a token");
            assert!(!signature.contains("AuthSession"), "{name} returns the session token");
            names.push(name);
        }
        assert!(names.len() >= 76, "{} commands", names.len());
        for (name, returns) in [("login", "native_session::SessionStatus"), ("resume_session", "native_session::SessionStatus")] {
            let (signature, _) = command_body(name);
            assert!(signature.contains(returns), "{name} returns only the status");
        }
        // AccountCreated carries the one-time recovery key by design, never a session.
        let identity = include_str!("../identity.rs");
        let created = &identity[identity.find("pub struct AccountCreated").unwrap()..];
        assert!(!created[..created.find('}').unwrap()].contains("session"));
    }

    // ---- Phase 6.1 audit A: the Remote Drive API stays separate ----

    #[test]
    fn remote_commands_never_touch_the_desktop_session() {
        let remote = include_str!("../remote.rs");
        let production = remote.split("\n#[cfg(test)]\nmod tests").next().unwrap();
        // Each command up to the end of its own body.
        let commands: Vec<&str> = production
            .split("#[tauri::command]")
            .skip(1)
            .map(|part| &part[..part.find("\n}\n").map_or(part.len(), |end| end + 2)])
            .collect();
        assert_eq!(commands.len(), 16, "the registered remote commands");
        for command in &commands {
            let name = command.split("fn ").nth(1).unwrap().split('(').next().unwrap();
            assert!(name.starts_with("remote_"), "{name}");
            // Their token is the Remote Drive API's own (server-issued, sent only
            // to that API); the desktop session is never read or forwarded.
            for desktop in ["native_session", "DriveService::local", "auth_", "resume_session", "principal_for_session"] {
                assert!(!command.contains(desktop), "{name} uses {desktop}");
            }
        }
        // The desktop Ask routes never take a remote token either.
        let proxy = include_str!("../api_proxy.rs");
        assert!(!proxy.contains("remote"), "the Ask proxy is separate from the remote API");
        // The remote session is never printed in debug output.
        assert!(production.contains("impl std::fmt::Debug for RemoteLogin"));
        assert!(!production.contains("#[derive(serde::Serialize, Debug)]\npub struct RemoteLogin"));
    }

    #[test]
    fn legacy_extract_preview_needs_a_session_and_refuses_oversized_files_unread() {
        use crate::document_text::{fixtures::pdf, MAX_EXTRACT_INPUT_BYTES};
        let (base, drive) = scratch();
        let documents = base.join("vault/documents");
        fs::write(documents.join("brief.pdf"), pdf(&["PREVIEW-MARKER-5150"])).unwrap();
        // Sparse: reports 32 MiB + 1 without holding that much data.
        let huge = fs::File::create(documents.join("huge.pdf")).unwrap();
        huge.set_len(MAX_EXTRACT_INPUT_BYTES + 1).unwrap();

        for token in ["", "not-a-session", &format!("ses_{}", "cd".repeat(32))] {
            denied(finder::preview_document_text(&drive, token, "drive", "brief.pdf"), "preview");
        }
        drive.register_account("preview-owner", "Vx12#Harbor-Quill-12").unwrap();
        let session = drive.login("preview-owner", "Vx12#Harbor-Quill-12").unwrap().session_id;
        let before = tree(&base.join("vault"));
        let text = finder::preview_document_text(&drive, &session, "drive", "brief.pdf").unwrap();
        assert!(text.contains("PREVIEW-MARKER-5150"));
        let err = finder::preview_document_text(&drive, &session, "drive", "huge.pdf").unwrap_err();
        assert_eq!(err.code, "too_large");
        for (path, code) in [("../x.pdf", "path_traversal"), ("/etc/x.pdf", "invalid_path"), ("missing.pdf", "not_found")] {
            assert_eq!(finder::preview_document_text(&drive, &session, "drive", path).unwrap_err().code, code, "{path}");
        }
        // A preview stores nothing: no sidecar, no metadata.
        let after = tree(&base.join("vault"));
        let changed: Vec<&String> = after.iter().filter(|entry| !before.contains(entry)).map(|(name, _)| name)
            .chain(before.iter().filter(|entry| !after.contains(entry)).map(|(name, _)| name)).collect();
        assert!(changed.is_empty(), "preview changed {changed:?}");
        drive.logout(&session).unwrap();
        denied(finder::preview_document_text(&drive, &session, "drive", "brief.pdf"), "preview after logout");
        let _ = fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod audit_tests {
    use super::finder;
    use crate::drive::DriveService;
    use crate::storage::LocalStorageBackend;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn scratch() -> (PathBuf, DriveService) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir().join(format!(
            "arxship-audit-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir(&base).unwrap();
        for child in ["vault", "Documents", "Downloads"] {
            fs::create_dir(base.join(child)).unwrap();
        }
        let drive = DriveService::new(Box::new(LocalStorageBackend::with_local_roots(
            base.join("vault"),
            base.join("Documents"),
            base.join("Downloads"),
        )));
        drive.initialize().unwrap();
        (base, drive)
    }

    fn log_path(base: &Path) -> PathBuf {
        base.join("vault/metadata/identity/audit.log")
    }

    fn log(base: &Path) -> String {
        fs::read_to_string(log_path(base)).unwrap_or_default()
    }

    /// Parses `<ts> drive_mutation k=v ...`; JSON-quoted values are decoded,
    /// so a value can never be mistaken for another field.
    fn mutations(base: &Path) -> Vec<BTreeMap<String, String>> {
        log(base)
            .lines()
            .filter_map(|line| line.split_once(" drive_mutation ").map(|(_, rest)| rest.to_string()))
            .map(|mut rest| {
                let mut fields = BTreeMap::new();
                while let Some((key, tail)) = rest.split_once('=') {
                    let key = key.trim().to_string();
                    let tail = tail.to_string();
                    let (value, next) = if tail.starts_with('"') || tail.starts_with('[') {
                        let mut stream = serde_json::Deserializer::from_str(&tail).into_iter::<serde_json::Value>();
                        let value = stream.next().unwrap().unwrap();
                        let used = stream.byte_offset();
                        let text = match value {
                            serde_json::Value::String(text) => text,
                            other => other.to_string(),
                        };
                        (text, tail[used..].to_string())
                    } else {
                        match tail.split_once(' ') {
                            Some((value, next)) => (value.to_string(), format!(" {next}")),
                            None => (tail.clone(), String::new()),
                        }
                    };
                    assert!(fields.insert(key.clone(), value).is_none(), "duplicate field {key}");
                    rest = next;
                }
                fields
            })
            .collect()
    }

    fn last(base: &Path) -> BTreeMap<String, String> {
        mutations(base).pop().expect("an audit line")
    }

    fn valid_op(op: &str) -> bool {
        op.len() == 35 && op.starts_with("op_") && op[3..].chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    }

    struct FakeShare(std::cell::RefCell<Vec<PathBuf>>);

    impl crate::apps::SharePresenter for FakeShare {
        fn present(&self, file: &Path) -> Result<(), crate::storage::StorageError> {
            self.0.borrow_mut().push(file.to_path_buf());
            Ok(())
        }
    }

    #[test]
    fn share_shows_the_picker_for_one_file_and_writes_one_line_without_a_path() {
        let (base, drive) = scratch();
        let documents = base.join("vault/documents");
        fs::create_dir_all(documents.join("Plans")).unwrap();
        fs::write(documents.join("Plans/plan.txt"), b"PLAN").unwrap();
        fs::write(documents.join("old-plan.txt"), b"OLD").unwrap();
        drive.register_account("sharer", "Vx3#Harbor-Quill-4").unwrap();
        let owner = drive.login("sharer", "Vx3#Harbor-Quill-4").unwrap().session_id;
        finder::delete_to_trash(&drive, &owner, "drive", "old-plan.txt").unwrap();
        let documents = fs::canonicalize(documents).unwrap();
        let share = FakeShare(std::cell::RefCell::new(Vec::new()));
        finder::share_item(&drive, &owner, "drive", "Plans/plan.txt", &share).unwrap();
        assert_eq!(share.0.borrow().as_slice(), [documents.join("Plans/plan.txt")]);
        let line = last(&base);
        assert_eq!((line["mutation"].as_str(), line["result"].as_str(), line.get("items").map(String::as_str)), ("share", "success", Some("1")));
        assert!(!line.values().any(|value| value.contains("plan")), "no path: {line:?}");

        // Not a folder, not Trash, not signed out: nothing is shown.
        assert!(finder::share_item(&drive, &owner, "drive", "Plans", &share).is_err());
        assert!(finder::share_item(&drive, &owner, "trash", "old-plan.txt", &share).is_err());
        assert!(finder::share_item(&drive, "not-a-session", "drive", "Plans/plan.txt", &share).is_err());
        assert_eq!(share.0.borrow().len(), 1);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn every_finder_mutation_writes_one_truthful_audit_line() {
        let (base, drive) = scratch();
        let documents = base.join("vault/documents");
        fs::create_dir_all(documents.join("Folder")).unwrap();
        fs::write(documents.join("a.txt"), b"SECRET-CONTENT-ALPHA").unwrap();
        let outside = base.join("outside.txt");
        fs::write(&outside, b"SECRET-CONTENT-IMPORT").unwrap();
        let account = drive.register_account("auditor", "Vx3#Harbor-Quill-3").unwrap();
        let session = drive.login("auditor", "Vx3#Harbor-Quill-3").unwrap().session_id;
        let actor = account.principal_id.clone();
        let mut seen_ops = std::collections::BTreeSet::new();
        let mut prefix = log(&base);

        let mut expect = |fields: BTreeMap<String, String>, mutation: &str, result: &str, checks: &[(&str, &str)]| {
            assert_eq!(fields["mutation"], mutation);
            assert_eq!(fields["result"], result, "{fields:?}");
            assert_eq!(fields["actor"], actor, "actor is the session principal");
            assert!(valid_op(&fields["op"]), "server-generated operation id");
            assert!(seen_ops.insert(fields["op"].clone()), "one operation id per mutation");
            for (key, value) in checks {
                assert_eq!(fields.get(*key).map(String::as_str), Some(*value), "{mutation}: {key}");
            }
            // Q (file log): append-only, earlier bytes never change.
            let now = log(&base);
            assert!(now.starts_with(&prefix), "audit log was rewritten");
            prefix = now;
        };

        // A. create folder
        finder::create_folder(&drive, &session, "drive", "", "Reports").unwrap();
        expect(last(&base), "create_folder", "success", &[("path", "Reports"), ("drive", "drive"), ("location", "drive")]);
        // B. import
        let imported = finder::import_files(&drive, &session, "drive", "Reports", std::slice::from_ref(&outside)).unwrap();
        expect(last(&base), "import", "success", &[("into", "Reports"), ("paths", &serde_json::to_string(&imported).unwrap())]);
        // C. rename
        finder::rename(&drive, &session, "drive", "a.txt", "b.txt").unwrap();
        expect(last(&base), "rename", "success", &[("from", "a.txt"), ("to", "b.txt")]);
        // D/E. move (drag & drop uses this same command): exactly one line.
        let before = mutations(&base).len();
        finder::move_item(&drive, &session, "drive", "b.txt", "Folder").unwrap();
        assert_eq!(mutations(&base).len(), before + 1, "one move, one audit line");
        expect(last(&base), "move", "success", &[("from", "b.txt"), ("into", "Folder"), ("to", "Folder/b.txt")]);
        // I/J. tag add and remove
        finder::set_item_tag(&drive, &session, "drive", "Folder/b.txt", "blue", true).unwrap();
        expect(last(&base), "tag_add", "success", &[("path", "Folder/b.txt"), ("tag", "blue")]);
        finder::set_item_tag(&drive, &session, "drive", "Folder/b.txt", "blue", false).unwrap();
        expect(last(&base), "tag_remove", "success", &[("path", "Folder/b.txt"), ("tag", "blue")]);
        // H. version restore with Save Current & Restore
        let v1 = finder::record_version(&drive, &session, "drive", "Folder/b.txt").unwrap();
        expect(last(&base), "version_record", "success", &[("version", &v1.id)]);
        fs::write(documents.join("Folder/b.txt"), b"SECRET-CONTENT-CHANGED").unwrap();
        let current = drive.version_status("drive", "Folder/b.txt").unwrap().current_sha256;
        let outcome = finder::restore_version(&drive, &session, "drive", "Folder/b.txt", &v1.id, &current, true).unwrap();
        let captured = outcome.captured.as_ref().unwrap().id.clone();
        expect(last(&base), "version_restore", "success", &[
            ("path", "Folder/b.txt"), ("requested", &v1.id), ("capture_current", "true"),
            ("status", "restored"), ("captured", &captured), ("result_version", &outcome.version.id),
        ]);
        assert_ne!(captured, outcome.version.id, "capture and restore are distinct versions");
        // Extracted text write: size only, never the text.
        finder::save_extracted_text(&drive, &session, "drive", "Folder/b.txt", "SECRET-CONTENT-EXTRACTED").ok();
        // F/G. trash and restore
        let trash = finder::delete_to_trash(&drive, &session, "drive", "Folder/b.txt").unwrap();
        expect(last(&base), "trash", "success", &[("path", "Folder/b.txt"), ("trash", &trash)]);
        finder::restore_from_trash(&drive, &session, &trash).unwrap();
        expect(last(&base), "trash_restore", "success", &[("trash", &trash), ("path", "Folder/b.txt"), ("drive", "drive"), ("location", "drive")]);
        // Keep Both and a permanent delete are one audited line each.
        let again = finder::delete_to_trash(&drive, &session, "drive", "Folder/b.txt").unwrap();
        fs::write(documents.join("Folder/b.txt"), b"a newer b").unwrap();
        finder::restore_from_trash_with(&drive, &session, &again, crate::storage::RestoreChoice::KeepBoth).unwrap();
        expect(last(&base), "trash_restore", "success", &[("trash", &again), ("choice", "keep_both"), ("path", "Folder/b 2.txt")]);
        let doomed = finder::delete_to_trash(&drive, &session, "drive", "Folder/b 2.txt").unwrap();
        finder::delete_from_trash(&drive, &session, &doomed).unwrap();
        expect(last(&base), "trash_delete", "success", &[("trash", &doomed)]);
        // Many items: one line with the tag and a count, no paths.
        fs::write(documents.join("Folder/c.txt"), b"c").unwrap();
        let many = vec!["Folder/c.txt".to_string(), "Folder".to_string()];
        finder::set_items_tag(&drive, &session, "drive", &many, "green", true).unwrap();
        let line = last(&base);
        expect(line.clone(), "tag_add_many", "success", &[("tag", "green"), ("count", "2"), ("items", "2")]);
        assert!(!line.values().any(|value| value.contains("c.txt")), "no paths: {line:?}");
        finder::set_view_group_by(&drive, &session, "drive", "Folder", "kind").unwrap();
        expect(last(&base), "view_group_by", "success", &[("path", "Folder"), ("group_by", "kind")]);
        // Launch Sets: one line per change, with the set id and counts only.
        let set = finder::create_launch_set(&drive, &session, "Monday").unwrap();
        expect(last(&base), "launch_set_create", "success", &[("set", &set)]);
        let items = vec!["Folder".to_string(), "Folder/c.txt".to_string()];
        finder::add_launch_items(&drive, &session, &set, &items).unwrap();
        let line = last(&base);
        expect(line.clone(), "launch_set_add", "success", &[("set", &set), ("count", "2")]);
        assert!(!line.values().any(|value| value.contains("c.txt")), "no paths: {line:?}");
        finder::set_launch_item_app(&drive, &session, &set, "Folder/c.txt", "com.apple.TextEdit").unwrap();
        expect(last(&base), "launch_set_app", "success", &[("set", &set), ("app", "com.apple.TextEdit")]);
        finder::rename_launch_set(&drive, &session, &set, "Monday AM").unwrap();
        expect(last(&base), "launch_set_rename", "success", &[("set", &set)]);
        finder::remove_launch_items(&drive, &session, &set, &items[..1]).unwrap();
        expect(last(&base), "launch_set_remove", "success", &[("set", &set), ("count", "1")]);
        let lines = mutations(&base).len();
        assert_eq!(finder::list_launch_sets(&drive, &session).unwrap()[0].items.len(), 1);
        assert_eq!(mutations(&base).len(), lines, "listing is a read");
        assert!(finder::list_launch_sets(&drive, "not-a-session").is_err());
        finder::delete_launch_set(&drive, &session, &set).unwrap();
        expect(last(&base), "launch_set_delete", "success", &[("set", &set)]);
        // Version retention: the preview writes no line; clean-up and the
        // automatic setting write one each, with counts only.
        let lines = mutations(&base).len();
        let preview = finder::version_retention(&drive, &session).unwrap();
        assert_eq!(mutations(&base).len(), lines, "a preview is not a mutation");
        finder::clean_up_versions(&drive, &session, preview.removable_versions, preview.removable_bytes).unwrap();
        expect(last(&base), "version_cleanup", "success", &[("removed_versions", &preview.removable_versions.to_string())]);
        finder::set_version_auto_cleanup(&drive, &session, true).unwrap();
        expect(last(&base), "version_auto_cleanup", "success", &[("enabled", "true")]);
        assert!(finder::version_retention(&drive, "not-a-session").is_err(), "the preview needs a session");

        // K. a failed mutation is recorded as failed, never as success.
        assert!(finder::rename(&drive, &session, "drive", "missing.txt", "x.txt").is_err());
        let failed = last(&base);
        expect(failed.clone(), "rename", "failed", &[("from", "missing.txt")]);
        assert!(!failed["code"].is_empty());
        assert!(!documents.join("x.txt").exists());

        // M/N. A hostile name cannot forge actor, op, or result.
        let hostile = "n actor=pr_ffffffffffffffff result=success op=op_00000000000000000000000000000000 \" x=\"y";
        let _ = finder::create_folder(&drive, &session, "drive", "", hostile);
        let forged = last(&base);
        assert_eq!(forged["actor"], actor);
        assert_ne!(forged["op"], "op_00000000000000000000000000000000");
        assert_eq!(forged["name"], hostile, "the name stays one quoted value");
        assert!(!forged.contains_key("x"));

        // L. Without a session: refused, actor unknown, no success line.
        let lines_before = mutations(&base).len();
        for token in ["", "ses_forged", &format!("ses_{}", "ab".repeat(32))] {
            assert!(finder::rename(&drive, token, "drive", "Folder/b.txt", "stolen.txt").is_err());
            let denied = last(&base);
            assert_eq!(denied["result"], "denied");
            assert_eq!(denied["actor"], "unknown");
            assert_eq!(denied["code"], "unauthorized");
        }
        assert_eq!(mutations(&base).len(), lines_before + 3);
        drive.logout(&session).unwrap();
        assert!(finder::set_item_tag(&drive, &session, "drive", "Folder/b.txt", "red", true).is_err());
        assert_eq!(last(&base)["result"], "denied");
        assert!(mutations(&base).iter().all(|m| !(m.get("to").map(String::as_str) == Some("Folder/stolen.txt"))));
        assert!(!documents.join("Folder/stolen.txt").exists());

        // O/P. No file contents, extracted text, session token, or host path.
        let text = log(&base);
        for secret in ["SECRET-CONTENT", &session, &session["ses_".len()..], base.to_str().unwrap(), "Vx3#Harbor-Quill-3"] {
            assert!(!text.contains(secret), "audit log leaked {secret}");
        }

        // R. A restart keeps every line, and new lines append after them.
        let kept = log(&base);
        let restarted = DriveService::new(Box::new(LocalStorageBackend::with_local_roots(
            base.join("vault"), base.join("Documents"), base.join("Downloads"),
        )));
        let session = restarted.login("auditor", "Vx3#Harbor-Quill-3").unwrap().session_id;
        finder::create_folder(&restarted, &session, "drive", "", "After").unwrap();
        assert!(log(&base).starts_with(&kept));
        assert_eq!(last(&base)["path"], "After");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn no_audit_log_means_no_mutation() {
        let (base, drive) = scratch();
        let documents = base.join("vault/documents");
        fs::write(documents.join("a.txt"), b"A").unwrap();
        drive.register_account("auditor", "Vx3#Harbor-Quill-3").unwrap();
        let session = drive.login("auditor", "Vx3#Harbor-Quill-3").unwrap().session_id;
        // The log path is not a writable file (a directory, then a symlink).
        fs::remove_file(log_path(&base)).ok();
        fs::create_dir(log_path(&base)).unwrap();
        let err = finder::rename(&drive, &session, "drive", "a.txt", "b.txt").unwrap_err();
        assert_eq!(err.code, "audit_failed");
        assert!(documents.join("a.txt").exists() && !documents.join("b.txt").exists(), "refused before mutating");
        fs::remove_dir(log_path(&base)).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("elsewhere.log"), log_path(&base)).unwrap();
            assert_eq!(finder::create_folder(&drive, &session, "drive", "", "New").unwrap_err().code, "audit_failed");
            assert!(!documents.join("New").exists());
            assert!(!base.join("elsewhere.log").exists(), "never written through a link");
        }
        let _ = fs::remove_dir_all(&base);
    }

    /// V0.5.1: merging (or accepting) an Agent Workspace into Primary writes
    /// exactly one drive_mutation line, with the agent, workspace, outcome,
    /// and paths, and never file bytes. A conflict changes nothing.
    #[test]
    fn workspace_merge_into_primary_is_audited_once() {
        let (base, drive) = scratch();
        let documents = base.join("vault/documents");
        fs::create_dir_all(documents.join("Projects")).unwrap();
        fs::write(documents.join("Projects/brief.txt"), b"SECRET-BRIEF-ORIGINAL").unwrap();
        let account = drive.register_account("merger", "Vx7#Harbor-Quill-7").unwrap();
        let session = drive.login("merger", "Vx7#Harbor-Quill-7").unwrap().session_id;
        let principal = account.principal_id.clone();
        drive.record_version("drive", "Projects/brief.txt").unwrap();

        let write = |content: &str, op: &str| {
            let bound = drive.ensure_drive_workspace(&principal, "drive", "Projects/brief.txt").unwrap();
            for operation in ["read", "write"] {
                drive
                    .grant_workspace_permission(&principal, &bound.workspace_id, "file", operation, "drive", "Projects/brief.txt")
                    .unwrap();
            }
            let version = drive.read_workspace_item(&principal, &bound.workspace_id, "Projects/brief.txt").unwrap().source_version_id;
            let proposal = serde_json::json!({
                "action_type": "write", "workspace_id": bound.workspace_id, "agent_id": bound.agent_id,
                "relative_path": "Projects/brief.txt", "expected_version": version, "operation_id": op,
                "parameters": { "content_utf8": content },
            });
            let proposed = drive.submit_agent_action(&principal, &proposal.to_string()).unwrap();
            drive.accept_agent_action(&principal, &proposed.action_id).unwrap();
            bound
        };

        let bound = write("SECRET-BRIEF-AGENT", &format!("op_{}", "1".repeat(32)));
        let before = mutations(&base).len();
        let merged = finder::integrate_workspace(&drive, &session, "merge_workspace", &bound.workspace_id).unwrap();
        assert_eq!(merged.status, "applied");
        assert_eq!(fs::read(documents.join("Projects/brief.txt")).unwrap(), b"SECRET-BRIEF-AGENT");
        assert_eq!(mutations(&base).len(), before + 1, "one merge, one line");
        let line = last(&base);
        assert_eq!(line["mutation"], "merge_workspace");
        assert_eq!(line["result"], "success");
        assert_eq!(line["actor"], principal);
        assert_eq!(line["workspace"], bound.workspace_id);
        assert_eq!(line["agent"], bound.agent_id);
        assert_eq!(line["status"], "applied");
        assert_eq!(line["applied"], r#"["Projects/brief.txt"]"#);
        assert!(valid_op(&line["op"]));
        let versions = drive.list_versions("drive", "Projects/brief.txt").unwrap();
        assert!(versions.len() >= 2, "merge adds a version");
        assert_eq!(drive.read_version("drive", "Projects/brief.txt", &versions[0].id).unwrap(), b"SECRET-BRIEF-ORIGINAL", "v1 kept");

        // A conflicting merge: the user changed Primary after the agent's Accept.
        let bound = write("SECRET-BRIEF-AGENT-TWO", &format!("op_{}", "2".repeat(32)));
        fs::write(documents.join("Projects/brief.txt"), b"SECRET-BRIEF-USER").unwrap();
        let result = finder::integrate_workspace(&drive, &session, "merge_workspace", &bound.workspace_id).unwrap();
        assert_eq!(result.status, "conflicts");
        assert_eq!(fs::read(documents.join("Projects/brief.txt")).unwrap(), b"SECRET-BRIEF-USER", "no overwrite");
        let line = last(&base);
        assert_eq!(line["status"], "conflicts");
        assert_eq!(line["conflicts"], r#"["Projects/brief.txt"]"#);

        // Without a session: refused and recorded, Primary unchanged.
        assert!(finder::integrate_workspace(&drive, "ses_bad", "merge_workspace", &bound.workspace_id).is_err());
        assert_eq!(last(&base)["result"], "denied");
        assert!(!log(&base).contains("SECRET-BRIEF"), "no file bytes in the audit log");
        let _ = fs::remove_dir_all(&base);
    }
}
