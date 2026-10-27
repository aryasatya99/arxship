//! Launch Sets (F3): named lists of ARXSHIP Drive items, each with the app
//! it opens in ("" for the default app). Kept in `metadata/launch-sets.json`
//! as logical Drive paths; an item follows its file through every rename
//! and move. An item whose file is in Trash, or gone, stays in its set and
//! is shown as such, so the set can be repaired instead of silently shrinking.

use super::{LocalStorageBackend, StorageError};

pub const MAX_LAUNCH_SETS: usize = 50;
pub const MAX_LAUNCH_ITEMS: usize = 50;
const MAX_SET_NAME: usize = 80;

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct LaunchSetStore {
    #[serde(default)]
    sets: Vec<StoredSet>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct StoredSet {
    id: String,
    name: String,
    #[serde(default)]
    items: Vec<StoredItem>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct StoredItem {
    relative_path: String,
    #[serde(default)]
    bundle_id: String,
}

/// A set as the window sees it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LaunchSet {
    pub id: String,
    pub name: String,
    pub items: Vec<LaunchItem>,
}

/// `status`: "available", "in_trash", or "missing".
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LaunchItem {
    pub relative_path: String,
    pub bundle_id: String,
    pub kind: String,
    pub status: String,
}

fn under(path: &str, prefix: &str) -> Option<String> {
    if path == prefix {
        Some(String::new())
    } else {
        path.strip_prefix(&format!("{prefix}/")).map(str::to_string)
    }
}

fn join(base: &str, rest: &str) -> String {
    if rest.is_empty() {
        base.to_string()
    } else {
        format!("{base}/{rest}")
    }
}

fn valid_set_id(id: &str) -> bool {
    id.strip_prefix("ls_").is_some_and(|rest| rest.len() == 16 && rest.chars().all(|c| c.is_ascii_hexdigit()))
}

fn clean_set_name(name: &str) -> Result<String, StorageError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_SET_NAME || name.chars().any(char::is_control) {
        return Err(StorageError::invalid_name(format!("A set name needs 1 to {MAX_SET_NAME} characters")));
    }
    Ok(name.to_string())
}

/// A bundle id as macOS writes them, or "" for the default app.
fn valid_bundle_id(bundle_id: &str) -> bool {
    bundle_id.is_empty()
        || (bundle_id.len() <= 200
            && bundle_id.contains('.')
            && bundle_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_'))
}

impl LocalStorageBackend {
    fn launch_sets_file(&self) -> Result<std::path::PathBuf, StorageError> {
        Ok(self.ensure_vault_child("metadata")?.join("launch-sets.json"))
    }

    fn read_launch_sets(&self) -> Result<LaunchSetStore, StorageError> {
        let path = self.launch_sets_file()?;
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(LaunchSetStore::default());
        }
        let bytes = std::fs::read(&path).map_err(|_| StorageError::io("Failed to read Launch Sets"))?;
        serde_json::from_slice(&bytes).map_err(|_| StorageError::io("Launch Sets are unreadable"))
    }

    fn write_launch_sets(&self, store: &LaunchSetStore) -> Result<(), StorageError> {
        let path = self.launch_sets_file()?;
        let temporary = path.with_file_name(".launch-sets.json.tmp");
        let json = serde_json::to_vec_pretty(store).map_err(|_| StorageError::io("Failed to save Launch Sets"))?;
        std::fs::write(&temporary, json).map_err(|_| StorageError::io("Failed to save Launch Sets"))?;
        if std::fs::rename(&temporary, &path).is_err() {
            let _ = std::fs::remove_file(&temporary);
            return Err(StorageError::io("Failed to save Launch Sets"));
        }
        Ok(())
    }

    /// Change one set under the Primary lock, then save.
    fn change_launch_set(
        &self,
        id: &str,
        change: impl FnOnce(&mut StoredSet) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        if !valid_set_id(id) {
            return Err(StorageError::invalid_path("Launch Set id is invalid"));
        }
        let _primary = self.enter_primary()?;
        let mut store = self.read_launch_sets()?;
        let set = store
            .sets
            .iter_mut()
            .find(|set| set.id == id)
            .ok_or_else(|| StorageError::not_found("Launch Set does not exist"))?;
        change(set)?;
        self.write_launch_sets(&store)
    }

    /// Drive paths that are in Trash now (the item or a folder above it).
    fn trashed_drive_paths(&self) -> Vec<String> {
        self.read_manifest()
            .map(|manifest| {
                manifest
                    .values()
                    .map(|value| Self::decode_origin(value))
                    .filter(|(location, _)| location == "drive")
                    .map(|(_, path)| path)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn list_launch_sets_inner(&self) -> Result<Vec<LaunchSet>, StorageError> {
        let store = self.read_launch_sets()?;
        let trashed = self.trashed_drive_paths();
        Ok(store
            .sets
            .into_iter()
            .map(|set| LaunchSet {
                id: set.id,
                name: set.name,
                items: set
                    .items
                    .into_iter()
                    .map(|item| {
                        let entry = self.confined_entry("drive", &item.relative_path).ok();
                        let status = if entry.is_some() {
                            "available"
                        } else if trashed.iter().any(|path| under(&item.relative_path, path).is_some()) {
                            "in_trash"
                        } else {
                            "missing"
                        };
                        let kind = match &entry {
                            Some(entry) if entry.canonical.is_dir() => "folder",
                            Some(_) => "file",
                            None => "",
                        };
                        LaunchItem {
                            relative_path: item.relative_path,
                            bundle_id: item.bundle_id,
                            kind: kind.to_string(),
                            status: status.to_string(),
                        }
                    })
                    .collect(),
            })
            .collect())
    }

    pub(super) fn create_launch_set_inner(&self, name: &str) -> Result<String, StorageError> {
        let name = clean_set_name(name)?;
        let _primary = self.enter_primary()?;
        let mut store = self.read_launch_sets()?;
        if store.sets.len() >= MAX_LAUNCH_SETS {
            return Err(StorageError::invalid_path(format!("At most {MAX_LAUNCH_SETS} Launch Sets")));
        }
        if store.sets.iter().any(|set| set.name.to_lowercase() == name.to_lowercase()) {
            return Err(StorageError::already_exists("A Launch Set with this name already exists"));
        }
        let mut id;
        loop {
            let mut bytes = [0u8; 8];
            getrandom::fill(&mut bytes).map_err(|_| StorageError::io("Failed to create a Launch Set"))?;
            id = format!("ls_{}", bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>());
            if !store.sets.iter().any(|set| set.id == id) {
                break;
            }
        }
        store.sets.push(StoredSet { id: id.clone(), name, items: Vec::new() });
        self.write_launch_sets(&store)?;
        Ok(id)
    }

    pub(super) fn rename_launch_set_inner(&self, id: &str, name: &str) -> Result<(), StorageError> {
        let name = clean_set_name(name)?;
        if !valid_set_id(id) {
            return Err(StorageError::invalid_path("Launch Set id is invalid"));
        }
        let _primary = self.enter_primary()?;
        let mut store = self.read_launch_sets()?;
        if store.sets.iter().any(|set| set.id != id && set.name.to_lowercase() == name.to_lowercase()) {
            return Err(StorageError::already_exists("A Launch Set with this name already exists"));
        }
        let set = store
            .sets
            .iter_mut()
            .find(|set| set.id == id)
            .ok_or_else(|| StorageError::not_found("Launch Set does not exist"))?;
        set.name = name;
        self.write_launch_sets(&store)
    }

    pub(super) fn delete_launch_set_inner(&self, id: &str) -> Result<(), StorageError> {
        if !valid_set_id(id) {
            return Err(StorageError::invalid_path("Launch Set id is invalid"));
        }
        let _primary = self.enter_primary()?;
        let mut store = self.read_launch_sets()?;
        let before = store.sets.len();
        store.sets.retain(|set| set.id != id);
        if store.sets.len() == before {
            return Err(StorageError::not_found("Launch Set does not exist"));
        }
        self.write_launch_sets(&store)
    }

    /// Add existing Drive items (all or none), each once, with the default app.
    pub(super) fn add_launch_items_inner(&self, id: &str, paths: &[String]) -> Result<(), StorageError> {
        let mut logical = Vec::new();
        for path in paths {
            let normalized = self.normalize_logical(path)?;
            if normalized.is_empty() {
                return Err(StorageError::invalid_path("Choose a file or folder"));
            }
            let entry = self.confined_entry("drive", &normalized)?;
            if !logical.contains(&entry.logical) {
                logical.push(entry.logical);
            }
        }
        self.change_launch_set(id, |set| {
            for path in logical {
                if !set.items.iter().any(|item| item.relative_path == path) {
                    set.items.push(StoredItem { relative_path: path, bundle_id: String::new() });
                }
            }
            if set.items.len() > MAX_LAUNCH_ITEMS {
                return Err(StorageError::invalid_path(format!("A Launch Set holds at most {MAX_LAUNCH_ITEMS} items")));
            }
            Ok(())
        })
    }

    pub(super) fn remove_launch_items_inner(&self, id: &str, paths: &[String]) -> Result<(), StorageError> {
        self.change_launch_set(id, |set| {
            set.items.retain(|item| !paths.contains(&item.relative_path));
            Ok(())
        })
    }

    /// The app an item opens in; "" for the default app.
    pub(super) fn set_launch_item_app_inner(&self, id: &str, path: &str, bundle_id: &str) -> Result<(), StorageError> {
        if !valid_bundle_id(bundle_id) {
            return Err(StorageError::invalid_path("App id is invalid"));
        }
        self.change_launch_set(id, |set| {
            let item = set
                .items
                .iter_mut()
                .find(|item| item.relative_path == path)
                .ok_or_else(|| StorageError::not_found("Item is not in this Launch Set"))?;
            item.bundle_id = bundle_id.to_string();
            Ok(())
        })
    }

    /// Move items of `from` (and anything inside it) to `to`. Called by
    /// every Drive rename and move, inside the Primary lock.
    pub(super) fn relocate_launch_items(&self, from: &str, to: &str) -> Result<(), StorageError> {
        let mut store = self.read_launch_sets()?;
        let mut changed = false;
        for set in &mut store.sets {
            for item in &mut set.items {
                if let Some(rest) = under(&item.relative_path, from) {
                    item.relative_path = join(to, &rest);
                    changed = true;
                }
            }
        }
        if changed {
            self.write_launch_sets(&store)?;
        }
        Ok(())
    }
}
