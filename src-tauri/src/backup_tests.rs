//! Backup tests. Every vault is a scratch folder; ~/ARXSHIP-Vault is never used.

use super::*;
use crate::storage::StorageBackend;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

const PASSWORD: &str = "violet-Anchor-7391-drift";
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
        backend.login("backup-tester", ACCOUNT_PASSWORD).unwrap();
        assert!(backend.login("backup-tester", "wrong-Password-1234-x").is_err());
        let _ = fs::remove_dir_all(&sources);
        Self { root, out, backend, recovery_key: account.recovery_key }
    }

    fn archive(&self, name: &str) -> PathBuf {
        self.out.join(format!("{name}.arxbackup"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        let _ = fs::remove_dir_all(&self.out);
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
    let verified = read_archive(archive, password, Some(&staging)).unwrap();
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
    let cloned = cfg!(target_os = "macos") && !force_copy();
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
        FORCE_COPY.with(|force| force.set(copy));
        body();
    }
    FORCE_COPY.with(|force| force.set(false));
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
        assert!(read_archive(&path, PASSWORD, Some(&staging)).is_err());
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
