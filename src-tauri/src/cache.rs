//! Bounded range cache for Drive reads.
//!
//! The cache is not Drive storage. Entries are keyed by user, drive, file,
//! and version, plus the byte span. A path alone is never the key.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::io::AsRawFd;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_RANGE_BYTES: u64 = 1024 * 1024;
pub const DEFAULT_CACHE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_IN_FLIGHT: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CacheIdentity {
    pub user_id: String,
    pub drive_id: String,
    pub file_id: String,
    pub version_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheState {
    Missing,
    Cached,
    Stale,
    Fetching,
    Failed,
}

pub struct ContentCache {
    root: PathBuf,
    max_bytes: u64,
    max_entry_bytes: u64,
    flights: Mutex<HashMap<String, Arc<Flight>>>,
}

struct Flight {
    done: Mutex<Option<Result<Vec<u8>, String>>>,
    cv: Condvar,
}

#[derive(Serialize, Deserialize)]
struct EntryMeta {
    user_id: String,
    drive_id: String,
    file_id: String,
    version_id: String,
    start: u64,
    end: u64,
    size: u64,
    sha256: String,
    cached_unix: u64,
    last_access: u64,
}

impl ContentCache {
    pub fn open(root: PathBuf, max_bytes: u64) -> io::Result<Self> {
        fs::create_dir_all(&root)?;
        let max_bytes = if max_bytes == 0 { DEFAULT_CACHE_BYTES } else { max_bytes };
        Ok(Self {
            root,
            max_bytes,
            max_entry_bytes: MAX_RANGE_BYTES,
            flights: Mutex::new(HashMap::new()),
        })
    }

    pub fn lookup(&self, identity: &CacheIdentity, start: u64, end: u64) -> Result<Option<Vec<u8>>, io::Error> {
        let name = entry_name(identity, start, end);
        let meta_path = self.root.join(format!("{name}.json"));
        let data_path = self.root.join(format!("{name}.bin"));
        if !meta_path.is_file() || !data_path.is_file() {
            let _state = CacheState::Missing;
            return Ok(None);
        }
        if is_symlink(&meta_path) || is_symlink(&data_path) {
            let _ = fs::remove_file(&meta_path);
            let _ = fs::remove_file(&data_path);
            return Ok(None);
        }
        let meta: EntryMeta = match serde_json::from_slice(&fs::read(&meta_path)?) {
            Ok(meta) => meta,
            Err(_) => {
                let _ = fs::remove_file(&meta_path);
                let _ = fs::remove_file(&data_path);
                return Ok(None);
            }
        };
        if meta.user_id != identity.user_id
            || meta.drive_id != identity.drive_id
            || meta.file_id != identity.file_id
            || meta.version_id != identity.version_id
            || meta.start != start
            || meta.end != end
        {
            let _state = CacheState::Stale;
            return Ok(None);
        }
        let bytes = fs::read(&data_path)?;
        if hex_sha256(&bytes) != meta.sha256 {
            let _ = fs::remove_file(&meta_path);
            let _ = fs::remove_file(&data_path);
            return Ok(None);
        }
        let mut touched = meta;
        touched.last_access = now_secs();
        let _ = self.write_meta(&name, &touched);
        let _state = CacheState::Cached;
        Ok(Some(bytes))
    }

    pub fn store(&self, identity: &CacheIdentity, start: u64, end: u64, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() as u64 > self.max_entry_bytes || end < start || (end - start + 1) != bytes.len() as u64 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "cache entry is too large"));
        }
        let name = entry_name(identity, start, end);
        let _lock = self.lock_entry(&name)?;
        atomic_write(&self.root, &format!("{name}.bin"), bytes)?;
        let meta = EntryMeta {
            user_id: identity.user_id.clone(),
            drive_id: identity.drive_id.clone(),
            file_id: identity.file_id.clone(),
            version_id: identity.version_id.clone(),
            start,
            end,
            size: bytes.len() as u64,
            sha256: hex_sha256(bytes),
            cached_unix: now_secs(),
            last_access: now_secs(),
        };
        self.write_meta(&name, &meta)?;
        self.evict()?;
        Ok(())
    }

    pub fn get_or_fetch<F>(&self, identity: &CacheIdentity, start: u64, end: u64, fetch: F) -> Result<Vec<u8>, io::Error>
    where
        F: FnOnce() -> Result<Vec<u8>, io::Error>,
    {
        if let Some(hit) = self.lookup(identity, start, end)? {
            let _state = CacheState::Cached;
            return Ok(hit);
        }
        let name = entry_name(identity, start, end);
        let flight = {
            let mut flights = self.flights.lock().expect("cache flights");
            if let Some(existing) = flights.get(&name) {
                Some(existing.clone())
            } else if flights.len() >= MAX_IN_FLIGHT {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "too many cache fetches"));
            } else {
                let created = Arc::new(Flight {
                    done: Mutex::new(None),
                    cv: Condvar::new(),
                });
                flights.insert(name.clone(), created);
                let _state = CacheState::Fetching;
                None
            }
        };
        if let Some(flight) = flight {
            let mut done = flight.done.lock().expect("cache flight");
            while done.is_none() {
                done = flight.cv.wait(done).expect("cache flight wait");
            }
            return match done.as_ref().expect("finished flight") {
                Ok(bytes) => Ok(bytes.clone()),
                Err(message) => Err(io::Error::other(message.clone())),
            };
        }
        let fetched = fetch();
        if let Ok(bytes) = &fetched {
            let _ = self.store(identity, start, end, bytes);
        } else {
            let _state = CacheState::Failed;
        }
        let flight = self.flights.lock().expect("cache flights").get(&name).cloned();
        if let Some(flight) = flight {
            let mut done = flight.done.lock().expect("cache flight");
            *done = Some(match &fetched {
                Ok(bytes) => Ok(bytes.clone()),
                Err(error) => Err(error.to_string()),
            });
            flight.cv.notify_all();
        }
        self.flights.lock().expect("cache flights").remove(&name);
        fetched
    }

    fn write_meta(&self, name: &str, meta: &EntryMeta) -> io::Result<()> {
        let bytes = serde_json::to_vec(meta).map_err(|error| io::Error::other(error.to_string()))?;
        atomic_write(&self.root, &format!("{name}.json"), &bytes)
    }

    fn lock_entry(&self, name: &str) -> io::Result<File> {
        let path = self.root.join(format!("{name}.lock"));
        // A lock file: its contents are never used, so never truncated.
        let file = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(path)?;
        #[cfg(unix)]
        {
            let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if result != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(file)
    }

    fn evict(&self) -> io::Result<()> {
        let mut entries = Vec::new();
        for item in fs::read_dir(&self.root)? {
            let item = item?;
            let path = item.path();
            let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            if !name.ends_with(".json") {
                continue;
            }
            let Ok(meta) = serde_json::from_slice::<EntryMeta>(&fs::read(&path)?) else {
                continue;
            };
            entries.push((meta.last_access, meta.size, name.trim_end_matches(".json").to_string()));
        }
        let mut total: u64 = entries.iter().map(|entry| entry.1).sum();
        entries.sort_by_key(|entry| entry.0);
        for (_, size, name) in entries {
            if total <= self.max_bytes {
                break;
            }
            let _ = fs::remove_file(self.root.join(format!("{name}.bin")));
            let _ = fs::remove_file(self.root.join(format!("{name}.json")));
            total = total.saturating_sub(size);
        }
        Ok(())
    }
}

pub fn default_cache_root() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ARXSHIP")
        .join("drive-cache")
}

fn entry_name(identity: &CacheIdentity, start: u64, end: u64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(identity.user_id.as_bytes());
    hasher.update([0]);
    hasher.update(identity.drive_id.as_bytes());
    hasher.update([0]);
    hasher.update(identity.file_id.as_bytes());
    hasher.update([0]);
    hasher.update(identity.version_id.as_bytes());
    hasher.update([0]);
    hasher.update(start.to_le_bytes());
    hasher.update(end.to_le_bytes());
    hex_encode(&hasher.finalize())
}

fn hex_sha256(bytes: &[u8]) -> String {
    hex_encode(&Sha256::digest(bytes))
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|value| value.as_secs()).unwrap_or(0)
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).map(|meta| meta.file_type().is_symlink()).unwrap_or(false)
}

fn atomic_write(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let temporary = dir.join(format!("{name}.tmp"));
    let final_path = dir.join(name);
    {
        let mut file = OpenOptions::new().create(true).write(true).truncate(true).open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    fs::rename(temporary, final_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::Duration;

    fn temp_root(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "arxship-cache-{label}-{}-{}",
            std::process::id(),
            now_secs()
        ));
        let _ = fs::remove_dir_all(&path);
        path
    }

    fn identity(user: &str, drive: &str, version: &str) -> CacheIdentity {
        CacheIdentity {
            user_id: user.to_string(),
            drive_id: drive.to_string(),
            file_id: "fil_0123456789abcdef".to_string(),
            version_id: version.to_string(),
        }
    }

    #[test]
    fn cache_miss_then_hit_and_exact_range() {
        let cache = ContentCache::open(temp_root("hit"), 1024).unwrap();
        let id = identity("usr_aaaaaaaaaaaaaaaa", "drv_aaaaaaaaaaaaaaaa", "ver_aaaaaaaaaaaaaaaa");
        assert!(cache.lookup(&id, 0, 3).unwrap().is_none());
        cache.store(&id, 0, 3, b"abcd").unwrap();
        assert_eq!(cache.lookup(&id, 0, 3).unwrap().unwrap(), b"abcd");
        assert!(cache.lookup(&id, 4, 7).unwrap().is_none());
        assert!(cache.root.read_dir().unwrap().all(|item| {
            let name = item.unwrap().file_name().into_encoded_bytes();
            !name.ends_with(b".tmp")
        }));
    }

    #[test]
    fn stale_version_user_and_drive_stay_isolated() {
        let cache = ContentCache::open(temp_root("iso"), 1024).unwrap();
        let current = identity("usr_aaaaaaaaaaaaaaaa", "drv_aaaaaaaaaaaaaaaa", "ver_v1");
        cache.store(&current, 0, 3, b"old!").unwrap();
        let next = identity("usr_aaaaaaaaaaaaaaaa", "drv_aaaaaaaaaaaaaaaa", "ver_v2");
        assert!(cache.lookup(&next, 0, 3).unwrap().is_none());
        assert_eq!(cache.lookup(&current, 0, 3).unwrap().unwrap(), b"old!");
        let other_user = identity("usr_bbbbbbbbbbbbbbbb", "drv_aaaaaaaaaaaaaaaa", "ver_v1");
        let other_drive = identity("usr_aaaaaaaaaaaaaaaa", "drv_bbbbbbbbbbbbbbbb", "ver_v1");
        assert!(cache.lookup(&other_user, 0, 3).unwrap().is_none());
        assert!(cache.lookup(&other_drive, 0, 3).unwrap().is_none());
    }

    #[test]
    fn corrupted_entry_is_discarded() {
        let cache = ContentCache::open(temp_root("bad"), 1024).unwrap();
        let id = identity("usr_aaaaaaaaaaaaaaaa", "drv_aaaaaaaaaaaaaaaa", "ver_v1");
        cache.store(&id, 0, 3, b"abcd").unwrap();
        let name = entry_name(&id, 0, 3);
        fs::write(cache.root.join(format!("{name}.bin")), b"zzzz").unwrap();
        assert!(cache.lookup(&id, 0, 3).unwrap().is_none());
        assert!(!cache.root.join(format!("{name}.bin")).exists());
    }

    #[test]
    fn eviction_keeps_the_cache_inside_its_limit() {
        let cache = ContentCache::open(temp_root("evict"), 4).unwrap();
        let id = identity("usr_aaaaaaaaaaaaaaaa", "drv_aaaaaaaaaaaaaaaa", "ver_v1");
        cache.store(&id, 0, 3, b"abcd").unwrap();
        thread::sleep(Duration::from_millis(1100));
        cache.store(&id, 4, 7, b"efgh").unwrap();
        assert!(cache.lookup(&id, 0, 3).unwrap().is_none());
        assert_eq!(cache.lookup(&id, 4, 7).unwrap().unwrap(), b"efgh");
    }

    #[test]
    fn store_failure_does_not_hide_fetched_bytes() {
        let root = temp_root("fail");
        let cache = ContentCache::open(root.clone(), 1024).unwrap();
        let file = root.join("not-a-directory");
        fs::write(&file, b"x").unwrap();
        let broken = ContentCache {
            root: file,
            max_bytes: 1024,
            max_entry_bytes: MAX_RANGE_BYTES,
            flights: Mutex::new(HashMap::new()),
        };
        let id = identity("usr_aaaaaaaaaaaaaaaa", "drv_aaaaaaaaaaaaaaaa", "ver_v1");
        let bytes = broken
            .get_or_fetch(&id, 0, 3, || Ok(b"abcd".to_vec()))
            .unwrap();
        assert_eq!(bytes, b"abcd");
        let _ = cache;
    }

    #[test]
    fn one_fetch_serves_waiters_for_the_same_key() {
        let cache = Arc::new(ContentCache::open(temp_root("join"), 1024).unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..2 {
            let cache = cache.clone();
            let hits = hits.clone();
            handles.push(thread::spawn(move || {
                let id = identity("usr_aaaaaaaaaaaaaaaa", "drv_aaaaaaaaaaaaaaaa", "ver_v1");
                cache
                    .get_or_fetch(&id, 0, 3, || {
                        hits.fetch_add(1, Ordering::SeqCst);
                        thread::sleep(Duration::from_millis(40));
                        Ok(b"abcd".to_vec())
                    })
                    .unwrap()
            }));
        }
        let results: Vec<_> = handles.into_iter().map(|handle| handle.join().unwrap()).collect();
        assert_eq!(results, vec![b"abcd".to_vec(), b"abcd".to_vec()]);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn default_cache_root_is_outside_the_vault() {
        let root = default_cache_root();
        let text = root.to_string_lossy();
        assert!(!text.contains("ARXSHIP-Vault"));
        assert!(text.contains("drive-cache"));
    }
}
