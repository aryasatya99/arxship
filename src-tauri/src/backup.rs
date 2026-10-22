//! Vault backup (V0.7 backup M1–M2): one age-encrypted (passphrase/scrypt)
//! tar of the vault, `.arxbackup`, mode 0600. `age -d backup.arxbackup | tar x`
//! opens it without ARXSHIP.
//!
//! Snapshot: every vault file lock is taken (the same flocks writers use,
//! with the same 2 s wait), the vault is cloned (APFS `clonefile`, else a
//! plain copy) into a private staging folder, and the locks are released.
//! Checks, hashing, tar, and encryption run on the clone, outside the locks.
//! A vault with an unfinished merge journal or an in-flight agent action is
//! refused: its recovery has not run yet.
//!
//! Left out, per device or rebuilt: sessions, attempts, revocation markers,
//! lock files, the merge journal. Keychain entries are never read.
//!
//! The archive is `manifest.json` (format, app version, UTC time, embedding
//! model, and every entry with size and SHA-256), then `vault/…`. Verify
//! decrypts and checks every entry against the manifest without writing.

use super::{LocalStorageBackend, StorageError};
use age::secrecy::SecretString;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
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
const EXCLUDED: [&str; 6] = [
    "metadata/identity/sessions",
    "metadata/identity/attempts",
    "metadata/identity/recovery-attempts",
    "metadata/identity/revocations",
    "metadata/locks",
    "metadata/merge-journal",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// "apfs_clone" or "copy".
    pub snapshot: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct VerifiedBackup {
    pub format_version: u32,
    pub app_version: String,
    pub created_utc: String,
    pub embedding_model: String,
    pub files: usize,
    pub bytes: u64,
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

impl LocalStorageBackend {
    /// Write an encrypted backup of this vault to `destination` (a new
    /// `.arxbackup` file outside the vault).
    pub fn create_backup(&self, destination: &Path, password: &str) -> Result<BackupSummary, StorageError> {
        check_backup_password(password)?;
        let vault = self.vault_root()?;
        let destination = new_destination(destination, &vault)?;
        let staging = Staging::new()?;

        let (lock_wait_us, lock_held_us, snapshot) = self.snapshot_into(&vault, &staging.vault())?;
        refuse_unfinished_recovery(&staging.vault())?;
        for excluded in EXCLUDED {
            remove_if_present(&staging.vault().join(excluded))?;
        }

        let entries = manifest_entries(&staging.vault())?;
        let manifest = BackupManifest {
            format: BACKUP_FORMAT.to_string(),
            format_version: BACKUP_FORMAT_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            created_utc: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            embedding_model: EMBEDDING_MODEL.to_string(),
            entries,
        };
        let (files, bytes) = totals(&manifest.entries);
        if let Err(err) = write_archive(&destination, password, &staging.vault(), &manifest) {
            let _ = fs::remove_file(&destination);
            return Err(err);
        }
        Ok(BackupSummary { files, bytes, lock_wait_us, lock_held_us, snapshot })
    }

    /// Hold every vault lock only for the clone (or copy) of the vault.
    fn snapshot_into(&self, vault: &Path, staging: &Path) -> Result<(u128, u128, &'static str), StorageError> {
        let mut locks = Vec::with_capacity(VAULT_LOCKS.len());
        let waiting = Instant::now();
        for name in VAULT_LOCKS {
            locks.push(self.acquire_vault_lock(name)?);
        }
        let waited = waiting.elapsed().as_micros();
        let held = Instant::now();
        let snapshot = if !force_copy() && clone_tree(vault, staging) {
            "apfs_clone"
        } else {
            copy_tree(vault, staging)?;
            "copy"
        };
        drop(locks);
        Ok((waited, held.elapsed().as_micros(), snapshot))
    }
}

/// Check an archive: password, every chunk's authentication, the manifest,
/// and every entry's size and hash. Nothing is written.
pub fn verify_backup(path: &Path, password: &str) -> Result<VerifiedBackup, StorageError> {
    read_archive(path, password, None)
}

fn corrupt() -> StorageError {
    StorageError::new("backup_corrupt", "The backup is damaged or incomplete.")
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

/// A private (0700) temporary folder, removed when dropped.
struct Staging(PathBuf);

impl Staging {
    fn new() -> Result<Self, StorageError> {
        let unique = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let root = std::env::temp_dir().join(format!("arxship-backup-{}-{unique}", std::process::id()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&root).map_err(|_| StorageError::io("Failed to prepare the backup"))?;
        Ok(Self(root))
    }

    fn vault(&self) -> PathBuf {
        self.0.join(VAULT_PREFIX)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// APFS clone of the whole tree in one call. False when unavailable
/// (another file system or volume), so the caller copies instead.
#[cfg(target_os = "macos")]
fn clone_tree(source: &Path, destination: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let (Ok(source), Ok(destination)) = (
        std::ffi::CString::new(source.as_os_str().as_bytes()),
        std::ffi::CString::new(destination.as_os_str().as_bytes()),
    ) else {
        return false;
    };
    // <sys/clonefile.h>; not exported by the libc crate.
    const CLONE_NOFOLLOW: u32 = 0x0001;
    let cloned = unsafe { libc::clonefile(source.as_ptr(), destination.as_ptr(), CLONE_NOFOLLOW) } == 0;
    if !cloned {
        let _ = fs::remove_dir_all(Path::new(std::ffi::OsStr::from_bytes(destination.as_bytes())));
    }
    cloned
}

#[cfg(not(target_os = "macos"))]
fn clone_tree(_source: &Path, _destination: &Path) -> bool {
    false
}

// Tests run the plain-copy path on macOS too (it is the only path on Linux).
#[cfg(test)]
thread_local! {
    static FORCE_COPY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn force_copy() -> bool {
    FORCE_COPY.with(|force| force.get())
}

#[cfg(not(test))]
fn force_copy() -> bool {
    false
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
        "Finish the interrupted merge or agent action first: open ARXSHIP, then back up again.",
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

/// Every entry under `root`, parents before children, in a stable order.
fn manifest_entries(root: &Path) -> Result<Vec<ManifestEntry>, StorageError> {
    let mut entries = Vec::new();
    walk(root, root, &mut entries)?;
    Ok(entries)
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<ManifestEntry>) -> Result<(), StorageError> {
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
            out.push(ManifestEntry::Symlink { path: relative, target: target.to_string() });
        } else if kind.is_dir() {
            out.push(ManifestEntry::Dir { path: relative });
            walk(root, &path, out)?;
        } else if kind.is_file() {
            let (size, sha256) = hash_reader(File::open(&path).map_err(failed)?).map_err(failed)?;
            out.push(ManifestEntry::File { path: relative, size, sha256 });
        }
    }
    Ok(())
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
    recipient.set_work_factor(SCRYPT_WORK_FACTOR);
    recipient
}

fn write_archive(destination: &Path, password: &str, snapshot: &Path, manifest: &BackupManifest) -> Result<(), StorageError> {
    let failed = |_| StorageError::io("Failed to write the backup");
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(destination).map_err(|err| match err.kind() {
        io::ErrorKind::AlreadyExists => StorageError::already_exists("A file with that name already exists"),
        _ => StorageError::io("Failed to write the backup"),
    })?;

    let recipient = recipient(password);
    let encryptor = age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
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

/// Decrypt and check an archive. With `extract_to` (an empty folder), the
/// vault entries are also written there, for tests and, later, restore.
fn read_archive(path: &Path, password: &str, extract_to: Option<&Path>) -> Result<VerifiedBackup, StorageError> {
    let file = File::open(path).map_err(|_| StorageError::not_found("The backup file does not exist"))?;
    let decryptor = age::Decryptor::new(BufReader::new(file)).map_err(|err| match err {
        age::DecryptError::Io(_) | age::DecryptError::InvalidHeader | age::DecryptError::UnknownFormat => {
            StorageError::new("backup_corrupt", "This is not an ARXSHIP backup, or it is damaged.")
        }
        _ => corrupt(),
    })?;
    if !decryptor.is_scrypt() {
        return Err(StorageError::new("backup_corrupt", "This is not an ARXSHIP backup."));
    }
    let identity = age::scrypt::Identity::new(SecretString::from(password.to_string()));
    let plain = decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(|err| match err {
            age::DecryptError::DecryptionFailed
            | age::DecryptError::KeyDecryptionFailed
            | age::DecryptError::NoMatchingKeys => StorageError::new("wrong_password", "The password does not open this backup."),
            age::DecryptError::ExcessiveWork { .. } => StorageError::new("backup_corrupt", "The backup asks for too much work to open."),
            _ => corrupt(),
        })?;

    let mut archive = tar::Archive::new(plain);
    let mut entries = archive.entries().map_err(|_| corrupt())?;

    let manifest: BackupManifest = {
        let mut first = entries.next().ok_or_else(corrupt)?.map_err(|_| corrupt())?;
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
        serde_json::from_value(header).map_err(|_| corrupt())?
    };

    let mut expected: BTreeMap<&str, &ManifestEntry> = BTreeMap::new();
    for entry in &manifest.entries {
        if safe_relative(entry.path()).is_none() || expected.insert(entry.path(), entry).is_some() {
            return Err(corrupt());
        }
    }

    for entry in entries {
        let mut entry = entry.map_err(|_| corrupt())?;
        let name = String::from_utf8(entry.path_bytes().into_owned()).map_err(|_| corrupt())?;
        let relative = name.strip_prefix(&format!("{VAULT_PREFIX}/")).ok_or_else(corrupt)?;
        let wanted = expected.remove(relative).ok_or_else(corrupt)?;
        let destination = match extract_to {
            Some(root) => Some(root.join(safe_relative(relative).ok_or_else(corrupt)?)),
            None => None,
        };
        match (wanted, entry.header().entry_type()) {
            (ManifestEntry::Dir { .. }, tar::EntryType::Directory) => {
                if let Some(destination) = destination {
                    fs::create_dir_all(destination).map_err(|_| StorageError::io("Failed to unpack the backup"))?;
                }
            }
            (ManifestEntry::File { size, sha256, .. }, tar::EntryType::Regular) => {
                if entry.size() != *size {
                    return Err(corrupt());
                }
                let (read, hash) = match destination {
                    Some(destination) => {
                        let out = OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(&destination)
                            .map_err(|_| StorageError::io("Failed to unpack the backup"))?;
                        hash_reader(Tee { inner: &mut entry, out })
                    }
                    None => hash_reader(&mut entry),
                }
                .map_err(|_| corrupt())?;
                if read != *size || &hash != sha256 {
                    return Err(corrupt());
                }
            }
            (ManifestEntry::Symlink { target, .. }, tar::EntryType::Symlink) => {
                let link = entry.link_name_bytes().ok_or_else(corrupt)?;
                if link.as_ref() != target.as_bytes() {
                    return Err(corrupt());
                }
                #[cfg(unix)]
                if let Some(destination) = destination {
                    std::os::unix::fs::symlink(target, destination).map_err(|_| StorageError::io("Failed to unpack the backup"))?;
                }
            }
            _ => return Err(corrupt()),
        }
    }
    if !expected.is_empty() {
        return Err(corrupt());
    }
    // Read to the end so age checks the final chunk (a cut-off archive fails here).
    io::copy(&mut archive.into_inner(), &mut io::sink()).map_err(|_| corrupt())?;

    let (files, bytes) = totals(&manifest.entries);
    Ok(VerifiedBackup {
        format_version: manifest.format_version,
        app_version: manifest.app_version,
        created_utc: manifest.created_utc,
        embedding_model: manifest.embedding_model,
        files,
        bytes,
    })
}

/// A vault-relative path with only normal components.
fn safe_relative(path: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    let normal = !path.as_os_str().is_empty() && path.components().all(|part| matches!(part, Component::Normal(_)));
    normal.then(|| path.to_path_buf())
}

/// Read through, writing every byte to `out` as well.
struct Tee<R, W> {
    inner: R,
    out: W,
}

impl<R: Read, W: Write> Read for Tee<R, W> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.out.write_all(&buffer[..read])?;
        Ok(read)
    }
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
