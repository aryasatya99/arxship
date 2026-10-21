use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, serde::Serialize)]
pub struct StorageError {
    pub code: &'static str,
    pub message: String,
}

impl StorageError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn invalid_path(message: impl Into<String>) -> Self {
        Self::new("invalid_path", message)
    }

    pub(crate) fn path_traversal(message: impl Into<String>) -> Self {
        Self::new("path_traversal", message)
    }

    pub(crate) fn outside_root(message: impl Into<String>) -> Self {
        Self::new("outside_root", message)
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::new("not_found", message)
    }

    pub(crate) fn not_a_directory(message: impl Into<String>) -> Self {
        Self::new("not_a_directory", message)
    }

    pub(crate) fn not_a_file(message: impl Into<String>) -> Self {
        Self::new("not_a_file", message)
    }

    pub(crate) fn already_exists(message: impl Into<String>) -> Self {
        Self::new("already_exists", message)
    }

    pub(crate) fn invalid_name(message: impl Into<String>) -> Self {
        Self::new("invalid_name", message)
    }

    pub(crate) fn io(message: impl Into<String>) -> Self {
        Self::new("io_error", message)
    }

    pub(crate) fn unsupported(message: impl Into<String>) -> Self {
        Self::new("unsupported", message)
    }
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for StorageError {}

fn map_io(err: std::io::Error, action: &str) -> StorageError {
    if err.kind() == ErrorKind::NotFound {
        StorageError::not_found("Item does not exist")
    } else {
        StorageError::io(format!("{action}: {err}"))
    }
}

#[derive(Debug, serde::Serialize)]
pub struct FileSystemItem {
    pub name: String,
    pub relative_path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub extension: String,
    pub modified_unix: u64,
    pub created_unix: Option<u64>,
}

#[derive(serde::Serialize)]
pub struct TrashItem {
    pub name: String,
    /// Logical location the item was deleted from: drive, documents,
    /// downloads, or this-mac. Older manifests without a location are drive.
    pub location: String,
    pub original_path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub modified_unix: u64,
}

/// A recently opened ARXSHIP Drive file. Only the logical Drive path is
/// stored — never a host absolute path.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct RecentRecord {
    relative_path: String,
    name: String,
    extension: String,
    opened_unix: u64,
}

const RECENTS_LIMIT: usize = 50;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FsLocation {
    Drive,
    Documents,
    Downloads,
    ThisMac,
    Recents,
    Trash,
}

#[derive(Clone, Copy)]
enum LocalFolder {
    Documents,
    Downloads,
}

/// A logical location resolved to one allowlisted root plus the path
/// inside that root. `logical` is what the frontend sends back.
struct LocationScope {
    root: PathBuf,
    inner: String,
    logical: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct DocumentMetadata {
    pub file_name: String,
    pub size_bytes: u64,
    pub extension: String,
    pub extracted_text_path: String,
}

/// How an item should be opened. The canonical path stays inside Rust.
#[derive(Debug)]
pub enum OpenIntent {
    Navigate {
        relative_path: String,
    },
    OpenFile {
        path: PathBuf,
        relative_path: String,
    },
}

struct ConfinedEntry {
    /// Directory entry to rename or delete. This is the symlink itself when
    /// the item is a link, not the link target.
    entry: PathBuf,
    /// Canonical target. Always inside the location's allowlisted root.
    canonical: PathBuf,
    logical: String,
    name: String,
    parent: PathBuf,
    parent_logical: String,
}

/// Storage layer seam: every filesystem operation the app uses goes
/// through this trait. Callers pass a logical location plus a relative
/// path. The backend resolves that pair onto an allowlisted root.
pub trait StorageBackend: Send + Sync {
    fn initialize(&self) -> Result<String, StorageError>;
    fn list_documents(&self) -> Result<Vec<String>, StorageError>;
    fn list_directory(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<Vec<FileSystemItem>, StorageError>;
    fn create_folder(
        &self,
        location: &str,
        relative_path: &str,
        name: &str,
    ) -> Result<String, StorageError>;
    fn rename(
        &self,
        location: &str,
        relative_path: &str,
        new_name: &str,
    ) -> Result<String, StorageError>;
    fn move_item(
        &self,
        location: &str,
        source_relative_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, StorageError>;
    fn delete_to_trash(&self, location: &str, relative_path: &str) -> Result<String, StorageError>;
    fn list_trash(&self) -> Result<Vec<TrashItem>, StorageError>;
    fn restore_from_trash(&self, trash_name: &str) -> Result<String, StorageError>;
    fn search(&self, location: &str, query: &str) -> Result<Vec<FileSystemItem>, StorageError>;
    fn metadata(&self, location: &str, relative_path: &str)
        -> Result<FileSystemItem, StorageError>;
    fn import_file(
        &self,
        location: &str,
        source_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, StorageError>;
    fn prepare_open(&self, location: &str, relative_path: &str)
        -> Result<OpenIntent, StorageError>;
    fn read_file_bytes(&self, location: &str, relative_path: &str)
        -> Result<Vec<u8>, StorageError>;
    fn write_extracted_text(
        &self,
        location: &str,
        relative_path: &str,
        text: &str,
    ) -> Result<String, StorageError>;
    /// Record a successfully opened file when it lives in ARXSHIP Drive.
    /// Files outside the Drive are ignored. The stored value is logical.
    fn note_opened_file(&self, canonical_path: &Path) -> Result<(), StorageError>;
}

fn validate_item_name(name: &str, empty_error: &str) -> Result<String, StorageError> {
    let name = name.trim();

    if name.is_empty() {
        return Err(StorageError::invalid_name(empty_error));
    }

    if name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(StorageError::invalid_name(format!("Invalid name: {name}")));
    }

    Ok(name.to_string())
}

/// Finder-like conflict resolution: never overwrite — pick
/// "name (1).ext", "name (2).ext", ... until the name is free.
fn unique_child_name(directory: &Path, file_name: &str) -> String {
    let path = Path::new(file_name);

    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| file_name.to_string());

    let extension = path.extension().map(|e| e.to_string_lossy().to_string());

    let mut candidate = file_name.to_string();
    let mut counter = 1;

    while directory.join(&candidate).symlink_metadata().is_ok() {
        candidate = match &extension {
            Some(ext) if !ext.is_empty() => {
                format!("{stem} ({counter}).{ext}")
            }
            _ => format!("{stem} ({counter})"),
        };

        counter += 1;
    }

    candidate
}

pub struct LocalStorageBackend {
    vault_root: PathBuf,
    /// When set, Documents resolves here instead of the user Documents folder.
    documents_override: Option<PathBuf>,
    /// When set, Downloads resolves here instead of the user Downloads folder.
    downloads_override: Option<PathBuf>,
}

impl LocalStorageBackend {
    pub fn new() -> Result<Self, StorageError> {
        let home =
            dirs::home_dir().ok_or_else(|| StorageError::io("Could not find home directory"))?;

        Ok(Self {
            vault_root: home.join("ARXSHIP-Vault"),
            documents_override: None,
            downloads_override: None,
        })
    }

    /// Test/seam constructor: point the backend at an arbitrary vault
    /// root (used by unit tests with temp dirs).
    #[allow(dead_code)]
    pub fn with_root(vault_root: PathBuf) -> Self {
        Self {
            vault_root,
            documents_override: None,
            downloads_override: None,
        }
    }

    /// Test constructor with explicit Documents and Downloads roots so
    /// location tests never touch the real home folders.
    #[cfg(test)]
    pub fn with_local_roots(vault_root: PathBuf, documents: PathBuf, downloads: PathBuf) -> Self {
        Self {
            vault_root,
            documents_override: Some(documents),
            downloads_override: Some(downloads),
        }
    }

    #[cfg(test)]
    fn documents_path(&self) -> PathBuf {
        self.vault_root.join("documents")
    }

    fn unix_time(time: std::io::Result<std::time::SystemTime>) -> Option<u64> {
        time.ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
    }

    fn ensure_inside(&self, canonical: &Path, root: &Path) -> Result<(), StorageError> {
        if canonical == root || canonical.starts_with(root) {
            Ok(())
        } else {
            Err(StorageError::outside_root(
                "Path is outside the allowed root",
            ))
        }
    }

    fn canonicalize_existing(&self, path: &Path) -> Result<PathBuf, StorageError> {
        fs::canonicalize(path).map_err(|err| map_io(err, "Failed to resolve path"))
    }

    fn vault_root(&self) -> Result<PathBuf, StorageError> {
        if !self.vault_root.exists() {
            return Err(StorageError::not_found("Vault does not exist"));
        }

        let canonical = self.canonicalize_existing(&self.vault_root)?;

        if !canonical.is_dir() {
            return Err(StorageError::not_a_directory("Vault is not a folder"));
        }

        Ok(canonical)
    }

    fn ensure_vault_child(&self, name: &str) -> Result<PathBuf, StorageError> {
        let vault = self.vault_root()?;
        let path = vault.join(name);

        if !path.exists() {
            fs::create_dir(&path).map_err(|err| map_io(err, "Failed to create vault folder"))?;
        }

        let canonical = self.canonicalize_existing(&path)?;
        self.ensure_inside(&canonical, &vault)?;

        if !canonical.is_dir() {
            return Err(StorageError::not_a_directory(
                "Vault folder is not a directory",
            ));
        }

        Ok(canonical)
    }

    fn documents_root(&self) -> Result<PathBuf, StorageError> {
        let vault = self.vault_root()?;
        let documents = vault.join("documents");

        if !documents.exists() {
            return Err(StorageError::not_found("Documents folder does not exist"));
        }

        let canonical = self.canonicalize_existing(&documents)?;
        self.ensure_inside(&canonical, &vault)?;

        if !canonical.is_dir() {
            return Err(StorageError::not_a_directory(
                "Documents folder is not a directory",
            ));
        }

        Ok(canonical)
    }

    fn ensure_trash_root(&self) -> Result<PathBuf, StorageError> {
        self.ensure_vault_child("trash")
    }

    /// Logical relative path. Rejects absolute paths and `..` before any
    /// filesystem access. `.` components are dropped.
    fn normalize_logical(&self, relative_path: &str) -> Result<String, StorageError> {
        let path = Path::new(relative_path);

        if path.is_absolute() {
            return Err(StorageError::invalid_path("Absolute paths are not allowed"));
        }

        let mut clean = PathBuf::new();

        for component in path.components() {
            match component {
                Component::Normal(value) => {
                    let name = value.to_string_lossy();
                    validate_item_name(&name, "Invalid path")?;
                    clean.push(value);
                }
                Component::CurDir => {}
                Component::ParentDir => {
                    return Err(StorageError::path_traversal(
                        "Parent directory traversal is not allowed",
                    ));
                }
                Component::RootDir | Component::Prefix(_) => {
                    return Err(StorageError::invalid_path("Invalid path"));
                }
            }
        }

        Ok(clean
            .components()
            .map(|component| component.as_os_str().to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("/"))
    }

    fn join_relative(&self, relative_path: &str, name: &str) -> String {
        if relative_path.trim().is_empty() {
            name.to_string()
        } else {
            format!("{}/{}", relative_path.trim_matches('/'), name)
        }
    }

    fn parent_logical(logical: &str) -> String {
        Path::new(logical)
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    fn parse_location(value: &str) -> Result<FsLocation, StorageError> {
        let value = value.trim();

        if value.is_empty() {
            return Err(StorageError::invalid_path("Location is required"));
        }

        if value.starts_with('/')
            || value.starts_with('\\')
            || value.contains("..")
            || value.contains('/')
            || value.contains('\\')
            || value.contains('\0')
        {
            return Err(StorageError::invalid_path(
                "Location must be a logical name",
            ));
        }

        match value {
            "drive" => Ok(FsLocation::Drive),
            "documents" => Ok(FsLocation::Documents),
            "downloads" => Ok(FsLocation::Downloads),
            "this-mac" => Ok(FsLocation::ThisMac),
            "recents" => Ok(FsLocation::Recents),
            "trash" => Ok(FsLocation::Trash),
            _ => Err(StorageError::invalid_path("Unknown location")),
        }
    }

    fn local_folder_root(&self, folder: LocalFolder) -> Result<PathBuf, StorageError> {
        let (override_path, label, fallback) = match folder {
            LocalFolder::Documents => (
                self.documents_override.as_ref(),
                "Documents",
                dirs::document_dir(),
            ),
            LocalFolder::Downloads => (
                self.downloads_override.as_ref(),
                "Downloads",
                dirs::download_dir(),
            ),
        };

        let path = match override_path {
            Some(path) => path.clone(),
            None => fallback.ok_or_else(|| {
                StorageError::not_found(format!("{label} folder is not available"))
            })?,
        };

        if fs::symlink_metadata(&path).is_err() {
            return Err(StorageError::not_found(format!(
                "{label} folder is not available"
            )));
        }

        let canonical = self.canonicalize_existing(&path)?;

        if !canonical.is_dir() {
            return Err(StorageError::not_a_directory(format!(
                "{label} is not a folder"
            )));
        }

        Ok(canonical)
    }

    /// Map a logical location and relative path onto one allowlisted root.
    /// This Mac is not a filesystem root: its first component must be
    /// Documents, Downloads, or ARXSHIP-Vault.
    fn scope(&self, location: &str, relative_path: &str) -> Result<LocationScope, StorageError> {
        let parsed = Self::parse_location(location)?;
        let logical_input = self.normalize_logical(relative_path)?;

        match parsed {
            FsLocation::Drive => {
                let root = self.documents_root()?;
                Ok(LocationScope {
                    root,
                    inner: logical_input.clone(),
                    logical: logical_input,
                })
            }
            FsLocation::Documents => {
                let root = self.local_folder_root(LocalFolder::Documents)?;
                Ok(LocationScope {
                    root,
                    inner: logical_input.clone(),
                    logical: logical_input,
                })
            }
            FsLocation::Downloads => {
                let root = self.local_folder_root(LocalFolder::Downloads)?;
                Ok(LocationScope {
                    root,
                    inner: logical_input.clone(),
                    logical: logical_input,
                })
            }
            FsLocation::ThisMac => self.this_mac_scope(&logical_input),
            FsLocation::Recents | FsLocation::Trash => Err(StorageError::unsupported(
                "This location does not browse the filesystem",
            )),
        }
    }

    fn this_mac_scope(&self, logical: &str) -> Result<LocationScope, StorageError> {
        if logical.is_empty() {
            return Err(StorageError::unsupported(
                "Open Documents, Downloads, or ARXSHIP Vault",
            ));
        }

        let (head, rest) = match logical.split_once('/') {
            Some((head, rest)) => (head, rest),
            None => (logical, ""),
        };

        let root = match head {
            "Documents" => self.local_folder_root(LocalFolder::Documents)?,
            "Downloads" => self.local_folder_root(LocalFolder::Downloads)?,
            "ARXSHIP-Vault" => self.vault_root()?,
            _ => {
                return Err(StorageError::invalid_path(
                    "Location is not available on This Mac",
                ));
            }
        };

        let logical = if rest.is_empty() {
            head.to_string()
        } else {
            format!("{head}/{rest}")
        };

        Ok(LocationScope {
            root,
            inner: rest.to_string(),
            logical,
        })
    }

    fn is_this_mac_anchor(location: &str, logical: &str) -> bool {
        location == "this-mac" && matches!(logical, "Documents" | "Downloads" | "ARXSHIP-Vault")
    }

    fn reject_anchor(&self, location: &str, relative_path: &str) -> Result<(), StorageError> {
        let logical = self.normalize_logical(relative_path)?;

        if Self::is_this_mac_anchor(location, &logical) {
            return Err(StorageError::unsupported(
                "This location cannot be renamed, moved, or deleted",
            ));
        }

        Ok(())
    }

    fn confine_directory(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<(PathBuf, String, PathBuf), StorageError> {
        let scope = self.scope(location, relative_path)?;
        let joined = if scope.inner.is_empty() {
            scope.root.clone()
        } else {
            scope.root.join(&scope.inner)
        };

        let canonical = self.canonicalize_existing(&joined)?;
        self.ensure_inside(&canonical, &scope.root)?;

        if !canonical.is_dir() {
            return Err(StorageError::not_a_directory("Path is not a folder"));
        }

        Ok((canonical, scope.logical, scope.root))
    }

    /// Resolve a logical item to its directory entry and canonical target.
    /// The canonical target must stay inside that location's allowlisted root.
    fn confined_entry(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<ConfinedEntry, StorageError> {
        let scope = self.scope(location, relative_path)?;

        if scope.inner.is_empty() {
            if scope.logical.is_empty() {
                return Err(StorageError::invalid_path("Path does not refer to an item"));
            }

            return Ok(ConfinedEntry {
                entry: scope.root.clone(),
                canonical: scope.root.clone(),
                logical: scope.logical.clone(),
                name: scope.logical,
                parent: scope.root,
                parent_logical: String::new(),
            });
        }

        let name = Path::new(&scope.inner)
            .file_name()
            .ok_or_else(|| StorageError::invalid_path("Invalid item name"))?
            .to_string_lossy()
            .to_string();

        let parent_inner = Self::parent_logical(&scope.inner);
        let parent_logical = Self::parent_logical(&scope.logical);
        let parent_path = if parent_inner.is_empty() {
            scope.root.clone()
        } else {
            scope.root.join(&parent_inner)
        };
        let parent = self.canonicalize_existing(&parent_path)?;
        self.ensure_inside(&parent, &scope.root)?;

        if !parent.is_dir() {
            return Err(StorageError::not_a_directory("Path is not a folder"));
        }

        let entry = parent.join(&name);

        if fs::symlink_metadata(&entry).is_err() {
            return Err(StorageError::not_found("Item does not exist"));
        }

        let canonical = self.canonicalize_existing(&entry)?;
        self.ensure_inside(&canonical, &scope.root)?;

        Ok(ConfinedEntry {
            entry,
            canonical,
            logical: scope.logical,
            name,
            parent,
            parent_logical,
        })
    }

    /// Canonical child of an already-confined directory.
    /// Outside symlinks and broken links are omitted.
    fn confined_child(&self, root: &Path, directory: &Path, name: &str) -> Option<PathBuf> {
        let entry = directory.join(name);

        if fs::symlink_metadata(&entry).is_err() {
            return None;
        }

        let canonical = fs::canonicalize(&entry).ok()?;

        if self.ensure_inside(&canonical, root).is_err() {
            return None;
        }

        Some(canonical)
    }

    fn describe(
        &self,
        canonical: &Path,
        name: &str,
        relative_path: &str,
    ) -> Result<FileSystemItem, StorageError> {
        let metadata =
            fs::metadata(canonical).map_err(|err| map_io(err, "Failed to read item metadata"))?;

        let kind = if metadata.is_dir() {
            "folder".to_string()
        } else {
            "file".to_string()
        };

        let extension = Path::new(name)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_string();

        Ok(FileSystemItem {
            name: name.to_string(),
            relative_path: relative_path.to_string(),
            kind,
            size_bytes: if metadata.is_file() {
                metadata.len()
            } else {
                0
            },
            extension,
            modified_unix: Self::unix_time(metadata.modified()).unwrap_or(0),
            created_unix: Self::unix_time(metadata.created()),
        })
    }

    fn is_hidden(name: &str) -> bool {
        name.starts_with('.')
    }

    fn validate_import_source(&self, source_path: &str) -> Result<PathBuf, StorageError> {
        if source_path.trim().is_empty() {
            return Err(StorageError::invalid_path("Source path is empty"));
        }

        let path = Path::new(source_path);

        if !path.is_absolute() {
            return Err(StorageError::invalid_path(
                "Import source must be an absolute path",
            ));
        }

        let canonical = fs::canonicalize(path).map_err(|err| {
            if err.kind() == ErrorKind::NotFound {
                StorageError::not_found("Source file does not exist")
            } else {
                StorageError::io(format!("Failed to resolve import source: {err}"))
            }
        })?;

        if !canonical.is_file() {
            return Err(StorageError::not_a_file("Only files can be imported"));
        }

        Ok(canonical)
    }

    /// Recreate a missing original parent as real directories under the
    /// location root. An intermediate symlink that leaves that root fails.
    fn ensure_restored_parent(
        &self,
        location: &str,
        parent_logical: &str,
    ) -> Result<PathBuf, StorageError> {
        let scope = self.scope(location, parent_logical)?;
        let root = scope.root;

        if scope.inner.is_empty() {
            return Ok(root);
        }

        let mut current = root.clone();

        for component in Path::new(&scope.inner).components() {
            let Component::Normal(part) = component else {
                return Err(StorageError::path_traversal(
                    "Parent directory traversal is not allowed",
                ));
            };

            let part = part.to_string_lossy().to_string();
            validate_item_name(&part, "Invalid folder name")?;

            let next = current.join(&part);

            match fs::symlink_metadata(&next) {
                Ok(_) => {
                    let canonical = self.canonicalize_existing(&next)?;
                    self.ensure_inside(&canonical, &root)?;

                    if !canonical.is_dir() {
                        return Err(StorageError::not_a_directory(
                            "Original location is not a folder",
                        ));
                    }

                    current = canonical;
                }
                Err(err) if err.kind() == ErrorKind::NotFound => {
                    fs::create_dir(&next).map_err(|create_err| {
                        map_io(create_err, "Failed to restore original folder")
                    })?;
                    let canonical = self.canonicalize_existing(&next)?;
                    self.ensure_inside(&canonical, &root)?;
                    current = canonical;
                }
                Err(err) => {
                    return Err(StorageError::io(format!(
                        "Failed to restore original folder: {err}"
                    )));
                }
            }
        }

        Ok(current)
    }

    fn read_manifest(&self) -> Result<BTreeMap<String, String>, StorageError> {
        let trash = self.ensure_trash_root()?;
        let path = trash.join(".manifest.json");

        if fs::symlink_metadata(&path).is_err() {
            return Ok(BTreeMap::new());
        }

        let canonical = self.canonicalize_existing(&path)?;
        self.ensure_inside(&canonical, &trash)?;

        if !canonical.is_file() {
            return Err(StorageError::invalid_path("Trash manifest is not a file"));
        }

        let raw = fs::read_to_string(&canonical)
            .map_err(|err| map_io(err, "Failed to read trash manifest"))?;

        serde_json::from_str(&raw).map_err(|_| StorageError::io("Failed to parse trash manifest"))
    }

    fn write_manifest(&self, manifest: &BTreeMap<String, String>) -> Result<(), StorageError> {
        let trash = self.ensure_trash_root()?;
        let path = trash.join(".manifest.json");

        if let Ok(meta) = fs::symlink_metadata(&path) {
            if meta.file_type().is_symlink() {
                return Err(StorageError::outside_root(
                    "Trash manifest must not be a symlink",
                ));
            }
        }

        let json = serde_json::to_string_pretty(manifest)
            .map_err(|_| StorageError::io("Failed to serialize trash manifest"))?;

        fs::write(&path, json).map_err(|err| map_io(err, "Failed to write trash manifest"))
    }

    fn encode_origin(location: &str, logical: &str) -> String {
        format!("loc:{location}:{logical}")
    }

    fn decode_origin(value: &str) -> (String, String) {
        if let Some(rest) = value.strip_prefix("loc:") {
            if let Some((location, path)) = rest.split_once(':') {
                if matches!(location, "drive" | "documents" | "downloads" | "this-mac") {
                    return (location.to_string(), path.to_string());
                }
            }
        }

        ("drive".to_string(), value.to_string())
    }

    fn recents_file(&self) -> Result<PathBuf, StorageError> {
        let metadata = self.ensure_vault_child("metadata")?;
        let path = metadata.join("recents.json");

        if let Ok(meta) = fs::symlink_metadata(&path) {
            if meta.file_type().is_symlink() {
                return Err(StorageError::outside_root(
                    "Recents store must not be a symlink",
                ));
            }

            let canonical = self.canonicalize_existing(&path)?;
            self.ensure_inside(&canonical, &metadata)?;
        }

        Ok(path)
    }

    fn read_recents(&self) -> Result<Vec<RecentRecord>, StorageError> {
        let path = self.recents_file()?;

        if fs::symlink_metadata(&path).is_err() {
            return Ok(Vec::new());
        }

        let raw = fs::read_to_string(&path).map_err(|err| map_io(err, "Failed to read recents"))?;

        serde_json::from_str(&raw).map_err(|_| StorageError::io("Failed to parse recents"))
    }

    fn write_recents(&self, records: &[RecentRecord]) -> Result<(), StorageError> {
        let path = self.recents_file()?;
        let json = serde_json::to_string_pretty(records)
            .map_err(|_| StorageError::io("Failed to serialize recents"))?;

        fs::write(&path, json).map_err(|err| map_io(err, "Failed to write recents"))
    }

    fn record_recent(&self, logical: &str) -> Result<(), StorageError> {
        let entry = self.confined_entry("drive", logical)?;

        if !entry.canonical.is_file() {
            return Ok(());
        }

        let extension = Path::new(&entry.name)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_string();

        let opened_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);

        let mut records = self.read_recents()?;
        records.retain(|record| record.relative_path != entry.logical);
        records.insert(
            0,
            RecentRecord {
                relative_path: entry.logical,
                name: entry.name,
                extension,
                opened_unix,
            },
        );
        records.truncate(RECENTS_LIMIT);
        self.write_recents(&records)
    }

    fn list_recent_items(&self) -> Result<Vec<FileSystemItem>, StorageError> {
        let records = self.read_recents()?;
        let mut items = Vec::new();

        for record in records {
            let Ok(entry) = self.confined_entry("drive", &record.relative_path) else {
                continue;
            };

            if !entry.canonical.is_file() {
                continue;
            }

            items.push(self.describe(&entry.canonical, &entry.name, &entry.logical)?);
        }

        Ok(items)
    }

    fn list_this_mac(&self) -> Result<Vec<FileSystemItem>, StorageError> {
        let entries = [
            (
                "Documents",
                "Documents",
                self.local_folder_root(LocalFolder::Documents),
            ),
            (
                "Downloads",
                "Downloads",
                self.local_folder_root(LocalFolder::Downloads),
            ),
            ("ARXSHIP Vault", "ARXSHIP-Vault", self.vault_root()),
        ];

        let mut items = Vec::new();

        for (name, relative_path, root) in entries {
            let Ok(root) = root else {
                continue;
            };

            items.push(self.describe(&root, name, relative_path)?);
        }

        if items.is_empty() {
            return Err(StorageError::not_found("No locations are available"));
        }

        self.sort_items(&mut items);
        Ok(items)
    }

    fn sort_items(&self, items: &mut [FileSystemItem]) {
        items.sort_by(|a, b| {
            if a.kind != b.kind {
                return if a.kind == "folder" {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                };
            }

            a.name.to_lowercase().cmp(&b.name.to_lowercase())
        });
    }

    fn search_tree(
        &self,
        root: &Path,
        prefix: &str,
        needle: &str,
    ) -> Result<Vec<FileSystemItem>, StorageError> {
        let mut results = Vec::new();
        let mut stack = vec![(root.to_path_buf(), prefix.to_string())];
        let mut seen = HashSet::new();

        while let Some((directory, base_relative)) = stack.pop() {
            if !seen.insert(directory.clone()) {
                continue;
            }

            let entries =
                fs::read_dir(&directory).map_err(|err| map_io(err, "Failed to read directory"))?;

            for entry in entries {
                let entry = entry.map_err(|err| StorageError::io(err.to_string()))?;
                let name = entry.file_name().to_string_lossy().to_string();

                if Self::is_hidden(&name) {
                    continue;
                }

                let Some(canonical) = self.confined_child(root, &directory, &name) else {
                    continue;
                };

                let relative = self.join_relative(&base_relative, &name);

                if canonical.is_dir() {
                    stack.push((canonical.clone(), relative.clone()));
                }

                if name.to_lowercase().contains(needle) {
                    results.push(self.describe(&canonical, &name, &relative)?);
                }
            }
        }

        Ok(results)
    }

    fn sidecar_name(
        &self,
        location: &str,
        logical: &str,
        extension: &str,
    ) -> Result<String, StorageError> {
        let encoded = format!("{location}__{}", logical.replace('/', "__"));
        let stem = Path::new(&encoded)
            .file_stem()
            .ok_or_else(|| StorageError::invalid_name("Invalid file name"))?
            .to_string_lossy()
            .to_string();

        validate_item_name(&stem, "Invalid file name")?;

        let file_name = format!("{stem}.{extension}");
        validate_item_name(&file_name, "Invalid file name")?;

        Ok(file_name)
    }

    fn list_real_directory(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<Vec<FileSystemItem>, StorageError> {
        let (directory, logical_base, root) = self.confine_directory(location, relative_path)?;
        let entries =
            fs::read_dir(&directory).map_err(|err| map_io(err, "Failed to read directory"))?;
        let mut items = Vec::new();

        for entry in entries {
            let entry = entry.map_err(|err| StorageError::io(err.to_string()))?;
            let name = entry.file_name().to_string_lossy().to_string();

            if Self::is_hidden(&name) {
                continue;
            }

            let Some(canonical) = self.confined_child(&root, &directory, &name) else {
                continue;
            };

            let relative = self.join_relative(&logical_base, &name);
            items.push(self.describe(&canonical, &name, &relative)?);
        }

        self.sort_items(&mut items);
        Ok(items)
    }
}

impl StorageBackend for LocalStorageBackend {
    fn initialize(&self) -> Result<String, StorageError> {
        fs::create_dir_all(&self.vault_root)
            .map_err(|err| map_io(err, "Failed to create vault"))?;

        let vault = self.vault_root()?;

        for dir in ["documents", "extracted", "metadata", "trash"] {
            let path = vault.join(dir);

            if !path.exists() {
                fs::create_dir(&path)
                    .map_err(|err| map_io(err, "Failed to create vault folder"))?;
            }

            let canonical = self.canonicalize_existing(&path)?;
            self.ensure_inside(&canonical, &vault)?;

            if !canonical.is_dir() {
                return Err(StorageError::not_a_directory(
                    "Vault folder is not a directory",
                ));
            }
        }

        Ok("ARXSHIP-Vault".to_string())
    }

    fn list_documents(&self) -> Result<Vec<String>, StorageError> {
        let root = match self.documents_root() {
            Ok(root) => root,
            Err(err) if err.code == "not_found" => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };

        let entries = fs::read_dir(&root).map_err(|err| map_io(err, "Failed to read documents"))?;
        let mut files = Vec::new();

        for entry in entries {
            let entry = entry.map_err(|err| StorageError::io(err.to_string()))?;
            let name = entry.file_name().to_string_lossy().to_string();

            if Self::is_hidden(&name) {
                continue;
            }

            let Some(canonical) = self.confined_child(&root, &root, &name) else {
                continue;
            };

            if canonical.is_file() {
                files.push(name);
            }
        }

        files.sort();
        Ok(files)
    }

    fn list_directory(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<Vec<FileSystemItem>, StorageError> {
        match Self::parse_location(location)? {
            FsLocation::Recents => {
                let logical = self.normalize_logical(relative_path)?;

                if !logical.is_empty() {
                    return Err(StorageError::invalid_path("Recents has no subfolders"));
                }

                self.list_recent_items()
            }
            FsLocation::Trash => Err(StorageError::unsupported(
                "Open Trash to view deleted items",
            )),
            FsLocation::ThisMac => {
                let logical = self.normalize_logical(relative_path)?;

                if logical.is_empty() {
                    return self.list_this_mac();
                }

                self.list_real_directory(location, &logical)
            }
            FsLocation::Drive | FsLocation::Documents | FsLocation::Downloads => {
                self.list_real_directory(location, relative_path)
            }
        }
    }

    fn create_folder(
        &self,
        location: &str,
        relative_path: &str,
        name: &str,
    ) -> Result<String, StorageError> {
        let name = validate_item_name(name, "Folder name cannot be empty")?;
        let (parent, parent_logical, _) = self.confine_directory(location, relative_path)?;
        let folder = parent.join(&name);

        if fs::symlink_metadata(&folder).is_ok() {
            return Err(StorageError::already_exists(
                "A file or folder with this name already exists",
            ));
        }

        fs::create_dir(&folder).map_err(|err| map_io(err, "Failed to create folder"))?;

        Ok(self.join_relative(&parent_logical, &name))
    }

    fn rename(
        &self,
        location: &str,
        relative_path: &str,
        new_name: &str,
    ) -> Result<String, StorageError> {
        let new_name = validate_item_name(new_name, "New name cannot be empty")?;
        self.reject_anchor(location, relative_path)?;
        let entry = self.confined_entry(location, relative_path)?;
        let destination = entry.parent.join(&new_name);

        if fs::symlink_metadata(&destination).is_ok() {
            return Err(StorageError::already_exists(
                "An item with this name already exists",
            ));
        }

        fs::rename(&entry.entry, &destination)
            .map_err(|err| map_io(err, "Failed to rename item"))?;

        Ok(self.join_relative(&entry.parent_logical, &new_name))
    }

    fn move_item(
        &self,
        location: &str,
        source_relative_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, StorageError> {
        // Reject a bad destination before probing the source, so a
        // traversal path cannot depend on whether the source exists.
        let (destination_directory, destination_logical, _) =
            self.confine_directory(location, destination_relative_path)?;
        self.reject_anchor(location, source_relative_path)?;
        let entry = self.confined_entry(location, source_relative_path)?;

        if entry.canonical.is_dir()
            && (destination_directory == entry.canonical
                || destination_directory.starts_with(&entry.canonical))
        {
            return Err(StorageError::invalid_path(
                "Cannot move a folder into itself",
            ));
        }

        if entry.parent == destination_directory {
            return Ok(entry.logical);
        }

        let destination = destination_directory.join(&entry.name);

        if fs::symlink_metadata(&destination).is_ok() {
            return Err(StorageError::already_exists(
                "An item with this name already exists in the destination",
            ));
        }

        fs::rename(&entry.entry, &destination).map_err(|err| map_io(err, "Failed to move item"))?;

        Ok(self.join_relative(&destination_logical, &entry.name))
    }

    fn delete_to_trash(&self, location: &str, relative_path: &str) -> Result<String, StorageError> {
        self.reject_anchor(location, relative_path)?;
        let entry = self.confined_entry(location, relative_path)?;
        let trash = self.ensure_trash_root()?;
        let candidate = unique_child_name(&trash, &entry.name);
        let destination = trash.join(&candidate);

        if destination.parent() != Some(trash.as_path()) {
            return Err(StorageError::outside_root(
                "Path is outside the allowed root",
            ));
        }

        let mut manifest = self.read_manifest()?;
        manifest.insert(
            candidate.clone(),
            Self::encode_origin(location, &entry.logical),
        );
        self.write_manifest(&manifest)?;

        if let Err(err) = fs::rename(&entry.entry, &destination) {
            manifest.remove(&candidate);
            let _ = self.write_manifest(&manifest);
            return Err(map_io(err, "Failed to move item to trash"));
        }

        Ok(entry.name)
    }

    fn list_trash(&self) -> Result<Vec<TrashItem>, StorageError> {
        let trash = self.ensure_trash_root()?;
        let vault = self.vault_root()?;
        let manifest = self.read_manifest()?;
        let entries = fs::read_dir(&trash).map_err(|err| map_io(err, "Failed to read trash"))?;
        let mut items = Vec::new();

        for entry in entries {
            let entry = entry.map_err(|err| StorageError::io(err.to_string()))?;
            let name = entry.file_name().to_string_lossy().to_string();

            if Self::is_hidden(&name) {
                continue;
            }

            let path = trash.join(&name);
            let canonical = match self.canonicalize_existing(&path) {
                Ok(canonical) => canonical,
                Err(_) => continue,
            };

            if self.ensure_inside(&canonical, &vault).is_err() {
                continue;
            }

            let metadata = fs::metadata(&canonical)
                .map_err(|err| map_io(err, "Failed to read item metadata"))?;
            let raw = manifest.get(&name).cloned().unwrap_or_default();
            let (location, original_path) = Self::decode_origin(&raw);

            items.push(TrashItem {
                name,
                location,
                original_path,
                kind: if metadata.is_dir() {
                    "folder".to_string()
                } else {
                    "file".to_string()
                },
                size_bytes: if metadata.is_file() {
                    metadata.len()
                } else {
                    0
                },
                modified_unix: Self::unix_time(metadata.modified()).unwrap_or(0),
            });
        }

        items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

        Ok(items)
    }

    fn restore_from_trash(&self, trash_name: &str) -> Result<String, StorageError> {
        let name = validate_item_name(trash_name, "Trash item name cannot be empty")?;
        let trash = self.ensure_trash_root()?;
        let vault = self.vault_root()?;
        let source = trash.join(&name);

        if fs::symlink_metadata(&source).is_err() {
            return Err(StorageError::not_found("Trash item does not exist"));
        }

        let canonical = self.canonicalize_existing(&source)?;
        self.ensure_inside(&canonical, &vault)?;

        let mut manifest = self.read_manifest()?;
        let raw = manifest.get(&name).cloned().ok_or_else(|| {
            StorageError::not_found("No original location recorded for this item")
        })?;
        let (location, original_path) = Self::decode_origin(&raw);
        let original_logical = self.normalize_logical(&original_path)?;

        if original_logical.is_empty() {
            return Err(StorageError::invalid_path("Original location is invalid"));
        }

        let parent_logical = Self::parent_logical(&original_logical);
        let parent = self.ensure_restored_parent(&location, &parent_logical)?;
        let candidate = unique_child_name(&parent, &name);
        let destination = parent.join(&candidate);

        fs::rename(&source, &destination).map_err(|err| map_io(err, "Failed to restore item"))?;

        manifest.remove(&name);
        self.write_manifest(&manifest)?;

        Ok(self.join_relative(&parent_logical, &candidate))
    }

    fn search(&self, location: &str, query: &str) -> Result<Vec<FileSystemItem>, StorageError> {
        let needle = query.trim().to_lowercase();

        if needle.is_empty() {
            return Ok(Vec::new());
        }

        let mut results = match Self::parse_location(location)? {
            FsLocation::Recents => {
                let mut items = self.list_recent_items()?;
                items.retain(|item| {
                    item.name.to_lowercase().contains(&needle)
                        || item.relative_path.to_lowercase().contains(&needle)
                });
                return Ok(items);
            }
            FsLocation::Trash => {
                return Err(StorageError::unsupported(
                    "Search Trash from the Trash view",
                ));
            }
            FsLocation::ThisMac => {
                let mut items = Vec::new();

                if let Ok(root) = self.local_folder_root(LocalFolder::Documents) {
                    items.extend(self.search_tree(&root, "Documents", &needle)?);
                }

                if let Ok(root) = self.local_folder_root(LocalFolder::Downloads) {
                    items.extend(self.search_tree(&root, "Downloads", &needle)?);
                }

                if let Ok(root) = self.vault_root() {
                    items.extend(self.search_tree(&root, "ARXSHIP-Vault", &needle)?);
                }

                items
            }
            FsLocation::Drive => {
                let root = match self.documents_root() {
                    Ok(root) => root,
                    Err(err) if err.code == "not_found" => return Ok(Vec::new()),
                    Err(err) => return Err(err),
                };
                self.search_tree(&root, "", &needle)?
            }
            FsLocation::Documents => {
                let root = self.local_folder_root(LocalFolder::Documents)?;
                self.search_tree(&root, "", &needle)?
            }
            FsLocation::Downloads => {
                let root = self.local_folder_root(LocalFolder::Downloads)?;
                self.search_tree(&root, "", &needle)?
            }
        };

        results.sort_by(|a, b| {
            if a.kind != b.kind {
                return if a.kind == "folder" {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                };
            }

            a.relative_path
                .to_lowercase()
                .cmp(&b.relative_path.to_lowercase())
        });

        Ok(results)
    }

    fn metadata(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<FileSystemItem, StorageError> {
        let logical = self.normalize_logical(relative_path)?;

        if logical.is_empty() {
            if Self::parse_location(location)? == FsLocation::ThisMac {
                return Err(StorageError::unsupported(
                    "Open Documents, Downloads, or ARXSHIP Vault",
                ));
            }

            let (canonical, _, _) = self.confine_directory(location, "")?;
            let label = match location {
                "documents" => "Documents",
                "downloads" => "Downloads",
                _ => "ARXSHIP Drive",
            };
            return self.describe(&canonical, label, "");
        }

        let entry = self.confined_entry(location, &logical)?;
        self.describe(&entry.canonical, &entry.name, &entry.logical)
    }

    fn import_file(
        &self,
        location: &str,
        source_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, StorageError> {
        let (destination_directory, destination_logical, _) =
            self.confine_directory(location, destination_relative_path)?;
        let source = self.validate_import_source(source_path)?;

        let file_name = source
            .file_name()
            .ok_or_else(|| StorageError::invalid_name("Invalid file name"))?
            .to_string_lossy()
            .to_string();

        validate_item_name(&file_name, "Invalid file name")?;

        let candidate = unique_child_name(&destination_directory, &file_name);
        let destination = destination_directory.join(&candidate);

        fs::copy(&source, &destination).map_err(|err| map_io(err, "Failed to import document"))?;

        Ok(self.join_relative(&destination_logical, &candidate))
    }

    fn prepare_open(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<OpenIntent, StorageError> {
        let parsed = Self::parse_location(location)?;
        let logical = self.normalize_logical(relative_path)?;

        if parsed == FsLocation::Recents {
            return self.prepare_open("drive", &logical);
        }

        if logical.is_empty() {
            if parsed == FsLocation::ThisMac {
                return Ok(OpenIntent::Navigate {
                    relative_path: String::new(),
                });
            }

            self.confine_directory(location, "")?;
            return Ok(OpenIntent::Navigate {
                relative_path: String::new(),
            });
        }

        let entry = self.confined_entry(location, &logical)?;

        if entry.canonical.is_dir() {
            Ok(OpenIntent::Navigate {
                relative_path: entry.logical,
            })
        } else if entry.canonical.is_file() {
            Ok(OpenIntent::OpenFile {
                path: entry.canonical,
                relative_path: entry.logical,
            })
        } else {
            Err(StorageError::unsupported("Item cannot be opened"))
        }
    }

    fn read_file_bytes(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<Vec<u8>, StorageError> {
        let entry = self.confined_entry(location, relative_path)?;

        if !entry.canonical.is_file() {
            return Err(StorageError::not_a_file("Document is not a file"));
        }

        fs::read(&entry.canonical).map_err(|err| map_io(err, "Failed to read document"))
    }

    fn write_extracted_text(
        &self,
        location: &str,
        relative_path: &str,
        text: &str,
    ) -> Result<String, StorageError> {
        let entry = self.confined_entry(location, relative_path)?;

        if !entry.canonical.is_file() {
            return Err(StorageError::not_a_file("Extraction requires a file"));
        }

        let extracted_dir = self.ensure_vault_child("extracted")?;
        let metadata_dir = self.ensure_vault_child("metadata")?;
        let text_name = self.sidecar_name(location, &entry.logical, "txt")?;
        let metadata_name = self.sidecar_name(location, &entry.logical, "json")?;
        let text_path = extracted_dir.join(&text_name);
        let metadata_path = metadata_dir.join(&metadata_name);

        fs::write(&text_path, text).map_err(|err| map_io(err, "Failed to save extracted text"))?;

        let metadata = fs::metadata(&entry.canonical)
            .map_err(|err| map_io(err, "Failed to read document metadata"))?;

        let extension = Path::new(&entry.name)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_string();

        let logical_text_path = format!("extracted/{text_name}");

        let record = DocumentMetadata {
            file_name: entry.logical,
            size_bytes: metadata.len(),
            extension,
            extracted_text_path: logical_text_path.clone(),
        };

        let json = serde_json::to_string_pretty(&record)
            .map_err(|_| StorageError::io("Failed to serialize metadata"))?;

        fs::write(&metadata_path, json).map_err(|err| map_io(err, "Failed to save metadata"))?;

        Ok(logical_text_path)
    }

    fn note_opened_file(&self, canonical_path: &Path) -> Result<(), StorageError> {
        let root = match self.documents_root() {
            Ok(root) => root,
            Err(_) => return Ok(()),
        };

        if self.ensure_inside(canonical_path, &root).is_err() {
            return Ok(());
        }

        let relative = canonical_path.strip_prefix(&root).unwrap_or(Path::new(""));
        let logical = relative.to_string_lossy().replace('\\', "/");

        if logical.is_empty() {
            return Ok(());
        }

        self.record_recent(&logical)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestVault {
        root: PathBuf,
    }

    impl TestVault {
        fn new() -> (Self, LocalStorageBackend) {
            let unique = format!(
                "arxship-test-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::SeqCst)
            );

            let root = std::env::temp_dir().join(unique);
            let backend = LocalStorageBackend::with_root(root.clone());
            backend.initialize().expect("initialize vault");

            (Self { root }, backend)
        }
    }

    impl Drop for TestVault {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn write_source(dir: &Path, name: &str, content: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, content).expect("write source file");
        path
    }

    fn assert_code<T>(result: Result<T, StorageError>, expected: &str) {
        match result {
            Err(err) => assert_eq!(err.code, expected, "{}", err.message),
            Ok(_) => panic!("expected an error"),
        }
    }

    #[test]
    fn create_rename_move_delete_restore_roundtrip() {
        let (_vault, backend) = TestVault::new();

        let created = backend.create_folder("drive", "", "Finance").unwrap();
        assert_eq!(created, "Finance");

        let imported = backend
            .import_file(
                "drive",
                write_source(&std::env::temp_dir(), "qa-report.txt", b"hello")
                    .to_str()
                    .unwrap(),
                "Finance",
            )
            .unwrap();
        assert_eq!(imported, "Finance/qa-report.txt");

        let renamed = backend
            .rename("drive", "Finance/qa-report.txt", "renamed.txt")
            .unwrap();
        assert_eq!(renamed, "Finance/renamed.txt");

        backend.create_folder("drive", "", "Archive").unwrap();
        let moved = backend
            .move_item("drive", "Finance/renamed.txt", "Archive")
            .unwrap();
        assert_eq!(moved, "Archive/renamed.txt");

        backend
            .delete_to_trash("drive", "Archive/renamed.txt")
            .unwrap();

        let trash = backend.list_trash().unwrap();
        assert_eq!(trash.len(), 1);
        assert_eq!(trash[0].original_path, "Archive/renamed.txt");

        let restored = backend.restore_from_trash(&trash[0].name).unwrap();
        assert_eq!(restored, "Archive/renamed.txt");
        assert!(backend.list_trash().unwrap().is_empty());

        let items = backend.list_directory("drive", "Archive").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "renamed.txt");
        assert_eq!(items[0].kind, "file");
    }

    #[test]
    fn restore_never_overwrites() {
        let (_vault, backend) = TestVault::new();

        let source = write_source(&std::env::temp_dir(), "dup.txt", b"v1");
        backend
            .import_file("drive", source.to_str().unwrap(), "")
            .unwrap();
        backend.delete_to_trash("drive", "dup.txt").unwrap();

        let source2 = write_source(&std::env::temp_dir(), "dup.txt", b"v2");
        backend
            .import_file("drive", source2.to_str().unwrap(), "")
            .unwrap();

        let trash = backend.list_trash().unwrap();
        let restored = backend.restore_from_trash(&trash[0].name).unwrap();

        assert_eq!(restored, "dup (1).txt");

        let root_items = backend.list_directory("drive", "").unwrap();
        assert_eq!(root_items.len(), 2);

        let original = backend.read_file_bytes("drive", "dup.txt").unwrap();
        assert_eq!(original, b"v2");
    }

    #[test]
    fn import_deduplicates_names() {
        let (_vault, backend) = TestVault::new();

        let source = write_source(&std::env::temp_dir(), "paper.pdf", b"pdf");
        let first = backend
            .import_file("drive", source.to_str().unwrap(), "")
            .unwrap();
        let second = backend
            .import_file("drive", source.to_str().unwrap(), "")
            .unwrap();
        let third = backend
            .import_file("drive", source.to_str().unwrap(), "")
            .unwrap();

        assert_eq!(first, "paper.pdf");
        assert_eq!(second, "paper (1).pdf");
        assert_eq!(third, "paper (2).pdf");
    }

    #[test]
    fn move_guards() {
        let (_vault, backend) = TestVault::new();

        backend.create_folder("drive", "", "A").unwrap();
        backend.create_folder("drive", "A", "B").unwrap();

        assert!(backend.move_item("drive", "A", "A/B").is_err());

        let noop = backend.move_item("drive", "A/B", "A").unwrap();
        assert_eq!(noop, "A/B");

        let source = write_source(&std::env::temp_dir(), "x.txt", b"x");
        backend
            .import_file("drive", source.to_str().unwrap(), "A")
            .unwrap();
        backend
            .import_file("drive", source.to_str().unwrap(), "A/B")
            .unwrap();
        assert!(backend.move_item("drive", "A/x.txt", "A/B").is_err());
    }

    #[test]
    fn search_finds_nested_and_hides_dotfiles() {
        let (_vault, backend) = TestVault::new();

        backend.create_folder("drive", "", "Finance").unwrap();
        backend
            .create_folder("drive", "Finance", "Mutual Funds")
            .unwrap();

        let source = write_source(&std::env::temp_dir(), "Reksadana-2026.txt", b"r");
        backend
            .import_file("drive", source.to_str().unwrap(), "Finance/Mutual Funds")
            .unwrap();

        fs::write(backend.documents_path().join(".DS_Store"), b"junk").unwrap();

        let results = backend.search("drive", "reksadana").unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0].relative_path,
            "Finance/Mutual Funds/Reksadana-2026.txt"
        );

        let folder_results = backend.search("drive", "mutual").unwrap();
        assert_eq!(folder_results.len(), 1);
        assert_eq!(folder_results[0].kind, "folder");

        let root_items = backend.list_directory("drive", "").unwrap();
        assert!(root_items.iter().all(|item| !item.name.starts_with('.')));

        assert!(backend.search("drive", "").unwrap().is_empty());
    }

    #[test]
    fn path_safety_is_enforced() {
        let (_vault, backend) = TestVault::new();

        assert_code(backend.list_directory("drive", "../.."), "path_traversal");
        assert_code(backend.list_directory("drive", "/etc"), "invalid_path");
        assert_code(backend.create_folder("drive", "", "a/b"), "invalid_name");
        assert_code(backend.create_folder("drive", "", ".."), "invalid_name");
        assert_code(backend.create_folder("drive", "", "   "), "invalid_name");
        assert_code(backend.rename("drive", "nope.txt", "x.txt"), "not_found");
    }

    #[test]
    fn metadata_reports_timestamps_and_kind() {
        let (_vault, backend) = TestVault::new();

        let source = write_source(&std::env::temp_dir(), "meta.txt", b"m");
        backend
            .import_file("drive", source.to_str().unwrap(), "")
            .unwrap();

        let meta = backend.metadata("drive", "meta.txt").unwrap();
        assert_eq!(meta.kind, "file");
        assert_eq!(meta.size_bytes, 1);
        assert!(meta.modified_unix > 0);
        assert!(meta.created_unix.is_some());

        backend.create_folder("drive", "", "Dir").unwrap();
        let dir_meta = backend.metadata("drive", "Dir").unwrap();
        assert_eq!(dir_meta.kind, "folder");

        assert_code(backend.metadata("drive", "missing.txt"), "not_found");
    }

    #[test]
    fn rejects_absolute_parent_and_nested_traversal() {
        let (_vault, backend) = TestVault::new();

        assert_code(backend.list_directory("drive", "/etc"), "invalid_path");
        assert_code(backend.metadata("drive", "/tmp/secret"), "invalid_path");
        assert_code(
            backend.create_folder("drive", "/tmp", "Nope"),
            "invalid_path",
        );
        assert_code(backend.rename("drive", "/etc/passwd", "x"), "invalid_path");
        assert_code(
            backend.move_item("drive", "/etc/passwd", ""),
            "invalid_path",
        );
        assert_code(
            backend.delete_to_trash("drive", "/etc/passwd"),
            "invalid_path",
        );
        assert_code(
            backend.read_file_bytes("drive", "/etc/passwd"),
            "invalid_path",
        );

        assert_code(backend.list_directory("drive", ".."), "path_traversal");
        assert_code(backend.list_directory("drive", "../.."), "path_traversal");
        assert_code(
            backend.list_directory("drive", "a/../../etc"),
            "path_traversal",
        );
        assert_code(
            backend.list_directory("drive", "foo/bar/../../../tmp"),
            "path_traversal",
        );
        assert_code(
            backend.create_folder("drive", "a/../../b", "x"),
            "path_traversal",
        );
        assert_code(
            backend.move_item("drive", "a.txt", "../.."),
            "path_traversal",
        );
        assert_code(
            backend.import_file("drive", "/tmp/nope", "../outside"),
            "path_traversal",
        );
        assert_code(backend.prepare_open("drive", "../.."), "path_traversal");
    }

    #[test]
    fn valid_nested_paths_stay_inside_documents() {
        let (_vault, backend) = TestVault::new();

        assert_eq!(backend.create_folder("drive", "", "A").unwrap(), "A");
        assert_eq!(backend.create_folder("drive", "A", "B").unwrap(), "A/B");

        let source = write_source(&std::env::temp_dir(), "nested.txt", b"n");
        let imported = backend
            .import_file("drive", source.to_str().unwrap(), "A/B")
            .unwrap();
        assert_eq!(imported, "A/B/nested.txt");

        let items = backend.list_directory("drive", "A/B").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].relative_path, "A/B/nested.txt");
        assert_eq!(items[0].kind, "file");

        match backend.prepare_open("drive", "A").unwrap() {
            OpenIntent::Navigate { relative_path } => assert_eq!(relative_path, "A"),
            OpenIntent::OpenFile { .. } => panic!("folder was prepared as a file"),
        }

        match backend.prepare_open("drive", "A/B/nested.txt").unwrap() {
            OpenIntent::OpenFile {
                path,
                relative_path,
            } => {
                assert_eq!(relative_path, "A/B/nested.txt");
                let root = backend.documents_root().unwrap();
                assert!(path.starts_with(&root));
                assert!(path.is_file());
            }
            OpenIntent::Navigate { .. } => panic!("file was prepared as a folder"),
        }
    }

    #[test]
    fn rename_move_and_import_destinations_stay_confined() {
        let (_vault, backend) = TestVault::new();

        let source = write_source(&std::env::temp_dir(), "stay.txt", b"s");
        backend
            .import_file("drive", source.to_str().unwrap(), "")
            .unwrap();
        backend.create_folder("drive", "", "Inbox").unwrap();

        assert_code(
            backend.rename("drive", "stay.txt", "../escape"),
            "invalid_name",
        );
        assert_code(backend.rename("drive", "stay.txt", "a/b"), "invalid_name");
        assert_code(
            backend.move_item("drive", "stay.txt", "../escape"),
            "path_traversal",
        );
        assert_code(
            backend.move_item("drive", "stay.txt", "/tmp"),
            "invalid_path",
        );

        let moved = backend.move_item("drive", "stay.txt", "Inbox").unwrap();
        assert_eq!(moved, "Inbox/stay.txt");

        let again = write_source(&std::env::temp_dir(), "other.txt", b"o");
        assert_code(
            backend.import_file("drive", again.to_str().unwrap(), ".."),
            "path_traversal",
        );
        assert_code(
            backend.import_file("drive", again.to_str().unwrap(), "/tmp"),
            "invalid_path",
        );
        assert_code(
            backend.import_file("drive", "relative.txt", ""),
            "invalid_path",
        );
        assert_code(
            backend.import_file("drive", backend.documents_path().to_str().unwrap(), ""),
            "not_a_file",
        );

        let imported = backend
            .import_file("drive", again.to_str().unwrap(), "Inbox")
            .unwrap();
        assert_eq!(imported, "Inbox/other.txt");
    }

    #[test]
    fn restore_rejects_manifest_traversal() {
        let (_vault, backend) = TestVault::new();

        let source = write_source(&std::env::temp_dir(), "putback.txt", b"p");
        backend
            .import_file("drive", source.to_str().unwrap(), "")
            .unwrap();
        backend.delete_to_trash("drive", "putback.txt").unwrap();

        let trash_name = backend.list_trash().unwrap()[0].name.clone();
        let mut manifest = backend.read_manifest().unwrap();
        manifest.insert(trash_name.clone(), "../../etc/passwd".to_string());
        backend.write_manifest(&manifest).unwrap();

        assert_code(backend.restore_from_trash(&trash_name), "path_traversal");

        manifest.insert(trash_name.clone(), "/etc/passwd".to_string());
        backend.write_manifest(&manifest).unwrap();
        assert_code(backend.restore_from_trash(&trash_name), "invalid_path");

        assert_eq!(backend.list_trash().unwrap().len(), 1);
    }

    struct TestPlaces {
        root: PathBuf,
        documents: PathBuf,
        downloads: PathBuf,
        backend: LocalStorageBackend,
    }

    impl TestPlaces {
        fn new() -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("arxship-loc-{}-{}", std::process::id(), n));
            let documents = root.join("Documents");
            let downloads = root.join("Downloads");
            fs::create_dir_all(&documents).unwrap();
            fs::create_dir_all(&downloads).unwrap();

            let backend = LocalStorageBackend::with_local_roots(
                root.join("vault"),
                documents.clone(),
                downloads.clone(),
            );
            backend.initialize().unwrap();

            Self {
                root,
                documents,
                downloads,
                backend,
            }
        }
    }

    impl Drop for TestPlaces {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn locations_resolve_nested_paths_and_reject_absolute_access() {
        let places = TestPlaces::new();
        let backend = &places.backend;
        let drive_root = fs::canonicalize(backend.documents_path()).unwrap();

        assert_eq!(
            backend.create_folder("drive", "", "Projects").unwrap(),
            "Projects"
        );
        assert_eq!(
            backend
                .create_folder("drive", "Projects", "Nested")
                .unwrap(),
            "Projects/Nested"
        );
        let drive_nested = fs::canonicalize(drive_root.join("Projects/Nested")).unwrap();
        assert!(drive_nested.starts_with(&drive_root));
        assert!(!places.documents.join("Projects").exists());

        assert_eq!(
            backend.create_folder("documents", "", "School").unwrap(),
            "School"
        );
        assert_eq!(
            backend
                .create_folder("documents", "School", "Notes")
                .unwrap(),
            "School/Notes"
        );
        fs::write(places.documents.join("School/Notes/note.txt"), b"hello").unwrap();

        let notes = backend.list_directory("documents", "School/Notes").unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].relative_path, "School/Notes/note.txt");
        assert!(!notes[0].relative_path.starts_with('/'));

        let documents_root = fs::canonicalize(&places.documents).unwrap();
        let note = fs::canonicalize(documents_root.join("School/Notes/note.txt")).unwrap();
        assert!(note.starts_with(&documents_root));
        assert!(!note.starts_with(&drive_root));
        assert_code(backend.list_directory("drive", "School"), "not_found");

        assert_eq!(
            backend
                .create_folder("downloads", "", "Installers")
                .unwrap(),
            "Installers"
        );
        fs::write(places.downloads.join("Installers/pkg.txt"), b"d").unwrap();

        let downloads = backend.list_directory("downloads", "Installers").unwrap();
        assert_eq!(downloads[0].relative_path, "Installers/pkg.txt");
        let downloads_root = fs::canonicalize(&places.downloads).unwrap();
        let pkg = fs::canonicalize(downloads_root.join("Installers/pkg.txt")).unwrap();
        assert!(pkg.starts_with(&downloads_root));
        assert!(!pkg.starts_with(&documents_root));

        let this_mac = backend.list_directory("this-mac", "").unwrap();
        let mut paths: Vec<_> = this_mac
            .iter()
            .map(|item| item.relative_path.as_str())
            .collect();
        paths.sort();
        assert_eq!(paths, vec!["ARXSHIP-Vault", "Documents", "Downloads"]);
        assert!(this_mac
            .iter()
            .all(|item| { item.kind == "folder" && !item.relative_path.starts_with('/') }));

        let via_documents = backend
            .list_directory("this-mac", "Documents/School/Notes")
            .unwrap();
        assert_eq!(
            via_documents[0].relative_path,
            "Documents/School/Notes/note.txt"
        );
        let via_downloads = backend
            .list_directory("this-mac", "Downloads/Installers")
            .unwrap();
        assert_eq!(
            via_downloads[0].relative_path,
            "Downloads/Installers/pkg.txt"
        );

        assert_code(backend.list_directory("/Users/someone", ""), "invalid_path");
        assert_code(backend.list_directory("/", ""), "invalid_path");
        assert_code(backend.list_directory("drive", "/etc"), "invalid_path");
        assert_code(
            backend.list_directory("documents", "/Users"),
            "invalid_path",
        );
        assert_code(backend.list_directory("downloads", "/tmp"), "invalid_path");
        assert_code(backend.list_directory("this-mac", "/etc"), "invalid_path");
        assert_code(
            backend.list_directory("this-mac", "Library"),
            "invalid_path",
        );
        assert_code(
            backend.list_directory("documents", "School/../../Downloads"),
            "path_traversal",
        );
        assert_code(
            backend.list_directory("downloads", "../Documents"),
            "path_traversal",
        );
        assert_code(
            backend.list_directory("this-mac", "Documents/../../etc"),
            "path_traversal",
        );
        assert_code(backend.metadata("documents", "/etc/passwd"), "invalid_path");
        assert_code(backend.create_folder("/tmp", "", "Nope"), "invalid_path");
        assert_code(
            backend.delete_to_trash("this-mac", "Documents"),
            "unsupported",
        );

        fs::write(drive_root.join("Projects/a.txt"), b"a").unwrap();
        fs::write(drive_root.join("b.txt"), b"b").unwrap();
        let opened_a = fs::canonicalize(drive_root.join("Projects/a.txt")).unwrap();
        let opened_b = fs::canonicalize(drive_root.join("b.txt")).unwrap();
        backend.note_opened_file(&opened_b).unwrap();
        backend.note_opened_file(&opened_a).unwrap();
        backend.note_opened_file(&opened_a).unwrap();

        let recents = backend.list_directory("recents", "").unwrap();
        assert_eq!(recents.len(), 2);
        assert_eq!(recents[0].relative_path, "Projects/a.txt");
        assert_eq!(recents[1].relative_path, "b.txt");
        assert!(recents
            .iter()
            .all(|item| !item.relative_path.starts_with('/')));

        backend.note_opened_file(&note).unwrap();
        assert_eq!(backend.list_directory("recents", "").unwrap().len(), 2);

        let raw = fs::read_to_string(places.root.join("vault/metadata/recents.json")).unwrap();
        let root_text = places.root.to_string_lossy();
        assert!(!raw.contains(root_text.as_ref()));
        assert!(!raw.contains("/Users"));
        assert!(!raw.contains("/private"));
        assert!(!raw.contains("/var"));

        backend
            .delete_to_trash("documents", "School/Notes/note.txt")
            .unwrap();
        assert!(backend
            .list_directory("documents", "School/Notes")
            .unwrap()
            .is_empty());
        let trash = backend.list_trash().unwrap();
        let trashed = trash
            .iter()
            .find(|item| item.original_path == "School/Notes/note.txt")
            .unwrap();
        assert_eq!(trashed.location, "documents");
        backend.restore_from_trash(&trashed.name).unwrap();
        assert!(places.documents.join("School/Notes/note.txt").exists());
        assert!(!drive_root.join("School").exists());
    }

    #[cfg(unix)]
    #[test]
    fn location_relative_paths_cannot_escape_through_symlinks() {
        use std::os::unix::fs::symlink;

        let places = TestPlaces::new();
        let backend = &places.backend;

        symlink(&places.downloads, places.documents.join("to-downloads")).unwrap();
        symlink(&places.documents, places.downloads.join("to-docs")).unwrap();

        assert_code(
            backend.metadata("documents", "to-downloads"),
            "outside_root",
        );
        assert_code(
            backend.list_directory("documents", "to-downloads"),
            "outside_root",
        );
        assert!(backend
            .list_directory("documents", "")
            .unwrap()
            .iter()
            .all(|item| item.name != "to-downloads"));
        assert_code(backend.metadata("downloads", "to-docs"), "outside_root");
        assert_code(
            backend.metadata("this-mac", "Documents/to-downloads"),
            "outside_root",
        );
        assert!(backend
            .list_directory("this-mac", "Documents")
            .unwrap()
            .iter()
            .all(|item| item.name != "to-downloads"));
        assert_code(
            backend.read_file_bytes("documents", "to-downloads/pkg.txt"),
            "outside_root",
        );
    }

    #[cfg(unix)]
    mod symlink_confinement {
        use std::fs;
        use std::os::unix::fs::symlink;
        use std::path::PathBuf;
        use std::sync::atomic::Ordering;

        use super::super::{OpenIntent, StorageBackend};
        use super::{assert_code, write_source, TestVault, COUNTER};

        struct Scratch {
            path: PathBuf,
        }

        impl Scratch {
            fn new() -> Self {
                let path = std::env::temp_dir().join(format!(
                    "arxship-outside-{}-{}",
                    std::process::id(),
                    COUNTER.fetch_add(1, Ordering::SeqCst)
                ));
                fs::create_dir_all(&path).unwrap();
                Self { path }
            }
        }

        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.path);
            }
        }

        #[test]
        fn symlink_outside_vault_is_rejected() {
            let (_vault, backend) = TestVault::new();
            let outside = Scratch::new();
            fs::write(outside.path.join("secret-marker.txt"), b"secret").unwrap();
            fs::create_dir(outside.path.join("drop-here")).unwrap();

            symlink(&outside.path, backend.documents_path().join("leak")).unwrap();

            assert_code(backend.list_directory("drive", "leak"), "outside_root");
            assert_code(backend.metadata("drive", "leak"), "outside_root");
            assert_code(backend.prepare_open("drive", "leak"), "outside_root");
            assert_code(backend.read_file_bytes("drive", "leak"), "outside_root");
            assert_code(backend.rename("drive", "leak", "renamed"), "outside_root");
            assert_code(backend.delete_to_trash("drive", "leak"), "outside_root");
            assert_code(
                backend.create_folder("drive", "leak", "Child"),
                "outside_root",
            );

            let source = write_source(&std::env::temp_dir(), "inside.txt", b"i");
            backend
                .import_file("drive", source.to_str().unwrap(), "")
                .unwrap();
            assert_code(
                backend.move_item("drive", "inside.txt", "leak"),
                "outside_root",
            );
            assert_code(
                backend.import_file("drive", source.to_str().unwrap(), "leak"),
                "outside_root",
            );

            let listed = backend.list_directory("drive", "").unwrap();
            assert!(listed.iter().all(|item| item.name != "leak"));
            assert!(backend.search("drive", "secret-marker").unwrap().is_empty());
            assert!(backend.search("drive", "leak").unwrap().is_empty());

            let err = backend.list_directory("drive", "leak").unwrap_err();
            assert!(!err.message.contains(outside.path.to_str().unwrap()));
        }

        #[test]
        fn symlink_inside_vault_is_allowed() {
            let (_vault, backend) = TestVault::new();

            backend.create_folder("drive", "", "Finance").unwrap();
            let source = write_source(&std::env::temp_dir(), "note.txt", b"n");
            backend
                .import_file("drive", source.to_str().unwrap(), "Finance")
                .unwrap();

            symlink("Finance", backend.documents_path().join("alias")).unwrap();

            let items = backend.list_directory("drive", "alias").unwrap();
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].name, "note.txt");
            assert_eq!(items[0].relative_path, "alias/note.txt");
            assert_eq!(items[0].kind, "file");

            let meta = backend.metadata("drive", "alias").unwrap();
            assert_eq!(meta.kind, "folder");
            assert_eq!(meta.relative_path, "alias");

            match backend.prepare_open("drive", "alias").unwrap() {
                OpenIntent::Navigate { relative_path } => assert_eq!(relative_path, "alias"),
                OpenIntent::OpenFile { .. } => panic!("inside symlink was treated as a file"),
            }

            let bytes = backend.read_file_bytes("drive", "alias/note.txt").unwrap();
            assert_eq!(bytes, b"n");

            let found = backend.search("drive", "note").unwrap();
            assert!(found
                .iter()
                .any(|item| item.relative_path.ends_with("note.txt")));
        }

        #[test]
        fn restore_rejects_parent_symlink_outside_vault() {
            let (_vault, backend) = TestVault::new();
            let outside = Scratch::new();

            symlink(&outside.path, backend.documents_path().join("escape")).unwrap();

            let source = write_source(&std::env::temp_dir(), "back.txt", b"b");
            backend
                .import_file("drive", source.to_str().unwrap(), "")
                .unwrap();
            backend.delete_to_trash("drive", "back.txt").unwrap();

            let trash_name = backend.list_trash().unwrap()[0].name.clone();
            let mut manifest = backend.read_manifest().unwrap();
            manifest.insert(trash_name.clone(), "escape/back.txt".to_string());
            backend.write_manifest(&manifest).unwrap();

            assert_code(backend.restore_from_trash(&trash_name), "outside_root");
            assert!(!outside.path.join("back.txt").exists());
            assert_eq!(backend.list_trash().unwrap().len(), 1);
        }
    }
}
