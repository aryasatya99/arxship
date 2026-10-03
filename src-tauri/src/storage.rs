use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(serde::Serialize)]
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
    pub original_path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub modified_unix: u64,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct DocumentMetadata {
    pub file_name: String,
    pub size_bytes: u64,
    pub extension: String,
    pub extracted_text_path: String,
}

/// Storage layer seam: every filesystem operation the app uses goes
/// through this trait. A future RemoteStorageBackend/MountService
/// (versioned drive, forks) implements the same surface; DriveService
/// holds it as a trait object.
pub trait StorageBackend: Send + Sync {
    fn initialize(&self) -> Result<String, String>;
    fn list_documents(&self) -> Result<Vec<String>, String>;
    fn list_directory(&self, relative_path: &str) -> Result<Vec<FileSystemItem>, String>;
    fn create_folder(&self, relative_path: &str, name: &str) -> Result<String, String>;
    fn rename(&self, relative_path: &str, new_name: &str) -> Result<String, String>;
    fn move_item(
        &self,
        source_relative_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, String>;
    fn delete_to_trash(&self, relative_path: &str) -> Result<String, String>;
    fn list_trash(&self) -> Result<Vec<TrashItem>, String>;
    fn restore_from_trash(&self, trash_name: &str) -> Result<String, String>;
    fn search(&self, query: &str) -> Result<Vec<FileSystemItem>, String>;
    fn metadata(&self, relative_path: &str) -> Result<FileSystemItem, String>;
    fn import_file(
        &self,
        source_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, String>;
    fn read_file_bytes(&self, relative_path: &str) -> Result<Vec<u8>, String>;
    fn write_extracted_text(&self, relative_path: &str, text: &str) -> Result<String, String>;
}

fn validate_item_name(name: &str, empty_error: &str) -> Result<String, String> {
    let name = name.trim();

    if name.is_empty() {
        return Err(empty_error.to_string());
    }

    if name == "." || name == ".." || name.contains('/') || name.contains('\\') {
        return Err(format!("Invalid name: {}", name));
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

    while directory.join(&candidate).exists() {
        candidate = match &extension {
            Some(ext) if !ext.is_empty() => {
                format!("{} ({}).{}", stem, counter, ext)
            }
            _ => format!("{} ({})", stem, counter),
        };

        counter += 1;
    }

    candidate
}

pub struct LocalStorageBackend {
    vault_root: PathBuf,
}

impl LocalStorageBackend {
    pub fn new() -> Result<Self, String> {
        let home = dirs::home_dir()
            .ok_or_else(|| "Could not find home directory".to_string())?;

        Ok(Self {
            vault_root: home.join("ARXSHIP-Vault"),
        })
    }

    /// Test/seam constructor: point the backend at an arbitrary vault
    /// root (used by unit tests with temp dirs; a future per-drive
    /// backend selection would use the same path).
    #[allow(dead_code)]
    pub fn with_root(vault_root: PathBuf) -> Self {
        Self { vault_root }
    }

    fn documents_path(&self) -> PathBuf {
        self.vault_root.join("documents")
    }

    fn trash_path(&self) -> PathBuf {
        self.vault_root.join("trash")
    }

    fn manifest_path(&self) -> PathBuf {
        self.trash_path().join(".manifest.json")
    }

    fn read_manifest(&self) -> Result<std::collections::BTreeMap<String, String>, String> {
        let path = self.manifest_path();

        if !path.exists() {
            return Ok(std::collections::BTreeMap::new());
        }

        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Failed to read trash manifest: {}", e))?;

        serde_json::from_str(&raw)
            .map_err(|e| format!("Failed to parse trash manifest: {}", e))
    }

    fn write_manifest(
        &self,
        manifest: &std::collections::BTreeMap<String, String>,
    ) -> Result<(), String> {
        let json = serde_json::to_string_pretty(manifest)
            .map_err(|e| format!("Failed to serialize trash manifest: {}", e))?;

        fs::write(self.manifest_path(), json)
            .map_err(|e| format!("Failed to write trash manifest: {}", e))
    }

    fn unix_time(time: std::io::Result<std::time::SystemTime>) -> Option<u64> {
        time.ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
    }

    fn build_item(&self, path: &Path, relative_path: &str) -> Result<FileSystemItem, String> {
        let metadata = fs::metadata(path)
            .map_err(|e| format!("Failed to read item metadata: {}", e))?;

        let name = path
            .file_name()
            .ok_or_else(|| "Invalid item name".to_string())?
            .to_string_lossy()
            .to_string();

        let kind = if metadata.is_dir() {
            "folder".to_string()
        } else {
            "file".to_string()
        };

        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_string();

        Ok(FileSystemItem {
            name,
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

    fn safe_relative_path(relative_path: &str) -> Result<PathBuf, String> {
        let path = Path::new(relative_path);

        if path.is_absolute() {
            return Err("Absolute paths are not allowed".to_string());
        }

        let mut clean = PathBuf::new();

        for component in path.components() {
            match component {
                Component::Normal(value) => clean.push(value),
                Component::CurDir => {}
                Component::ParentDir => {
                    return Err("Parent directory traversal is not allowed".to_string());
                }
                Component::RootDir | Component::Prefix(_) => {
                    return Err("Invalid path".to_string());
                }
            }
        }

        Ok(clean)
    }

    fn resolve(&self, relative_path: &str) -> Result<PathBuf, String> {
        Ok(self
            .documents_path()
            .join(Self::safe_relative_path(relative_path)?))
    }

    fn join_relative(&self, relative_path: &str, name: &str) -> String {
        if relative_path.trim().is_empty() {
            name.to_string()
        } else {
            format!("{}/{}", relative_path.trim_matches('/'), name)
        }
    }
}

impl StorageBackend for LocalStorageBackend {
    fn initialize(&self) -> Result<String, String> {
        for dir in ["documents", "extracted", "metadata", "trash"] {
            fs::create_dir_all(self.vault_root.join(dir))
                .map_err(|e| format!("Failed to create {} directory: {}", dir, e))?;
        }

        Ok(self.vault_root.to_string_lossy().to_string())
    }

    fn list_documents(&self) -> Result<Vec<String>, String> {
        let documents = self.documents_path();

        fs::create_dir_all(&documents)
            .map_err(|e| format!("Failed to create documents directory: {}", e))?;

        let entries = fs::read_dir(&documents)
            .map_err(|e| format!("Failed to read documents: {}", e))?;

        let mut files = Vec::new();

        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();

            if path.is_file() {
                if let Some(name) = path.file_name() {
                    files.push(name.to_string_lossy().to_string());
                }
            }
        }

        files.sort();
        Ok(files)
    }

    fn list_directory(&self, relative_path: &str) -> Result<Vec<FileSystemItem>, String> {
        let directory = self.resolve(relative_path)?;

        // Listing must never mutate: a mistyped or stale path is an
        // error, not a silently created folder.
        let entries = fs::read_dir(&directory)
            .map_err(|e| format!("Failed to read directory: {}", e))?;

        let mut items = Vec::new();

        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();

            let name = entry.file_name().to_string_lossy().to_string();

            if Self::is_hidden(&name) {
                continue;
            }

            items.push(self.build_item(&path, &self.join_relative(relative_path, &name))?);
        }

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

        Ok(items)
    }

    fn create_folder(&self, relative_path: &str, name: &str) -> Result<String, String> {
        let name = validate_item_name(name, "Folder name cannot be empty")?;

        let parent = self.resolve(relative_path)?;
        let folder = parent.join(&name);

        if folder.exists() {
            return Err("A file or folder with this name already exists".to_string());
        }

        fs::create_dir_all(&folder)
            .map_err(|e| format!("Failed to create folder: {}", e))?;

        Ok(self.join_relative(relative_path, &name))
    }

    fn rename(&self, relative_path: &str, new_name: &str) -> Result<String, String> {
        let new_name = validate_item_name(new_name, "New name cannot be empty")?;

        let source = self.resolve(relative_path)?;

        if !source.exists() {
            return Err("Item does not exist".to_string());
        }

        let parent = source
            .parent()
            .ok_or_else(|| "Could not determine parent directory".to_string())?;

        let destination = parent.join(&new_name);

        if destination.exists() {
            return Err("An item with this name already exists".to_string());
        }

        fs::rename(&source, &destination)
            .map_err(|e| format!("Failed to rename item: {}", e))?;

        let parent_relative = Path::new(relative_path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();

        Ok(self.join_relative(&parent_relative, &new_name))
    }

    fn move_item(
        &self,
        source_relative_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, String> {
        let source = self.resolve(source_relative_path)?;
        let destination_directory = self.resolve(destination_relative_path)?;

        if !source.exists() {
            return Err("Source item does not exist".to_string());
        }

        if !destination_directory.is_dir() {
            return Err("Destination is not a folder".to_string());
        }

        // Moving a folder into itself or one of its descendants is invalid.
        if source.is_dir() && destination_directory.starts_with(&source) {
            return Err("Cannot move a folder into itself".to_string());
        }

        // Dropping an item onto the folder it already lives in is a no-op.
        if source.parent() == Some(destination_directory.as_path()) {
            return Ok(source_relative_path.to_string());
        }

        let name = source
            .file_name()
            .ok_or_else(|| "Invalid source name".to_string())?;

        let destination = destination_directory.join(name);

        if destination.exists() {
            return Err("An item with this name already exists in the destination".to_string());
        }

        fs::rename(&source, &destination)
            .map_err(|e| format!("Failed to move item: {}", e))?;

        Ok(self.join_relative(
            destination_relative_path,
            &name.to_string_lossy(),
        ))
    }

    fn delete_to_trash(&self, relative_path: &str) -> Result<String, String> {
        let source = self.resolve(relative_path)?;

        if !source.exists() {
            return Err("Item does not exist".to_string());
        }

        let trash = self.vault_root.join("trash");

        fs::create_dir_all(&trash)
            .map_err(|e| format!("Failed to create trash directory: {}", e))?;

        let name = source
            .file_name()
            .ok_or_else(|| "Invalid item name".to_string())?
            .to_string_lossy()
            .to_string();

        // Same "name (N)" rule as imports: two trashed items with the
        // same name must never collide, even within the same second.
        let candidate = unique_child_name(&trash, &name);
        let destination = trash.join(&candidate);

        fs::rename(&source, &destination)
            .map_err(|e| format!("Failed to move item to trash: {}", e))?;

        // Sidecar manifest records the original location so Restore can
        // put the item back where it came from.
        let mut manifest = self.read_manifest()?;
        manifest.insert(candidate, relative_path.trim_matches('/').to_string());
        self.write_manifest(&manifest)?;

        Ok(name)
    }

    fn list_trash(&self) -> Result<Vec<TrashItem>, String> {
        let trash = self.trash_path();

        fs::create_dir_all(&trash)
            .map_err(|e| format!("Failed to create trash directory: {}", e))?;

        let manifest = self.read_manifest()?;

        let entries = fs::read_dir(&trash)
            .map_err(|e| format!("Failed to read trash: {}", e))?;

        let mut items = Vec::new();

        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();

            let name = entry.file_name().to_string_lossy().to_string();

            if Self::is_hidden(&name) {
                continue;
            }

            let metadata = fs::metadata(&path)
                .map_err(|e| format!("Failed to read item metadata: {}", e))?;

            let original_path = manifest
                .get(&name)
                .cloned()
                .unwrap_or_default();

            items.push(TrashItem {
                name,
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

    fn restore_from_trash(&self, trash_name: &str) -> Result<String, String> {
        let name = validate_item_name(trash_name, "Trash item name cannot be empty")?;

        let source = self.trash_path().join(&name);

        if !source.exists() {
            return Err("Trash item does not exist".to_string());
        }

        let mut manifest = self.read_manifest()?;

        let original_path = manifest
            .get(&name)
            .cloned()
            .ok_or_else(|| "No original location recorded for this item".to_string())?;

        let parent_relative = Path::new(&original_path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();

        // The original parent may be gone (or trashed itself); recreate
        // it rather than failing or dumping the item elsewhere.
        let parent = self.resolve(&parent_relative)?;

        fs::create_dir_all(&parent)
            .map_err(|e| format!("Failed to recreate original folder: {}", e))?;

        let file_name = source
            .file_name()
            .ok_or_else(|| "Invalid item name".to_string())?
            .to_string_lossy()
            .to_string();

        // Never overwrite whatever now lives at the original spot.
        let candidate = unique_child_name(&parent, &file_name);
        let destination = parent.join(&candidate);

        fs::rename(&source, &destination)
            .map_err(|e| format!("Failed to restore item: {}", e))?;

        manifest.remove(&name);
        self.write_manifest(&manifest)?;

        Ok(self.join_relative(&parent_relative, &candidate))
    }

    fn search(&self, query: &str) -> Result<Vec<FileSystemItem>, String> {
        let needle = query.trim().to_lowercase();

        if needle.is_empty() {
            return Ok(Vec::new());
        }

        let root = self.documents_path();

        if !root.is_dir() {
            return Ok(Vec::new());
        }

        let mut results = Vec::new();
        let mut stack = vec![(root, String::new())];

        while let Some((directory, base_relative)) = stack.pop() {
            let entries = fs::read_dir(&directory)
                .map_err(|e| format!("Failed to read directory: {}", e))?;

            for entry in entries {
                let entry = entry.map_err(|e| e.to_string())?;
                let path = entry.path();

                let name = entry.file_name().to_string_lossy().to_string();

                if Self::is_hidden(&name) {
                    continue;
                }

                let relative = self.join_relative(&base_relative, &name);

                if path.is_dir() {
                    stack.push((path.clone(), relative.clone()));
                }

                if name.to_lowercase().contains(&needle) {
                    results.push(self.build_item(&path, &relative)?);
                }
            }
        }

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

    fn metadata(&self, relative_path: &str) -> Result<FileSystemItem, String> {
        let path = self.resolve(relative_path)?;

        if !path.exists() {
            return Err("Item does not exist".to_string());
        }

        self.build_item(&path, relative_path.trim_matches('/'))
    }

    fn import_file(
        &self,
        source_path: &str,
        destination_relative_path: &str,
    ) -> Result<String, String> {
        let destination_directory = self.resolve(destination_relative_path)?;

        fs::create_dir_all(&destination_directory)
            .map_err(|e| format!("Failed to create destination directory: {}", e))?;

        let source = Path::new(source_path);

        if !source.exists() {
            return Err(format!("Source file does not exist: {}", source_path));
        }

        let file_name = source
            .file_name()
            .ok_or_else(|| "Invalid file name".to_string())?
            .to_string_lossy()
            .to_string();

        let candidate = unique_child_name(&destination_directory, &file_name);
        let destination = destination_directory.join(&candidate);

        fs::copy(source, &destination)
            .map_err(|e| format!("Failed to import document: {}", e))?;

        Ok(self.join_relative(destination_relative_path, &candidate))
    }

    fn read_file_bytes(&self, relative_path: &str) -> Result<Vec<u8>, String> {
        let path = self.resolve(relative_path)?;

        if !path.exists() {
            return Err(format!("Document not found: {}", relative_path));
        }

        fs::read(&path).map_err(|e| format!("Failed to read document: {}", e))
    }

    fn write_extracted_text(&self, relative_path: &str, text: &str) -> Result<String, String> {
        let extracted_dir = self.vault_root.join("extracted");
        let metadata_dir = self.vault_root.join("metadata");

        fs::create_dir_all(&extracted_dir)
            .map_err(|e| format!("Failed to create extracted directory: {}", e))?;

        fs::create_dir_all(&metadata_dir)
            .map_err(|e| format!("Failed to create metadata directory: {}", e))?;

        // Encode the full relative path so same-named PDFs in different
        // folders do not overwrite each other's extracted text.
        let encoded = relative_path.trim_matches('/').replace('/', "__");

        let base_name = Path::new(&encoded)
            .file_stem()
            .ok_or_else(|| "Invalid file name".to_string())?
            .to_string_lossy()
            .to_string();

        let text_path = extracted_dir.join(format!("{}.txt", base_name));

        fs::write(&text_path, text)
            .map_err(|e| format!("Failed to save extracted text: {}", e))?;

        let original_path = self.resolve(relative_path)?;

        let size_bytes = fs::metadata(&original_path)
            .map_err(|e| format!("Failed to read document metadata: {}", e))?
            .len();

        let extension = Path::new(relative_path)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_string();

        let metadata = DocumentMetadata {
            file_name: relative_path.to_string(),
            size_bytes,
            extension,
            extracted_text_path: text_path.to_string_lossy().to_string(),
        };

        let metadata_path = metadata_dir.join(format!("{}.json", base_name));

        let json = serde_json::to_string_pretty(&metadata)
            .map_err(|e| format!("Failed to serialize metadata: {}", e))?;

        fs::write(&metadata_path, json)
            .map_err(|e| format!("Failed to save metadata: {}", e))?;

        Ok(text_path.to_string_lossy().to_string())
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

    #[test]
    fn create_rename_move_delete_restore_roundtrip() {
        let (_vault, backend) = TestVault::new();

        let created = backend.create_folder("", "Finance").unwrap();
        assert_eq!(created, "Finance");

        let imported = backend
            .import_file(
                write_source(&std::env::temp_dir(), "qa-report.txt", b"hello")
                    .to_str()
                    .unwrap(),
                "Finance",
            )
            .unwrap();
        assert_eq!(imported, "Finance/qa-report.txt");

        let renamed = backend.rename("Finance/qa-report.txt", "renamed.txt").unwrap();
        assert_eq!(renamed, "Finance/renamed.txt");

        backend.create_folder("", "Archive").unwrap();
        let moved = backend.move_item("Finance/renamed.txt", "Archive").unwrap();
        assert_eq!(moved, "Archive/renamed.txt");

        backend.delete_to_trash("Archive/renamed.txt").unwrap();

        let trash = backend.list_trash().unwrap();
        assert_eq!(trash.len(), 1);
        assert_eq!(trash[0].original_path, "Archive/renamed.txt");

        let restored = backend.restore_from_trash(&trash[0].name).unwrap();
        assert_eq!(restored, "Archive/renamed.txt");
        assert!(backend.list_trash().unwrap().is_empty());

        let items = backend.list_directory("Archive").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "renamed.txt");
        assert_eq!(items[0].kind, "file");
    }

    #[test]
    fn restore_never_overwrites() {
        let (_vault, backend) = TestVault::new();

        let source = write_source(&std::env::temp_dir(), "dup.txt", b"v1");
        backend.import_file(source.to_str().unwrap(), "").unwrap();
        backend.delete_to_trash("dup.txt").unwrap();

        // A new file takes the original spot while the old one is trashed.
        let source2 = write_source(&std::env::temp_dir(), "dup.txt", b"v2");
        backend.import_file(source2.to_str().unwrap(), "").unwrap();

        let trash = backend.list_trash().unwrap();
        let restored = backend.restore_from_trash(&trash[0].name).unwrap();

        assert_eq!(restored, "dup (1).txt");

        let root_items = backend.list_directory("").unwrap();
        assert_eq!(root_items.len(), 2);

        let original = backend.read_file_bytes("dup.txt").unwrap();
        assert_eq!(original, b"v2");
    }

    #[test]
    fn import_deduplicates_names() {
        let (_vault, backend) = TestVault::new();

        let source = write_source(&std::env::temp_dir(), "paper.pdf", b"pdf");
        let first = backend.import_file(source.to_str().unwrap(), "").unwrap();
        let second = backend.import_file(source.to_str().unwrap(), "").unwrap();
        let third = backend.import_file(source.to_str().unwrap(), "").unwrap();

        assert_eq!(first, "paper.pdf");
        assert_eq!(second, "paper (1).pdf");
        assert_eq!(third, "paper (2).pdf");
    }

    #[test]
    fn move_guards() {
        let (_vault, backend) = TestVault::new();

        backend.create_folder("", "A").unwrap();
        backend.create_folder("A", "B").unwrap();

        // Folder into its own descendant is rejected.
        assert!(backend.move_item("A", "A/B").is_err());

        // Move onto the current parent is a no-op.
        let noop = backend.move_item("A/B", "A").unwrap();
        assert_eq!(noop, "A/B");

        // Name collision at destination is rejected.
        let source = write_source(&std::env::temp_dir(), "x.txt", b"x");
        backend.import_file(source.to_str().unwrap(), "A").unwrap();
        backend.import_file(source.to_str().unwrap(), "A/B").unwrap();
        assert!(backend.move_item("A/x.txt", "A/B").is_err());
    }

    #[test]
    fn search_finds_nested_and_hides_dotfiles() {
        let (_vault, backend) = TestVault::new();

        backend.create_folder("", "Finance").unwrap();
        backend.create_folder("Finance", "Mutual Funds").unwrap();

        let source = write_source(&std::env::temp_dir(), "Reksadana-2026.txt", b"r");
        backend
            .import_file(source.to_str().unwrap(), "Finance/Mutual Funds")
            .unwrap();

        fs::write(
            backend.documents_path().join(".DS_Store"),
            b"junk",
        )
        .unwrap();

        let results = backend.search("reksadana").unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].relative_path, "Finance/Mutual Funds/Reksadana-2026.txt");

        let folder_results = backend.search("mutual").unwrap();
        assert_eq!(folder_results.len(), 1);
        assert_eq!(folder_results[0].kind, "folder");

        let root_items = backend.list_directory("").unwrap();
        assert!(root_items.iter().all(|i| !i.name.starts_with('.')));

        assert!(backend.search("").unwrap().is_empty());
    }

    #[test]
    fn path_safety_is_enforced() {
        let (_vault, backend) = TestVault::new();

        assert!(backend.list_directory("../..").is_err());
        assert!(backend.list_directory("/etc").is_err());
        assert!(backend.create_folder("", "a/b").is_err());
        assert!(backend.create_folder("", "..").is_err());
        assert!(backend.create_folder("", "   ").is_err());
        assert!(backend.rename("nope.txt", "x.txt").is_err());
    }

    #[test]
    fn metadata_reports_timestamps_and_kind() {
        let (_vault, backend) = TestVault::new();

        let source = write_source(&std::env::temp_dir(), "meta.txt", b"m");
        backend.import_file(source.to_str().unwrap(), "").unwrap();

        let meta = backend.metadata("meta.txt").unwrap();
        assert_eq!(meta.kind, "file");
        assert_eq!(meta.size_bytes, 1);
        assert!(meta.modified_unix > 0);
        assert!(meta.created_unix.is_some());

        backend.create_folder("", "Dir").unwrap();
        let dir_meta = backend.metadata("Dir").unwrap();
        assert_eq!(dir_meta.kind, "folder");

        assert!(backend.metadata("missing.txt").is_err());
    }
}
