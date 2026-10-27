//! Versions for Drive files edited in other apps (F2-M2).
//!
//! When ARXSHIP opens a Drive file in another app it watches the file's
//! FOLDER (not the file: an atomic save replaces the file's inode). A change
//! is recorded as a new version once the file has been quiet for
//! `STABLE_FOR` and only if its bytes differ from the newest version, so a
//! sync client rewriting the same bytes adds nothing. The window is told so
//! its listing shows the new size and date.
//!
//! Limits, for a laptop: FSEvents only (no polling), one non-recursive watch
//! per folder, at most `MAX_WATCHED_FOLDERS` (the oldest is dropped), and
//! nothing outside ARXSHIP Drive: not Trash, not vault metadata. Lock and
//! temporary files of editors, and tool folders such as `.git` or
//! `node_modules`, are ignored. A folder opened in an app as a project is
//! never versioned automatically (Git is the tool for that). Everything
//! stops when the session ends.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const STABLE_FOR: Duration = Duration::from_secs(3);
pub const MAX_WATCHED_FOLDERS: usize = 24;

/// Folders whose contents are never versioned automatically.
pub const IGNORED_DIRS: &[&str] = &[".git", "node_modules", ".venv", "venv", "__pycache__", "build", "dist", "target"];

pub const FILE_OPEN_ELSEWHERE: &str = "This file is open in another app. Close it there, then try again.";

/// Lock and temporary files of editors and sync clients.
pub fn ignored_name(name: &str) -> bool {
    name.starts_with("~$")
        || name.starts_with(".~lock")
        || name.starts_with(".sb-")
        || name.starts_with('.')
        || name.ends_with(".tmp")
        || name.ends_with(".blend1")
        || name.ends_with(".blend@")
        || name == ".DS_Store"
}

/// Whether a path (relative or absolute) should never be versioned
/// automatically: an ignored name, or anything inside an ignored folder.
pub fn ignored_path(path: &Path) -> bool {
    let mut parts = path.components().filter_map(|part| part.as_os_str().to_str()).peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return ignored_name(part);
        }
        if IGNORED_DIRS.contains(&part) {
            return true;
        }
    }
    false
}

/// Whether an editor holds `file` open with a lock file beside it: Word
/// ("~$" and the name without its first two letters), Excel and PowerPoint
/// ("~$" and the whole name), LibreOffice (".~lock.<name>#").
pub fn open_elsewhere(file: &Path) -> bool {
    let (Some(parent), Some(name)) = (file.parent(), file.file_name().and_then(|name| name.to_str())) else {
        return false;
    };
    let mut candidates = vec![format!("~${name}"), format!(".~lock.{name}#")];
    let chars: Vec<char> = name.chars().collect();
    if chars.len() > 2 {
        candidates.push(format!("~${}", chars[2..].iter().collect::<String>()));
    }
    if chars.len() > 1 {
        candidates.push(format!("~${}", chars[1..].iter().collect::<String>()));
    }
    candidates.iter().any(|candidate| parent.join(candidate).is_file())
}

/// Changes waiting to settle: path → when it last changed.
#[derive(Default)]
pub struct Debouncer {
    pending: HashMap<PathBuf, Instant>,
}

impl Debouncer {
    pub fn note(&mut self, path: PathBuf, now: Instant) {
        self.pending.insert(path, now);
    }

    /// Paths quiet for `stable_for`, removed from the waiting list.
    pub fn take_ready(&mut self, now: Instant, stable_for: Duration) -> Vec<PathBuf> {
        let ready: Vec<PathBuf> = self
            .pending
            .iter()
            .filter(|(_, changed)| now.duration_since(**changed) >= stable_for)
            .map(|(path, _)| path.clone())
            .collect();
        for path in &ready {
            self.pending.remove(path);
        }
        ready
    }

    /// When the next path settles, if any waits.
    pub fn next_deadline(&self, stable_for: Duration) -> Option<Instant> {
        self.pending.values().min().map(|changed| *changed + stable_for)
    }

    pub fn clear(&mut self) {
        self.pending.clear();
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }
}

struct State {
    /// Watched folders, oldest first (canonical paths).
    folders: Vec<PathBuf>,
    /// Folders opened in an app as a whole: never versioned automatically.
    projects: Vec<PathBuf>,
    debouncer: Debouncer,
    watcher: Option<notify::RecommendedWatcher>,
    /// Bumped by `stop`: events of an earlier session are dropped.
    generation: u64,
}

/// One watcher for the app. `stable_for` is shortened in tests.
pub struct FolderWatch {
    state: Mutex<State>,
    wake: Condvar,
    stable_for: Duration,
}

impl FolderWatch {
    pub fn new(stable_for: Duration) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                folders: Vec::new(),
                projects: Vec::new(),
                debouncer: Debouncer::default(),
                watcher: None,
                generation: 0,
            }),
            wake: Condvar::new(),
            stable_for,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Watch `folder` (the folder of a file just opened in another app).
    /// Folders inside a project or an ignored folder are not watched.
    pub fn watch_folder(self: &Arc<Self>, folder: &Path) -> Result<(), String> {
        use notify::Watcher;

        if ignored_path(&folder.join("x")) {
            return Ok(());
        }
        let mut state = self.lock();
        if state.projects.iter().any(|project| folder.starts_with(project)) {
            return Ok(());
        }
        if let Some(index) = state.folders.iter().position(|known| known == folder) {
            // Most recently used last.
            let known = state.folders.remove(index);
            state.folders.push(known);
            return Ok(());
        }

        if state.watcher.is_none() {
            let watch = Arc::downgrade(self);
            let generation = state.generation;
            let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if let (Some(watch), Ok(event)) = (watch.upgrade(), event) {
                    watch.on_event(generation, &event.paths);
                }
            })
            .map_err(|_| "File changes cannot be watched".to_string())?;
            state.watcher = Some(watcher);
        }

        if state.folders.len() >= MAX_WATCHED_FOLDERS {
            let oldest = state.folders.remove(0);
            if let Some(watcher) = state.watcher.as_mut() {
                let _ = watcher.unwatch(&oldest);
            }
        }
        if let Some(watcher) = state.watcher.as_mut() {
            watcher
                .watch(folder, notify::RecursiveMode::NonRecursive)
                .map_err(|_| "File changes cannot be watched".to_string())?;
        }
        state.folders.push(folder.to_path_buf());
        Ok(())
    }

    /// `folder` was opened in an app as a whole (a code project): stop
    /// watching it and everything inside, and never version it automatically.
    pub fn mark_project(&self, folder: &Path) {
        use notify::Watcher;

        let mut state = self.lock();
        let inside: Vec<PathBuf> = state.folders.iter().filter(|known| known.starts_with(folder)).cloned().collect();
        for known in inside {
            if let Some(watcher) = state.watcher.as_mut() {
                let _ = watcher.unwatch(&known);
            }
            state.folders.retain(|other| other != &known);
        }
        if !state.projects.iter().any(|project| project == folder) {
            state.projects.push(folder.to_path_buf());
        }
        state.debouncer.pending.retain(|path, _| !path.starts_with(folder));
    }

    pub fn is_project(&self, path: &Path) -> bool {
        self.lock().projects.iter().any(|project| path.starts_with(project))
    }

    /// Stop everything (sign-out, account switch): no watches, nothing pending.
    pub fn stop(&self) {
        let mut state = self.lock();
        state.watcher = None;
        state.folders.clear();
        state.projects.clear();
        state.debouncer.clear();
        state.generation += 1;
        self.wake.notify_all();
    }

    pub fn watched_folders(&self) -> Vec<PathBuf> {
        self.lock().folders.clone()
    }

    pub fn pending_count(&self) -> usize {
        self.lock().debouncer.len()
    }

    /// A change under a watched folder. Ignored names, projects and other
    /// folders are dropped at once.
    pub fn on_event(&self, generation: u64, paths: &[PathBuf]) {
        let mut state = self.lock();
        if generation != state.generation {
            return;
        }
        let now = Instant::now();
        let mut noted = false;
        for path in paths {
            let Some(parent) = path.parent() else { continue };
            if ignored_path(path)
                || !state.folders.iter().any(|folder| folder == parent)
                || state.projects.iter().any(|project| path.starts_with(project))
            {
                continue;
            }
            state.debouncer.note(path.clone(), now);
            noted = true;
        }
        if noted {
            self.wake.notify_all();
        }
    }

    /// The current generation, for events fed in by hand (tests).
    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    /// Paths that have settled now.
    pub fn take_ready(&self) -> Vec<PathBuf> {
        self.lock().debouncer.take_ready(Instant::now(), self.stable_for)
    }

    /// Block until something may have settled, or `limit` passes. Sleeps
    /// without polling the disk while nothing is pending.
    pub fn wait(&self, limit: Duration) {
        let state = self.lock();
        let wait_for = state
            .debouncer
            .next_deadline(self.stable_for)
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
            .unwrap_or(limit)
            .min(limit);
        let _ = self.wake.wait_timeout(state, wait_for);
    }
}

/// A settled change, as the window is told about it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DriveChange {
    pub relative_path: String,
    /// The new version, or "" when the bytes equal the newest one or the
    /// file is gone.
    pub version_id: String,
}

/// Record settled changes as versions. Files that are gone, outside the
/// Drive, or unchanged give a change without a version (the listing still
/// refreshes).
pub fn record_changes(backend: &dyn crate::storage::StorageBackend, paths: &[PathBuf]) -> Vec<DriveChange> {
    let mut changes = Vec::new();
    for path in paths {
        let Some(relative_path) = backend.drive_relative(path) else { continue };
        let version_id = if path.is_file() {
            backend
                .record_external_change(path)
                .ok()
                .flatten()
                .map(|version| version.id)
                .unwrap_or_default()
        } else {
            String::new()
        };
        if !version_id.is_empty() {
            use crate::commands::finder::quoted;
            let fields = vec![("path", quoted(&relative_path)), ("version", quoted(&version_id))];
            if let Some(line) = crate::commands::finder::external_change_line(fields) {
                // The version is kept either way; a missing line shows in Verify Chain.
                let _ = backend.audit_drive_mutation(&line);
            }
        }
        changes.push(DriveChange { relative_path, version_id });
    }
    changes
}

static GLOBAL: OnceLock<Arc<FolderWatch>> = OnceLock::new();

/// The app's watcher; its worker thread starts on first use.
pub fn global() -> &'static Arc<FolderWatch> {
    GLOBAL.get_or_init(|| {
        let watch = FolderWatch::new(STABLE_FOR);
        let worker = Arc::clone(&watch);
        std::thread::Builder::new()
            .name("arxship-watch".to_string())
            .spawn(move || loop {
                worker.wait(Duration::from_secs(60));
                let ready = worker.take_ready();
                if ready.is_empty() || !crate::native_session::ACTIVE.is_active() {
                    continue;
                }
                let Ok(drive) = crate::drive::DriveService::local() else { continue };
                let changes = record_changes(drive.backend(), &ready);
                if !changes.is_empty() {
                    emit_changes(&changes);
                }
            })
            .ok();
        watch
    })
}

/// Stop watching, if the watcher ever started (sign-out, account switch).
pub fn stop_all() {
    if let Some(watch) = GLOBAL.get() {
        watch.stop();
    }
}

static EMIT: OnceLock<Box<dyn Fn(&[DriveChange]) + Send + Sync>> = OnceLock::new();

/// Where settled changes go: the window's "drive-items-changed" event.
pub fn set_emitter(emit: Box<dyn Fn(&[DriveChange]) + Send + Sync>) {
    let _ = EMIT.set(emit);
}

fn emit_changes(changes: &[DriveChange]) {
    if let Some(emit) = EMIT.get() {
        emit(changes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{LocalStorageBackend, StorageBackend};
    use std::fs;

    #[test]
    fn editor_lock_and_temporary_files_and_tool_folders_are_ignored() {
        for name in ["~$report.docx", ".~lock.report.docx#", "save.tmp", ".sb-1234", "scene.blend1", "scene.blend@", ".DS_Store", ".hidden"] {
            assert!(ignored_name(name), "{name}");
        }
        for name in ["report.docx", "scene.blend", "notes.txt", "build.txt"] {
            assert!(!ignored_name(name), "{name}");
        }
        for path in [".git/HEAD", "app/node_modules/x/index.js", "p/.venv/lib/a.py", "venv/a", "src/__pycache__/m.pyc", "build/out.o", "dist/app.js", "target/debug/x"] {
            assert!(ignored_path(Path::new(path)), "{path}");
        }
        for path in ["Projects/build.txt", "School/report.docx", "a/b/c.txt"] {
            assert!(!ignored_path(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn office_and_libreoffice_locks_mark_a_file_open_elsewhere() {
        let dir = std::env::temp_dir().join(format!("arxship-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let word = dir.join("Quarterly.docx");
        let excel = dir.join("Budget.xlsx");
        let calc = dir.join("plan.ods");
        for file in [&word, &excel, &calc] {
            fs::write(file, b"x").unwrap();
            assert!(!open_elsewhere(file));
        }
        fs::write(dir.join("~$arterly.docx"), b"lock").unwrap();
        fs::write(dir.join("~$Budget.xlsx"), b"lock").unwrap();
        fs::write(dir.join(".~lock.plan.ods#"), b"lock").unwrap();
        for file in [&word, &excel, &calc] {
            assert!(open_elsewhere(file), "{}", file.display());
        }
        fs::remove_file(dir.join("~$Budget.xlsx")).unwrap();
        assert!(!open_elsewhere(&excel));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_change_settles_only_after_it_has_been_quiet() {
        let mut debouncer = Debouncer::default();
        let start = Instant::now();
        let stable = Duration::from_secs(3);
        let file = PathBuf::from("/d/a.txt");
        debouncer.note(file.clone(), start);
        assert!(debouncer.take_ready(start + Duration::from_secs(2), stable).is_empty());
        // Another write restarts the wait.
        debouncer.note(file.clone(), start + Duration::from_secs(2));
        assert!(debouncer.take_ready(start + Duration::from_secs(4), stable).is_empty());
        assert_eq!(debouncer.next_deadline(stable), Some(start + Duration::from_secs(5)));
        assert_eq!(debouncer.take_ready(start + Duration::from_secs(5), stable), [file]);
        assert_eq!(debouncer.len(), 0);
    }

    fn drive() -> (PathBuf, LocalStorageBackend) {
        let root = std::env::temp_dir().join(format!(
            "arxship-watch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let backend = LocalStorageBackend::with_root(root.clone());
        backend.initialize().unwrap();
        (root, backend)
    }

    fn wait_for(watch: &FolderWatch, what: impl Fn(&FolderWatch) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if what(watch) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    /// FSEvents end to end: an editor's atomic save (write a temporary file,
    /// rename it over the original) becomes one new version after it
    /// settles; lock and temporary files never do; same bytes add nothing.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_atomic_save_becomes_one_version_and_noise_does_not() {
        let (root, backend) = drive();
        let documents = fs::canonicalize(root.join("documents")).unwrap();
        fs::create_dir(documents.join("Plans")).unwrap();
        let folder = documents.join("Plans");
        let file = folder.join("report.docx");
        fs::write(&file, b"first").unwrap();
        backend.snapshot_before_open("drive", "Plans/report.docx").unwrap();

        let watch = FolderWatch::new(Duration::from_millis(400));
        watch.watch_folder(&folder).unwrap();
        std::thread::sleep(Duration::from_millis(300));

        // Word: lock file, temporary file, then rename over the original.
        fs::write(folder.join("~$report.docx"), b"lock").unwrap();
        fs::write(folder.join("report.docx.tmp"), b"second").unwrap();
        fs::rename(folder.join("report.docx.tmp"), &file).unwrap();
        assert!(wait_for(&watch, |watch| watch.pending_count() > 0), "the save was seen");
        // Not settled while it is still fresh.
        assert!(watch.take_ready().is_empty());
        std::thread::sleep(Duration::from_millis(700));
        let ready = watch.take_ready();
        assert!(!ready.is_empty(), "settled");
        assert!(ready.iter().all(|path| !ignored_path(path)), "no lock or temporary file: {ready:?}");
        let changes = record_changes(&backend, &ready);
        let versioned: Vec<_> = changes.iter().filter(|change| !change.version_id.is_empty()).collect();
        assert_eq!(versioned.len(), 1, "{changes:?}");
        assert_eq!(versioned[0].relative_path, "Plans/report.docx");
        assert_eq!(backend.read_version("drive", "Plans/report.docx", &versioned[0].version_id).unwrap(), b"second");

        // A sync client rewriting the same bytes adds no version.
        fs::write(&file, b"second").unwrap();
        assert!(wait_for(&watch, |watch| watch.pending_count() > 0));
        std::thread::sleep(Duration::from_millis(600));
        let again = record_changes(&backend, &watch.take_ready());
        assert!(again.iter().all(|change| change.version_id.is_empty()), "{again:?}");
        assert_eq!(backend.list_versions("drive", "Plans/report.docx").unwrap().len(), 2);
        // The change an app made is a Drive event: audited, and a block in the chain.
        let chain = backend.chain_view(Some("Plans/report.docx")).unwrap();
        assert_eq!(chain.iter().map(|entry| entry.mutation.as_str()).collect::<Vec<_>>(), vec!["external_change"], "{chain:?}");
        assert!(backend.verify_chain().unwrap().ok);
        watch.stop();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_project_folder_is_never_watched_or_versioned() {
        let (root, backend) = drive();
        let documents = fs::canonicalize(root.join("documents")).unwrap();
        let project = documents.join("App");
        fs::create_dir_all(project.join("src")).unwrap();
        fs::write(project.join("src/main.rs"), b"fn main() {}").unwrap();
        let watch = FolderWatch::new(Duration::from_millis(10));
        watch.watch_folder(&project.join("src")).unwrap();
        watch.mark_project(&project);
        assert!(watch.watched_folders().is_empty(), "its folders are no longer watched");
        watch.watch_folder(&project.join("src")).unwrap();
        assert!(watch.watched_folders().is_empty(), "and are not watched again");
        watch.on_event(watch.generation(), &[project.join("src/main.rs")]);
        assert_eq!(watch.pending_count(), 0);
        assert!(watch.is_project(&project.join("src/main.rs")));
        // Inside a tool folder nothing is watched either.
        fs::create_dir_all(documents.join("Web/node_modules")).unwrap();
        watch.watch_folder(&documents.join("Web/node_modules")).unwrap();
        assert!(watch.watched_folders().is_empty());
        assert!(backend.list_versions("drive", "App/src/main.rs").unwrap().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stopping_ends_every_watch_and_drops_what_was_pending() {
        let (root, _backend) = drive();
        let documents = fs::canonicalize(root.join("documents")).unwrap();
        let folder = documents.join("Notes");
        fs::create_dir(&folder).unwrap();
        let watch = FolderWatch::new(Duration::from_secs(60));
        watch.watch_folder(&folder).unwrap();
        let before = watch.generation();
        watch.on_event(before, &[folder.join("a.txt")]);
        assert_eq!(watch.pending_count(), 1);
        watch.stop();
        assert!(watch.watched_folders().is_empty());
        assert_eq!(watch.pending_count(), 0);
        // A late event of the ended session is dropped.
        watch.on_event(before, &[folder.join("a.txt")]);
        assert_eq!(watch.pending_count(), 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ending_the_session_stops_the_app_watcher() {
        use crate::native_session::{tests_support, NativeSession};
        let (root, _backend) = drive();
        let folder = fs::canonicalize(root.join("documents")).unwrap();
        let session = NativeSession::new();
        tests_support::begin(&session, "ses_watch");
        global().watch_folder(&folder).unwrap();
        assert!(global().watched_folders().contains(&folder));
        tests_support::end(&session);
        assert!(global().watched_folders().is_empty(), "sign-out stops every watch");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn at_most_a_fixed_number_of_folders_are_watched() {
        let (root, _backend) = drive();
        let documents = fs::canonicalize(root.join("documents")).unwrap();
        let watch = FolderWatch::new(Duration::from_secs(60));
        for index in 0..MAX_WATCHED_FOLDERS + 3 {
            let folder = documents.join(format!("F{index}"));
            fs::create_dir(&folder).unwrap();
            watch.watch_folder(&folder).unwrap();
        }
        let watched = watch.watched_folders();
        assert_eq!(watched.len(), MAX_WATCHED_FOLDERS);
        assert_eq!(watched[0], documents.join("F3"), "the oldest were dropped");
        watch.stop();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn changes_outside_the_drive_or_in_trash_are_not_recorded() {
        let (root, backend) = drive();
        fs::write(root.join("documents/a.txt"), b"a").unwrap();
        fs::create_dir_all(root.join("trash")).unwrap();
        fs::write(root.join("trash/b.txt"), b"b").unwrap();
        fs::create_dir_all(root.join("metadata")).unwrap();
        let documents = fs::canonicalize(root.join("documents")).unwrap();
        let vault = fs::canonicalize(&root).unwrap();
        let changes = record_changes(
            &backend,
            &[documents.join("a.txt"), vault.join("trash/b.txt"), vault.join("metadata/x.json"), documents.join("gone.txt")],
        );
        assert_eq!(
            changes,
            [
                DriveChange { relative_path: "a.txt".to_string(), version_id: "v1".to_string() },
                DriveChange { relative_path: "gone.txt".to_string(), version_id: String::new() },
            ]
        );
        let _ = fs::remove_dir_all(&root);
    }
}
