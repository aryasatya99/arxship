//! Finder-style tags for ARXSHIP Drive items.
//!
//! A Drive item's identity is its Drive logical path, the same identity the
//! version history uses. Tags follow every Drive rename and move through
//! `relocate_version_records`, and are parked with an item while it sits in
//! Trash. Only the fixed tag ids below are accepted.

use std::collections::BTreeMap;
use std::fs;

use super::{FsLocation, LocalStorageBackend, RagSource, StorageBackend, StorageError};

/// Stable id, display name. Order is the display order.
pub const TAG_DEFINITIONS: &[(&str, &str)] = &[
    ("red", "Red"),
    ("orange", "Orange"),
    ("yellow", "Yellow"),
    ("green", "Green"),
    ("blue", "Blue"),
    ("purple", "Purple"),
    ("gray", "Gray"),
];

pub const TAGS_ONLY_DRIVE: &str = "Tags belong to ARXSHIP Drive files and folders.";
const MAX_TAG_METADATA_SOURCES: usize = 50;
/// Most items one bulk tag change touches.
pub const MAX_BULK_TAG_ITEMS: usize = 1000;
/// "Group By" values a folder view can keep. "none" clears the setting.
const GROUP_BY_VALUES: &[&str] = &["kind", "date", "tags", "folder"];

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct TagStore {
    /// Drive logical path -> tag ids in display order.
    #[serde(default)]
    items: BTreeMap<String, Vec<String>>,
    /// Trash name -> (path inside the trashed item, "" for itself) -> tag ids.
    #[serde(default)]
    trashed: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    /// Folder view "Group By", keyed "drive:<path>", "<place>:<path>",
    /// "recents:" or "search:". Drive keys follow renames and moves.
    #[serde(default)]
    views: BTreeMap<String, String>,
}

fn drive_view_key(logical: &str) -> String {
    format!("drive:{logical}")
}

fn tag_order(id: &str) -> Option<usize> {
    TAG_DEFINITIONS.iter().position(|(known, _)| *known == id)
}

pub fn tag_name(id: &str) -> &'static str {
    TAG_DEFINITIONS
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, name)| *name)
        .unwrap_or("")
}

fn clean_tags(tags: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = tags
        .iter()
        .filter(|tag| tag_order(tag).is_some())
        .cloned()
        .collect();
    kept.sort_by_key(|tag| tag_order(tag));
    kept.dedup();
    kept
}

fn under(path: &str, prefix: &str) -> Option<String> {
    if path == prefix {
        Some(String::new())
    } else {
        path.strip_prefix(&format!("{prefix}/")).map(str::to_string)
    }
}

fn join(base: &str, rest: &str) -> String {
    match (base.is_empty(), rest.is_empty()) {
        (_, true) => base.to_string(),
        (true, false) => rest.to_string(),
        (false, false) => format!("{base}/{rest}"),
    }
}

impl LocalStorageBackend {
    fn tags_file(&self) -> Result<std::path::PathBuf, StorageError> {
        let root = self.ensure_vault_child("tags")?;
        Ok(root.join("drive.json"))
    }

    /// A missing file is an empty store. An unreadable one is an error, so
    /// existing metadata is never silently replaced.
    pub(super) fn read_tag_store(&self) -> Result<TagStore, StorageError> {
        let path = self.tags_file()?;

        if fs::symlink_metadata(&path).is_err() {
            return Ok(TagStore::default());
        }

        let root = self.ensure_vault_child("tags")?;
        let canonical = self.canonicalize_existing(&path)?;
        self.ensure_inside(&canonical, &root)?;
        let bytes = fs::read(&canonical).map_err(|_| StorageError::io("Failed to read tags"))?;
        serde_json::from_slice(&bytes).map_err(|_| StorageError::io("Tag metadata is unreadable"))
    }

    fn write_tag_store(&self, store: &TagStore) -> Result<(), StorageError> {
        let path = self.tags_file()?;
        let root = self.ensure_vault_child("tags")?;
        let temporary = root.join(".drive.json.tmp");
        let json = serde_json::to_vec_pretty(store)
            .map_err(|_| StorageError::io("Failed to encode tags"))?;

        fs::write(&temporary, json).map_err(|_| StorageError::io("Failed to save tags"))?;

        if fs::rename(&temporary, &path).is_err() {
            let _ = fs::remove_file(&temporary);
            return Err(StorageError::io("Failed to save tags"));
        }

        Ok(())
    }

    /// The logical path of an existing Drive item, confined to the Drive root.
    fn tag_target(&self, location: &str, relative_path: &str) -> Result<String, StorageError> {
        if Self::parse_location(location)? != FsLocation::Drive {
            return Err(StorageError::unsupported(TAGS_ONLY_DRIVE));
        }

        let logical = self.normalize_logical(relative_path)?;

        if logical.is_empty() {
            return Err(StorageError::invalid_path("Choose a file or folder to tag"));
        }

        let entry = self.confined_entry("drive", &logical)?;
        Ok(entry.logical)
    }

    pub(super) fn item_tags_inner(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<Vec<String>, StorageError> {
        let logical = self.tag_target(location, relative_path)?;
        let store = self.read_tag_store()?;
        Ok(store.items.get(&logical).map(|tags| clean_tags(tags)).unwrap_or_default())
    }

    pub(super) fn set_item_tag_inner(
        &self,
        location: &str,
        relative_path: &str,
        tag: &str,
        enabled: bool,
    ) -> Result<Vec<String>, StorageError> {
        if tag_order(tag).is_none() {
            return Err(StorageError::invalid_path("Tag is not available"));
        }

        let _primary = self.enter_primary()?;
        let logical = self.tag_target(location, relative_path)?;
        let mut store = self.read_tag_store()?;
        let mut tags = store.items.get(&logical).cloned().unwrap_or_default();

        if enabled {
            tags.push(tag.to_string());
        } else {
            tags.retain(|existing| existing != tag);
        }

        let tags = clean_tags(&tags);

        if tags.is_empty() {
            store.items.remove(&logical);
        } else {
            store.items.insert(logical, tags.clone());
        }

        self.write_tag_store(&store)?;
        Ok(tags)
    }

    /// Add or remove one tag on many Drive items at once. Every path is
    /// checked before anything is written; one bad path refuses them all.
    /// Returns each item's tags after the change.
    pub(super) fn set_items_tag_inner(
        &self,
        location: &str,
        relative_paths: &[String],
        tag: &str,
        enabled: bool,
    ) -> Result<BTreeMap<String, Vec<String>>, StorageError> {
        if tag_order(tag).is_none() {
            return Err(StorageError::invalid_path("Tag is not available"));
        }
        if relative_paths.is_empty() {
            return Err(StorageError::invalid_path("Choose a file or folder to tag"));
        }
        if relative_paths.len() > MAX_BULK_TAG_ITEMS {
            return Err(StorageError::invalid_path(format!(
                "Tag at most {MAX_BULK_TAG_ITEMS} items at a time"
            )));
        }

        let _primary = self.enter_primary()?;
        let mut targets = Vec::new();
        for path in relative_paths {
            let logical = self.tag_target(location, path)?;
            if !targets.contains(&logical) {
                targets.push(logical);
            }
        }

        let mut store = self.read_tag_store()?;
        let mut result = BTreeMap::new();
        for logical in targets {
            let mut tags = store.items.get(&logical).cloned().unwrap_or_default();
            if enabled {
                tags.push(tag.to_string());
            } else {
                tags.retain(|existing| existing != tag);
            }
            let tags = clean_tags(&tags);
            if tags.is_empty() {
                store.items.remove(&logical);
            } else {
                store.items.insert(logical.clone(), tags.clone());
            }
            result.insert(logical, tags);
        }

        self.write_tag_store(&store)?;
        Ok(result)
    }

    /// The store key of a folder view: an existing folder in a known place,
    /// or the Recents and search-results views.
    fn view_key(&self, location: &str, relative_path: &str) -> Result<String, StorageError> {
        if location == "search" {
            if !relative_path.is_empty() {
                return Err(StorageError::invalid_path("Search results have no folder"));
            }
            return Ok("search:".to_string());
        }

        match Self::parse_location(location)? {
            FsLocation::Trash => Err(StorageError::unsupported("Trash is not grouped")),
            FsLocation::Recents => Ok("recents:".to_string()),
            parsed => {
                let logical = self.normalize_logical(relative_path)?;
                if !logical.is_empty() {
                    let entry = self.confined_entry(location, &logical)?;
                    if !entry.canonical.is_dir() {
                        return Err(StorageError::not_a_directory("Group By is set on folders"));
                    }
                    if parsed == FsLocation::Drive {
                        return Ok(drive_view_key(&entry.logical));
                    }
                    return Ok(format!("{location}:{}", entry.logical));
                }
                Ok(format!("{location}:"))
            }
        }
    }

    /// The folder's "Group By", or "" when none is set.
    pub(super) fn view_group_by_inner(&self, location: &str, relative_path: &str) -> Result<String, StorageError> {
        let key = self.view_key(location, relative_path)?;
        Ok(self.read_tag_store()?.views.get(&key).cloned().unwrap_or_default())
    }

    pub(super) fn set_view_group_by_inner(
        &self,
        location: &str,
        relative_path: &str,
        group_by: &str,
    ) -> Result<(), StorageError> {
        if group_by != "none" && !GROUP_BY_VALUES.contains(&group_by) {
            return Err(StorageError::invalid_path("Group By value is not available"));
        }

        let _primary = self.enter_primary()?;
        let key = self.view_key(location, relative_path)?;
        let mut store = self.read_tag_store()?;
        if group_by == "none" {
            if store.views.remove(&key).is_none() {
                return Ok(());
            }
        } else {
            store.views.insert(key, group_by.to_string());
        }
        self.write_tag_store(&store)
    }

    /// Tags of Drive items that exist now. Parked and stale entries are not active.
    pub(super) fn drive_tag_map_inner(&self) -> Result<BTreeMap<String, Vec<String>>, StorageError> {
        let store = self.read_tag_store()?;
        let mut active = BTreeMap::new();

        for (path, tags) in store.items {
            let tags = clean_tags(&tags);

            if !tags.is_empty() && self.confined_entry("drive", &path).is_ok() {
                active.insert(path, tags);
            }
        }

        Ok(active)
    }

    pub(super) fn tagged_items_inner(&self, tag: &str) -> Result<Vec<super::FileSystemItem>, StorageError> {
        if tag_order(tag).is_none() {
            return Err(StorageError::invalid_path("Tag is not available"));
        }

        let mut items = Vec::new();

        for (path, tags) in self.drive_tag_map_inner()? {
            if tags.iter().any(|existing| existing == tag) {
                if let Ok(item) = self.metadata("drive", &path) {
                    items.push(item);
                }
            }
        }

        items.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
        Ok(items)
    }

    /// Move tags of `from` (and anything inside it) to `to`. Called by every
    /// Drive rename and move, inside the Primary lock.
    pub(super) fn relocate_drive_tags(&self, from: &str, to: &str) -> Result<(), StorageError> {
        let mut store = self.read_tag_store()?;
        let moving: Vec<String> = store
            .items
            .keys()
            .filter(|path| under(path, from).is_some())
            .cloned()
            .collect();
        let moving_views: Vec<String> = store
            .views
            .keys()
            .filter(|key| key.strip_prefix("drive:").is_some_and(|path| under(path, from).is_some()))
            .cloned()
            .collect();

        if moving.is_empty() && moving_views.is_empty() {
            return Ok(());
        }

        for path in moving {
            if let Some(tags) = store.items.remove(&path) {
                let rest = under(&path, from).unwrap_or_default();
                store.items.insert(join(to, &rest), tags);
            }
        }

        for key in moving_views {
            if let Some(view) = store.views.remove(&key) {
                let rest = under(&key["drive:".len()..], from).unwrap_or_default();
                store.views.insert(drive_view_key(&join(to, &rest)), view);
            }
        }

        self.write_tag_store(&store)
    }

    /// Park tags with an item that moved to Trash under `trash_name`.
    pub(super) fn park_drive_tags(&self, logical: &str, trash_name: &str) -> Result<(), StorageError> {
        let mut store = self.read_tag_store()?;
        let parked: BTreeMap<String, Vec<String>> = store
            .items
            .iter()
            .filter_map(|(path, tags)| under(path, logical).map(|rest| (rest, tags.clone())))
            .collect();

        // Views are not parked: a restored folder starts ungrouped.
        let views_before = store.views.len();
        store
            .views
            .retain(|key, _| !key.strip_prefix("drive:").is_some_and(|path| under(path, logical).is_some()));

        if parked.is_empty() {
            if store.views.len() != views_before {
                return self.write_tag_store(&store);
            }
            return Ok(());
        }

        store.items.retain(|path, _| under(path, logical).is_none());
        store.trashed.insert(trash_name.to_string(), parked);
        self.write_tag_store(&store)
    }

    /// Reattach parked tags when a Trash item is restored to `logical`.
    pub(super) fn unpark_drive_tags(&self, trash_name: &str, logical: &str) -> Result<(), StorageError> {
        let mut store = self.read_tag_store()?;

        let Some(parked) = store.trashed.remove(trash_name) else {
            return Ok(());
        };

        for (rest, tags) in parked {
            store.items.insert(join(logical, &rest), tags);
        }

        self.write_tag_store(&store)
    }

    /// Forget the tags parked with a Trash item deleted permanently.
    pub(super) fn drop_parked_drive_tags(&self, trash_name: &str) -> Result<(), StorageError> {
        let mut store = self.read_tag_store()?;
        if store.trashed.remove(trash_name).is_none() {
            return Ok(());
        }
        self.write_tag_store(&store)
    }

    /// Ask may read tags as metadata. Sources for tagged Drive files in the
    /// Ask scope gain one fixed line; tagged files without readable text get
    /// a metadata-only source. Tag names come from the fixed list above.
    pub(super) fn add_tag_context(
        &self,
        sources: &mut Vec<RagSource>,
        location: &str,
        relative_path: &str,
        scope: &str,
    ) {
        let Ok(map) = self.drive_tag_map_inner() else {
            return;
        };

        let drive_wide = scope == "drive";

        if !drive_wide && location != "drive" {
            return;
        }

        let base = self.normalize_logical(relative_path).unwrap_or_default();
        let in_scope = |path: &str| {
            drive_wide
                || match scope {
                    "file" => path == base,
                    _ => base.is_empty() || under(path, &base).is_some(),
                }
        };
        let names = |tags: &[String]| {
            tags.iter().map(|tag| tag_name(tag)).collect::<Vec<_>>().join(", ")
        };

        for source in sources.iter_mut() {
            if source.location != "drive" {
                continue;
            }

            if let Some(tags) = map.get(&source.relative_path) {
                source.text = format!("ARXSHIP tags: {}\n\n{}", names(tags), source.text);
            }
        }

        let mut added = 0;

        for (path, tags) in &map {
            if added >= MAX_TAG_METADATA_SOURCES || !in_scope(path) {
                continue;
            }

            if sources.iter().any(|source| source.location == "drive" && &source.relative_path == path) {
                continue;
            }

            let Ok(item) = self.metadata("drive", path) else {
                continue;
            };

            if item.kind != "file" {
                continue;
            }

            let file_type = item
                .name
                .rsplit_once('.')
                .map(|(_, extension)| extension.to_lowercase())
                .filter(|extension| !extension.is_empty() && extension.len() <= 16)
                .unwrap_or_else(|| "file".to_string());

            sources.push(RagSource {
                location: "drive".to_string(),
                relative_path: path.clone(),
                filename: item.name,
                file_type,
                source_type: "plain_text".to_string(),
                text: format!(
                    "ARXSHIP tags: {}\n\nARXSHIP has no readable text for this file. Only its tags are known.",
                    names(tags)
                ),
            });
            added += 1;
        }
    }
}
