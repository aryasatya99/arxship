//! Backup tests. Every vault is a scratch folder; ~/ARXSHIP-Vault is never used.

use super::*;
use crate::storage::StorageBackend;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

const PASSWORD: &str = "violet-Anchor-7391-drift";

fn pw(password: &str) -> BackupKey {
    BackupKey::Password(zeroize::Zeroizing::new(password.to_string()))
}
const ACCOUNT_PASSWORD: &str = "quiet-Harbor-5826-lamp";

fn scratch(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let path = std::env::temp_dir().join(format!(
        "arxship-backup-test-{tag}-{}-{}-{unique}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    path
}

/// A scratch vault with folders, files, versions, Trash, a link, an account,
/// a session, and a failed sign-in, plus a folder outside it for archives.
struct Fixture {
    root: PathBuf,
    out: PathBuf,
    backend: Arc<LocalStorageBackend>,
    recovery_key: String,
    session: String,
}

impl Fixture {
    fn new() -> Self {
        let root = scratch("vault");
        let out = scratch("out");
        let backend = Arc::new(LocalStorageBackend::with_root(root.clone()));
        backend.initialize().unwrap();
        backend.create_folder("drive", "", "Projects").unwrap();
        backend.create_folder("drive", "Projects", "Empty").unwrap();
        let sources = scratch("src");
        fs::write(sources.join("a.txt"), b"Alpha notes\n").unwrap();
        fs::write(sources.join("blob.bin"), (0..=255u8).cycle().take(300_000).collect::<Vec<_>>()).unwrap();
        fs::write(sources.join("gone.txt"), b"to Trash").unwrap();
        for name in ["a.txt", "blob.bin", "gone.txt"] {
            backend.import_file("drive", sources.join(name).to_str().unwrap(), "Projects").unwrap();
        }
        fs::write(root.join("documents/Projects/a.txt"), b"Alpha notes, edited\n").unwrap();
        backend.record_version("drive", "Projects/a.txt").unwrap();
        backend.delete_to_trash("drive", "Projects/gone.txt").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("a.txt", root.join("documents/Projects/link-to-a")).unwrap();
        let account = backend.register_account("backup-tester", ACCOUNT_PASSWORD).unwrap();
        let session = backend.login("backup-tester", ACCOUNT_PASSWORD).unwrap().session_id;
        assert!(backend.login("backup-tester", "wrong-Password-1234-x").is_err());
        let _ = fs::remove_dir_all(&sources);
        Self { root, out, backend, recovery_key: account.recovery_key, session }
    }

    fn archive(&self, name: &str) -> PathBuf {
        self.out.join(format!("{name}.arxbackup"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        let _ = fs::remove_dir_all(&self.out);
        remove_siblings(&self.root);
    }
}

fn is_excluded(relative: &Path) -> bool {
    EXCLUDED.iter().any(|excluded| relative == Path::new(excluded))
}

#[derive(Debug, PartialEq, Eq)]
enum Node {
    Dir,
    File(Vec<u8>),
    Link(PathBuf),
}

/// Every entry under `root` by relative path, without the excluded state.
fn tree(root: &Path) -> BTreeMap<String, Node> {
    fn visit(root: &Path, dir: &Path, out: &mut BTreeMap<String, Node>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap();
            if is_excluded(relative) {
                continue;
            }
            let key = relative.to_str().unwrap().to_string();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                out.insert(key, Node::Link(fs::read_link(&path).unwrap()));
            } else if meta.is_dir() {
                out.insert(key, Node::Dir);
                visit(root, &path, out);
            } else {
                out.insert(key, Node::File(fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}

fn unpack(archive: &Path, password: &str) -> (PathBuf, VerifiedBackup) {
    let staging = scratch("staging");
    let verified = read_archive(archive, &pw(password), Some(&staging)).unwrap();
    (staging, verified)
}

fn code<T: std::fmt::Debug>(result: Result<T, StorageError>) -> &'static str {
    result.expect_err("expected a refusal").code
}

#[test]
fn a_backup_round_trips_byte_identical() {
    both_snapshots(round_trips_byte_identical);
}

fn round_trips_byte_identical() {
    let fx = Fixture::new();
    let archive = fx.archive("full");
    let summary = fx.backend.create_backup(&archive, PASSWORD).unwrap();
    assert!(summary.files >= 5, "{summary:?}");
    let cloned = !plain_copy();
    assert_eq!(summary.snapshot, if cloned { "apfs_clone" } else { "copy" });

    let verified = verify_backup(&archive, PASSWORD).unwrap();
    assert_eq!((verified.files, verified.bytes), (summary.files, summary.bytes));
    assert_eq!(verified.format_version, BACKUP_FORMAT_VERSION);
    assert_eq!(verified.embedding_model, EMBEDDING_MODEL);
    assert_eq!(verified.app_version, env!("CARGO_PKG_VERSION"));

    let (staging, _) = unpack(&archive, PASSWORD);
    let original = tree(&fx.root);
    assert!(original.contains_key("documents/Projects/Empty"));
    assert!(matches!(original.get("documents/Projects/link-to-a"), Some(Node::Link(_))));
    assert!(original.keys().any(|path| path.starts_with("trash/")));
    assert!(original.keys().any(|path| path.starts_with("versions/")));
    assert_eq!(tree(&staging), original, "the unpacked backup differs from the vault");
    let _ = fs::remove_dir_all(&staging);
}

#[test]
fn sessions_attempts_and_locks_stay_out_of_the_backup() {
    both_snapshots(sessions_attempts_and_locks_stay_out);
}

fn sessions_attempts_and_locks_stay_out() {
    let fx = Fixture::new();
    let identity = fx.root.join("metadata/identity");
    for kept_out in ["sessions", "attempts"] {
        assert!(fs::read_dir(identity.join(kept_out)).unwrap().next().is_some(), "{kept_out} is empty in the vault");
    }
    let archive = fx.archive("excluded");
    fx.backend.create_backup(&archive, PASSWORD).unwrap();
    assert!(fx.root.join("metadata/locks").is_dir(), "the vault has lock files");

    let (staging, _) = unpack(&archive, PASSWORD);
    for excluded in EXCLUDED {
        assert!(!staging.join(excluded).exists(), "{excluded} entered the backup");
    }
    assert!(staging.join("metadata/identity/users").is_dir(), "accounts belong in the backup");
    let _ = fs::remove_dir_all(&staging);
}

/// Run `body` once with the APFS clone (where available) and once with the
/// plain copy, the only snapshot on Linux.
fn both_snapshots(body: impl Fn()) {
    for copy in [false, true] {
        test_hooks::FORCE_COPY.with(|force| force.set(copy));
        body();
    }
    test_hooks::FORCE_COPY.with(|force| force.set(false));
}

#[test]
fn an_unfinished_merge_or_agent_action_is_refused() {
    both_snapshots(unfinished_merge_or_agent_action_is_refused);
}

fn unfinished_merge_or_agent_action_is_refused() {
    let fx = Fixture::new();
    let journal = fx.root.join("metadata/merge-journal/records");
    fs::create_dir_all(&journal).unwrap();
    fs::write(journal.join("op_1.json"), b"{}").unwrap();
    assert_eq!(code(fx.backend.create_backup(&fx.archive("journal"), PASSWORD)), "recovery_required");
    assert!(!fx.archive("journal").exists());
    fs::remove_file(journal.join("op_1.json")).unwrap();

    let actions = fx.root.join("agent-actions/records");
    fs::create_dir_all(&actions).unwrap();
    fs::write(actions.join("act_1.json"), br#"{"status":"applying"}"#).unwrap();
    assert_eq!(code(fx.backend.create_backup(&fx.archive("inflight"), PASSWORD)), "recovery_required");
    fs::write(actions.join("act_1.json"), br#"{"status":"completed"}"#).unwrap();
    fx.backend.create_backup(&fx.archive("done"), PASSWORD).unwrap();
}

#[test]
fn writes_during_a_snapshot_never_tear_the_archive() {
    let fx = Fixture::new();
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let (backend, stop) = (fx.backend.clone(), stop.clone());
        std::thread::spawn(move || {
            let (mut renames, mut errors) = (0u32, Vec::new());
            let mut name = "a.txt";
            while !stop.load(Ordering::Relaxed) {
                let next = if name == "a.txt" { "b.txt" } else { "a.txt" };
                match backend.rename("drive", &format!("Projects/{name}"), next) {
                    Ok(_) => {
                        name = next;
                        renames += 1;
                    }
                    Err(err) => errors.push(err.code),
                }
            }
            (renames, errors)
        })
    };

    let (mut longest, mut waited) = (0u128, 0u128);
    let mut archives = Vec::new();
    for round in 0..5 {
        let archive = fx.archive(&format!("busy-{round}"));
        let summary = fx.backend.create_backup(&archive, PASSWORD).unwrap();
        longest = longest.max(summary.lock_held_us);
        waited = waited.max(summary.lock_wait_us);
        archives.push(archive);
    }
    stop.store(true, Ordering::Relaxed);
    let (renames, errors) = writer.join().unwrap();
    println!("vault locks held at most {longest} µs (waited at most {waited} µs) over 5 backups; {renames} concurrent renames");
    assert!(renames > 0, "the writer never ran");
    assert!(errors.is_empty(), "writers were refused while the snapshot held the locks: {errors:?}");
    assert!(longest < 2_000_000, "locks held {longest} µs, writers wait at most 2 s");

    for archive in archives {
        let (staging, _) = unpack(&archive, PASSWORD);
        let projects = staging.join("documents/Projects");
        let present: Vec<_> = ["a.txt", "b.txt"].into_iter().filter(|name| projects.join(name).exists()).collect();
        assert_eq!(present.len(), 1, "a rename was torn: {present:?}");
        assert_eq!(fs::read(projects.join(present[0])).unwrap(), b"Alpha notes, edited\n");
        let _ = fs::remove_dir_all(&staging);
    }
}

#[test]
fn a_wrong_password_and_damaged_archives_fail_closed() {
    let fx = Fixture::new();
    let archive = fx.archive("good");
    fx.backend.create_backup(&archive, PASSWORD).unwrap();
    let bytes = fs::read(&archive).unwrap();

    assert_eq!(code(verify_backup(&archive, "violet-Anchor-7391-drifT")), "wrong_password");

    let damaged = |name: &str, bytes: &[u8]| {
        let path = fx.archive(name);
        fs::write(&path, bytes).unwrap();
        path
    };
    for at in [100, bytes.len() / 2, bytes.len() - 20] {
        let mut flipped = bytes.clone();
        flipped[at] ^= 0x01;
        let path = damaged(&format!("flip-{at}"), &flipped);
        assert_eq!(code(verify_backup(&path, PASSWORD)), "backup_corrupt", "flip at {at}");
    }
    for keep in [40, bytes.len() / 2, bytes.len() - 1] {
        let path = damaged(&format!("cut-{keep}"), &bytes[..keep]);
        assert_eq!(code(verify_backup(&path, PASSWORD)), "backup_corrupt", "cut to {keep}");
        let staging = scratch("cut");
        assert!(read_archive(&path, &pw(PASSWORD), Some(&staging)).is_err());
        let _ = fs::remove_dir_all(&staging);
    }
    assert_eq!(code(verify_backup(&damaged("not-age", b"plain text, not a backup"), PASSWORD)), "backup_corrupt");
}

#[test]
fn a_newer_format_version_is_refused() {
    let fx = Fixture::new();
    let snapshot = scratch("snapshot");
    fs::create_dir(snapshot.join("documents")).unwrap();
    let manifest = BackupManifest {
        format: BACKUP_FORMAT.to_string(),
        format_version: BACKUP_FORMAT_VERSION + 1,
        app_version: "9.9.9".to_string(),
        created_utc: "2030-01-01T00:00:00Z".to_string(),
        embedding_model: EMBEDDING_MODEL.to_string(),
        skipped_outside_links: 0,
        entries: manifest_entries(&snapshot).unwrap(),
    };
    let archive = fx.archive("future");
    write_archive(&archive, PASSWORD, &snapshot, &manifest).unwrap();
    assert_eq!(code(verify_backup(&archive, PASSWORD)), "unsupported_version");
    let _ = fs::remove_dir_all(&snapshot);
}

#[test]
fn weak_or_recovery_key_passwords_and_bad_destinations_are_refused() {
    let fx = Fixture::new();
    let lowered = fx.recovery_key.to_lowercase();
    let squeezed: String = fx.recovery_key.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    for password in ["password", "short-1", "aaaaaaaaaaaaaaaa", fx.recovery_key.as_str(), lowered.as_str(), squeezed.as_str()] {
        assert_eq!(code(fx.backend.create_backup(&fx.archive("weak"), password)), "weak_password", "{password:?}");
        assert!(!fx.archive("weak").exists());
    }

    fs::write(fx.archive("taken"), b"keep me").unwrap();
    assert_eq!(code(fx.backend.create_backup(&fx.archive("taken"), PASSWORD)), "already_exists");
    assert_eq!(fs::read(fx.archive("taken")).unwrap(), b"keep me");
    assert_eq!(code(fx.backend.create_backup(&fx.root.join("inside.arxbackup"), PASSWORD)), "invalid_path");
    assert_eq!(code(fx.backend.create_backup(&fx.out.join("backup.zip"), PASSWORD)), "invalid_path");
}

#[cfg(unix)]
#[test]
fn a_backup_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let archive = fx.archive("private");
    fx.backend.create_backup(&archive, PASSWORD).unwrap();
    assert_eq!(fs::metadata(&archive).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn the_embedding_model_matches_the_backend() {
    let backend = include_str!("../../backend/app/services/embedding_service.py");
    assert!(backend.contains(&format!("EMBEDDING_MODEL = \"{EMBEDDING_MODEL}\"")));
}

/// The archive is plain age + tar. Run by scripts/test_all.sh when the
/// `age` CLI (1.3+, with age-plugin-batchpass) is installed.
#[test]
#[ignore = "SKIPPED: butuh CLI age dengan age-plugin-batchpass (brew install age)"]
fn the_age_cli_opens_a_backup() {
    let fx = Fixture::new();
    let archive = fx.archive("cli");
    fx.backend.create_backup(&archive, PASSWORD).unwrap();
    let tar_path = fx.out.join("cli.tar");
    let status = std::process::Command::new("age")
        .args(["-d", "-j", "batchpass", "-o"])
        .arg(&tar_path)
        .arg(&archive)
        .env("AGE_PASSPHRASE", PASSWORD)
        .status()
        .expect("the age CLI is not installed");
    assert!(status.success(), "age -d failed");
    let unpacked = scratch("cli-unpacked");
    let status = std::process::Command::new("tar").arg("-xf").arg(&tar_path).arg("-C").arg(&unpacked).status().unwrap();
    assert!(status.success(), "tar -x failed");
    assert!(unpacked.join(MANIFEST_NAME).is_file());
    assert_eq!(tree(&unpacked.join(VAULT_PREFIX)), tree(&fx.root));
    let _ = fs::remove_dir_all(&unpacked);
}

/// A measurement, not a check: lock time on a larger vault (3,000 files,
/// about 300 MB), and what the plain-copy fallback would hold instead.
#[test]
#[ignore = "pengukuran: cargo test --lib lock_time_on_a_larger_vault -- --ignored --nocapture"]
fn lock_time_on_a_larger_vault() {
    let root = scratch("large");
    let backend = LocalStorageBackend::with_root(root.clone());
    backend.initialize().unwrap();
    let block: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    for folder in 0..30 {
        let dir = root.join(format!("documents/F{folder:02}"));
        fs::create_dir(&dir).unwrap();
        for file in 0..100 {
            fs::write(dir.join(format!("f{file:03}.bin")), &block).unwrap();
        }
    }
    let out = scratch("large-out");
    let archive = out.join("large.arxbackup");
    let started = Instant::now();
    let summary = backend.create_backup(&archive, PASSWORD).unwrap();
    let total = started.elapsed();
    let copy_target = scratch("large-copy").join("vault");
    let copying = Instant::now();
    copy_tree(&root, &copy_target).unwrap();
    let copy = copying.elapsed();
    println!(
        "{} files, {} MB: locks held {} µs ({}), whole backup {:?}; a plain copy would hold them {:?}",
        summary.files, summary.bytes / 1_000_000, summary.lock_held_us, summary.snapshot, total, copy
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&out);
    let _ = fs::remove_dir_all(copy_target.parent().unwrap());
}

// ---------------------------------------------------------------- restore (M4)

/// Remove the old-vault, unpack, and journal entries left beside `vault`.
fn remove_siblings(vault: &Path) {
    let (Some(parent), Some(name)) = (vault.parent(), vault.file_name().and_then(|name| name.to_str())) else {
        return;
    };
    for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
        let entry_name = entry.file_name().to_string_lossy().to_string();
        if entry_name.starts_with(&format!("{name}.")) || entry_name.starts_with(&format!(".{name}.")) {
            let _ = fs::remove_dir_all(entry.path());
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// What sits beside `vault`: old vaults, unpack folders, journals.
fn siblings(vault: &Path) -> Vec<String> {
    let name = vault.file_name().unwrap().to_str().unwrap();
    let mut found: Vec<String> = fs::read_dir(vault.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|entry| entry.starts_with(&format!("{name}.")) || entry.starts_with(&format!(".{name}.")))
        .collect();
    found.sort();
    found
}

fn previous_vault(vault: &Path) -> PathBuf {
    let previous: Vec<_> = siblings(vault).into_iter().filter(|name| name.contains(".before-restore-")).collect();
    assert_eq!(previous.len(), 1, "{previous:?}");
    vault.parent().unwrap().join(&previous[0])
}

/// A backed-up fixture whose vault then moves on: a new file and account.
struct Restorable {
    fx: Fixture,
    archive: PathBuf,
    at_backup: BTreeMap<String, Node>,
    after_backup: BTreeMap<String, Node>,
}

fn restorable() -> Restorable {
    let fx = Fixture::new();
    let archive = fx.archive("restore");
    fx.backend.create_backup(&archive, PASSWORD).unwrap();
    let at_backup = tree(&fx.root);
    fs::write(fx.root.join("documents/Projects/after-backup.txt"), b"only in the old vault").unwrap();
    fx.backend.register_account("later-user", ACCOUNT_PASSWORD).unwrap();
    let after_backup = tree(&fx.root);
    assert_ne!(at_backup, after_backup);
    Restorable { fx, archive, at_backup, after_backup }
}

#[test]
fn a_restore_replaces_the_vault_byte_identical_and_keeps_the_old_one() {
    let r = restorable();
    assert!(r.fx.backend.vault_keychain_holds_a_session());
    let summary = r.fx.backend.restore_backup(&r.archive, PASSWORD).unwrap();
    assert!(summary.previous.is_some());
    assert_eq!(tree(&r.fx.root), r.at_backup, "the restored vault differs from the backup");
    assert_eq!(tree(&previous_vault(&r.fx.root)), r.after_backup, "the old vault was changed");
    assert!(!r.fx.backend.vault_keychain_holds_a_session(), "the Keychain session survived the restore");
    assert!(siblings(&r.fx.root).iter().all(|name| name.contains(".before-restore-")), "{:?}", siblings(&r.fx.root));
}

#[test]
fn after_a_restore_old_sessions_end_and_the_backups_accounts_sign_in() {
    let r = restorable();
    assert!(r.fx.backend.principal_for_session(&r.fx.session).is_ok());
    r.fx.backend.restore_backup(&r.archive, PASSWORD).unwrap();
    r.fx.backend.initialize().unwrap();
    assert!(r.fx.backend.principal_for_session(&r.fx.session).is_err(), "an old session still works");
    let session = r.fx.backend.login("backup-tester", ACCOUNT_PASSWORD).unwrap();
    assert!(r.fx.backend.principal_for_session(&session.session_id).is_ok());
    assert!(r.fx.backend.login("later-user", ACCOUNT_PASSWORD).is_err(), "an account made after the backup came back");
}

#[test]
fn a_restore_on_a_new_mac_creates_the_vault() {
    let r = restorable();
    let home = scratch("new-mac");
    let fresh = Arc::new(LocalStorageBackend::with_root(home.join("ARXSHIP-Vault")));
    let summary = fresh.restore_backup(&r.archive, PASSWORD).unwrap();
    assert_eq!(summary.previous, None);
    fresh.initialize().unwrap();
    assert_eq!(tree(&home.join("ARXSHIP-Vault")), r.at_backup);
    assert!(fresh.login("backup-tester", ACCOUNT_PASSWORD).is_ok());
    let left: Vec<_> = fs::read_dir(&home).unwrap().flatten().map(|entry| entry.file_name()).collect();
    assert_eq!(left, vec![std::ffi::OsString::from("ARXSHIP-Vault")], "only the vault, nothing left beside it");
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn a_crash_at_any_point_leaves_one_whole_vault_after_startup() {
    for (point, restored) in [("after_extract", false), ("after_journal", false), ("between_renames", true), ("after_swap", true)] {
        let r = restorable();
        test_hooks::CRASH_AT.with(|crash| crash.set(Some(point)));
        let crashed = r.fx.backend.restore_backup(&r.archive, PASSWORD);
        test_hooks::CRASH_AT.with(|crash| crash.set(None));
        assert_eq!(code(crashed), "simulated_crash", "{point}");

        // Next start of the app.
        r.fx.backend.initialize().unwrap();
        let now = tree(&r.fx.root);
        if restored {
            assert_eq!(now, r.at_backup, "{point}: the restore was not finished");
            assert_eq!(tree(&previous_vault(&r.fx.root)), r.after_backup, "{point}: the old vault was changed");
            assert!(!r.fx.backend.vault_keychain_holds_a_session(), "{point}: the Keychain session survived");
        } else {
            assert_eq!(now, r.after_backup, "{point}: the old vault was not kept as it was");
            assert!(siblings(&r.fx.root).is_empty(), "{point}: {:?}", siblings(&r.fx.root));
        }
        assert!(
            siblings(&r.fx.root).iter().all(|name| name.contains(".before-restore-")),
            "{point}: unpack folder or journal left: {:?}",
            siblings(&r.fx.root)
        );
        assert!(r.fx.backend.login("backup-tester", ACCOUNT_PASSWORD).is_ok(), "{point}");
    }
}

#[test]
fn a_new_mac_crash_mid_restore_finishes_at_startup() {
    let r = restorable();
    for point in ["after_journal", "after_swap"] {
        let home = scratch("new-mac-crash");
        let fresh = LocalStorageBackend::with_root(home.join("ARXSHIP-Vault"));
        test_hooks::CRASH_AT.with(|crash| crash.set(Some(point)));
        assert_eq!(code(fresh.restore_backup(&r.archive, PASSWORD)), "simulated_crash");
        test_hooks::CRASH_AT.with(|crash| crash.set(None));
        fresh.initialize().unwrap();
        assert_eq!(tree(&home.join("ARXSHIP-Vault")), r.at_backup, "{point}");
        assert_eq!(fs::read_dir(&home).unwrap().count(), 1, "{point}: something left beside the vault");
        let _ = fs::remove_dir_all(&home);
    }
}

#[test]
fn not_enough_space_or_a_full_disk_leaves_the_vault_untouched() {
    let r = restorable();
    test_hooks::FREE_BYTES.with(|free| free.set(Some(1_000)));
    assert_eq!(code(r.fx.backend.restore_backup(&r.archive, PASSWORD)), "insufficient_space");
    test_hooks::FREE_BYTES.with(|free| free.set(None));
    assert_eq!(tree(&r.fx.root), r.after_backup);
    assert!(siblings(&r.fx.root).is_empty(), "{:?}", siblings(&r.fx.root));

    test_hooks::WRITE_BUDGET.with(|budget| budget.set(Some(50_000)));
    let full = r.fx.backend.restore_backup(&r.archive, PASSWORD);
    test_hooks::WRITE_BUDGET.with(|budget| budget.set(None));
    let err = full.expect_err("a full disk must stop the restore");
    assert_eq!(err.code, "io_error", "{}", err.message);
    assert!(err.message.contains("disk may be full"), "{}", err.message);
    assert_eq!(tree(&r.fx.root), r.after_backup);
    assert!(siblings(&r.fx.root).is_empty(), "{:?}", siblings(&r.fx.root));
}

// ------------------------------------------------- hostile archives, by hand

fn sha(bytes: &[u8]) -> String {
    hash_reader(bytes).unwrap().1
}

/// One raw tar entry, written without the tar crate's path checks.
struct Raw {
    name: String,
    kind: tar::EntryType,
    data: Vec<u8>,
    link: Option<String>,
}

fn raw(name: &str, kind: tar::EntryType, data: &[u8], link: Option<&str>) -> Raw {
    Raw { name: name.to_string(), kind, data: data.to_vec(), link: link.map(str::to_string) }
}

fn craft(path: &Path, entries: Vec<ManifestEntry>, raws: Vec<Raw>) {
    craft_with(path, entries, raws, |_| {});
}

/// `craft`, with the manifest JSON edited first (an older format, say).
fn craft_with(path: &Path, entries: Vec<ManifestEntry>, raws: Vec<Raw>, edit: impl FnOnce(&mut serde_json::Value)) {
    let manifest = BackupManifest {
        format: BACKUP_FORMAT.to_string(),
        format_version: BACKUP_FORMAT_VERSION,
        app_version: "test".to_string(),
        created_utc: "2026-10-22T00:00:00Z".to_string(),
        embedding_model: EMBEDDING_MODEL.to_string(),
        skipped_outside_links: 0,
        entries,
    };
    let mut builder = tar::Builder::new(Vec::new());
    let mut value = serde_json::to_value(&manifest).unwrap();
    edit(&mut value);
    let json = serde_json::to_vec(&value).unwrap();
    let mut header = tar::Header::new_gnu();
    header.set_size(json.len() as u64);
    header.set_mode(0o600);
    builder.append_data(&mut header, MANIFEST_NAME, json.as_slice()).unwrap();
    for entry in raws {
        let mut header = tar::Header::new_old();
        {
            let old = header.as_old_mut();
            old.name[..entry.name.len()].copy_from_slice(entry.name.as_bytes());
            if let Some(link) = &entry.link {
                old.linkname[..link.len()].copy_from_slice(link.as_bytes());
            }
        }
        header.set_entry_type(entry.kind);
        header.set_size(entry.data.len() as u64);
        header.set_mode(0o600);
        header.set_cksum();
        builder.append(&header, entry.data.as_slice()).unwrap();
    }
    let tar_bytes = builder.into_inner().unwrap();
    let recipient = recipient(PASSWORD);
    let encryptor = age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient)).unwrap();
    let mut out = encryptor.wrap_output(File::create(path).unwrap()).unwrap();
    out.write_all(&tar_bytes).unwrap();
    out.finish().unwrap();
}

#[test]
fn hostile_archives_fail_closed_and_write_nothing_outside() {
    use tar::EntryType::{Block, Char, Directory, Fifo, Link, Regular, Symlink};
    let r = restorable();
    let evil = format!("evil-{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos());
    let good = b"good file";
    let docs = || ManifestEntry::Dir { path: "documents".into() };
    let a = || ManifestEntry::File { path: "documents/a.txt".into(), size: good.len() as u64, sha256: sha(good) };
    let file = |path: &str| ManifestEntry::File { path: path.into(), size: good.len() as u64, sha256: sha(good) };
    let base = || vec![raw("vault/documents", Directory, b"", None), raw("vault/documents/a.txt", Regular, good, None)];
    let with = |extra: Vec<Raw>| {
        let mut all = base();
        all.extend(extra);
        all
    };

    let cases: Vec<(&str, Vec<ManifestEntry>, Vec<Raw>)> = vec![
        ("traversal listed", vec![docs(), a(), file(&format!("../{evil}"))], with(vec![raw(&format!("vault/../{evil}"), Regular, good, None)])),
        ("traversal unlisted", vec![docs(), a()], with(vec![raw(&format!("vault/../{evil}"), Regular, good, None)])),
        ("absolute path", vec![docs(), a()], with(vec![raw(&format!("/tmp/{evil}"), Regular, good, None)])),
        ("empty and dot parts", vec![docs(), a(), file("documents//b.txt"), file("documents/./c.txt")], base()),
        ("link outside", vec![docs(), a(), ManifestEntry::Symlink { path: "documents/out".into(), target: "../../..".into() }],
            with(vec![raw("vault/documents/out", Symlink, b"", Some("../../.."))])),
        ("absolute link", vec![docs(), a(), ManifestEntry::Symlink { path: "documents/etc".into(), target: "/etc".into() }],
            with(vec![raw("vault/documents/etc", Symlink, b"", Some("/etc"))])),
        ("write through a link", vec![docs(), a(), ManifestEntry::Symlink { path: "documents/l".into(), target: ".".into() }, file("documents/l/x")],
            with(vec![raw("vault/documents/l", Symlink, b"", Some(".")), raw("vault/documents/l/x", Regular, good, None)])),
        ("hard link", vec![docs(), a(), file("documents/h")], with(vec![raw("vault/documents/h", Link, b"", Some("vault/documents/a.txt"))])),
        ("character device", vec![docs(), a(), file("documents/dev")], with(vec![raw("vault/documents/dev", Char, b"", None)])),
        ("block device", vec![docs(), a(), file("documents/blk")], with(vec![raw("vault/documents/blk", Block, b"", None)])),
        ("fifo", vec![docs(), a(), file("documents/fifo")], with(vec![raw("vault/documents/fifo", Fifo, b"", None)])),
        ("entry outside the manifest", vec![docs(), a()], with(vec![raw("vault/documents/extra.txt", Regular, good, None)])),
        ("duplicate entry", vec![docs(), a()], with(vec![raw("vault/documents/a.txt", Regular, good, None)])),
        ("sha256 mismatch", vec![docs(), ManifestEntry::File { path: "documents/a.txt".into(), size: good.len() as u64, sha256: sha(b"other") }], base()),
        ("missing entry", vec![docs(), a(), file("documents/b.txt")], base()),
        ("child before its folder", vec![docs(), a()], vec![raw("vault/documents/a.txt", Regular, good, None), raw("vault/documents", Directory, b"", None)]),
    ];

    let parent = r.fx.root.parent().unwrap().to_path_buf();
    for (name, manifest, raws) in cases {
        let archive = r.fx.out.join(format!("{}.arxbackup", name.replace(' ', "-")));
        craft(&archive, manifest, raws);
        assert_eq!(code(verify_backup(&archive, PASSWORD)), "backup_corrupt", "{name}: verify");
        assert_eq!(code(r.fx.backend.restore_backup(&archive, PASSWORD)), "backup_corrupt", "{name}: restore");
        assert_eq!(tree(&r.fx.root), r.after_backup, "{name}: the vault changed");
        assert!(siblings(&r.fx.root).is_empty(), "{name}: {:?}", siblings(&r.fx.root));

        // The unpack step alone, as a second line of defence.
        let staging = scratch("hostile");
        assert!(read_archive(&archive, &pw(PASSWORD), Some(&staging)).is_err(), "{name}: unpack");
        for place in [&parent, staging.parent().unwrap(), Path::new("/tmp")] {
            assert!(fs::symlink_metadata(place.join(&evil)).is_err(), "{name}: wrote outside into {place:?}");
        }
        let _ = fs::remove_dir_all(&staging);
    }
}

#[test]
fn links_out_of_the_vault_are_skipped_counted_and_never_restored() {
    let fx = Fixture::new();
    // A Python virtualenv moved to Trash, as `python -m venv` leaves it:
    // links to the system interpreter, absolute and relative.
    let bin = fx.root.join("trash/tasks/.venv/bin");
    fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink("/usr/bin/python3", bin.join("python3")).unwrap();
    std::os::unix::fs::symlink("../../../../../outside-the-vault", bin.join("python")).unwrap();
    // Inside the vault: kept as before (even when what it points to is skipped).
    std::os::unix::fs::symlink("python3", bin.join("python3.14")).unwrap();
    std::os::unix::fs::symlink("../../metadata", fx.root.join("documents/Projects/escape-inside")).unwrap();
    std::os::unix::fs::symlink("/etc/hosts", fx.root.join("documents/Projects/hosts")).unwrap();
    let skipped = ["trash/tasks/.venv/bin/python3", "trash/tasks/.venv/bin/python", "documents/Projects/hosts"];

    let archive = fx.archive("venv");
    let summary = fx.backend.create_backup(&archive, PASSWORD).expect("links out of the vault no longer stop a backup");
    assert_eq!(summary.skipped_outside_links, 3, "{summary:?}");

    let verified = verify_backup(&archive, PASSWORD).unwrap();
    assert_eq!(verified.skipped_outside_links, 3);
    assert_eq!((verified.files, verified.bytes), (summary.files, summary.bytes));

    // Restore's own check unpacks exactly the manifest: no skipped link comes back.
    let (staging, unpacked) = unpack(&archive, PASSWORD);
    assert_eq!(unpacked.skipped_outside_links, 3);
    let restored = tree(&staging);
    for path in skipped {
        assert!(!restored.contains_key(path), "{path} was restored");
    }
    assert!(matches!(restored.get("trash/tasks/.venv/bin/python3.14"), Some(Node::Link(_))));
    assert!(matches!(restored.get("documents/Projects/escape-inside"), Some(Node::Link(_))));
    let mut expected = tree(&fx.root);
    for path in skipped {
        expected.remove(path);
    }
    assert_eq!(restored, expected, "everything but the skipped links round-trips");
    let _ = fs::remove_dir_all(&staging);

    // A vault without such links reports none.
    for path in skipped {
        fs::remove_file(fx.root.join(path)).unwrap();
    }
    let clean = fx.backend.create_backup(&fx.archive("clean"), PASSWORD).unwrap();
    assert_eq!(clean.skipped_outside_links, 0);
}

#[test]
fn a_restore_still_refuses_an_archived_link_out_of_the_vault() {
    let r = restorable();
    let archive = r.fx.out.join("crafted-escape.arxbackup");
    craft(
        &archive,
        vec![
            ManifestEntry::Dir { path: "documents".into() },
            ManifestEntry::Symlink { path: "documents/escape".into(), target: "/usr/bin/python3".into() },
        ],
        vec![
            raw("vault/documents", tar::EntryType::Directory, b"", None),
            raw("vault/documents/escape", tar::EntryType::Symlink, b"", Some("/usr/bin/python3")),
        ],
    );
    assert_eq!(code(verify_backup(&archive, PASSWORD)), "backup_corrupt");
    let before = tree(&r.fx.root);
    assert_eq!(code(r.fx.backend.restore_backup(&archive, PASSWORD)), "backup_corrupt");
    assert_eq!(tree(&r.fx.root), before, "a refused restore changes nothing");
}

#[test]
fn an_archive_made_before_skipped_links_were_counted_still_verifies_and_unpacks() {
    let fx = Fixture::new();
    let archive = fx.out.join("older.arxbackup");
    let good = b"made by an earlier ARXSHIP";
    let entries = vec![
        ManifestEntry::Dir { path: "documents".into() },
        ManifestEntry::File { path: "documents/old.txt".into(), size: good.len() as u64, sha256: sha(good) },
    ];
    // The manifest as an earlier version wrote it: no skipped_outside_links.
    craft_with(&archive, entries, vec![
        raw("vault/documents", tar::EntryType::Directory, b"", None),
        raw("vault/documents/old.txt", tar::EntryType::Regular, good, None),
    ], |manifest| {
        manifest.as_object_mut().unwrap().remove("skipped_outside_links");
    });
    let verified = verify_backup(&archive, PASSWORD).expect("an older archive verifies");
    assert_eq!((verified.skipped_outside_links, verified.files), (0, 1));
    let (staging, _) = unpack(&archive, PASSWORD);
    assert_eq!(fs::read(staging.join("documents/old.txt")).unwrap(), good);
    let _ = fs::remove_dir_all(&staging);
}

/// The scratch-vault half of the Ask end-to-end check after a restore:
/// back up, restore on a "new Mac", and collect what Ask would send. With
/// ARXSHIP_E2E_SOURCES_OUT set, writes it for backend/test_ask_e2e.py.
#[test]
fn a_restored_vault_feeds_ask() {
    const FACT: &str = "Kode arsip cadangan ARXSHIP adalah HERON-5190.";
    let fx = Fixture::new();
    fx.backend.create_folder("drive", "", "Pulih").unwrap();
    let source = fx.out.join("fakta-pulih.txt");
    fs::write(&source, format!("Catatan sebelum backup.\n{FACT}\n")).unwrap();
    fx.backend.import_file("drive", source.to_str().unwrap(), "Pulih").unwrap();
    let archive = fx.archive("ask");
    fx.backend.create_backup(&archive, PASSWORD).unwrap();

    let home = scratch("ask-new-mac");
    let fresh = LocalStorageBackend::with_root(home.join("ARXSHIP-Vault"));
    fresh.restore_backup(&archive, PASSWORD).unwrap();
    fresh.initialize().unwrap();
    let sources = fresh.collect_rag_sources("drive", "Pulih/fakta-pulih.txt", "file").unwrap();
    assert_eq!(sources.len(), 1);
    assert!(sources[0].text.contains(FACT));
    let payload = serde_json::json!({ "fact": FACT, "sources": sources.iter().map(|source| serde_json::json!({
        "location": source.location, "relative_path": source.relative_path, "filename": source.filename,
        "file_type": source.file_type, "source_type": source.source_type, "text": source.text,
    })).collect::<Vec<_>>() });
    assert!(!payload.to_string().contains("/Users/"));
    if let Some(out) = std::env::var_os("ARXSHIP_E2E_SOURCES_OUT") {
        fs::write(out, serde_json::to_string_pretty(&payload).unwrap()).unwrap();
    }
    let _ = fs::remove_dir_all(&home);
}

/// A measurement, not a check: backup and restore of about 300 MB. Run in
/// release: cargo test --release --lib backup_and_restore_timing -- --ignored --nocapture
#[test]
#[ignore = "pengukuran: cargo test --release --lib backup_and_restore_timing -- --ignored --nocapture"]
fn backup_and_restore_timing() {
    let home = scratch("timing");
    let vault = home.join("ARXSHIP-Vault");
    let backend = LocalStorageBackend::with_root(vault.clone());
    backend.initialize().unwrap();
    let block: Vec<u8> = (0..100_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    for folder in 0..30 {
        let dir = vault.join(format!("documents/F{folder:02}"));
        fs::create_dir(&dir).unwrap();
        for file in 0..100 {
            fs::write(dir.join(format!("f{file:03}.bin")), &block).unwrap();
        }
    }
    let archive = home.join("timing.arxbackup");
    // Production cost: scrypt work factor 18, as real backups use.
    test_hooks::WORK_FACTOR.with(|factor| factor.set(Some(18)));
    let started = Instant::now();
    let summary = backend.create_backup(&archive, PASSWORD).unwrap();
    let backup = started.elapsed();
    let target = scratch("timing-target").join("ARXSHIP-Vault");
    let restorer = LocalStorageBackend::with_root(target.clone());
    let started = Instant::now();
    restorer.restore_backup(&archive, PASSWORD).unwrap();
    let restore = started.elapsed();
    println!(
        "{} files, {} MB, archive {} MB: backup {:?} (locks {} µs, {}), restore {:?} (verify + unpack + check + swap); scrypt work factor {}",
        summary.files,
        summary.bytes / 1_000_000,
        fs::metadata(&archive).unwrap().len() / 1_000_000,
        backup,
        summary.lock_held_us,
        summary.snapshot,
        restore,
        test_hooks::WORK_FACTOR.with(|factor| factor.get()).unwrap()
    );
    let _ = fs::remove_dir_all(&home);
    let _ = fs::remove_dir_all(target.parent().unwrap());
}

// ------------------------------------------------- Settings support (M5)

#[test]
fn the_backup_state_is_recorded_but_never_archived() {
    let fx = Fixture::new();
    assert_eq!(fx.backend.backup_state(), None);
    let archive = fx.archive("state");
    fx.backend.create_backup(&archive, PASSWORD).unwrap();
    let state = fx.backend.backup_state().expect("a backup records its state");
    assert_eq!(state.file_name, "state.arxbackup");
    let raw = fs::read_to_string(fx.root.join(BACKUP_STATE)).unwrap();
    assert!(!raw.contains(PASSWORD) && !raw.contains(fx.out.to_str().unwrap()), "only the time and file name: {raw}");

    // A second backup does not carry the first one's note.
    let second = fx.archive("state-2");
    fx.backend.create_backup(&second, PASSWORD).unwrap();
    let (staging, _) = unpack(&second, PASSWORD);
    assert!(!staging.join(BACKUP_STATE).exists(), "backup-state.json entered the archive");
    let _ = fs::remove_dir_all(&staging);

    // The restored vault is that backup: its note says so.
    fx.backend.restore_backup(&second, PASSWORD).unwrap();
    assert_eq!(fx.backend.backup_state().unwrap().file_name, "state-2.arxbackup");
}

#[test]
fn a_restore_is_refused_while_an_agent_action_or_merge_runs() {
    let r = restorable();
    let actions = r.fx.root.join("agent-actions/records");
    fs::create_dir_all(&actions).unwrap();
    fs::write(actions.join("act_live.json"), br#"{"status":"applying"}"#).unwrap();
    assert_eq!(code(r.fx.backend.restore_backup(&r.archive, PASSWORD)), "recovery_required");
    fs::remove_file(actions.join("act_live.json")).unwrap();

    let journal = r.fx.root.join("metadata/merge-journal/records");
    fs::create_dir_all(&journal).unwrap();
    fs::write(journal.join("op_live.json"), b"{}").unwrap();
    assert_eq!(code(r.fx.backend.restore_backup(&r.archive, PASSWORD)), "recovery_required");
    fs::remove_file(journal.join("op_live.json")).unwrap();
    assert!(siblings(&r.fx.root).is_empty(), "{:?}", siblings(&r.fx.root));
    assert!(tree(&r.fx.root).contains_key("documents/Projects/after-backup.txt"), "the vault was replaced");
}

fn recorded(run: impl FnOnce(&Progress)) -> Vec<ProgressEvent> {
    let events = std::cell::RefCell::new(Vec::new());
    let cancel = AtomicBool::new(false);
    let report = |event: ProgressEvent| events.borrow_mut().push(event);
    run(&Progress::new(&report, &cancel));
    events.into_inner()
}

/// Stage names in order, each once.
fn stages(events: &[ProgressEvent]) -> Vec<&'static str> {
    let mut seen = Vec::new();
    for event in events {
        if seen.last() != Some(&event.stage) {
            seen.push(event.stage);
        }
    }
    seen
}

#[test]
fn backup_and_restore_report_their_stages_in_order() {
    let r = restorable();
    let backup = recorded(|progress| {
        r.fx.backend.create_backup_with(&r.fx.archive("progress"), PASSWORD, progress).unwrap();
    });
    assert_eq!(stages(&backup), ["snapshot", "writing"]);
    let last = backup.last().unwrap();
    assert!(last.total > 0 && last.done == last.total, "{last:?}");
    assert!(backup.iter().all(|event| event.operation == "backup" && event.can_cancel));

    let restore = recorded(|progress| {
        r.fx.backend.restore_backup_with(&r.archive, PASSWORD, progress).unwrap();
    });
    assert_eq!(stages(&restore), ["verifying", "extracting", "checking", "replacing"]);
    for event in &restore {
        assert_eq!(event.can_cancel, event.stage != "replacing", "{event:?}");
        assert!(event.done <= event.total || event.total == 0, "{event:?}");
    }
}

#[test]
fn cancel_before_the_swap_changes_nothing() {
    for stop_at in ["verifying", "extracting", "checking"] {
        let r = restorable();
        let cancel = AtomicBool::new(false);
        let report = |event: ProgressEvent| {
            if event.stage == stop_at {
                cancel.store(true, Ordering::SeqCst);
            }
        };
        let result = r.fx.backend.restore_backup_with(&r.archive, PASSWORD, &Progress::new(&report, &cancel));
        assert_eq!(code(result), "cancelled", "{stop_at}");
        assert_eq!(tree(&r.fx.root), r.after_backup, "{stop_at}: the vault changed");
        assert!(siblings(&r.fx.root).is_empty(), "{stop_at}: {:?}", siblings(&r.fx.root));
        assert!(r.fx.backend.vault_keychain_holds_a_session(), "{stop_at}: the session was dropped");
    }

    // Once replacing starts, Cancel no longer stops it.
    let r = restorable();
    let cancel = AtomicBool::new(false);
    let report = |event: ProgressEvent| {
        if event.stage == "replacing" {
            cancel.store(true, Ordering::SeqCst);
        }
    };
    r.fx.backend.restore_backup_with(&r.archive, PASSWORD, &Progress::new(&report, &cancel)).unwrap();
    assert_eq!(tree(&r.fx.root), r.at_backup);

    // A cancelled backup leaves no file behind.
    let fx = Fixture::new();
    let cancel = AtomicBool::new(false);
    let report = |event: ProgressEvent| {
        if event.stage == "writing" {
            cancel.store(true, Ordering::SeqCst);
        }
    };
    let archive = fx.archive("cancelled");
    assert_eq!(code(fx.backend.create_backup_with(&archive, PASSWORD, &Progress::new(&report, &cancel))), "cancelled");
    assert!(!archive.exists(), "a cancelled backup left a file");
    assert_eq!(fx.backend.backup_state(), None);
}

#[test]
fn old_vaults_are_listed_and_deleted_only_by_their_name() {
    let r = restorable();
    assert!(r.fx.backend.previous_vaults().is_empty());
    r.fx.backend.restore_backup(&r.archive, PASSWORD).unwrap();
    let listed = r.fx.backend.previous_vaults();
    assert_eq!(listed.len(), 1);
    let old = &listed[0];
    assert!(old.created_utc.as_deref().is_some_and(|time| time.ends_with('Z')), "{old:?}");
    assert!(old.bytes > 300_000, "{old:?}");

    let vault_name = r.fx.root.file_name().unwrap().to_str().unwrap().to_string();
    for wrong in [vault_name.as_str(), "../etc", ".", "", "x.before-restore-1"] {
        assert_eq!(code(r.fx.backend.delete_previous_vault(wrong)), "not_found", "{wrong:?}");
    }
    assert!(r.fx.root.is_dir());
    r.fx.backend.delete_previous_vault(&old.name).unwrap();
    assert!(r.fx.backend.previous_vaults().is_empty());
    assert_eq!(tree(&r.fx.root), r.at_backup, "deleting the old vault touched the vault");
}

#[test]
fn the_restore_preview_reads_the_manifest_and_checks_the_password() {
    let fx = Fixture::new();
    let archive = fx.archive("preview");
    let summary = fx.backend.create_backup(&archive, PASSWORD).unwrap();
    let preview = read_backup_summary(&archive, PASSWORD).unwrap();
    assert_eq!((preview.files, preview.bytes), (summary.files, summary.bytes));
    assert_eq!(preview.app_version, env!("CARGO_PKG_VERSION"));
    assert!(preview.created_utc.ends_with('Z'), "{}", preview.created_utc);
    assert_eq!(code(read_backup_summary(&archive, "violet-Anchor-7391-drifT")), "wrong_password");
    let not_a_backup = fx.out.join("x.arxbackup");
    fs::write(&not_a_backup, b"nope").unwrap();
    assert_eq!(code(read_backup_summary(&not_a_backup, PASSWORD)), "backup_corrupt");
}

// ---- L1-4: backups to the recovery phrase ----

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";
const OTHER_PHRASE: &str = "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo vote";

fn phrase_root(text: &str) -> crate::seed::Root {
    crate::seed::Root::derive(&crate::seed::Phrase::parse(text).unwrap(), "").unwrap()
}

fn with_keyring(fx: &Fixture) -> crate::seed::Root {
    let root = phrase_root(PHRASE);
    let (keyring, _) = crate::storage::Keyring::create(&root, false, 1_800_000_000).unwrap();
    fx.backend.save_keyring(&keyring).unwrap();
    root
}

#[test]
fn a_backup_to_the_recovery_phrase_opens_with_that_phrase_only() {
    let fx = Fixture::new();
    let root = with_keyring(&fx);
    let archive = fx.archive("phrase");
    let summary = fx.backend.create_backup_to(&archive, &BackupKey::phrase(&fx.backend).unwrap()).unwrap();
    assert!(summary.files > 0);
    let identity = BackupKey::Identity(root.backup_identity().unwrap());
    assert_eq!(verify_backup_with_key(&archive, &identity).unwrap().files, summary.files);
    assert!(read_backup_summary_with_key(&archive, &identity).is_ok());

    let wrong = verify_backup_with_key(&archive, &BackupKey::Identity(phrase_root(OTHER_PHRASE).backup_identity().unwrap())).unwrap_err();
    assert_eq!((wrong.code, wrong.message.as_str()), ("wrong_phrase", "This recovery phrase does not open this backup."));
    let password = verify_backup_with_key(&archive, &BackupKey::Password(zeroize::Zeroizing::new(PASSWORD.to_string()))).unwrap_err();
    assert_eq!(password.message, "This backup was made with the recovery phrase. Open it with the phrase.");

    // Restore with the phrase brings the vault back.
    fs::write(fx.root.join("documents/Projects/a.txt"), b"changed after the backup").unwrap();
    fx.backend.restore_backup_to(&archive, &identity).unwrap();
    assert_eq!(fs::read(fx.root.join("documents/Projects/a.txt")).unwrap(), b"Alpha notes, edited\n");
}

#[test]
fn a_password_backup_still_opens_with_its_password_and_says_so_to_a_phrase() {
    let fx = Fixture::new();
    let root = with_keyring(&fx);
    let archive = fx.archive("password");
    fx.backend.create_backup(&archive, PASSWORD).unwrap();
    assert!(verify_backup(&archive, PASSWORD).is_ok());
    let refused = verify_backup_with_key(&archive, &BackupKey::Identity(root.backup_identity().unwrap())).unwrap_err();
    assert_eq!(refused.message, "This backup was made with a password. Open it with that password.");
    // Without a recovery phrase there is no phrase backup to make.
    let bare = Fixture::new();
    assert!(BackupKey::phrase(&bare.backend).unwrap_err().message.contains("Create a recovery phrase first"));
}

#[test]
fn the_age_identity_is_exported_only_for_this_vaults_phrase() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new();
    let root = with_keyring(&fx);
    let file = fx.backend.export_backup_identity(&fx.out, PHRASE, "").unwrap();
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains(&root.backup_identity().unwrap().to_public().to_string()), "names its recipient");
    assert!(text.lines().any(|line| line.starts_with("AGE-SECRET-KEY-1")));
    let refused = fx.backend.export_backup_identity(&fx.out, OTHER_PHRASE, "").unwrap_err();
    assert_eq!(refused.message, "That is not the recovery phrase of this vault.");
    assert!(fx.backend.export_backup_identity(&fx.root.join("documents"), PHRASE, "").is_err(), "never into the vault");
    assert!(fx.backend.export_backup_identity(&fx.out, PHRASE, "").unwrap_err().message.contains("already"), "never overwritten");
}

/// The age CLI opens a phrase backup with the exported identity (plain age,
/// no plugin). Run by scripts/test_all.sh with the other age CLI test.
#[test]
#[ignore = "SKIPPED: butuh CLI age dengan age-plugin-batchpass (brew install age)"]
fn the_age_cli_opens_a_phrase_backup() {
    let fx = Fixture::new();
    with_keyring(&fx);
    let archive = fx.archive("cli-phrase");
    fx.backend.create_backup_to(&archive, &BackupKey::phrase(&fx.backend).unwrap()).unwrap();
    let identity = fx.backend.export_backup_identity(&fx.out, PHRASE, "").unwrap();
    let tar_path = fx.out.join("cli-phrase.tar");
    let status = std::process::Command::new("age")
        .args(["-d", "-i"])
        .arg(&identity)
        .arg("-o")
        .arg(&tar_path)
        .arg(&archive)
        .status()
        .expect("the age CLI is not installed");
    assert!(status.success(), "age -d -i failed");
    let unpacked = scratch("cli-phrase-unpacked");
    assert!(std::process::Command::new("tar").arg("-xf").arg(&tar_path).arg("-C").arg(&unpacked).status().unwrap().success());
    assert!(unpacked.join(MANIFEST_NAME).is_file());
    let _ = fs::remove_dir_all(&unpacked);
}
