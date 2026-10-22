//! Read-only view of one ARXSHIP Drive.
//!
//! VirtualMountBackend is an in-memory session used by unit tests.
//! MacOSMountBackend asks macOS to mount an FSKit volume of type `arxship`.
//! Both call the same authorization and path checks. Neither copies the Drive.

#[cfg(target_os = "macos")]
mod macos_mount;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::cache::{CacheIdentity, ContentCache, MAX_RANGE_BYTES};
use crate::remote::logical_path;
use crate::storage::StorageError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountState {
    Mounted,
    Unmounted,
}

#[derive(Clone)]
pub struct MountRecord {
    pub mount_id: String,
    pub user_id: String,
    pub drive_id: String,
    session_token: String,
    pub state: MountState,
    pub view_prefix: String,
    pub mount_path: String,
}

impl std::fmt::Debug for MountRecord {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MountRecord")
            .field("mount_id", &self.mount_id)
            .field("user_id", &self.user_id)
            .field("drive_id", &self.drive_id)
            .field("state", &self.state)
            .field("mount_path", &self.mount_path)
            .field("session", &"redacted")
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountEntry {
    pub file_id: String,
    pub name: String,
    pub relative_path: String,
    pub kind: String,
    pub size: u64,
    pub version_id: String,
}

pub trait DriveView {
    fn list(&self, token: &str, drive_id: &str, path: &str) -> Result<Vec<MountEntry>, StorageError>;
    fn stat(&self, token: &str, drive_id: &str, path: &str) -> Result<MountEntry, StorageError>;
    fn read_range(
        &self,
        token: &str,
        drive_id: &str,
        path: &str,
        start: u64,
        end: u64,
    ) -> Result<Vec<u8>, StorageError>;
}

pub trait MountBackend {
    fn kind(&self) -> &'static str;
    fn attach(&mut self, record: MountRecord) -> Result<(), StorageError>;
    fn detach(&mut self, mount_id: &str) -> Result<(), StorageError>;
    fn lookup(&self, mount_id: &str) -> Option<MountRecord>;

    fn set_location(&mut self, _mount_id: &str, _mount_path: &std::path::Path, _session_path: &std::path::Path) {}

    fn location(&self, _mount_id: &str) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
        None
    }
}

pub struct VirtualMountBackend {
    mounts: HashMap<String, MountRecord>,
}

impl VirtualMountBackend {
    pub fn new() -> Self {
        Self { mounts: HashMap::new() }
    }
}

impl Default for VirtualMountBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl MountBackend for VirtualMountBackend {
    fn kind(&self) -> &'static str {
        "virtual"
    }

    fn attach(&mut self, record: MountRecord) -> Result<(), StorageError> {
        if self.mounts.len() >= 8 {
            return Err(StorageError::unsupported("Too many mounts"));
        }
        self.mounts.insert(record.mount_id.clone(), record);
        Ok(())
    }

    fn detach(&mut self, mount_id: &str) -> Result<(), StorageError> {
        if let Some(record) = self.mounts.get_mut(mount_id) {
            record.state = MountState::Unmounted;
        }
        self.mounts.remove(mount_id);
        Ok(())
    }

    fn lookup(&self, mount_id: &str) -> Option<MountRecord> {
        self.mounts.get(mount_id).cloned()
    }
}

pub struct MountService<V: DriveView> {
    inner: Arc<ServiceInner<V>>,
}

struct ServiceInner<V: DriveView> {
    backend: Mutex<Box<dyn MountBackend + Send>>,
    cache: ContentCache,
    view: V,
    port: Mutex<Option<u16>>,
}

impl<V: DriveView> Clone for MountService<V> {
    fn clone(&self) -> Self {
        Self { inner: Arc::clone(&self.inner) }
    }
}

impl<V: DriveView + Send + Sync + 'static> MountService<V> {
    pub fn new(view: V, cache: ContentCache) -> Self {
        Self::from_backend(view, cache, Box::new(VirtualMountBackend::new()))
    }

    #[cfg(target_os = "macos")]
    pub fn macos(view: V, cache: ContentCache) -> Self {
        Self::from_backend(view, cache, Box::new(macos_mount::MacOSMountBackend::new()))
    }

    fn from_backend(view: V, cache: ContentCache, backend: Box<dyn MountBackend + Send>) -> Self {
        Self {
            inner: Arc::new(ServiceInner {
                backend: Mutex::new(backend),
                cache,
                view,
                port: Mutex::new(None),
            }),
        }
    }

    pub fn backend_kind(&self) -> &'static str {
        self.inner.backend.lock().expect("mounts").kind()
    }

    pub fn mount(&self, token: &str, user_id: &str, drive_id: &str) -> Result<MountRecord, StorageError> {
        validate_ids(token, user_id, drive_id)?;
        self.inner.view.stat(token, drive_id, "")?;
        let mount_id = prefixed("mnt_");
        let record = MountRecord {
            view_prefix: format!("mount/{mount_id}"),
            mount_id,
            user_id: user_id.to_string(),
            drive_id: drive_id.to_string(),
            session_token: token.to_string(),
            state: MountState::Mounted,
            mount_path: String::new(),
        };
        self.inner.backend.lock().expect("mounts").attach(record.clone())?;
        if self.backend_kind() == "macos" {
            #[cfg(target_os = "macos")]
            if let Err(error) = self.publish_os(&record) {
                let _ = self.inner.backend.lock().expect("mounts").detach(&record.mount_id);
                return Err(error);
            }
        }
        Ok(self.inner.backend.lock().expect("mounts").lookup(&record.mount_id).unwrap_or(record))
    }

    pub fn unmount(&self, token: &str, mount_id: &str) -> Result<(), StorageError> {
        let _ = self.require(token, mount_id)?;
        if self.backend_kind() == "macos" {
            if let Some((point, session)) = self.inner.backend.lock().expect("mounts").location(mount_id) {
                #[cfg(target_os = "macos")]
                {
                    macos_mount::unmount_filesystem(&point)?;
                    let _ = std::fs::remove_dir_all(&session);
                    let _ = std::fs::remove_dir(&point);
                }
            }
        }
        self.inner.backend.lock().expect("mounts").detach(mount_id)
    }

    pub fn list(&self, token: &str, mount_id: &str, path: &str) -> Result<Vec<MountEntry>, StorageError> {
        let record = self.require(token, mount_id)?;
        let logical = logical_from_view(&record.view_prefix, path)?;
        let entries = self.inner.view.list(&record.session_token, &record.drive_id, &logical)?;
        if entries.iter().any(|entry| entry.kind == "symlink") {
            return Err(StorageError::unsupported("Symlinks are not available"));
        }
        Ok(entries)
    }

    pub fn stat(&self, token: &str, mount_id: &str, path: &str) -> Result<MountEntry, StorageError> {
        let record = self.require(token, mount_id)?;
        let logical = logical_from_view(&record.view_prefix, path)?;
        let entry = self.inner.view.stat(&record.session_token, &record.drive_id, &logical)?;
        if entry.kind == "symlink" {
            return Err(StorageError::unsupported("Symlinks are not available"));
        }
        Ok(entry)
    }

    pub fn read(&self, token: &str, mount_id: &str, path: &str) -> Result<Vec<u8>, StorageError> {
        let entry = self.stat(token, mount_id, path)?;
        if entry.kind != "file" {
            return Err(StorageError::unsupported("Mount is read-only"));
        }
        if entry.size == 0 {
            return Ok(Vec::new());
        }
        let mut output = Vec::with_capacity(entry.size as usize);
        let mut start = 0u64;
        while start < entry.size {
            let end = (start + MAX_RANGE_BYTES - 1).min(entry.size - 1);
            output.extend(self.read_span(token, mount_id, path, &entry, start, end)?);
            start = end + 1;
        }
        Ok(output)
    }

    pub fn read_at(&self, token: &str, mount_id: &str, path: &str, start: u64, end: u64) -> Result<Vec<u8>, StorageError> {
        let entry = self.stat(token, mount_id, path)?;
        if entry.kind != "file" {
            return Err(StorageError::unsupported("Mount is read-only"));
        }
        if start >= entry.size || entry.size == 0 {
            return Ok(Vec::new());
        }
        let mut cursor = start;
        let last = end.min(entry.size - 1);
        let mut output = Vec::new();
        while cursor <= last {
            let span_end = (cursor + MAX_RANGE_BYTES - 1).min(last);
            output.extend(self.read_span(token, mount_id, path, &entry, cursor, span_end)?);
            cursor = span_end + 1;
        }
        Ok(output)
    }

    pub fn create_file(&self, token: &str, mount_id: &str, path: &str) -> Result<(), StorageError> {
        let _ = (self.require(token, mount_id)?, logical_from_view("", path)?);
        Err(StorageError::unsupported("Mount is read-only"))
    }

    fn read_span(
        &self,
        token: &str,
        mount_id: &str,
        path: &str,
        entry: &MountEntry,
        start: u64,
        end: u64,
    ) -> Result<Vec<u8>, StorageError> {
        let record = self.require(token, mount_id)?;
        let logical = logical_from_view(&record.view_prefix, path)?;
        let identity = CacheIdentity {
            user_id: record.user_id.clone(),
            drive_id: record.drive_id.clone(),
            file_id: entry.file_id.clone(),
            version_id: entry.version_id.clone(),
        };
        self.inner.cache
            .get_or_fetch(&identity, start, end, || {
                self.inner.view
                    .read_range(&record.session_token, &record.drive_id, &logical, start, end)
                    .map_err(|error| std::io::Error::other(error.message))
            })
            .map_err(|error| StorageError::io(error.to_string()))
    }

    #[cfg(target_os = "macos")]
    fn publish_os(&self, record: &MountRecord) -> Result<(), StorageError> {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let port = macos_mount::ensure_listener(self)?;
        macos_mount::install_extension()?;
        let session = std::env::temp_dir().join(format!("arxship-fskit-{}-{}", std::process::id(), record.mount_id));
        let point = std::env::temp_dir().join(format!("arxship-volume-{}-{}", std::process::id(), record.mount_id));
        if session.components().any(|part| part.as_os_str() == "ARXSHIP-Vault") {
            return Err(StorageError::invalid_path("Path is invalid"));
        }
        std::fs::create_dir_all(&session).map_err(|error| StorageError::io(error.to_string()))?;
        std::fs::set_permissions(&session, std::fs::Permissions::from_mode(0o700)).map_err(|error| StorageError::io(error.to_string()))?;
        let mut uuid_bytes = [0u8; 16];
        getrandom::fill(&mut uuid_bytes).map_err(|_| StorageError::io("Failed to create mount"))?;
        uuid_bytes[6] = (uuid_bytes[6] & 0x0f) | 0x40;
        uuid_bytes[8] = (uuid_bytes[8] & 0x3f) | 0x80;
        let uuid = format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            uuid_bytes[0], uuid_bytes[1], uuid_bytes[2], uuid_bytes[3], uuid_bytes[4], uuid_bytes[5], uuid_bytes[6], uuid_bytes[7], uuid_bytes[8],
            uuid_bytes[9], uuid_bytes[10], uuid_bytes[11], uuid_bytes[12], uuid_bytes[13], uuid_bytes[14], uuid_bytes[15]
        );
        let body = serde_json::json!({
            "port": port,
            "mount_id": record.mount_id,
            "token": record.session_token,
            "volume_uuid": uuid,
        });
        let file = session.join("session.json");
        let mut handle = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&file)
            .map_err(|error| StorageError::io(error.to_string()))?;
        std::io::Write::write_all(&mut handle, body.to_string().as_bytes()).map_err(|error| StorageError::io(error.to_string()))?;
        if let Err(error) = macos_mount::mount_filesystem(&session, &point) {
            let _ = macos_mount::unmount_filesystem(&point);
            let _ = std::fs::remove_dir_all(&session);
            let _ = std::fs::remove_dir_all(&point);
            return Err(error);
        }
        self.inner.backend.lock().expect("mounts").set_location(&record.mount_id, &point, &session);
        Ok(())
    }

    fn require(&self, token: &str, mount_id: &str) -> Result<MountRecord, StorageError> {
        let backend = self.inner.backend.lock().expect("mounts");
        match backend.lookup(mount_id) {
            Some(record) if record.state == MountState::Mounted && record.session_token == token => Ok(record),
            _ => Err(StorageError::not_found("Mount is not available")),
        }
    }
}

fn validate_ids(token: &str, user_id: &str, drive_id: &str) -> Result<(), StorageError> {
    let token_ok = token.len() == 68 && token.starts_with("ses_") && token[4..].bytes().all(|byte| byte.is_ascii_hexdigit());
    let user_ok = user_id.len() == 20 && user_id.starts_with("usr_") && user_id[4..].bytes().all(|byte| byte.is_ascii_hexdigit());
    let drive_ok = drive_id.len() == 20 && drive_id.starts_with("drv_") && drive_id[4..].bytes().all(|byte| byte.is_ascii_hexdigit());
    if token_ok && user_ok && drive_ok {
        Ok(())
    } else {
        Err(StorageError::unauthorized("Mount is not available"))
    }
}

fn logical_from_view(prefix: &str, raw: &str) -> Result<String, StorageError> {
    if raw.contains('\0') {
        return Err(StorageError::invalid_path("Path is invalid"));
    }
    let relative = if raw.starts_with('/') || raw.contains(':') {
        if prefix.is_empty() {
            return Err(StorageError::invalid_path("Path is invalid"));
        }
        let trimmed = prefix.trim_end_matches('/');
        if raw == trimmed {
            ""
        } else if let Some(rest) = raw.strip_prefix(&format!("{trimmed}/")) {
            rest
        } else {
            return Err(StorageError::invalid_path("Path is invalid"));
        }
    } else if !prefix.is_empty() && (raw == prefix || raw.starts_with(&format!("{prefix}/"))) {
        raw.strip_prefix(&format!("{prefix}/")).unwrap_or("")
    } else {
        raw
    };
    logical_path(relative)
}

fn prefixed(prefix: &str) -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("mount id");
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{prefix}{hex}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::ContentCache;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex as StdMutex;

    struct FakeView {
        token: String,
        drive_id: String,
        files: StdMutex<HashMap<String, (String, String, Vec<u8>)>>,
        reads: AtomicUsize,
        symlink: StdMutex<Option<String>>,
    }

    impl FakeView {
        fn new() -> Self {
            let mut files = HashMap::new();
            files.insert(
                "Project/a.txt".to_string(),
                ("fil_0123456789abcdef".to_string(), "ver_aaaaaaaaaaaaaaaa".to_string(), b"alpha-bytes".to_vec()),
            );
            Self {
                token: format!("ses_{}", "ab".repeat(32)),
                drive_id: "drv_0123456789abcdef".to_string(),
                files: StdMutex::new(files),
                reads: AtomicUsize::new(0),
                symlink: StdMutex::new(None),
            }
        }
    }

    impl DriveView for FakeView {
        fn list(&self, token: &str, drive_id: &str, path: &str) -> Result<Vec<MountEntry>, StorageError> {
            self.stat(token, drive_id, path)?;
            let prefix = if path.is_empty() { String::new() } else { format!("{path}/") };
            let files = self.files.lock().expect("files");
            let mut names = Vec::new();
            for key in files.keys() {
                if path.is_empty() {
                    names.push(key.split('/').next().unwrap_or(key).to_string());
                } else if let Some(rest) = key.strip_prefix(&prefix) {
                    names.push(rest.split('/').next().unwrap_or(rest).to_string());
                }
            }
            names.sort();
            names.dedup();
            Ok(names
                .into_iter()
                .map(|name| {
                    let relative = if path.is_empty() { name.clone() } else { format!("{path}/{name}") };
                    let file = files.get(&relative);
                    MountEntry {
                        file_id: file.map(|item| item.0.clone()).unwrap_or_else(|| "fld_0123456789abcdef".to_string()),
                        relative_path: relative,
                        name,
                        kind: if file.is_some() { "file" } else { "folder" }.to_string(),
                        size: file.map(|item| item.2.len() as u64).unwrap_or(0),
                        version_id: file.map(|item| item.1.clone()).unwrap_or_default(),
                    }
                })
                .collect())
        }

        fn stat(&self, token: &str, drive_id: &str, path: &str) -> Result<MountEntry, StorageError> {
            if token != self.token || drive_id != self.drive_id {
                return Err(StorageError::unauthorized("Drive is not available"));
            }
            if self.symlink.lock().expect("symlink").as_deref() == Some(path) {
                return Ok(MountEntry {
                    file_id: "fil_ffffffffffffffff".to_string(),
                    name: "link".to_string(),
                    relative_path: path.to_string(),
                    kind: "symlink".to_string(),
                    size: 0,
                    version_id: String::new(),
                });
            }
            if path.is_empty() || path == "Project" {
                return Ok(MountEntry {
                    file_id: "fld_0123456789abcdef".to_string(),
                    name: if path.is_empty() { String::new() } else { "Project".to_string() },
                    relative_path: path.to_string(),
                    kind: "folder".to_string(),
                    size: 0,
                    version_id: String::new(),
                });
            }
            let files = self.files.lock().expect("files");
            let Some((file_id, version, bytes)) = files.get(path) else {
                return Err(StorageError::not_found("Item is not available"));
            };
            Ok(MountEntry {
                file_id: file_id.clone(),
                name: path.rsplit('/').next().unwrap_or(path).to_string(),
                relative_path: path.to_string(),
                kind: "file".to_string(),
                size: bytes.len() as u64,
                version_id: version.clone(),
            })
        }

        fn read_range(&self, token: &str, drive_id: &str, path: &str, start: u64, end: u64) -> Result<Vec<u8>, StorageError> {
            let entry = self.stat(token, drive_id, path)?;
            if entry.kind != "file" {
                return Err(StorageError::unsupported("Item is not a file"));
            }
            let files = self.files.lock().expect("files");
            let bytes = &files.get(path).expect("file").2;
            self.reads.fetch_add(1, Ordering::SeqCst);
            Ok(bytes[start as usize..=end as usize].to_vec())
        }
    }

    fn service(root_label: &str) -> (MountService<FakeView>, String) {
        let root = std::env::temp_dir().join(format!("arxship-mount-{root_label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache = ContentCache::open(root, 1024 * 1024).unwrap();
        let view = FakeView::new();
        let token = view.token.clone();
        (MountService::new(view, cache), token)
    }

    #[test]
    fn virtual_mount_lists_stats_reads_and_unmounts() {
        let (service, token) = service("basic");
        assert_eq!(service.backend_kind(), "virtual");
        let mounted = service.mount(&token, "usr_0123456789abcdef", "drv_0123456789abcdef").unwrap();
        let listed = service.list(&token, &mounted.mount_id, "").unwrap();
        assert_eq!(listed[0].name, "Project");
        let entry = service.stat(&token, &mounted.mount_id, "Project/a.txt").unwrap();
        assert_eq!(entry.kind, "file");
        assert_eq!(entry.size, 11);
        assert_eq!(service.read(&token, &mounted.mount_id, "Project/a.txt").unwrap(), b"alpha-bytes");
        service.unmount(&token, &mounted.mount_id).unwrap();
        assert_eq!(
            service.list(&token, &mounted.mount_id, "").unwrap_err().code,
            "not_found"
        );
    }

    #[test]
    fn mount_rejects_foreign_sessions_paths_and_writes() {
        let (service, token) = service("secure");
        let mounted = service.mount(&token, "usr_0123456789abcdef", "drv_0123456789abcdef").unwrap();
        let stranger = format!("ses_{}", "cd".repeat(32));
        assert_eq!(
            service.list(&stranger, &mounted.mount_id, "Project/a.txt").unwrap_err().code,
            "not_found"
        );
        assert_eq!(service.list(&token, "mnt_0123456789abcdef", "").unwrap_err().code, "not_found");
        assert!(service.mount(&token, "usr_0123456789abcdef", "drv_ffffffffffffffff").is_err());
        for path in ["../secret", "/etc/passwd", "a\\b", "a\0b", "~/vault", "C:/secret", &format!("{}/../../etc", mounted.view_prefix)] {
            assert!(service.stat(&token, &mounted.mount_id, path).is_err(), "{path}");
        }
        assert_eq!(
            service.create_file(&token, &mounted.mount_id, "Project/new.txt").unwrap_err().code,
            "unsupported"
        );
        let text = format!("{:?}", mounted);
        assert!(!text.contains(&token));
    }

    #[test]
    fn repeated_read_uses_the_cache_until_the_version_changes() {
        let (service, token) = service("cache");
        let mounted = service.mount(&token, "usr_0123456789abcdef", "drv_0123456789abcdef").unwrap();
        assert_eq!(service.read(&token, &mounted.mount_id, "Project/a.txt").unwrap(), b"alpha-bytes");
        assert_eq!(service.read(&token, &mounted.mount_id, "Project/a.txt").unwrap(), b"alpha-bytes");
        assert_eq!(service.inner.view.reads.load(Ordering::SeqCst), 1);
        {
            let mut files = service.inner.view.files.lock().expect("files");
            files.insert(
                "Project/a.txt".to_string(),
                ("fil_0123456789abcdef".to_string(), "ver_bbbbbbbbbbbbbbbb".to_string(), b"beta-bytes!".to_vec()),
            );
        }
        assert_eq!(service.read(&token, &mounted.mount_id, "Project/a.txt").unwrap(), b"beta-bytes!");
        assert_eq!(service.inner.view.reads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn symlink_targets_are_not_followed() {
        let (service, token) = service("link");
        let mounted = service.mount(&token, "usr_0123456789abcdef", "drv_0123456789abcdef").unwrap();
        *service.inner.view.symlink.lock().expect("symlink") = Some("Project/link".to_string());
        assert_eq!(
            service.read(&token, &mounted.mount_id, "Project/link").unwrap_err().code,
            "unsupported"
        );
        assert_eq!(service.inner.view.reads.load(Ordering::SeqCst), 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "macOS keeps the FSKit module disabled until File System Extensions is enabled"]
    fn native_macos_mount_is_a_filesystem() {
        let root = std::env::temp_dir().join(format!("arxship-native-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache = ContentCache::open(root, 1024 * 1024).unwrap();
        let view = FakeView::new();
        let token = view.token.clone();
        let service = MountService::macos(view, cache);
        assert_eq!(service.backend_kind(), "macos");
        let mounted = service.mount(&token, "usr_0123456789abcdef", "drv_0123456789abcdef").unwrap();
        let point = std::path::PathBuf::from(&mounted.mount_path);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_eq!(super::macos_mount::filesystem_type(&point).unwrap(), "arxship");
            let names = std::fs::read_dir(&point).unwrap().map(|entry| entry.unwrap().file_name().into_encoded_bytes()).collect::<Vec<_>>();
            assert!(names.iter().any(|name| name == b"Project"));
            assert!(!names.iter().any(|name| name == b"session.json"));
            let file = point.join("Project").join("a.txt");
            assert_eq!(std::fs::read(&file).unwrap(), b"alpha-bytes");
            assert!(std::fs::write(point.join("new.txt"), b"nope").is_err());
        }));
        let unmounted = service.unmount(&token, &mounted.mount_id);
        assert!(unmounted.is_ok());
        assert!(super::macos_mount::filesystem_type(&point).map(|kind| kind != "arxship").unwrap_or(true));
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
    }
}
