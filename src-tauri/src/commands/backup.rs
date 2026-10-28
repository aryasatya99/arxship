// Settings → Backup (backup M5). The window never names a file: Rust opens
// the save and open dialogs and keeps the chosen paths here; the window gets
// file names, sizes, and progress events (`vault-backup-progress`) only.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

use super::finder;
use crate::drive::DriveService;
use crate::native_session;
use crate::storage::{
    read_backup_summary_with_key, verify_backup_with_key, BackupKey, BackupSummary, LocalStorageBackend, PreviousVault,
    Progress, ProgressEvent, RestoreSummary, StorageError, VerifiedBackup,
};

pub const PROGRESS_EVENT: &str = "vault-backup-progress";

/// Paths chosen in the native dialogs, and the running operation's Cancel.
#[derive(Default)]
pub struct BackupTargets {
    destination: Mutex<Option<PathBuf>>,
    source: Mutex<Option<PathBuf>>,
    /// Settings → Verify backup: its own slot, never Restore's `source`, so
    /// a file chosen to verify can never be restored by mistake.
    verify: Mutex<Option<PathBuf>>,
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}

#[derive(Serialize)]
pub struct BackupStatus {
    pub last_backup_utc: Option<String>,
    pub file_name: Option<String>,
    pub previous: Vec<PreviousVault>,
}

#[derive(Serialize)]
pub struct BackupTarget {
    pub file_name: String,
    /// The backup would sit on the vault's own disk.
    pub same_volume: bool,
}

#[tauri::command]
pub fn vault_backup_status() -> Result<BackupStatus, StorageError> {
    native_session::authorized(&native_session::ACTIVE, |token| {
        DriveService::local()?.principal_for_session(token)?;
        let vault = LocalStorageBackend::new()?;
        let state = vault.backup_state();
        Ok(BackupStatus {
            last_backup_utc: state.as_ref().map(|state| state.last_backup_utc.clone()),
            file_name: state.map(|state| state.file_name),
            previous: vault.previous_vaults(),
        })
    })
}

/// The save dialog, in the folder used last. Nothing is written yet.
#[tauri::command]
pub async fn choose_backup_destination(
    app: tauri::AppHandle,
    targets: tauri::State<'_, BackupTargets>,
) -> Result<Option<BackupTarget>, StorageError> {
    let token = native_session::ACTIVE.token()?;
    finder::authorize(&DriveService::local()?, &token, "backup", "drive", Vec::new())?;
    let mut dialog = app
        .dialog()
        .file()
        .set_file_name(format!("ARXSHIP-{}.arxbackup", chrono::Local::now().format("%Y-%m-%d")))
        .add_filter("ARXSHIP backup", &["arxbackup"]);
    if let Some(folder) = last_folder(&app).or_else(dirs::document_dir) {
        dialog = dialog.set_directory(folder);
    }
    let Some(picked) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let mut path = picked.into_path().map_err(|_| StorageError::invalid_path("Choose a file on this Mac"))?;
    if path.extension().and_then(|ext| ext.to_str()) != Some("arxbackup") {
        path.set_extension("arxbackup");
    }
    let file_name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_string();
    let vault = LocalStorageBackend::new()?;
    let same_volume = path.parent().is_some_and(|folder| vault.is_on_vault_volume(folder));
    *targets.destination.lock().unwrap() = Some(path);
    Ok(Some(BackupTarget { file_name, same_volume }))
}

#[tauri::command]
pub async fn start_vault_backup(
    app: tauri::AppHandle,
    targets: tauri::State<'_, BackupTargets>,
    password: String,
    use_phrase: Option<bool>,
) -> Result<BackupSummary, StorageError> {
    let token = native_session::ACTIVE.token()?;
    let destination = targets
        .destination
        .lock()
        .unwrap()
        .take()
        .ok_or_else(|| StorageError::invalid_path("Choose where to save the backup first"))?;
    let (cancel, running) = begin(&targets)?;
    let emitter = app.clone();
    let folder = destination.parent().map(Path::to_path_buf);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _running = Running(running);
        let report = move |event: ProgressEvent| {
            let _ = emitter.emit(PROGRESS_EVENT, &event);
        };
        let progress = Progress::new(&report, &cancel);
        let drive = DriveService::local()?;
        // L1-4: to the recovery phrase (its public recipient), or a password.
        let phrase = use_phrase.unwrap_or(false);
        let fields = vec![
            ("file", finder::quoted(&file_label(&destination))),
            ("key", if phrase { "phrase" } else { "password" }.to_string()),
        ];
        finder::audited_vault(&drive, &token, "backup", fields, || {
            let vault = LocalStorageBackend::new()?;
            let key = if phrase { BackupKey::phrase(&vault)? } else { BackupKey::Password(zeroize::Zeroizing::new(password)) };
            vault.create_backup_key_with(&destination, &key, &progress)
        })
    })
    .await
    .map_err(|_| StorageError::io("The backup did not finish"))?;
    if result.is_ok() {
        if let Some(folder) = folder {
            remember_folder(&app, &folder);
        }
        // B3: a backup also anchors the chain head that records it.
        super::anchor_after_backup();
    }
    result
}

#[tauri::command]
pub async fn choose_backup_file(
    app: tauri::AppHandle,
    targets: tauri::State<'_, BackupTargets>,
) -> Result<Option<String>, StorageError> {
    let token = native_session::ACTIVE.token()?;
    finder::authorize(&DriveService::local()?, &token, "restore", "drive", Vec::new())?;
    let mut dialog = app.dialog().file().add_filter("ARXSHIP backup", &["arxbackup"]);
    if let Some(folder) = last_folder(&app).or_else(dirs::document_dir) {
        dialog = dialog.set_directory(folder);
    }
    let Some(picked) = dialog.blocking_pick_file() else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|_| StorageError::invalid_path("Choose a file on this Mac"))?;
    let file_name = file_label(&path);
    *targets.source.lock().unwrap() = Some(path);
    Ok(Some(file_name))
}

/// Settings → Verify backup…, step 1: choose the file (read-only).
#[tauri::command]
pub async fn choose_verify_file(
    app: tauri::AppHandle,
    targets: tauri::State<'_, BackupTargets>,
) -> Result<Option<String>, StorageError> {
    let token = native_session::ACTIVE.token()?;
    finder::authorize(&DriveService::local()?, &token, "restore", "drive", Vec::new())?;
    let mut dialog = app.dialog().file().add_filter("ARXSHIP backup", &["arxbackup"]);
    if let Some(folder) = last_folder(&app).or_else(dirs::document_dir) {
        dialog = dialog.set_directory(folder);
    }
    let Some(picked) = dialog.blocking_pick_file() else {
        return Ok(None);
    };
    let path = picked.into_path().map_err(|_| StorageError::invalid_path("Choose a file on this Mac"))?;
    let file_name = file_label(&path);
    *targets.verify.lock().unwrap() = Some(path);
    Ok(Some(file_name))
}

/// Step 2: read the whole backup with the password and check every file
/// against its manifest. Nothing is unpacked or changed; the file stays
/// chosen, so a mistyped password can be tried again.
#[tauri::command]
pub async fn verify_backup_file(
    targets: tauri::State<'_, BackupTargets>,
    password: String,
    phrase: Option<String>,
    passphrase: Option<String>,
) -> Result<VerifiedBackup, StorageError> {
    let token = native_session::ACTIVE.token()?;
    finder::authorize(&DriveService::local()?, &token, "restore", "drive", Vec::new())?;
    let source = chosen_for_verify(&targets)?;
    tauri::async_runtime::spawn_blocking(move || verify_backup_with_key(&source, &opening_key(password, phrase, passphrase)?))
        .await
        .map_err(|_| StorageError::io("The backup could not be read"))?
}

/// L1-4: the key a backup is opened with: the typed recovery phrase (and
/// passphrase) when given, otherwise the password. Wiped after use.
fn opening_key(password: String, phrase: Option<String>, passphrase: Option<String>) -> Result<BackupKey, StorageError> {
    let password = zeroize::Zeroizing::new(password);
    let passphrase = zeroize::Zeroizing::new(passphrase.unwrap_or_default());
    match phrase.map(zeroize::Zeroizing::new) {
        Some(words) if !words.trim().is_empty() => BackupKey::typed_phrase(&words, &passphrase),
        _ => Ok(BackupKey::Password(password)),
    }
}

fn chosen_for_verify(targets: &BackupTargets) -> Result<PathBuf, StorageError> {
    targets.verify.lock().unwrap().clone().ok_or_else(|| StorageError::invalid_path("Choose a backup first"))
}

/// The Restore preview: the password opens the chosen backup; its date,
/// size, and app version. Nothing changes.
#[tauri::command]
pub async fn inspect_backup(
    targets: tauri::State<'_, BackupTargets>,
    password: String,
    phrase: Option<String>,
    passphrase: Option<String>,
) -> Result<VerifiedBackup, StorageError> {
    let token = native_session::ACTIVE.token()?;
    finder::authorize(&DriveService::local()?, &token, "restore", "drive", Vec::new())?;
    let source = targets.source.lock().unwrap().clone().ok_or_else(|| StorageError::invalid_path("Choose a backup first"))?;
    tauri::async_runtime::spawn_blocking(move || read_backup_summary_with_key(&source, &opening_key(password, phrase, passphrase)?))
        .await
        .map_err(|_| StorageError::io("The backup could not be read"))?
}

/// L1-4: "Export Backup Identity…": the folder is picked here (the window
/// never sees the path); the phrase must be this vault's. Audited, without
/// the location.
#[tauri::command]
pub async fn export_backup_identity(
    app: tauri::AppHandle,
    phrase: String,
    passphrase: String,
) -> Result<Option<String>, StorageError> {
    let phrase = zeroize::Zeroizing::new(phrase);
    let passphrase = zeroize::Zeroizing::new(passphrase);
    let token = native_session::ACTIVE.token()?;
    finder::authorize(&DriveService::local()?, &token, "backup_identity_export", "drive", Vec::new())?;
    let mut dialog = app.dialog().file().set_title("Save the backup identity to…");
    if let Some(folder) = dirs::document_dir() {
        dialog = dialog.set_directory(folder);
    }
    let Some(picked) = dialog.blocking_pick_folder() else {
        return Ok(None);
    };
    let destination = picked.into_path().map_err(|_| StorageError::invalid_path("Choose a folder on this Mac"))?;
    tauri::async_runtime::spawn_blocking(move || {
        let drive = DriveService::local()?;
        finder::audited_vault(&drive, &token, "backup_identity_export", Vec::new(), || {
            LocalStorageBackend::new()?.export_backup_identity(&destination, &phrase, &passphrase)
        })
    })
    .await
    .map_err(|_| StorageError::io("The identity could not be saved"))?
    .map(|path| path.file_name().map(|name| name.to_string_lossy().to_string()))
}

/// Replace the vault with the chosen backup. On success this window is
/// signed out: the restored vault has no sessions.
#[tauri::command]
pub async fn start_vault_restore(
    app: tauri::AppHandle,
    targets: tauri::State<'_, BackupTargets>,
    password: String,
    phrase: Option<String>,
    passphrase: Option<String>,
) -> Result<RestoreSummary, StorageError> {
    let token = native_session::ACTIVE.token()?;
    let source = targets.source.lock().unwrap().take().ok_or_else(|| StorageError::invalid_path("Choose a backup first"))?;
    let (cancel, running) = begin(&targets)?;
    let session = token.to_string();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _running = Running(running);
        let report = move |event: ProgressEvent| {
            let _ = app.emit(PROGRESS_EVENT, &event);
        };
        let progress = Progress::new(&report, &cancel);
        let drive = DriveService::local()?;
        finder::audited_vault(&drive, &session, "restore", vec![("file", finder::quoted(&file_label(&source)))], || {
            let typed = phrase.clone().filter(|words| !words.trim().is_empty()).map(zeroize::Zeroizing::new);
            let pass = zeroize::Zeroizing::new(passphrase.clone().unwrap_or_default());
            let restored = LocalStorageBackend::new()?.restore_backup_key_with(&source, &opening_key(password, phrase, passphrase)?, &progress)?;
            // L1-6: restored with the phrase: this Mac gets its keys back
            // (data keys, and the chain signs with the phrase's key again).
            if let Some(words) = typed {
                let vault = LocalStorageBackend::new()?;
                if vault.keyring()?.is_some() {
                    vault.install_keys_from_phrase(&words, &pass)?;
                }
            }
            Ok(restored)
        })
    })
    .await
    .map_err(|_| StorageError::io("The restore did not finish"))?;
    if result.is_ok() {
        // The old session belongs to the old vault: forget it here too.
        native_session::end_after_refusal(&native_session::ACTIVE, &token);
    }
    result
}

/// Ask the running backup or restore to stop. A restore that has started
/// replacing the vault finishes regardless.
#[tauri::command]
pub fn cancel_vault_operation(targets: tauri::State<'_, BackupTargets>) {
    targets.cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub fn delete_previous_vault(name: String) -> Result<(), StorageError> {
    native_session::authorized(&native_session::ACTIVE, |token| {
        let drive = DriveService::local()?;
        finder::audited_vault(&drive, token, "delete_old_vault", vec![("name", finder::quoted(&name))], || {
            LocalStorageBackend::new()?.delete_previous_vault(&name)
        })
    })
}

/// One operation at a time; a fresh Cancel flag for it.
fn begin(targets: &BackupTargets) -> Result<(Arc<AtomicBool>, Arc<AtomicBool>), StorageError> {
    if targets.running.swap(true, Ordering::SeqCst) {
        return Err(StorageError::new("busy", "A backup or restore is already running."));
    }
    targets.cancel.store(false, Ordering::SeqCst);
    Ok((targets.cancel.clone(), targets.running.clone()))
}

struct Running(Arc<AtomicBool>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn file_label(path: &Path) -> String {
    path.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_string()
}

/// The folder of the last backup, per Mac (app config, not the vault).
fn prefs_file(app: &tauri::AppHandle) -> Option<PathBuf> {
    Some(app.path().app_config_dir().ok()?.join("backup-prefs.json"))
}

fn last_folder(app: &tauri::AppHandle) -> Option<PathBuf> {
    let prefs: serde_json::Value = serde_json::from_slice(&std::fs::read(prefs_file(app)?).ok()?).ok()?;
    let folder = PathBuf::from(prefs["last_folder"].as_str()?);
    folder.is_dir().then_some(folder)
}

fn remember_folder(app: &tauri::AppHandle, folder: &Path) {
    let Some(file) = prefs_file(app) else { return };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(file, serde_json::json!({ "last_folder": folder }).to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_and_restore_never_share_a_chosen_file() {
        let targets = BackupTargets::default();
        *targets.source.lock().unwrap() = Some(PathBuf::from("/tmp/chosen-for-restore.arxbackup"));
        let refused = chosen_for_verify(&targets).unwrap_err();
        assert_eq!(refused.message, "Choose a backup first", "Verify must not pick up Restore's file");

        *targets.verify.lock().unwrap() = Some(PathBuf::from("/tmp/chosen-to-verify.arxbackup"));
        assert_eq!(chosen_for_verify(&targets).unwrap(), PathBuf::from("/tmp/chosen-to-verify.arxbackup"));
        assert_eq!(
            targets.source.lock().unwrap().as_deref(),
            Some(Path::new("/tmp/chosen-for-restore.arxbackup")),
            "choosing a file to verify leaves Restore's choice alone"
        );
        // Verifying keeps the file chosen (a mistyped password can be retried).
        assert!(chosen_for_verify(&targets).is_ok());
    }

    #[test]
    fn the_verify_commands_only_read() {
        let source = include_str!("backup.rs");
        let body = |name: &str| {
            let start = source.find(&format!("pub async fn {name}(")).unwrap();
            let end = source[start..].find("\n}\n").unwrap();
            &source[start..start + end]
        };
        for name in ["choose_verify_file", "verify_backup_file"] {
            let code = body(name);
            for forbidden in ["restore_backup", "start_vault_restore", "create_backup", "targets.source", "remove", "rename"] {
                assert!(!code.contains(forbidden), "{name} uses {forbidden}");
            }
        }
        // L1-6: a restore with the phrase gives this Mac its keys again.
        let restore = body("start_vault_restore");
        assert!(restore.contains("install_keys_from_phrase"), "a phrase restore installs the keys");
        assert!(body("verify_backup_file").contains("verify_backup_with_key(&source, &opening_key(password, phrase, passphrase)?)"));
    }
}
