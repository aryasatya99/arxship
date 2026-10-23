//! The signed-in session, held natively (V0.6.1.2 phase 6).
//!
//! The window never receives the session token. `login`, account creation,
//! and `resume_session` keep it here, in this process's memory, and return
//! only who is signed in and until when. Every command that needs a session
//! takes it from here instead of from its arguments, so there is nothing for
//! the window (or script injected into it) to read, forge, or replay. The
//! macOS Keychain still holds it across restarts, as before.
//!
//! Each use is validated again by the identity store (record, expiry,
//! revocation, credential epoch). A refusal of the session itself clears it
//! here too, but only if it is still the active one, so a sign-in that
//! happened meanwhile is never undone. A command already running when the
//! session ends finishes with the session it started with; the window drops
//! its result (auth epoch). The window can still ask Rust to act for the
//! signed-in account: it is the app's interface. What it cannot do is take
//! the credential elsewhere.

use std::sync::Mutex;

use zeroize::Zeroizing;

use crate::drive::DriveService;
use crate::storage::{StorageError, LOGOUT_INCOMPLETE, SESSION_INVALID};

/// The one active session of this app process.
/// Tokens are held as `Zeroizing<String>`: their buffers are wiped when
/// dropped (sign-out, switch, or a refusal). Copies other code makes (the
/// HTTP client, the OS) are outside this and are not wiped.
pub struct NativeSession {
    active: Mutex<Option<Zeroizing<String>>>,
    /// Signed-out sessions whose removal was not confirmed (phase 6.1).
    /// Never used to authorize anything; kept only to retry the removal and
    /// to refuse resuming them.
    pending: Mutex<Vec<Zeroizing<String>>>,
}

pub static ACTIVE: NativeSession = NativeSession::new();

/// What the window may know about the session: never the token or ids.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SessionStatus {
    pub username: String,
    pub expires_unix: u64,
}

impl NativeSession {
    pub const fn new() -> Self {
        Self { active: Mutex::new(None), pending: Mutex::new(Vec::new()) }
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Zeroizing<String>>> {
        self.active.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn pending_slot(&self) -> std::sync::MutexGuard<'_, Vec<Zeroizing<String>>> {
        self.pending.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether a sign-out is still unfinished.
    pub fn sign_out_pending(&self) -> bool {
        !self.pending_slot().is_empty()
    }

    /// A copy of the active token for one use, wiped when the caller drops
    /// it, or the usual refusal when there is none.
    pub fn token(&self) -> Result<Zeroizing<String>, StorageError> {
        self.slot().clone().ok_or_else(|| StorageError::unauthorized(SESSION_INVALID))
    }

    pub fn is_active(&self) -> bool {
        self.slot().is_some()
    }

    /// Whether `token` is still the active session (phase 6.3): a reply to
    /// a request made with an ended session is not handed on.
    pub fn holds(&self, token: &str) -> bool {
        self.slot().as_deref().map(String::as_str) == Some(token)
    }

    /// A new sign-in replaces whatever was active (account switch).
    fn begin(&self, token: Zeroizing<String>) {
        // Another account's watches end with its session.
        crate::watcher::stop_all();
        *self.slot() = Some(token);
    }

    /// Clear only if `token` is still the active session.
    fn end_if(&self, token: &str) {
        let mut slot = self.slot();
        if slot.as_deref().map(String::as_str) == Some(token) {
            *slot = None;
            crate::watcher::stop_all();
        }
    }

    /// Clear and return the active session (sign-out).
    fn take(&self) -> Option<Zeroizing<String>> {
        crate::watcher::stop_all();
        self.slot().take()
    }
}

pub(crate) fn is_session_refusal(error: &StorageError) -> bool {
    error.code == "unauthorized" && error.message == SESSION_INVALID
}

/// Run `body` with the active session. With none, it is refused without
/// running. If Rust refuses the session itself, it is cleared here too.
pub fn authorized<T>(
    session: &NativeSession,
    body: impl FnOnce(&str) -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    let token = session.token()?;
    let result = body(&token);
    if let Err(error) = &result {
        if is_session_refusal(error) {
            session.end_if(&token);
        }
    }
    result
}

/// The API refused the session (HTTP 401): forget it, if still active.
pub fn end_after_refusal(session: &NativeSession, token: &str) {
    session.end_if(token);
}

/// Sign in (or switch account). The session token stays here. An
/// unfinished earlier sign-out is retried (best effort).
pub fn sign_in(
    session: &NativeSession,
    drive: &DriveService,
    username: &str,
    password: &str,
) -> Result<SessionStatus, StorageError> {
    let auth = drive.login(username, password)?;
    let status = SessionStatus { username: auth.username, expires_unix: auth.expires_unix };
    session.begin(Zeroizing::new(auth.session_id));
    let _ = finish_pending(session, drive);
    Ok(status)
}

/// Restore the Keychain session at startup. No stored or valid session is
/// a refusal, and nothing becomes active. A session the user signed out of
/// is never resumed, even if its removal did not finish.
pub fn resume(session: &NativeSession, drive: &DriveService) -> Result<SessionStatus, StorageError> {
    let auth = drive.resume_session()?;
    let token = Zeroizing::new(auth.session_id);
    if session.pending_slot().iter().any(|pending| pending.as_str() == token.as_str()) {
        let _ = drive.forget_keychain_session(&token);
        return Err(StorageError::unauthorized(SESSION_INVALID));
    }
    let status = SessionStatus { username: auth.username, expires_unix: auth.expires_unix };
    session.begin(token);
    Ok(status)
}

/// Revoke one signed-out session: the record and the Keychain entry. An
/// already-ended session only needs its Keychain entry cleared. Ok only
/// when nothing that could restore it is known to remain.
fn revoke(drive: &DriveService, token: &str) -> Result<(), StorageError> {
    match drive.logout(token) {
        Ok(()) => Ok(()),
        Err(error) if is_session_refusal(&error) => {
            if drive.forget_keychain_session(token) {
                Ok(())
            } else {
                Err(StorageError::io(LOGOUT_INCOMPLETE))
            }
        }
        // Lock busy, a record that could not be removed, or a Keychain
        // entry that would not clear. Still make sure no restart resumes
        // it: the Keychain needs no identity lock.
        Err(_) => {
            let _ = drive.forget_keychain_session(token);
            Err(StorageError::io(LOGOUT_INCOMPLETE))
        }
    }
}

/// Retry unfinished sign-outs. Ok when none is left.
fn finish_pending(session: &NativeSession, drive: &DriveService) -> Result<(), StorageError> {
    let tokens = session.pending_slot().clone();
    let mut result = Ok(());
    for token in tokens {
        match revoke(drive, &token) {
            Ok(()) => session.pending_slot().retain(|pending| pending.as_str() != token.as_str()),
            Err(error) => result = Err(error),
        }
    }
    result
}

/// Sign out (phase 6.1). The session leaves memory first, so concurrent
/// commands are refused and the window stays locked whatever follows. Then
/// its Keychain entry and record are removed. If that is not confirmed, the
/// sign-out is reported incomplete, the session is kept aside only to retry
/// (next sign-out or sign-in) and is never resumed. Signing out with no
/// session, or one that already ended, is not an error. Another device's
/// sessions are not touched.
pub fn sign_out(session: &NativeSession, drive: &DriveService) -> Result<(), StorageError> {
    if let Some(token) = session.take() {
        if let Err(error) = revoke(drive, &token) {
            session.pending_slot().push(token);
            return Err(error);
        }
    }
    finish_pending(session, drive)
}

/// Test-only: make a token active without an identity store.
#[cfg(test)]
pub(crate) mod tests_support {
    pub fn begin(session: &super::NativeSession, token: &str) {
        session.begin(zeroize::Zeroizing::new(token.to_string()));
    }

    /// The session leaves memory, as the first step of a sign-out does.
    pub fn end(session: &super::NativeSession) {
        let _ = session.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slot_holds_one_session_and_clears_only_its_own() {
        let session = NativeSession::new();
        assert!(!session.is_active());
        let refused = session.token().unwrap_err();
        assert!(is_session_refusal(&refused));

        session.begin(Zeroizing::new("ses_first".to_string()));
        assert_eq!(session.token().unwrap().as_str(), "ses_first");
        session.begin(Zeroizing::new("ses_second".to_string()));
        session.end_if("ses_first");
        assert_eq!(session.token().unwrap().as_str(), "ses_second", "a stale clear never ends a newer session");
        session.end_if("ses_second");
        assert!(!session.is_active());

        session.begin(Zeroizing::new("ses_third".to_string()));
        assert_eq!(session.take().as_deref().map(String::as_str), Some("ses_third"));
        assert!(session.take().is_none());
    }

    #[test]
    fn authorized_never_runs_without_a_session_and_clears_a_refused_one() {
        let session = NativeSession::new();
        let mut ran = false;
        let refused = authorized(&session, |_| {
            ran = true;
            Ok(())
        });
        assert!(refused.is_err() && !ran);

        session.begin(Zeroizing::new("ses_active".to_string()));
        let seen = authorized(&session, |token| Ok(token.to_string())).unwrap();
        assert_eq!(seen, "ses_active");
        // Another refusal (a foreign workspace) leaves the session alone.
        let _ = authorized::<()>(&session, |_| Err(StorageError::unauthorized("Access denied")));
        assert!(session.is_active());
        // The session's own refusal clears it.
        let _ = authorized::<()>(&session, |_| Err(StorageError::unauthorized(SESSION_INVALID)));
        assert!(!session.is_active());
    }

    // ---- Phase 6.1: failure-safe sign-out (scratch vault, test Keychain) ----

    use crate::storage::LocalStorageBackend;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    const PASSWORD: &str = "Vx18#Harbor-Quill-18";

    /// A scratch vault, the Drive over it, and a second handle on the same
    /// vault for test hooks (Keychain view and injected failures).
    fn scratch(name: &str) -> (PathBuf, DriveService, LocalStorageBackend) {
        let root = std::env::temp_dir().join(format!(
            "arxship-signout-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let drive = DriveService::new(Box::new(LocalStorageBackend::with_root(root.join("vault"))));
        drive.initialize().unwrap();
        drive.register_account("signout-owner", PASSWORD).unwrap();
        let hooks = LocalStorageBackend::with_root(root.join("vault"));
        (root, drive, hooks)
    }

    fn signed_in(drive: &DriveService) -> (NativeSession, String) {
        let session = NativeSession::new();
        sign_in(&session, drive, "signout-owner", PASSWORD).unwrap();
        let token = session.token().unwrap().to_string();
        (session, token)
    }

    fn incomplete(result: Result<(), StorageError>) {
        let error = result.expect_err("sign-out reported complete");
        assert_eq!((error.code, error.message.as_str()), ("io_error", LOGOUT_INCOMPLETE));
    }

    fn session_hash(token: &str) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(token.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The persistent session record (named by the session's hash).
    fn record_path(root: &std::path::Path, token: &str) -> PathBuf {
        root.join("vault/metadata/identity/sessions").join(format!("{}.json", session_hash(token)))
    }

    /// The durable sign-out marker (phase 6.2).
    fn marker_path(root: &std::path::Path, token: &str) -> PathBuf {
        root.join("vault/metadata/identity/revocations").join(format!("{}.json", session_hash(token)))
    }

    fn set_mode(path: &std::path::Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_confirmed_sign_out_leaves_nothing_to_resume() {
        let (root, drive, hooks) = scratch("ok");
        let (session, token) = signed_in(&drive);
        assert_eq!(hooks.keychain_token_for_test().as_deref(), Some(token.as_str()));
        sign_out(&session, &drive).unwrap();
        assert!(!session.is_active() && !session.sign_out_pending());
        assert!(hooks.keychain_token_for_test().is_none(), "Keychain cleared");
        assert!(drive.principal_for_session(&token).is_err(), "record revoked");
        assert!(resume(&NativeSession::new(), &drive).is_err(), "a restart resumes nothing");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_record_that_cannot_be_removed_is_reported_and_never_resumed() {
        let (root, drive, hooks) = scratch("record");
        let (session, token) = signed_in(&drive);
        let sessions = root.join("vault/metadata/identity/sessions");
        set_mode(&sessions, 0o555);
        let result = sign_out(&session, &drive);
        set_mode(&sessions, 0o755);
        incomplete(result);
        assert!(!session.is_active(), "locked at once");
        assert!(session.sign_out_pending());
        assert!(authorized(&session, |_| Ok(())).is_err(), "nothing runs");
        // The Keychain went first: no restart can resume it.
        assert!(hooks.keychain_token_for_test().is_none());
        // The record survived on disk, but the durable marker (phase 6.2)
        // already makes the session unusable.
        assert!(record_path(&root, &token).exists() && marker_path(&root, &token).exists());
        assert!(drive.principal_for_session(&token).is_err());
        assert!(resume(&NativeSession::new(), &drive).is_err());
        sign_out(&session, &drive).unwrap();
        assert!(!session.sign_out_pending());
        assert!(!record_path(&root, &token).exists() && !marker_path(&root, &token).exists());
        assert!(drive.principal_for_session(&token).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_keychain_entry_that_will_not_clear_is_reported_and_cannot_restore() {
        let (root, drive, hooks) = scratch("keychain");
        let (session, token) = signed_in(&drive);
        hooks.fail_keychain_clear_for_test(true);
        let result = sign_out(&session, &drive);
        incomplete(result);
        assert!(drive.principal_for_session(&token).is_err(), "record revoked anyway");
        assert_eq!(hooks.keychain_token_for_test().as_deref(), Some(token.as_str()), "the stale entry stayed");
        // It cannot restore: its record is gone.
        let restarted = NativeSession::new();
        assert!(resume(&restarted, &drive).is_err() && !restarted.is_active());
        hooks.fail_keychain_clear_for_test(false);
        sign_out(&session, &drive).unwrap();
        assert!(!session.sign_out_pending());
        assert!(hooks.keychain_token_for_test().is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_busy_identity_lock_still_clears_the_keychain_and_retries() {
        use std::os::unix::io::AsRawFd;
        let (root, drive, hooks) = scratch("busy");
        let (session, token) = signed_in(&drive);
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.join("vault/metadata/locks/identity.lock"))
            .unwrap();
        assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }, 0);
        incomplete(sign_out(&session, &drive));
        assert!(hooks.keychain_token_for_test().is_none(), "cleared without the identity lock");
        assert!(!session.is_active() && session.sign_out_pending());
        drop(lock);
        assert!(resume(&NativeSession::new(), &drive).is_err(), "a restart resumes nothing");
        sign_out(&session, &drive).unwrap();
        assert!(drive.principal_for_session(&token).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_double_failure_is_never_resumed_by_this_process_and_a_sign_in_finishes_it() {
        let (root, drive, hooks) = scratch("double");
        let (session, token) = signed_in(&drive);
        let sessions = root.join("vault/metadata/identity/sessions");
        hooks.fail_keychain_clear_for_test(true);
        set_mode(&sessions, 0o555);
        let result = sign_out(&session, &drive);
        set_mode(&sessions, 0o755);
        incomplete(result);
        // Both remain, so the identity store would resume it; this process refuses.
        let resumed = resume(&session, &drive);
        assert_eq!(resumed.unwrap_err().code, "unauthorized");
        assert!(!session.is_active());
        hooks.fail_keychain_clear_for_test(false);
        // Signing in again finishes the earlier sign-out.
        sign_in(&session, &drive, "signout-owner", PASSWORD).unwrap();
        assert!(!session.sign_out_pending());
        assert!(drive.principal_for_session(&token).is_err());
        assert_ne!(hooks.keychain_token_for_test().as_deref(), Some(token.as_str()));
        sign_out(&session, &drive).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_during_a_failing_sign_out_never_outlive_it() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let (root, drive, _hooks) = scratch("concurrent");
        let drive = Arc::new(drive);
        let (session, _) = signed_in(&drive);
        let session = Arc::new(session);
        let done = Arc::new(AtomicBool::new(false));
        let mut readers = Vec::new();
        for _ in 0..3 {
            let (drive, session, done) = (Arc::clone(&drive), Arc::clone(&session), Arc::clone(&done));
            readers.push(std::thread::spawn(move || {
                for _ in 0..40 {
                    let finished = done.load(Ordering::SeqCst);
                    let result = authorized(&session, |token| drive.principal_for_session(token));
                    if finished {
                        assert!(result.is_err(), "a read ran after sign-out returned");
                    }
                }
            }));
        }
        let sessions = root.join("vault/metadata/identity/sessions");
        set_mode(&sessions, 0o555);
        let result = sign_out(&session, &drive);
        done.store(true, Ordering::SeqCst);
        for reader in readers {
            reader.join().unwrap();
        }
        set_mode(&sessions, 0o755);
        incomplete(result);
        sign_out(&session, &drive).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn debug_output_never_carries_a_session() {
        let (root, drive, _hooks) = scratch("debug");
        let auth = drive.login("signout-owner", PASSWORD).unwrap();
        let printed = format!("{auth:?}");
        assert!(printed.contains("<redacted>") && !printed.contains(&auth.session_id), "{printed}");
        assert!(printed.contains("signout-owner"), "the rest stays readable");
        let remote = crate::remote::RemoteLogin {
            session_id: format!("ses_{}", "ef".repeat(32)),
            user_id: "usr_x".to_string(),
            expires_unix: 9,
        };
        let printed = format!("{remote:?}");
        assert!(printed.contains("<redacted>") && !printed.contains(&remote.session_id));
        drive.logout(&auth.session_id).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    // ---- Phase 6.2b: lock contention ----

    /// Hold the vault's identity lock (as a slow Keychain call or a sign-in
    /// would) until the returned file is dropped.
    fn hold_identity_lock(root: &std::path::Path) -> fs::File {
        use std::os::unix::io::AsRawFd;
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.join("vault/metadata/locks/identity.lock"))
            .unwrap();
        assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }, 0);
        lock
    }

    #[test]
    fn a_held_identity_lock_does_not_block_session_checks() {
        let (root, drive, _hooks) = scratch("contention");
        let (session, token) = signed_in(&drive);
        let lock = hold_identity_lock(&root);
        // A protected read's session check while the lock is held elsewhere.
        let principal = authorized(&session, |token| drive.principal_for_session(token));
        drop(lock);
        assert!(principal.is_ok(), "check failed under a held identity lock: {:?}", principal.err().map(|e| e.message));
        let _ = token;
        sign_out(&session, &drive).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    // ---- Phase 6.2b: logout survives crashes, restarts, and I/O failure ----

    /// A fresh "process" on the same scratch vault (the test Keychain persists,
    /// like the real one; native memory does not).
    fn restarted(root: &std::path::Path) -> DriveService {
        DriveService::new(Box::new(LocalStorageBackend::with_root(root.join("vault"))))
    }

    /// What is left on disk and in the Keychain for one session.
    fn leftovers(root: &std::path::Path, hooks: &LocalStorageBackend, token: &str) -> (bool, bool, bool) {
        (
            record_path(root, token).exists(),
            marker_path(root, token).exists(),
            hooks.keychain_token_for_test().as_deref() == Some(token),
        )
    }

    #[test]
    fn a_crash_after_any_sign_out_step_never_resumes_and_restart_finishes_cleanup() {
        // Each case stops "the process" after a different step.
        for steps in 1..=3 {
            let (root, drive, hooks) = scratch(&format!("crash{steps}"));
            let (session, token) = signed_in(&drive);
            assert!(hooks.mark_revoked_for_test(&token), "step 1: marker");
            if steps >= 2 {
                assert!(drive.forget_keychain_session(&token), "step 2: Keychain");
            }
            if steps >= 3 {
                assert!(hooks.remove_session_record_for_test(&token), "step 3: record");
            }
            drop(session); // the process dies: native memory is gone

            // Before any restart, the old session already authorizes nothing.
            assert!(drive.principal_for_session(&token).is_err(), "steps={steps}");
            let after = restarted(&root);
            let fresh = NativeSession::new();
            assert!(resume(&fresh, &after).is_err(), "steps={steps}: resumed after a crash");
            assert!(!fresh.is_active());
            assert_eq!(leftovers(&root, &hooks, &token), (false, false, false), "steps={steps}: cleanup finished");
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn a_double_failure_survives_a_restart_without_resuming() {
        let (root, drive, hooks) = scratch("double-restart");
        let (session, token) = signed_in(&drive);
        let sessions = root.join("vault/metadata/identity/sessions");
        hooks.fail_keychain_clear_for_test(true);
        set_mode(&sessions, 0o555);
        incomplete(sign_out(&session, &drive));
        // Record and Keychain entry both survived; the marker did not fail.
        assert_eq!(leftovers(&root, &hooks, &token), (true, true, true));

        // Restart while the failures persist: refused, nothing removed yet.
        let after = restarted(&root);
        let fresh = NativeSession::new();
        assert!(resume(&fresh, &after).is_err() && !fresh.is_active());
        assert!(after.principal_for_session(&token).is_err(), "the old session authorizes nothing");
        assert_eq!(leftovers(&root, &hooks, &token), (true, true, true));

        // Storage recovers; the next start finishes the sign-out.
        set_mode(&sessions, 0o755);
        hooks.fail_keychain_clear_for_test(false);
        let again = NativeSession::new();
        assert!(resume(&again, &restarted(&root)).is_err());
        assert_eq!(leftovers(&root, &hooks, &token), (false, false, false));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_busy_lock_at_sign_out_still_leaves_a_marker_and_restart_cleans_up() {
        let (root, drive, hooks) = scratch("busy-restart");
        let (session, token) = signed_in(&drive);
        let lock = hold_identity_lock(&root);
        incomplete(sign_out(&session, &drive));
        assert!(marker_path(&root, &token).exists(), "written without the identity lock");
        assert!(!leftovers(&root, &hooks, &token).2, "Keychain cleared without the lock");
        assert!(drive.principal_for_session(&token).is_err());
        drop(lock);
        assert!(resume(&NativeSession::new(), &restarted(&root)).is_err());
        assert_eq!(leftovers(&root, &hooks, &token), (false, false, false));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn when_even_the_marker_cannot_be_written_only_this_process_refuses() {
        // The documented limit: marker, Keychain clear, and record removal
        // all fail. This process refuses; a new one would resume.
        let (root, drive, hooks) = scratch("triple");
        let (session, token) = signed_in(&drive);
        let identity = root.join("vault/metadata/identity");
        let revocations = identity.join("revocations");
        fs::create_dir_all(&revocations).unwrap();
        let sessions = identity.join("sessions");
        set_mode(&revocations, 0o555);
        set_mode(&sessions, 0o555);
        hooks.fail_keychain_clear_for_test(true);
        incomplete(sign_out(&session, &drive));
        assert_eq!(leftovers(&root, &hooks, &token), (true, false, true));
        // While all three failures persist:
        assert!(resume(&session, &drive).is_err(), "this process never resumes it");
        let other = NativeSession::new();
        let resumed = resume(&other, &restarted(&root));
        set_mode(&revocations, 0o755);
        set_mode(&sessions, 0o755);
        hooks.fail_keychain_clear_for_test(false);
        assert!(resumed.is_ok(), "documented limit: a new process can resume it");
        // Once storage recovers, the pending sign-out in this process finishes it.
        sign_out(&session, &drive).unwrap();
        assert_eq!(leftovers(&root, &hooks, &token), (false, false, false));
        assert!(other.token().map(|token| drive.principal_for_session(&token).is_err()).unwrap_or(true));
        let _ = fs::remove_dir_all(&root);
    }

    // ---- Phase 6.3: durability is confirmed before a marker is trusted or removed ----

    #[test]
    fn a_marker_whose_durability_is_unknown_is_reported_and_still_refuses() {
        let (root, drive, hooks) = scratch("marker-sync");
        let (session, token) = signed_in(&drive);
        hooks.fail_dir_sync_for_test(true);
        let durable = hooks.mark_revoked_for_test(&token);
        hooks.fail_dir_sync_for_test(false);
        assert!(!durable, "an unconfirmed marker is not reported durable");
        // What did reach the folder stays, failing closed.
        assert!(marker_path(&root, &token).exists());
        assert!(drive.principal_for_session(&token).is_err());
        drop(session);
        assert!(resume(&NativeSession::new(), &restarted(&root)).is_err());
        assert_eq!(leftovers(&root, &hooks, &token), (false, false, false));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_marker_outlives_a_record_removal_that_is_not_yet_durable() {
        let (root, drive, hooks) = scratch("record-sync");
        let (session, token) = signed_in(&drive);
        hooks.fail_dir_sync_for_test(true);
        // The sign-out itself is done: Keychain cleared, record removed.
        sign_out(&session, &drive).unwrap();
        assert!(!session.is_active() && !session.sign_out_pending());
        // But the removal is not known to be on disk, so the marker stays: if
        // a power loss brought the record back, it would still be refused.
        assert_eq!(leftovers(&root, &hooks, &token), (false, true, false));
        // Startup sweeps retry, and keep it while syncing still fails.
        assert!(resume(&NativeSession::new(), &restarted(&root)).is_err());
        assert!(marker_path(&root, &token).exists());
        hooks.fail_dir_sync_for_test(false);
        assert!(resume(&NativeSession::new(), &restarted(&root)).is_err());
        assert_eq!(leftovers(&root, &hooks, &token), (false, false, false));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_reappearing_record_is_refused_while_its_marker_remains() {
        // Simulates the power-loss case above: the record comes back.
        let (root, drive, hooks) = scratch("reappear");
        let (session, token) = signed_in(&drive);
        let saved = fs::read(record_path(&root, &token)).unwrap();
        hooks.fail_dir_sync_for_test(true);
        sign_out(&session, &drive).unwrap();
        fs::write(record_path(&root, &token), &saved).unwrap();
        assert!(drive.principal_for_session(&token).is_err(), "the marker refuses the restored record");
        hooks.fail_dir_sync_for_test(false);
        assert!(resume(&NativeSession::new(), &restarted(&root)).is_err());
        assert_eq!(leftovers(&root, &hooks, &token), (false, false, false), "the sweep removes it again");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn startup_finishes_pending_markers_and_resumes_only_the_live_session() {
        let (root, drive, hooks) = scratch("startup-markers");
        // Session A's sign-out crashed after its marker; then B signed in
        // from another window (its Keychain entry replaced A's).
        let (first, old) = signed_in(&drive);
        drop(first);
        let (second, new) = signed_in(&drive);
        drop(second);
        assert!(hooks.mark_revoked_for_test(&old));
        assert_eq!(hooks.keychain_token_for_test().as_deref(), Some(new.as_str()));
        // Stray files in the markers folder are ignored, not trusted.
        let revocations = root.join("vault/metadata/identity/revocations");
        fs::write(revocations.join("not-a-session.json"), b"{}").unwrap();
        fs::write(revocations.join(format!("{}.json", "g".repeat(64))), b"{}").unwrap();

        let fresh = NativeSession::new();
        let status = resume(&fresh, &restarted(&root)).unwrap();
        assert_eq!(status.username, "signout-owner");
        assert!(fresh.holds(&new), "the live session resumes");
        assert!(drive.principal_for_session(&old).is_err());
        assert_eq!((record_path(&root, &old).exists(), marker_path(&root, &old).exists()), (false, false));
        assert!(record_path(&root, &new).exists() && !marker_path(&root, &new).exists());
        sign_out(&fresh, &drive).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn another_account_and_a_new_session_are_unaffected_by_a_pending_sign_out() {
        let (root, drive, hooks) = scratch("other-account");
        drive.register_account("signout-second", "Vx19#Harbor-Quill-19").unwrap();
        let (session, old) = signed_in(&drive);
        let sessions = root.join("vault/metadata/identity/sessions");
        hooks.fail_keychain_clear_for_test(true);
        set_mode(&sessions, 0o555);
        incomplete(sign_out(&session, &drive));
        set_mode(&sessions, 0o755);
        hooks.fail_keychain_clear_for_test(false);

        // Another account signs in: works, and its sign-in finishes the old sign-out.
        sign_in(&session, &drive, "signout-second", "Vx19#Harbor-Quill-19").unwrap();
        let second = session.token().unwrap().to_string();
        assert!(authorized(&session, |token| drive.principal_for_session(token)).is_ok());
        assert!(!marker_path(&root, &second).exists(), "no marker for the new session");
        assert_eq!(leftovers(&root, &hooks, &old), (false, false, false));
        assert!(drive.principal_for_session(&old).is_err());

        // The first account signs in again: a new session, unaffected.
        sign_out(&session, &drive).unwrap();
        sign_in(&session, &drive, "signout-owner", PASSWORD).unwrap();
        assert!(authorized(&session, |token| drive.principal_for_session(token)).is_ok());
        assert_ne!(session.token().unwrap().as_str(), old.as_str());
        sign_out(&session, &drive).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn repeated_sign_outs_are_idempotent_and_leave_nothing() {
        let (root, drive, hooks) = scratch("repeat");
        let (session, token) = signed_in(&drive);
        for _ in 0..3 {
            sign_out(&session, &drive).unwrap();
            assert_eq!(leftovers(&root, &hooks, &token), (false, false, false));
            assert!(!session.is_active() && !session.sign_out_pending());
        }
        assert_eq!(fs::read_dir(root.join("vault/metadata/identity/revocations")).map(|d| d.count()).unwrap_or(0), 0);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn sign_out_racing_expiry_ends_refused_and_clean() {
        let (root, drive, hooks) = scratch("expiry-race");
        let drive = std::sync::Arc::new(drive);
        let (session, token) = signed_in(&drive);
        let session = std::sync::Arc::new(session);
        let record = record_path(&root, &token);
        let expirer = {
            let record = record.clone();
            std::thread::spawn(move || {
                if let Ok(bytes) = fs::read(&record) {
                    if let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                        value["expires_unix"] = serde_json::json!(1);
                        let _ = fs::write(&record, serde_json::to_vec(&value).unwrap());
                    }
                }
            })
        };
        let result = sign_out(&session, &drive);
        expirer.join().unwrap();
        assert!(result.is_ok() || result.unwrap_err().message == LOGOUT_INCOMPLETE);
        assert!(drive.principal_for_session(&token).is_err());
        assert!(resume(&NativeSession::new(), &restarted(&root)).is_err());
        let (_, _, keychain) = leftovers(&root, &hooks, &token);
        assert!(!keychain);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn concurrent_sign_in_sign_out_and_reads_stay_consistent() {
        use std::sync::{Arc, Barrier};
        for _round in 0..5 {
            let (root, drive, _hooks) = scratch("concurrent-auth");
            drive.register_account("signout-second", "Vx19#Harbor-Quill-19").unwrap();
            let drive = Arc::new(drive);
            let first = Arc::new(NativeSession::new());
            let second = Arc::new(NativeSession::new());
            sign_in(&first, &drive, "signout-owner", PASSWORD).unwrap();
            let start = Arc::new(Barrier::new(3));
            let workers = [
                {
                    let (drive, first, start) = (Arc::clone(&drive), Arc::clone(&first), Arc::clone(&start));
                    std::thread::spawn(move || {
                        start.wait();
                        // A concurrent sign-in holds the identity lock through
                        // its password check; under heavy load that can outlast
                        // the lock wait, and the sign-out is then reported
                        // incomplete (marker written, Keychain cleared, session
                        // already unusable). Retrying finishes it, as the app
                        // would on the next sign-out or sign-in.
                        let mut result = sign_out(&first, &drive);
                        for _ in 0..5 {
                            match &result {
                                Err(error) if error.message == LOGOUT_INCOMPLETE => result = sign_out(&first, &drive),
                                _ => break,
                            }
                        }
                        result.map(|_| "signed out")
                    })
                },
                {
                    let (drive, second, start) = (Arc::clone(&drive), Arc::clone(&second), Arc::clone(&start));
                    std::thread::spawn(move || {
                        start.wait();
                        sign_in(&second, &drive, "signout-second", "Vx19#Harbor-Quill-19").map(|_| "signed in")
                    })
                },
                {
                    let (drive, first, start) = (Arc::clone(&drive), Arc::clone(&first), Arc::clone(&start));
                    std::thread::spawn(move || {
                        start.wait();
                        for _ in 0..30 {
                            match authorized(&first, |token| drive.principal_for_session(token)) {
                                Ok(_) => {}
                                Err(error) => assert_eq!(error.message, SESSION_INVALID, "a refusal is always the same"),
                            }
                        }
                        Ok("read")
                    })
                },
            ];
            for worker in workers {
                worker.join().unwrap().unwrap();
            }
            assert!(!first.is_active() && !first.sign_out_pending());
            assert!(authorized(&first, |_| Ok(())).is_err());
            // Nothing of the first session is left to resume.
            assert_eq!(fs::read_dir(root.join("vault/metadata/identity/revocations")).map(|d| d.count()).unwrap_or(0), 0);
            assert!(authorized(&second, |token| drive.principal_for_session(token)).is_ok());
            sign_out(&second, &drive).unwrap();
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn a_slow_keychain_during_sign_in_does_not_block_other_checks() {
        let (root, drive, hooks) = scratch("slow-keychain");
        let drive = std::sync::Arc::new(drive);
        let (session, _) = signed_in(&drive);
        // The next sign-in's Keychain write takes 3 s, holding the identity lock.
        hooks.slow_keychain_store_for_test(3_000);
        let signing_in = {
            let drive = std::sync::Arc::clone(&drive);
            std::thread::spawn(move || {
                let other = NativeSession::new();
                sign_in(&other, &drive, "signout-owner", PASSWORD).map(|_| ())
            })
        };
        while !hooks.keychain_store_started_for_test() {
            std::thread::yield_now();
        }
        // The sign-in now holds the lock; existing sessions are checked anyway.
        for _ in 0..20 {
            authorized(&session, |token| drive.principal_for_session(token)).unwrap();
        }
        signing_in.join().unwrap().unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_invalid_session_is_refused_even_while_the_lock_is_held() {
        let (root, drive, _hooks) = scratch("refuse-held");
        let (session, token) = signed_in(&drive);
        let record = record_path(&root, &token);
        let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
        value["expires_unix"] = serde_json::json!(1);
        fs::write(&record, serde_json::to_vec(&value).unwrap()).unwrap();
        let lock = hold_identity_lock(&root);
        let refused = authorized(&session, |token| drive.principal_for_session(token));
        assert_eq!(refused.err().map(|error| error.message), Some(SESSION_INVALID.to_string()), "refused, not busy");
        assert!(record.exists(), "cleanup waits for the lock");
        drop(lock);
        assert!(drive.principal_for_session(&token).is_err());
        assert!(!record.exists(), "cleaned once the lock is free");
        let _ = fs::remove_dir_all(&root);
    }

    /// Phase 6.2: every buffer ARXSHIP owns that holds a session token is a
    /// `Zeroizing` one, wiped when dropped. (Copies made by the HTTP client,
    /// serde, the OS, or freed memory are outside this.)
    #[test]
    fn owned_token_buffers_are_zeroizing() {
        let native = include_str!("native_session.rs");
        assert!(native.contains("active: Mutex<Option<Zeroizing<String>>>"));
        assert!(native.contains("pending: Mutex<Vec<Zeroizing<String>>>"));
        assert!(native.contains("pub fn token(&self) -> Result<Zeroizing<String>, StorageError>"));
        assert!(native.contains("session.begin(Zeroizing::new(auth.session_id))"), "the issued buffer moves in, no copy");
        let proxy = include_str!("api_proxy.rs");
        assert!(proxy.contains("let authorization = zeroize::Zeroizing::new(format!(\"Bearer {}\", token.as_str()));"));
        let stream = include_str!("ask_stream.rs");
        assert!(stream.contains("let request = Zeroizing::new(format!("), "ask_stream: the request head");
        let remote = include_str!("remote.rs");
        for held in [
            "active: Mutex<Option<Zeroizing<String>>>",
            "pub token: Zeroizing<String>,",
            "session_token: Zeroizing<String>,",
            "let authorization = Zeroizing::new(format!(\"Bearer {}\", request.token.as_str()));",
            "*session.slot() = Some(Zeroizing::new(session_id));",
        ] {
            assert!(remote.contains(held), "remote: {held}");
        }
        let identity = include_str!("identity.rs");
        for held in [
            "fn random_session_id() -> Result<zeroize::Zeroizing<String>, StorageError>",
            "let bytes = zeroize::Zeroizing::new(Self::random_bytes::<32>()?);",
            "session_id: std::mem::take(&mut *session_id),",
            "fn read_active_session(&self) -> Result<zeroize::Zeroizing<String>, StorageError>",
            "pub(super) fn load(account: &str) -> Option<zeroize::Zeroizing<String>>",
            "let command = zeroize::Zeroizing::new(format!(",
        ] {
            assert!(identity.contains(held), "identity: {held}");
        }
        // The dependency is direct, as approved.
        assert!(include_str!("../Cargo.toml").contains("zeroize = \"1.9\""));
    }

    #[test]
    fn status_carries_no_credential() {
        let status = SessionStatus { username: "someone".to_string(), expires_unix: 7 };
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json, serde_json::json!({ "username": "someone", "expires_unix": 7 }));
    }
}
