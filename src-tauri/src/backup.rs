//! Vault backup and restore (V0.7 backup M1–M4): one age-encrypted
//! (passphrase/scrypt) tar of the vault, `.arxbackup`, mode 0600.
//! `age -d backup.arxbackup | tar x` opens it without ARXSHIP.
//!
//! Backup: every vault file lock is taken (the same flocks writers use,
//! with the same 2 s wait), the vault is cloned with APFS `clonefile` into a
//! private folder beside it (same volume), and the locks are released. On
//! macOS a vault that cannot be cloned is not backed up. Elsewhere (and in
//! tests) a plain copy is taken under the locks instead. Checks, hashing,
//! tar, and encryption run on the clone, outside the locks. A vault with an
//! unfinished merge journal or an in-flight agent action is refused. A link
//! that points outside the vault (a Python `.venv`, `node_modules`) is left
//! out of the archive and only counted (`skipped_outside_links`, no paths);
//! links inside the vault are kept.
//!
//! Left out, per device or rebuilt: sessions, attempts, revocation markers,
//! lock files, the merge journal. Keychain entries are never read.
//!
//! The archive is `manifest.json` (format, app version, UTC time, embedding
//! model, and every entry with size and SHA-256), then `vault/…`. Only
//! entries the manifest lists, of kind folder, file, or link, are accepted;
//! every parent must be a folder listed before it, so nothing is ever
//! written through a link.
//!
//! Restore: full verify, free-space check, unpack into a private folder
//! beside the vault, compare it with the manifest again, then, under the
//! vault locks and a journal, rename the vault to
//! `<vault>.before-restore-<UTC>` (never deleted) and the unpacked folder to
//! the vault, and forget this vault's Keychain session. Anything failing
//! before the swap leaves the vault untouched. A restore cut off during the
//! swap is finished or undone at the next `initialize`, from the journal.

use super::{LocalStorageBackend, StorageError};
use age::secrecy::SecretString;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const BACKUP_FORMAT: &str = "arxship-vault-backup";
pub const BACKUP_FORMAT_VERSION: u32 = 1;
pub const BACKUP_EXTENSION: &str = "arxbackup";
/// The backend's embedding model (backend/app/services/embedding_service.py,
/// EMBEDDING_MODEL). A restore re-indexes with it.
pub const EMBEDDING_MODEL: &str = "nomic-embed-text";

const MANIFEST_NAME: &str = "manifest.json";
const VAULT_PREFIX: &str = "vault";
const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;
/// Every vault lock (see `vault_lock_file`), outermost first.
const VAULT_LOCKS: [&str; 6] = ["merge-journal", "agent", "workspace-content", "fork", "primary", "identity"];
/// Vault-relative paths that never enter a backup.
const EXCLUDED: [&str; 7] = [
    "metadata/identity/sessions",
    "metadata/identity/attempts",
    "metadata/identity/recovery-attempts",
    "metadata/identity/revocations",
    "metadata/locks",
    "metadata/merge-journal",
    // When this vault was last backed up; per vault, and restore writes it.
    BACKUP_STATE,
];
const BACKUP_STATE: &str = "metadata/backup-state.json";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ManifestEntry {
    Dir { path: String },
    File { path: String, size: u64, sha256: String },
    Symlink { path: String, target: String },
}

impl ManifestEntry {
    fn path(&self) -> &str {
        match self {
            Self::Dir { path } | Self::File { path, .. } | Self::Symlink { path, .. } => path,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupManifest {
    pub format: String,
    pub format_version: u32,
    pub app_version: String,
    pub created_utc: String,
    pub embedding_model: String,
    /// Links out of the vault left out of this backup. Absent (0) in
    /// archives made before it was counted; still format version 1.
    #[serde(default)]
    pub skipped_outside_links: u64,
    pub entries: Vec<ManifestEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupSummary {
    pub files: usize,
    pub bytes: u64,
    /// Waiting for writers to release the vault locks.
    pub lock_wait_us: u128,
    /// Holding every vault lock (writers wait this long at most).
    pub lock_held_us: u128,
    /// "apfs_clone", or "copy" off macOS.
    pub snapshot: &'static str,
    /// Links pointing outside the vault, left out (the window warns).
    pub skipped_outside_links: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct VerifiedBackup {
    pub format_version: u32,
    pub app_version: String,
    pub created_utc: String,
    pub embedding_model: String,
    pub files: usize,
    pub bytes: u64,
    pub skipped_outside_links: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RestoreSummary {
    pub files: usize,
    pub bytes: u64,
    /// The folder the old vault was renamed to, beside the vault; none when
    /// there was no vault (a new Mac).
    pub previous: Option<String>,
}

/// When this vault was last backed up (`metadata/backup-state.json`): the
/// UTC time and the file name only. Never in an archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupState {
    pub last_backup_utc: String,
    pub file_name: String,
}

/// An old vault kept beside this one by a restore.
#[derive(Debug, Clone, Serialize)]
pub struct PreviousVault {
    pub name: String,
    pub created_utc: Option<String>,
    pub bytes: u64,
}

/// One progress step for the window, in stage order. Backup: `snapshot`,
/// `writing`. Restore: `verifying`, `extracting`, `checking`, `replacing`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProgressEvent {
    pub operation: &'static str,
    pub stage: &'static str,
    pub done: u64,
    pub total: u64,
    /// False from the moment a restore starts replacing the vault.
    pub can_cancel: bool,
}

/// Progress reports and the Cancel flag. Cancel is honoured at every step
/// of a backup, and of a restore until it starts replacing the vault.
pub struct Progress<'a> {
    report: &'a dyn Fn(ProgressEvent),
    cancel: &'a AtomicBool,
    last: Cell<Option<(&'static str, Instant)>>,
}

impl<'a> Progress<'a> {
    pub fn new(report: &'a dyn Fn(ProgressEvent), cancel: &'a AtomicBool) -> Self {
        Self { report, cancel, last: Cell::new(None) }
    }

    fn stage(&self, operation: &'static str, stage: &'static str, done: u64, total: u64) {
        self.last.set(Some((stage, Instant::now())));
        (self.report)(ProgressEvent { operation, stage, done, total, can_cancel: stage != "replacing" });
    }

    /// At most about ten reports a second, plus the first and last of a stage.
    fn bytes(&self, operation: &'static str, stage: &'static str, done: u64, total: u64) {
        let due = match self.last.get() {
            Some((last, at)) => last != stage || done >= total || at.elapsed().as_millis() >= 100,
            None => true,
        };
        if due {
            self.stage(operation, stage, done, total);
        }
    }

    fn check(&self) -> Result<(), StorageError> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(StorageError::new("cancelled", "Cancelled. Nothing was changed."));
        }
        Ok(())
    }
}

/// How a backup is encrypted, or opened (L1-4). Age gives every backup its
/// own random file key; this is what that key is wrapped to.
pub enum BackupKey {
    /// A password (scrypt), as before the recovery phrase.
    Password(zeroize::Zeroizing<String>),
    /// A new backup to the recovery phrase: the public recipient from the
    /// keyring (nothing secret is needed to make a backup).
    Recipient(age::x25519::Recipient),
    /// Opening a phrase backup: the identity from the typed phrase.
    Identity(age::x25519::Identity),
}

impl std::fmt::Debug for BackupKey {
    /// The kind only: never a password or a key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            BackupKey::Password(_) => "BackupKey::Password",
            BackupKey::Recipient(_) => "BackupKey::Recipient",
            BackupKey::Identity(_) => "BackupKey::Identity",
        })
    }
}

impl BackupKey {
    /// This vault's recovery phrase recipient.
    pub fn phrase(vault: &LocalStorageBackend) -> Result<Self, StorageError> {
        let keyring = vault
            .keyring()?
            .ok_or_else(|| StorageError::invalid_name("Create a recovery phrase first (Settings → Recovery Phrase), or use a password."))?;
        keyring
            .backup_recipient
            .parse::<age::x25519::Recipient>()
            .map(BackupKey::Recipient)
            .map_err(|_| StorageError::io("The recovery keyring is damaged"))
    }

    /// The identity of a typed phrase (+ passphrase).
    pub fn typed_phrase(words: &str, passphrase: &str) -> Result<Self, StorageError> {
        let phrase = crate::seed::Phrase::parse(words).map_err(|error| StorageError::invalid_name(&error.0))?;
        let root = crate::seed::Root::derive(&phrase, passphrase).map_err(|error| StorageError::io(&error.0))?;
        root.backup_identity().map(BackupKey::Identity).map_err(|error| StorageError::io(&error.0))
    }
}

/// The backup password: the account password policy, and never a recovery key.
pub fn check_backup_password(password: &str) -> Result<(), StorageError> {
    crate::password_policy::check(password, "")?;
    if LocalStorageBackend::canonical_recovery_key(password).is_some() {
        return Err(StorageError::new(
            "weak_password",
            "Choose a backup password that is not a recovery key.",
        ));
    }
    Ok(())
}

fn snapshot_unavailable() -> StorageError {
    StorageError::new(
        "snapshot_unavailable",
        "ARXSHIP could not take an instant APFS snapshot of the vault, so nothing was backed up. \
         The vault must be on the Mac's APFS disk.",
    )
}

impl LocalStorageBackend {
    /// Write an encrypted backup of this vault to `destination` (a new
    /// `.arxbackup` file outside the vault).
    /// Without progress or Cancel (tests).
    #[cfg(test)]
    pub fn create_backup(&self, destination: &Path, password: &str) -> Result<BackupSummary, StorageError> {
        let cancel = AtomicBool::new(false);
        self.create_backup_with(destination, password, &Progress::new(&|_| {}, &cancel))
    }

    pub fn create_backup_with(&self, destination: &Path, password: &str, progress: &Progress) -> Result<BackupSummary, StorageError> {
        self.create_backup_key_with(destination, &BackupKey::Password(zeroize::Zeroizing::new(password.to_string())), progress)
    }

    pub fn create_backup_to(&self, destination: &Path, key: &BackupKey) -> Result<BackupSummary, StorageError> {
        let cancel = AtomicBool::new(false);
        self.create_backup_key_with(destination, key, &Progress::new(&|_| {}, &cancel))
    }

    pub fn create_backup_key_with(&self, destination: &Path, key: &BackupKey, progress: &Progress) -> Result<BackupSummary, StorageError> {
        match key {
            BackupKey::Password(password) => check_backup_password(password)?,
            BackupKey::Recipient(_) => {}
            BackupKey::Identity(_) => return Err(StorageError::invalid_name("A backup is made to a recipient, not an identity")),
        }
        let vault = self.vault_root()?;
        let destination = new_destination(destination, &vault)?;
        let place = Place::of(&vault)?;
        let staging = Staging::create(&place, "backup")?;
        if !same_volume(&vault, &staging.path) {
            return Err(snapshot_unavailable());
        }
        let snapshot_root = staging.path.join(VAULT_PREFIX);

        progress.check()?;
        progress.stage("backup", "snapshot", 0, 0);
        let (lock_wait_us, lock_held_us, snapshot) = self.snapshot_into(&vault, &snapshot_root)?;
        refuse_unfinished_recovery(&snapshot_root)?;
        for excluded in EXCLUDED {
            remove_if_present(&snapshot_root.join(excluded))?;
        }

        let (entries, skipped_outside_links) = backup_entries(&snapshot_root)?;
        let manifest = BackupManifest {
            format: BACKUP_FORMAT.to_string(),
            format_version: BACKUP_FORMAT_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            created_utc: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            embedding_model: EMBEDDING_MODEL.to_string(),
            skipped_outside_links,
            entries,
        };
        let (files, bytes) = totals(&manifest.entries);
        if let Err(err) = write_archive_with(&destination, key, &snapshot_root, &manifest, progress) {
            let _ = fs::remove_file(&destination);
            return Err(err);
        }
        let file_name = destination.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_string();
        write_backup_state(&vault, &BackupState { last_backup_utc: manifest.created_utc.clone(), file_name });
        Ok(BackupSummary { files, bytes, lock_wait_us, lock_held_us, snapshot, skipped_outside_links })
    }

    /// "Export age identity…": the phrase's backup identity as an age key
    /// file, so a phrase backup opens with the age CLI alone
    /// (`age -d -i <file> backup.arxbackup | tar x`). Only for this vault's
    /// phrase (checked against the keyring's verifier), never into the
    /// vault, never over an existing file, readable by its owner only.
    pub fn export_backup_identity(&self, destination: &Path, words: &str, passphrase: &str) -> Result<PathBuf, StorageError> {
        use age::secrecy::ExposeSecret;
        let keyring = self.keyring()?.ok_or_else(|| StorageError::invalid_name("This vault has no recovery phrase yet."))?;
        let phrase = crate::seed::Phrase::parse(words).map_err(|error| StorageError::invalid_name(&error.0))?;
        let root = crate::seed::Root::derive(&phrase, passphrase).map_err(|error| StorageError::io(&error.0))?;
        if root.verifier() != keyring.verifier {
            return Err(StorageError::invalid_name("That is not the recovery phrase of this vault."));
        }
        let destination = destination.canonicalize().map_err(|_| StorageError::invalid_path("Choose an existing folder"))?;
        let vault = self.vault_root()?.canonicalize().map_err(|_| StorageError::io("The vault cannot be read"))?;
        if destination.starts_with(&vault) {
            return Err(StorageError::invalid_path("Save the identity outside the vault"));
        }
        let identity = root.backup_identity().map_err(|error| StorageError::io(&error.0))?;
        let path = destination.join("arxship-backup-identity.txt");
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&path).map_err(|err| match err.kind() {
            io::ErrorKind::AlreadyExists => StorageError::already_exists("An identity file is already there"),
            _ => StorageError::io("The identity could not be saved"),
        })?;
        let secret = identity.to_string();
        let text = zeroize::Zeroizing::new(format!(
            "# ARXSHIP backup identity (age X25519). It opens this vault's recovery-phrase backups:\n\
             #   age -d -i arxship-backup-identity.txt backup.arxbackup | tar x\n\
             # Keep it like the phrase itself. Public key: {}\n{}\n",
            identity.to_public(),
            secret.expose_secret()
        ));
        file.write_all(text.as_bytes()).and_then(|_| file.sync_all()).map_err(|_| StorageError::io("The identity could not be saved"))?;
        Ok(path)
    }

    /// Hold every vault lock only for the clone (or, off macOS, the copy).
    fn snapshot_into(&self, vault: &Path, staging: &Path) -> Result<(u128, u128, &'static str), StorageError> {
        let waiting = Instant::now();
        let locks = self.vault_locks()?;
        let waited = waiting.elapsed().as_micros();
        let held = Instant::now();
        let snapshot = if plain_copy() {
            copy_tree(vault, staging)?;
            "copy"
        } else if clone_tree(vault, staging) {
            "apfs_clone"
        } else {
            return Err(snapshot_unavailable());
        };
        drop(locks);
        Ok((waited, held.elapsed().as_micros(), snapshot))
    }

    fn vault_locks(&self) -> Result<Vec<super::VaultFileLock>, StorageError> {
        VAULT_LOCKS.iter().map(|name| self.acquire_vault_lock(name)).collect()
    }

    /// Replace this vault with the backup's. The old vault is kept beside it
    /// as `<vault>.before-restore-<UTC>`; the Keychain session is forgotten.
    /// Without progress or Cancel (tests).
    #[cfg(test)]
    pub fn restore_backup(&self, archive: &Path, password: &str) -> Result<RestoreSummary, StorageError> {
        let cancel = AtomicBool::new(false);
        self.restore_backup_with(archive, password, &Progress::new(&|_| {}, &cancel))
    }

    pub fn restore_backup_with(&self, archive: &Path, password: &str, progress: &Progress) -> Result<RestoreSummary, StorageError> {
        self.restore_backup_key_with(archive, &BackupKey::Password(zeroize::Zeroizing::new(password.to_string())), progress)
    }

    pub fn restore_backup_to(&self, archive: &Path, key: &BackupKey) -> Result<RestoreSummary, StorageError> {
        let cancel = AtomicBool::new(false);
        self.restore_backup_key_with(archive, key, &Progress::new(&|_| {}, &cancel))
    }

    pub fn restore_backup_key_with(&self, archive: &Path, key: &BackupKey, progress: &Progress) -> Result<RestoreSummary, StorageError> {
        progress.stage("restore", "verifying", 0, 0);
        let verified = read_archive_with(archive, key, None, progress, "verifying")?;
        let place = Place::of(&self.vault_root)?;
        let vault = place.vault();
        if fs::symlink_metadata(&vault).is_ok() {
            refuse_unfinished_recovery(&vault)?;
        }
        if fs::symlink_metadata(place.journal()).is_ok() {
            return Err(StorageError::new(
                "recovery_required",
                "An earlier restore was interrupted. Open ARXSHIP again to finish it, then restore.",
            ));
        }
        check_free_space(&place.parent, verified.bytes)?;
        progress.check()?;

        let mut staging = Staging::create(&place, "restore")?;
        read_archive_with(archive, key, Some(&staging.path), progress, "extracting")?;
        // Every file was handed to the disk; one full sync makes them durable
        // before the swap can make them the vault.
        File::open(&staging.path)
            .and_then(|folder| folder.sync_all())
            .map_err(|_| StorageError::io("Failed to save the unpacked vault"))?;
        crash_point(&mut staging, "after_extract")?;
        // The last moment Cancel is honoured.
        progress.check()?;

        let previous = match fs::symlink_metadata(&vault) {
            Ok(_) => Some(place.previous_name()),
            Err(_) => None,
        };
        let locks = match previous {
            Some(_) => self.vault_locks()?,
            None => Vec::new(),
        };
        // Checked again under the locks: nothing may start meanwhile.
        if previous.is_some() {
            refuse_unfinished_recovery(&vault)?;
        }
        progress.stage("restore", "replacing", 0, 0);
        let journal = RestoreJournal { staging: staging.name.clone(), previous: previous.clone() };
        write_journal(&place, &journal)?;
        crash_point(&mut staging, "after_journal")?;

        let swap_failed = |_| StorageError::io("Failed to replace the vault");
        if let Some(previous) = &previous {
            if let Err(err) = fs::rename(&vault, place.parent.join(previous)) {
                let _ = fs::remove_file(place.journal());
                return Err(swap_failed(err));
            }
        }
        crash_point(&mut staging, "between_renames")?;
        if let Err(err) = fs::rename(&staging.path, &vault) {
            // Put the old vault back; the journal goes only once it is back.
            if let Some(previous) = &previous {
                if fs::rename(place.parent.join(previous), &vault).is_ok() {
                    let _ = fs::remove_file(place.journal());
                }
            }
            return Err(swap_failed(err));
        }
        staging.keep();
        sync_dir(&place.parent);
        drop(locks);
        crash_point(&mut staging, "after_swap")?;

        self.clear_vault_keychain();
        fs::remove_file(place.journal()).map_err(|_| StorageError::io("Failed to finish the restore"))?;
        sync_dir(&place.parent);
        // The restored vault is exactly that backup.
        let file_name = archive.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_string();
        write_backup_state(&vault, &BackupState { last_backup_utc: verified.created_utc.clone(), file_name });
        Ok(RestoreSummary { files: verified.files, bytes: verified.bytes, previous })
    }

    /// Whether `folder` is on the vault's disk: a backup there does not
    /// survive losing this Mac (Settings warns).
    pub fn is_on_vault_volume(&self, folder: &Path) -> bool {
        self.vault_root().map(|vault| same_volume(&vault, folder)).unwrap_or(false)
    }

    /// When this vault was last backed up, if ever.
    pub fn backup_state(&self) -> Option<BackupState> {
        let vault = self.vault_root().ok()?;
        serde_json::from_slice(&fs::read(vault.join(BACKUP_STATE)).ok()?).ok()
    }

    /// Old vaults kept beside this one by restores, newest first.
    pub fn previous_vaults(&self) -> Vec<PreviousVault> {
        let Ok(place) = Place::of(&self.vault_root) else {
            return Vec::new();
        };
        let mut found: Vec<PreviousVault> = fs::read_dir(&place.parent)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_string();
                let is_dir = fs::symlink_metadata(entry.path()).ok()?.is_dir();
                (place.is_previous_name(&name) && is_dir).then(|| PreviousVault {
                    created_utc: previous_time(&name, &place.name),
                    bytes: tree_bytes(&entry.path()),
                    name,
                })
            })
            .collect();
        found.sort_by(|a, b| b.name.cmp(&a.name));
        found
    }

    /// Permanently delete one old vault kept by a restore.
    pub fn delete_previous_vault(&self, name: &str) -> Result<(), StorageError> {
        let place = Place::of(&self.vault_root)?;
        let path = place.parent.join(name);
        let is_dir = fs::symlink_metadata(&path).map(|meta| meta.is_dir()).unwrap_or(false);
        if !place.is_previous_name(name) || !is_dir {
            return Err(StorageError::not_found("That old vault does not exist"));
        }
        fs::remove_dir_all(&path).map_err(|_| StorageError::io("Failed to delete the old vault"))
    }

    /// At startup: finish or undo a restore cut off during the swap, so the
    /// vault is always one whole vault, and remove unpacked or snapshot
    /// folders left by a process that ended mid-way.
    pub(super) fn recover_interrupted_restore(&self) -> Result<Option<&'static str>, StorageError> {
        let Ok(place) = Place::of(&self.vault_root) else {
            return Ok(None);
        };
        let mut outcome = None;
        if fs::symlink_metadata(place.journal()).is_ok() {
            let unreadable = || StorageError::new(
                "restore_recovery_failed",
                "A restore was interrupted and its record cannot be read. Nothing was changed.",
            );
            let journal: RestoreJournal = fs::read(place.journal())
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .ok_or_else(unreadable)?;
            if !place.is_staging_name(&journal.staging, "restore")
                || journal.previous.as_deref().is_some_and(|name| !place.is_previous_name(name))
            {
                return Err(unreadable());
            }
            let vault = place.vault();
            let staging = place.parent.join(&journal.staging);
            let previous = journal.previous.as_ref().map(|name| place.parent.join(name));
            let exists = |path: &Path| fs::symlink_metadata(path).is_ok();
            let failed = |_| StorageError::new("restore_recovery_failed", "Could not finish an interrupted restore.");
            outcome = Some(match (exists(&vault), exists(&staging)) {
                // Cut off before the first rename: the vault is the old one.
                (true, true) => {
                    fs::remove_dir_all(&staging).map_err(failed)?;
                    "rolled_back"
                }
                // Between the renames: the unpacked vault was complete and checked.
                (false, true) => {
                    fs::rename(&staging, &vault).map_err(failed)?;
                    "completed"
                }
                (true, false) => "completed",
                (false, false) => match previous.filter(|previous| exists(previous)) {
                    Some(previous) => {
                        fs::rename(previous, &vault).map_err(failed)?;
                        "rolled_back"
                    }
                    None => return Err(unreadable()),
                },
            });
            sync_dir(&place.parent);
            if outcome == Some("completed") {
                self.clear_vault_keychain();
            }
            fs::remove_file(place.journal()).map_err(failed)?;
            sync_dir(&place.parent);
        }
        for entry in fs::read_dir(&place.parent).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let leftover = place.is_staging_name(name, "restore") || place.is_staging_name(name, "backup");
            if leftover && entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        Ok(outcome)
    }
}

/// Check an archive: password, every chunk's authentication, the manifest,
/// and every entry's kind, size, and hash. Nothing is written. Settings →
/// Verify backup… (commands/backup.rs) uses it as is.
pub fn verify_backup(path: &Path, password: &str) -> Result<VerifiedBackup, StorageError> {
    verify_backup_with_key(path, &BackupKey::Password(zeroize::Zeroizing::new(password.to_string())))
}

pub fn verify_backup_with_key(path: &Path, key: &BackupKey) -> Result<VerifiedBackup, StorageError> {
    read_archive(path, key, None)
}

fn corrupt() -> StorageError {
    StorageError::new("backup_corrupt", "The backup is damaged, incomplete, or not safe to open.")
}

fn new_destination(destination: &Path, vault: &Path) -> Result<PathBuf, StorageError> {
    if destination.extension().and_then(|ext| ext.to_str()) != Some(BACKUP_EXTENSION) {
        return Err(StorageError::invalid_path("A backup file ends in .arxbackup"));
    }
    let parent = destination.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let parent = fs::canonicalize(parent).map_err(|_| StorageError::not_found("The backup folder does not exist"))?;
    if parent.starts_with(vault) {
        return Err(StorageError::invalid_path("A backup cannot be saved inside the vault"));
    }
    let name = destination.file_name().ok_or_else(|| StorageError::invalid_path("A backup needs a file name"))?;
    let destination = parent.join(name);
    if fs::symlink_metadata(&destination).is_ok() {
        return Err(StorageError::already_exists("A file with that name already exists"));
    }
    Ok(destination)
}

/// Where a vault lives: its folder's parent and its name. Snapshot, unpack,
/// journal, and old-vault folders sit beside it, on the same volume.
struct Place {
    parent: PathBuf,
    name: String,
}

impl Place {
    fn of(vault: &Path) -> Result<Self, StorageError> {
        let invalid = || StorageError::invalid_path("The vault location is invalid");
        let name = vault.file_name().and_then(|name| name.to_str()).ok_or_else(invalid)?.to_string();
        let parent = vault.parent().filter(|parent| !parent.as_os_str().is_empty()).ok_or_else(invalid)?;
        let parent = fs::canonicalize(parent).map_err(|_| StorageError::not_found("The vault's folder does not exist"))?;
        Ok(Self { parent, name })
    }

    fn vault(&self) -> PathBuf {
        self.parent.join(&self.name)
    }

    fn journal(&self) -> PathBuf {
        self.parent.join(format!(".{}.restore-journal.json", self.name))
    }

    fn is_staging_name(&self, name: &str, kind: &str) -> bool {
        let prefix = format!(".{}.{kind}-", self.name);
        name.starts_with(&prefix) && name != format!(".{}.restore-journal.json", self.name) && !name.contains('/')
    }

    fn is_previous_name(&self, name: &str) -> bool {
        name.starts_with(&format!("{}.before-restore-", self.name)) && !name.contains('/')
    }

    fn previous_name(&self) -> String {
        let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
        let base = format!("{}.before-restore-{stamp}", self.name);
        let mut name = base.clone();
        let mut n = 1;
        while fs::symlink_metadata(self.parent.join(&name)).is_ok() {
            n += 1;
            name = format!("{base}-{n}");
        }
        name
    }
}

/// A private (0700) folder beside the vault, removed when dropped unless kept.
struct Staging {
    path: PathBuf,
    name: String,
    keep: bool,
}

impl Staging {
    fn create(place: &Place, kind: &str) -> Result<Self, StorageError> {
        let unique = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let name = format!(".{}.{kind}-{}-{unique}", place.name, std::process::id());
        let path = place.parent.join(&name);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&path).map_err(|_| StorageError::io("Failed to prepare a private working folder"))?;
        Ok(Self { path, name, keep: false })
    }

    fn keep(&mut self) {
        self.keep = true;
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct RestoreJournal {
    /// Names only, beside the vault.
    staging: String,
    previous: Option<String>,
}

fn write_journal(place: &Place, journal: &RestoreJournal) -> Result<(), StorageError> {
    let failed = |_| StorageError::io("Failed to record the restore");
    let temporary = place.parent.join(format!(".{}.restore-journal.tmp", place.name));
    let bytes = serde_json::to_vec(journal).map_err(|_| StorageError::io("Failed to record the restore"))?;
    let mut file = File::create(&temporary).map_err(failed)?;
    file.write_all(&bytes).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    fs::rename(&temporary, place.journal()).map_err(failed)?;
    sync_dir(&place.parent);
    Ok(())
}

/// Hand a file's bytes to the disk. On macOS `sync_all` is F_FULLFSYNC,
/// which flushes the drive's whole cache each time; a plain fsync per file,
/// then one F_FULLFSYNC (`sync_all` on the folder) is as durable and far
/// faster for thousands of files.
fn hand_to_disk(file: &File) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::io::AsRawFd;
        if unsafe { libc::fsync(file.as_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    file.sync_all()
}

/// Best effort: a finished backup is not undone because its note failed.
fn write_backup_state(vault: &Path, state: &BackupState) {
    let Ok(bytes) = serde_json::to_vec(state) else { return };
    let target = vault.join(BACKUP_STATE);
    let temporary = target.with_extension("json.tmp");
    if fs::write(&temporary, bytes).is_ok() && fs::rename(&temporary, &target).is_err() {
        let _ = fs::remove_file(&temporary);
    }
}

/// `<vault>.before-restore-20261022T101500Z[-n]` → `2026-10-22T10:15:00Z`.
fn previous_time(name: &str, vault: &str) -> Option<String> {
    let stamp = name.strip_prefix(&format!("{vault}.before-restore-"))?.get(..16)?;
    let parsed = chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%dT%H%M%SZ").ok()?;
    Some(parsed.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// Bytes of the regular files under `root`, links not followed.
fn tree_bytes(root: &Path) -> u64 {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match fs::symlink_metadata(entry.path()) {
            Ok(meta) if meta.is_dir() => tree_bytes(&entry.path()),
            Ok(meta) if meta.is_file() => meta.len(),
            _ => 0,
        })
        .sum()
}

fn sync_dir(dir: &Path) {
    if let Ok(dir) = File::open(dir) {
        let _ = dir.sync_all();
    }
}

#[cfg(unix)]
fn same_volume(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_volume(_a: &Path, _b: &Path) -> bool {
    true
}

fn check_free_space(dir: &Path, bytes: u64) -> Result<(), StorageError> {
    let needed = bytes + bytes / 10;
    let free = free_bytes(dir)?;
    if free < needed {
        return Err(StorageError::new(
            "insufficient_space",
            format!(
                "Not enough free space to restore: {} MB needed, {} MB free.",
                needed.div_ceil(1_000_000),
                free / 1_000_000
            ),
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn free_bytes(dir: &Path) -> Result<u64, StorageError> {
    #[cfg(test)]
    if let Some(free) = test_hooks::FREE_BYTES.with(|free| free.get()) {
        return Ok(free);
    }
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).map_err(|_| StorageError::invalid_path("Invalid path"))?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
        return Err(StorageError::io("Could not read the free space"));
    }
    Ok((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

#[cfg(not(unix))]
fn free_bytes(_dir: &Path) -> Result<u64, StorageError> {
    Ok(u64::MAX)
}

/// APFS clone of the whole tree in one call; false when unavailable.
#[cfg(target_os = "macos")]
fn clone_tree(source: &Path, destination: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    // <sys/clonefile.h>; not exported by the libc crate.
    const CLONE_NOFOLLOW: u32 = 0x0001;
    let (Ok(source), Ok(destination_c)) = (
        std::ffi::CString::new(source.as_os_str().as_bytes()),
        std::ffi::CString::new(destination.as_os_str().as_bytes()),
    ) else {
        return false;
    };
    let cloned = unsafe { libc::clonefile(source.as_ptr(), destination_c.as_ptr(), CLONE_NOFOLLOW) } == 0;
    if !cloned {
        let _ = fs::remove_dir_all(destination);
    }
    cloned
}

#[cfg(not(target_os = "macos"))]
fn clone_tree(_source: &Path, _destination: &Path) -> bool {
    false
}

/// The plain copy is the snapshot off macOS (no APFS), and in tests that
/// exercise it on macOS too. On macOS a failed clone is a refusal instead.
fn plain_copy() -> bool {
    #[cfg(test)]
    if test_hooks::FORCE_COPY.with(|force| force.get()) {
        return true;
    }
    cfg!(not(target_os = "macos"))
}

/// Plain copy: folders, regular files, and symlinks (as links, never
/// followed). Other file types are left out. Nothing is skipped here: the
/// recovery check reads the merge journal from the copy, exactly as from a
/// clone, and the excluded paths are removed afterwards in both cases.
fn copy_tree(source: &Path, destination: &Path) -> Result<(), StorageError> {
    let failed = |_| StorageError::io("Failed to copy the vault");
    fs::create_dir(destination).map_err(failed)?;
    for entry in fs::read_dir(source).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let kind = entry.file_type().map_err(failed)?;
        let target = destination.join(entry.file_name());
        if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(entry.path()).map_err(failed)?, &target).map_err(failed)?;
        } else if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target).map_err(failed)?;
        }
    }
    Ok(())
}

fn remove_if_present(path: &Path) -> Result<(), StorageError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(_) => return Ok(()),
    }
    .map_err(|_| StorageError::io("Failed to prepare the backup"))
}

/// The snapshot is refused while recovery still has work: a merge journal
/// record, or an agent action between claim and completion.
fn refuse_unfinished_recovery(snapshot: &Path) -> Result<(), StorageError> {
    let pending = || StorageError::new(
        "recovery_required",
        "An agent action or merge is still running or was interrupted. Let it finish (open ARXSHIP again if needed), then try again.",
    );
    let journal = snapshot.join("metadata/merge-journal/records");
    if fs::read_dir(&journal).map(|mut entries| entries.next().is_some()).unwrap_or(false) {
        return Err(pending());
    }
    let actions = snapshot.join("agent-actions/records");
    let Ok(entries) = fs::read_dir(&actions) else {
        return Ok(());
    };
    for entry in entries {
        let path = entry.map_err(|_| StorageError::io("Failed to read actions"))?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let record: serde_json::Value = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or_else(|| StorageError::io("Action record is unreadable"))?;
        if matches!(record["status"].as_str(), Some("claimed" | "prepared" | "applying" | "applied")) {
            return Err(pending());
        }
    }
    Ok(())
}

/// Every entry under `root`, parents before children, in a stable order. A
/// link out of the vault is refused: this checks an unpacked restore.
fn manifest_entries(root: &Path) -> Result<Vec<ManifestEntry>, StorageError> {
    let mut entries = Vec::new();
    walk(root, root, &mut entries, None)?;
    Ok(entries)
}

/// What a backup archives, and how many links out of the vault it leaves
/// out (they are only counted, never named).
fn backup_entries(root: &Path) -> Result<(Vec<ManifestEntry>, u64), StorageError> {
    let mut entries = Vec::new();
    let mut skipped = 0;
    walk(root, root, &mut entries, Some(&mut skipped))?;
    Ok((entries, skipped))
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<ManifestEntry>, mut skipped: Option<&mut u64>) -> Result<(), StorageError> {
    let failed = |_| StorageError::io("Failed to read the vault snapshot");
    let mut children: Vec<_> = fs::read_dir(dir).map_err(failed)?.collect::<Result<_, _>>().map_err(failed)?;
    children.sort_by_key(|entry| entry.file_name());
    for entry in children {
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .ok()
            .and_then(|relative| relative.to_str())
            .ok_or_else(|| StorageError::io("A vault name is not valid UTF-8"))?
            .to_string();
        let kind = entry.file_type().map_err(failed)?;
        if kind.is_symlink() {
            let target = fs::read_link(&path).map_err(failed)?;
            let target = target.to_str().ok_or_else(|| StorageError::io("A link target is not valid UTF-8"))?;
            if !link_stays_inside(&relative, target) {
                match skipped.as_deref_mut() {
                    Some(count) => {
                        *count += 1;
                        continue;
                    }
                    // Never the link's name: it is a user path.
                    None => return Err(StorageError::new("link_outside_vault", "A link points outside the vault.")),
                }
            }
            out.push(ManifestEntry::Symlink { path: relative, target: target.to_string() });
        } else if kind.is_dir() {
            out.push(ManifestEntry::Dir { path: relative });
            walk(root, &path, out, skipped.as_deref_mut())?;
        } else if kind.is_file() {
            let (size, sha256) = hash_reader(File::open(&path).map_err(failed)?).map_err(failed)?;
            out.push(ManifestEntry::File { path: relative, size, sha256 });
        }
    }
    Ok(())
}

/// A relative target that, resolved from the link's folder without touching
/// the disk, stays inside the vault.
fn link_stays_inside(link: &str, target: &str) -> bool {
    let target = Path::new(target);
    if target.as_os_str().is_empty() || target.is_absolute() {
        return false;
    }
    let mut depth: Vec<&std::ffi::OsStr> = Path::new(link)
        .parent()
        .map(|parent| parent.iter().collect())
        .unwrap_or_default();
    for part in target.components() {
        match part {
            Component::Normal(part) => depth.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                if depth.pop().is_none() {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

/// A vault-relative path: `/`-separated, non-empty normal parts only.
fn valid_entry_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\0')
        && !path.contains('\\')
        && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(parent, _)| parent).unwrap_or("")
}

fn hash_reader(mut reader: impl Read) -> io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    Ok((size, format!("{:x}", hasher.finalize())))
}

fn totals(entries: &[ManifestEntry]) -> (usize, u64) {
    entries.iter().fold((0, 0), |(files, bytes), entry| match entry {
        ManifestEntry::File { size, .. } => (files + 1, bytes + size),
        _ => (files, bytes),
    })
}

/// scrypt work factor (log2 N). 18 is the age CLI's default, and the CLI
/// refuses more than 22, so a backup always opens with `age -d`. (The crate
/// would otherwise calibrate to the machine.) Tests use a small one.
#[cfg(not(test))]
const SCRYPT_WORK_FACTOR: u8 = 18;
#[cfg(test)]
const SCRYPT_WORK_FACTOR: u8 = 10;

fn recipient(password: &str) -> age::scrypt::Recipient {
    let mut recipient = age::scrypt::Recipient::new(SecretString::from(password.to_string()));
    #[cfg(test)]
    if let Some(work_factor) = test_hooks::WORK_FACTOR.with(|factor| factor.get()) {
        recipient.set_work_factor(work_factor);
        return recipient;
    }
    recipient.set_work_factor(SCRYPT_WORK_FACTOR);
    recipient
}

#[cfg(test)]
fn write_archive(destination: &Path, password: &str, snapshot: &Path, manifest: &BackupManifest) -> Result<(), StorageError> {
    let cancel = AtomicBool::new(false);
    let key = BackupKey::Password(zeroize::Zeroizing::new(password.to_string()));
    write_archive_with(destination, &key, snapshot, manifest, &Progress::new(&|_| {}, &cancel))
}

fn write_archive_with(
    destination: &Path,
    key: &BackupKey,
    snapshot: &Path,
    manifest: &BackupManifest,
    progress: &Progress,
) -> Result<(), StorageError> {
    let (_, total) = totals(&manifest.entries);
    let mut done = 0u64;
    let failed = |_| StorageError::io("Failed to write the backup");
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(destination).map_err(|err| match err.kind() {
        io::ErrorKind::AlreadyExists => StorageError::already_exists("A file with that name already exists"),
        _ => StorageError::io("Failed to write the backup"),
    })?;

    let scrypt;
    let recipient: &dyn age::Recipient = match key {
        BackupKey::Password(password) => {
            scrypt = recipient(password);
            &scrypt
        }
        BackupKey::Recipient(recipient) => recipient,
        BackupKey::Identity(_) => return Err(StorageError::invalid_name("A backup is made to a recipient, not an identity")),
    };
    let encryptor = age::Encryptor::with_recipients(std::iter::once(recipient))
        .map_err(|_| StorageError::io("Failed to encrypt the backup"))?;
    let encrypted = encryptor.wrap_output(BufWriter::new(file)).map_err(failed)?;
    let mut tar = tar::Builder::new(encrypted);
    tar.mode(tar::HeaderMode::Deterministic);

    let json = serde_json::to_vec_pretty(manifest).map_err(|_| StorageError::io("Failed to write the backup"))?;
    let mut header = tar::Header::new_gnu();
    header.set_size(json.len() as u64);
    header.set_mode(0o600);
    tar.append_data(&mut header, MANIFEST_NAME, json.as_slice()).map_err(failed)?;

    for entry in &manifest.entries {
        progress.check()?;
        let name = format!("{VAULT_PREFIX}/{}", entry.path());
        let source = snapshot.join(entry.path());
        let mut header = tar::Header::new_gnu();
        match entry {
            ManifestEntry::Dir { .. } => {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(0o700);
                header.set_size(0);
                tar.append_data(&mut header, &name, io::empty()).map_err(failed)?;
            }
            ManifestEntry::File { size, .. } => {
                header.set_entry_type(tar::EntryType::Regular);
                header.set_mode(0o600);
                header.set_size(*size);
                // The snapshot is private and unchanging; the size is the
                // manifest's, so a changed file would fail the archive here.
                let reader = File::open(&source).map_err(failed)?.take(*size);
                tar.append_data(&mut header, &name, reader).map_err(failed)?;
                done += size;
                progress.bytes("backup", "writing", done, total);
            }
            ManifestEntry::Symlink { target, .. } => {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_mode(0o600);
                header.set_size(0);
                tar.append_link(&mut header, &name, target).map_err(failed)?;
            }
        }
    }

    let encrypted = tar.into_inner().map_err(failed)?;
    let mut file = encrypted.finish().map_err(failed)?;
    file.flush().map_err(failed)?;
    file.into_inner().map_err(|_| StorageError::io("Failed to write the backup"))?.sync_all().map_err(failed)?;
    Ok(())
}

/// The manifest's entries by path, if every path is valid, unique, and under
/// a folder listed before it, and every link stays inside the vault.
fn checked_manifest(manifest: &BackupManifest) -> Result<BTreeMap<&str, &ManifestEntry>, StorageError> {
    let mut entries = BTreeMap::new();
    let mut folders = BTreeSet::from([""]);
    for entry in &manifest.entries {
        let path = entry.path();
        if !valid_entry_path(path) || !folders.contains(parent_of(path)) || entries.insert(path, entry).is_some() {
            return Err(corrupt());
        }
        match entry {
            ManifestEntry::Dir { .. } => {
                folders.insert(path);
            }
            ManifestEntry::Symlink { target, .. } if !link_stays_inside(path, target) => return Err(corrupt()),
            _ => {}
        }
    }
    Ok(entries)
}

/// Decrypt and check an archive. With `unpack_to` (an empty private folder),
/// the vault entries are also written there, never through a link, and the
/// result is compared with the manifest once more.
fn read_archive(path: &Path, key: &BackupKey, unpack_to: Option<&Path>) -> Result<VerifiedBackup, StorageError> {
    let cancel = AtomicBool::new(false);
    read_archive_with(path, key, unpack_to, &Progress::new(&|_| {}, &cancel), "verifying")
}

fn read_archive_with(
    path: &Path,
    key: &BackupKey,
    unpack_to: Option<&Path>,
    progress: &Progress,
    stage: &'static str,
) -> Result<VerifiedBackup, StorageError> {
    let mut archive = tar::Archive::new(decrypt(path, key)?);
    let mut entries = archive.entries().map_err(|_| corrupt())?;
    let manifest = parse_manifest(entries.next())?;

    let mut expected = checked_manifest(&manifest)?;
    let (_, total) = totals(&manifest.entries);
    let mut done = 0u64;
    // Folders this archive has produced so far: an entry needs its parent here.
    let mut folders: BTreeSet<String> = BTreeSet::from([String::new()]);
    let unpack_failed = |_| StorageError::io("Failed to unpack the backup");

    for entry in entries {
        progress.check()?;
        let mut entry = entry.map_err(|_| corrupt())?;
        let name = String::from_utf8(entry.path_bytes().into_owned()).map_err(|_| corrupt())?;
        let relative = name.strip_prefix(&format!("{VAULT_PREFIX}/")).ok_or_else(corrupt)?.to_string();
        let wanted = expected.remove(relative.as_str()).ok_or_else(corrupt)?;
        if !folders.contains(parent_of(&relative)) {
            return Err(corrupt());
        }
        let destination = unpack_to.map(|root| root.join(&relative));
        match (wanted, entry.header().entry_type()) {
            (ManifestEntry::Dir { .. }, tar::EntryType::Directory) => {
                if let Some(destination) = &destination {
                    fs::create_dir(destination).map_err(unpack_failed)?;
                }
                folders.insert(relative);
            }
            (ManifestEntry::File { size, sha256, .. }, tar::EntryType::Regular) => {
                if entry.size() != *size {
                    return Err(corrupt());
                }
                let (read, hash) = match &destination {
                    Some(destination) => {
                        let out = OpenOptions::new().write(true).create_new(true).open(destination).map_err(unpack_failed)?;
                        let mut tee = Tee { inner: &mut entry, out, write_failed: false };
                        let result = hash_reader(&mut tee);
                        if tee.write_failed {
                            return Err(StorageError::io("Failed to unpack the backup: the disk may be full"));
                        }
                        hand_to_disk(&tee.out).map_err(unpack_failed)?;
                        result
                    }
                    None => hash_reader(&mut entry),
                }
                .map_err(|_| corrupt())?;
                if read != *size || &hash != sha256 {
                    return Err(corrupt());
                }
                done += size;
                progress.bytes("restore", stage, done, total);
            }
            (ManifestEntry::Symlink { target, .. }, tar::EntryType::Symlink) => {
                let link = entry.link_name_bytes().ok_or_else(corrupt)?;
                if link.as_ref() != target.as_bytes() {
                    return Err(corrupt());
                }
                #[cfg(unix)]
                if let Some(destination) = &destination {
                    std::os::unix::fs::symlink(target, destination).map_err(unpack_failed)?;
                }
            }
            // Hard links, devices, FIFOs, and a kind the manifest does not name.
            _ => return Err(corrupt()),
        }
    }
    if !expected.is_empty() {
        return Err(corrupt());
    }
    // Read to the end so age checks the final chunk (a cut-off archive fails here).
    io::copy(&mut archive.into_inner(), &mut io::sink()).map_err(|_| corrupt())?;

    // Before anything uses the unpacked tree: it is exactly the manifest.
    if let Some(root) = unpack_to {
        progress.check()?;
        progress.stage("restore", "checking", 0, 0);
        let unpacked: BTreeSet<ManifestEntry> = manifest_entries(root).map_err(|_| corrupt())?.into_iter().collect();
        let listed: BTreeSet<ManifestEntry> = manifest.entries.iter().cloned().collect();
        if unpacked != listed {
            return Err(corrupt());
        }
    }

    Ok(summary_of(manifest))
}

/// The decrypted stream of an archive, or why it does not open.
fn decrypt(path: &Path, key: &BackupKey) -> Result<age::stream::StreamReader<BufReader<File>>, StorageError> {
    let file = File::open(path).map_err(|_| StorageError::not_found("The backup file does not exist"))?;
    let decryptor = age::Decryptor::new(BufReader::new(file)).map_err(|err| match err {
        age::DecryptError::Io(_) | age::DecryptError::InvalidHeader | age::DecryptError::UnknownFormat => {
            StorageError::new("backup_corrupt", "This is not an ARXSHIP backup, or it is damaged.")
        }
        _ => corrupt(),
    })?;
    let scrypt;
    let (identity, wrong): (&dyn age::Identity, StorageError) = match (decryptor.is_scrypt(), key) {
        (true, BackupKey::Password(password)) => {
            scrypt = age::scrypt::Identity::new(SecretString::from(password.to_string()));
            (&scrypt, StorageError::new("wrong_password", "The password does not open this backup."))
        }
        (false, BackupKey::Identity(identity)) => {
            (identity, StorageError::new("wrong_phrase", "This recovery phrase does not open this backup."))
        }
        (true, _) => {
            return Err(StorageError::new("wrong_kind", "This backup was made with a password. Open it with that password."));
        }
        (false, _) => {
            return Err(StorageError::new("wrong_kind", "This backup was made with the recovery phrase. Open it with the phrase."));
        }
    };
    decryptor
        .decrypt(std::iter::once(identity))
        .map_err(|err| match err {
            age::DecryptError::DecryptionFailed
            | age::DecryptError::KeyDecryptionFailed
            | age::DecryptError::NoMatchingKeys => wrong,
            age::DecryptError::ExcessiveWork { .. } => StorageError::new("backup_corrupt", "The backup asks for too much work to open."),
            _ => corrupt(),
        })
}

/// The first tar entry, which must be the manifest of a known format.
fn parse_manifest<R: Read>(first: Option<io::Result<tar::Entry<'_, R>>>) -> Result<BackupManifest, StorageError> {
    let mut first = first.ok_or_else(corrupt)?.map_err(|_| corrupt())?;
    if first.path_bytes().as_ref() != MANIFEST_NAME.as_bytes() || first.size() > MAX_MANIFEST_BYTES {
        return Err(corrupt());
    }
    let mut json = Vec::new();
    first.read_to_end(&mut json).map_err(|_| corrupt())?;
    let header: serde_json::Value = serde_json::from_slice(&json).map_err(|_| corrupt())?;
    if header["format"] != BACKUP_FORMAT {
        return Err(StorageError::new("backup_corrupt", "This is not an ARXSHIP backup."));
    }
    match header["format_version"].as_u64() {
        Some(version) if version > u64::from(BACKUP_FORMAT_VERSION) => {
            return Err(StorageError::new(
                "unsupported_version",
                "This backup was made by a newer ARXSHIP. Update ARXSHIP to open it.",
            ));
        }
        Some(version) if version >= 1 => {}
        _ => return Err(corrupt()),
    }
    let manifest: BackupManifest = serde_json::from_value(header).map_err(|_| corrupt())?;
    checked_manifest(&manifest)?;
    Ok(manifest)
}

fn summary_of(manifest: BackupManifest) -> VerifiedBackup {
    let (files, bytes) = totals(&manifest.entries);
    VerifiedBackup {
        format_version: manifest.format_version,
        app_version: manifest.app_version,
        created_utc: manifest.created_utc,
        embedding_model: manifest.embedding_model,
        files,
        bytes,
        skipped_outside_links: manifest.skipped_outside_links,
    }
}

/// For the Restore preview: the password opens the archive and its manifest
/// reads. Restore still verifies every entry before it changes anything.
pub fn read_backup_summary(path: &Path, password: &str) -> Result<VerifiedBackup, StorageError> {
    read_backup_summary_with_key(path, &BackupKey::Password(zeroize::Zeroizing::new(password.to_string())))
}

pub fn read_backup_summary_with_key(path: &Path, key: &BackupKey) -> Result<VerifiedBackup, StorageError> {
    let mut archive = tar::Archive::new(decrypt(path, key)?);
    let mut entries = archive.entries().map_err(|_| corrupt())?;
    Ok(summary_of(parse_manifest(entries.next())?))
}

/// Read through, writing every byte to `out` as well.
struct Tee<R, W> {
    inner: R,
    out: W,
    write_failed: bool,
}

impl<R: Read, W: Write> Read for Tee<R, W> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer)?;
        #[allow(unused_mut)]
        let mut written = self.out.write_all(&buffer[..read]);
        #[cfg(test)]
        if written.is_ok() {
            written = test_hooks::spend_write_budget(read);
        }
        if let Err(err) = written {
            self.write_failed = true;
            return Err(err);
        }
        Ok(read)
    }
}

/// A simulated crash: the process ends here, so nothing is cleaned up.
fn crash_point(staging: &mut Staging, point: &'static str) -> Result<(), StorageError> {
    #[cfg(test)]
    if test_hooks::CRASH_AT.with(|crash| crash.get()) == Some(point) {
        staging.keep();
        return Err(StorageError::new("simulated_crash", point));
    }
    let _ = (staging, point);
    Ok(())
}

#[cfg(test)]
mod test_hooks {
    use std::cell::Cell;

    thread_local! {
        /// Take the plain-copy snapshot on macOS too.
        pub static FORCE_COPY: Cell<bool> = const { Cell::new(false) };
        /// Report this much free space instead of asking the disk.
        pub static FREE_BYTES: Cell<Option<u64>> = const { Cell::new(None) };
        /// Unpack fails, as on a full disk, after this many bytes.
        pub static WRITE_BUDGET: Cell<Option<u64>> = const { Cell::new(None) };
        /// The scrypt work factor for new archives (timing at production cost).
        pub static WORK_FACTOR: Cell<Option<u8>> = const { Cell::new(None) };
        /// End the restore here, as a crash would.
        pub static CRASH_AT: Cell<Option<&'static str>> = const { Cell::new(None) };
    }

    pub fn spend_write_budget(bytes: usize) -> std::io::Result<()> {
        WRITE_BUDGET.with(|budget| match budget.get() {
            Some(left) if left < bytes as u64 => Err(std::io::Error::other("No space left on device (simulated)")),
            Some(left) => {
                budget.set(Some(left - bytes as u64));
                Ok(())
            }
            None => Ok(()),
        })
    }
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
