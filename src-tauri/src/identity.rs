use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;

use super::{
    LocalStorageBackend, StorageError, IDENTITY_LOCK, LOCAL_PRINCIPAL_ID, LOCAL_PRINCIPAL_KIND,
    OTHER_LOCAL_PRINCIPAL_ID, AUTH_BACKOFF_SECS, AUTH_FAILED, AUTH_FAILURE_LIMIT,
    AUTH_FAILURE_WINDOW_SECS, MAX_AUTH_ATTEMPT_FILES, MAX_IDENTITY_RECORD_BYTES, MAX_LOCAL_USERS,
    LOGOUT_INCOMPLETE, MAX_SESSIONS, SESSION_INVALID, SESSION_TTL_SECS,
};

static USER_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Crockford Base32: no I, L, O, or U, so keys are easy to read aloud.
const RECOVERY_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const RESCUE_FAILED: &str = "Account rescue did not succeed. Nothing was changed.";
/// One answer for every failed recovery-key reset: unknown account, no
/// recovery key, wrong or malformed key, or too many attempts.
pub(super) const RECOVERY_FAILED: &str =
    "Recovery did not succeed. Check the account name and recovery key. After several tries, wait a few minutes. Nothing was changed.";
const PASSWORD_REUSED: &str = "Choose a password you have not used for this account. Nothing was changed.";
/// Sign-in accepts the shorter passwords of accounts made before the
/// current policy; new passwords must pass `password_policy`.
const LEGACY_MIN_PASSWORD_LEN: usize = 8;

#[derive(Debug, Clone, serde::Serialize)]
pub struct AccountCreated {
    pub user_id: String,
    pub principal_id: String,
    /// Shown once at creation; only its Argon2id hash is kept.
    pub recovery_key: String,
}

/// The outcome of a Mac-owner account rescue. The recovery key is returned
/// once, here, and never again; only its Argon2id hash is kept.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AccountRescued {
    pub username: String,
    pub recovery_key: String,
    pub sessions_revoked: usize,
    /// False only if the reset happened but its audit line could not be written.
    pub audited: bool,
    /// L1-5: recovered with the recovery phrase, which keeps working (no new
    /// key is made, and `recovery_key` is empty).
    #[serde(default)]
    pub phrase: bool,
}

#[derive(Clone, serde::Serialize)]
pub struct AuthSession {
    pub session_id: String,
    pub user_id: String,
    pub username: String,
    pub principal_id: String,
    pub expires_unix: u64,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct UserRecord {
    pub(super) user_id: String,
    pub(super) username: String,
    pub(super) principal_id: String,
    pub(super) password_hash: String,
    pub(super) created_unix: u64,
    /// Argon2id hash of the recovery key. The key itself is never stored.
    /// Records written before recovery existed have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) recovery_hash: Option<String>,
    #[serde(default)]
    pub(super) recovery_created_unix: u64,
    /// L1-5: the recovery key is the one derived from the recovery phrase.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) recovery_from_phrase: bool,
    /// Raised on every credential reset. A session issued under an older
    /// epoch is refused even if its record was not deleted (e.g. a crash).
    #[serde(default)]
    pub(super) credential_epoch: u64,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct PrincipalRecord {
    pub(super) principal_id: String,
    pub(super) user_id: String,
    pub(super) principal_kind: String,
}

/// A session on disk names only the SHA-256 of its bearer token, in both
/// the file name and the record. The token itself is never written to the
/// vault: it lives in this process and, for resume, in the OS keychain.
/// Never prints the session token (phase 6.1): a `{:?}` or a failed
/// `unwrap` in a log or test output must not carry the credential.
impl std::fmt::Debug for AuthSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AuthSession")
            .field("session_id", &"<redacted>")
            .field("user_id", &self.user_id)
            .field("username", &self.username)
            .field("principal_id", &self.principal_id)
            .field("expires_unix", &self.expires_unix)
            .finish()
    }
}

/// Why an unlocked session check refused (phase 6.2).
struct SessionRefusal {
    cleanup: bool,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct SessionRecord {
    session_hash: String,
    user_id: String,
    principal_id: String,
    created_unix: u64,
    expires_unix: u64,
    /// The user's credential epoch when the session was issued.
    #[serde(default)]
    credential_epoch: u64,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct AuthAttempt {
    failures: u32,
    window_started_unix: u64,
    blocked_until_unix: u64,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct UsernameIndex {
    user_id: String,
}

impl LocalStorageBackend {
    pub(super) fn auth_register(
        &self,
        username: &str,
        password: &str,
    ) -> Result<AccountCreated, StorageError> {
        let username = Self::normalize_username(username)?;
        crate::password_policy::check(password, &username)?;
        // The slow Argon2id work happens before the identity lock is taken.
        let password_hash = Self::hash_password(password)?;
        let (recovery_key, canonical) = Self::new_recovery_key()?;
        let recovery_hash = Self::hash_password(&canonical)?;
        self.with_identity(|backend| {
            backend.register_locked(&username, &password_hash, recovery_key, &recovery_hash)
        })
    }

    pub(super) fn auth_login(
        &self,
        username: &str,
        password: &str,
    ) -> Result<AuthSession, StorageError> {
        let username = match Self::normalize_username(username) {
            Ok(username) => username,
            Err(_) => {
                let _ = Self::verify_password(password, Self::dummy_password_hash());
                self.audit_auth("login_failure", "unknown");
                return Err(StorageError::unauthorized(AUTH_FAILED));
            }
        };

        self.with_identity(|backend| backend.login_locked(&username, password))
    }

    /// Sign-out (phase 6.2). The durable, non-secret revocation marker is
    /// written first and without the identity lock, so once it exists no
    /// restart, retry, or other process can resume this session, even if
    /// the Keychain clear and the record removal both fail or the process
    /// dies mid-way. Then, under the lock, the Keychain entry and the record
    /// go, and the marker with them once both are confirmed.
    pub(super) fn auth_logout(&self, session_token: &str) -> Result<(), StorageError> {
        // Best effort: if even this cannot be written, the steps below still
        // run, and the in-process guard still refuses to resume it. A session
        // whose record is already gone cannot be resumed and needs no marker.
        if self.session_record_may_exist(session_token) {
            let _ = self.auth_mark_revoked(session_token);
        }
        let session_token = session_token.to_string();
        self.with_identity(|backend| backend.logout_locked(&session_token))
    }

    pub(super) fn auth_resume(&self) -> Result<AuthSession, StorageError> {
        self.with_identity(|backend| backend.resume_locked())
    }

    /// The session's principal, checked without the identity lock (phase
    /// 6.2): records are written atomically (temporary file, fsync, rename),
    /// so a read sees a whole record or none, and a check never waits behind
    /// a sign-in or a slow Keychain call. Only an invalid session needs the
    /// lock, to be cleaned up; it is refused either way, even if the lock is
    /// busy.
    pub(super) fn auth_principal(&self, session_token: &str) -> Result<String, StorageError> {
        match self.session_view_unlocked(session_token) {
            Ok(view) => Ok(view.principal_id),
            Err(SessionRefusal { cleanup }) => {
                if cleanup {
                    let session_token = session_token.to_string();
                    let _ = self.with_identity(|backend| backend.session_view(&session_token).map(|_| ()));
                }
                Err(StorageError::unauthorized(SESSION_INVALID))
            }
        }
    }

    /// L1-5: the signed-in account's recovery key becomes the one derived
    /// from the recovery phrase; the previous key stops working.
    pub(super) fn auth_use_phrase_recovery(&self, session_token: &str, canonical: &str) -> Result<(), StorageError> {
        let view = self.session_view_unlocked(session_token).map_err(|_| StorageError::unauthorized(SESSION_INVALID))?;
        let canonical = canonical.to_string();
        self.with_identity(|backend| {
            let mut user = backend.read_user_record(&view.user_id)?;
            user.recovery_hash = Some(Self::hash_password(&canonical)?);
            user.recovery_created_unix = Self::auth_now();
            user.recovery_from_phrase = true;
            let json = serde_json::to_vec_pretty(&user).map_err(|_| StorageError::io("Failed to store account"))?;
            let users = backend.identity_dir("users", false)?;
            backend.write_identity_replace(&users, &format!("{}.json", user.user_id), &json)?;
            backend.write_identity_audit(&format!("recovery_key_from_phrase {}", user.user_id))
        })
    }

    pub(super) fn auth_claim_legacy(
        &self,
        session_token: &str,
        legacy_principal_id: &str,
    ) -> Result<(), StorageError> {
        let session_token = session_token.to_string();
        let legacy_principal_id = legacy_principal_id.to_string();
        self.with_identity(|backend| backend.claim_locked(&session_token, &legacy_principal_id))
    }

    pub(super) fn read_principal_record(
        &self,
        principal_id: &str,
    ) -> Result<PrincipalRecord, StorageError> {
        if !Self::valid_principal_id(principal_id) {
            return Err(StorageError::unauthorized("Principal is not allowed"));
        }

        let records = self.identity_dir("principals", false)?;
        self.read_identity_json(&records, &format!("{principal_id}.json"))
    }

    pub(super) fn read_user_record(&self, user_id: &str) -> Result<UserRecord, StorageError> {
        if !Self::valid_prefixed_id(user_id, "usr_") {
            return Err(StorageError::unauthorized("Principal is not allowed"));
        }

        let records = self.identity_dir("users", false)?;
        self.read_identity_json(&records, &format!("{user_id}.json"))
    }

    #[cfg(test)]
    pub(super) fn install_test_identities(&self) -> Result<(), StorageError> {
        self.with_identity(|backend| {
            backend.install_bound_identity(
                "usr_0000000000000001",
                "local-owner",
                LOCAL_PRINCIPAL_ID,
            )?;
            backend.install_bound_identity(
                "usr_0000000000000002",
                "other-owner",
                OTHER_LOCAL_PRINCIPAL_ID,
            )
        })
    }

    fn with_identity<T>(
        &self,
        body: impl FnOnce(&Self) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let _guard = IDENTITY_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _cross = self.acquire_vault_lock("identity")?;
        body(self)
    }

    fn register_locked(
        &self,
        username: &str,
        password_hash: &str,
        recovery_key: String,
        recovery_hash: &str,
    ) -> Result<AccountCreated, StorageError> {
        if self.identity_ids("users", "usr_")?.len() >= MAX_LOCAL_USERS {
            return Err(StorageError::unsupported("Too many accounts"));
        }

        if self.username_index(username)?.is_some() {
            return Err(StorageError::already_exists("Account is not available"));
        }

        let created_unix = Self::auth_now();

        for _ in 0..8 {
            let user_id = Self::allocate_prefixed_id("usr_", &USER_COUNTER);
            let principal_id = Self::allocate_prefixed_id("pr_", &USER_COUNTER);
            let user = UserRecord {
                user_id: user_id.clone(),
                username: username.to_string(),
                principal_id: principal_id.clone(),
                password_hash: password_hash.to_string(),
                created_unix,
                recovery_hash: Some(recovery_hash.to_string()),
                recovery_from_phrase: false,
                recovery_created_unix: created_unix,
                credential_epoch: 0,
            };
            let principal = PrincipalRecord {
                principal_id: principal_id.clone(),
                user_id: user_id.clone(),
                principal_kind: LOCAL_PRINCIPAL_KIND.to_string(),
            };

            if self.identity_exists("users", &format!("{user_id}.json"))?
                || self.identity_exists("principals", &format!("{principal_id}.json"))?
            {
                continue;
            }

            let principal_json = serde_json::to_vec_pretty(&principal)
                .map_err(|_| StorageError::io("Failed to store account"))?;
            let user_json = serde_json::to_vec_pretty(&user)
                .map_err(|_| StorageError::io("Failed to store account"))?;
            let index_json = serde_json::to_vec_pretty(&UsernameIndex {
                user_id: user_id.clone(),
            })
            .map_err(|_| StorageError::io("Failed to store account"))?;

            let principals = self.identity_dir("principals", true)?;
            let users = self.identity_dir("users", true)?;
            let names = self.identity_dir("usernames", true)?;

            if self
                .write_identity_new(&principals, &format!("{principal_id}.json"), &principal_json)
                .is_err()
            {
                continue;
            }

            if self
                .write_identity_new(&users, &format!("{user_id}.json"), &user_json)
                .is_err()
            {
                let _ = self.remove_identity_file(&principals, &format!("{principal_id}.json"));
                continue;
            }

            let name_file = format!("{}.json", Self::content_hash(username.as_bytes()));

            if self
                .write_identity_new(&names, &name_file, &index_json)
                .is_err()
            {
                let _ = self.remove_identity_file(&users, &format!("{user_id}.json"));
                let _ = self.remove_identity_file(&principals, &format!("{principal_id}.json"));
                return Err(StorageError::already_exists("Account is not available"));
            }

            self.audit_auth("account_created", &user_id);
            return Ok(AccountCreated {
                user_id,
                principal_id,
                recovery_key: recovery_key.clone(),
            });
        }

        Err(StorageError::io("Could not allocate an account"))
    }

    fn login_locked(&self, username: &str, password: &str) -> Result<AuthSession, StorageError> {
        let now = Self::auth_now();
        let user = match self.user_by_username(username) {
            Ok(user) => user,
            Err(err) if err.code == "not_found" => {
                // No account: nothing to protect, so nothing is recorded. A
                // made-up name can never take a slot in the attempt store.
                let _ = Self::verify_password(password, Self::dummy_password_hash());
                self.audit_auth("login_failure", "unknown");
                return Err(StorageError::unauthorized(AUTH_FAILED));
            }
            Err(err) => return Err(err),
        };

        // The attempt store must be usable before a password is checked. If
        // it is not (unreadable record, missing or full store) sign-in is
        // refused, never run without a limit.
        let mut attempt = match self.prepare_attempt(username, now) {
            Ok(attempt) => attempt,
            Err(_) => {
                let _ = Self::verify_password(password, Self::dummy_password_hash());
                self.audit_auth("login_failure", &user.user_id);
                return Err(StorageError::unauthorized(AUTH_FAILED));
            }
        };

        if now.saturating_sub(attempt.window_started_unix) > AUTH_FAILURE_WINDOW_SECS {
            attempt.failures = 0;
            attempt.window_started_unix = now;
            attempt.blocked_until_unix = 0;
        }

        let blocked = attempt.blocked_until_unix > now;
        let matched = Self::verify_password(password, &user.password_hash) && Self::acceptable_login_password(password);

        if blocked || !matched {
            if !blocked {
                attempt.failures = attempt.failures.saturating_add(1);

                if attempt.failures == 1 {
                    attempt.window_started_unix = now;
                }

                if attempt.failures >= AUTH_FAILURE_LIMIT {
                    attempt.blocked_until_unix = now.saturating_add(AUTH_BACKOFF_SECS);
                }

                let _ = self.write_attempt(username, &attempt);
            }

            self.audit_auth("login_failure", &user.user_id);
            return Err(StorageError::unauthorized(AUTH_FAILED));
        }

        // A clean record is the same as no record: remove it.
        let _ = self.clear_attempt(username);
        let session = self.issue_session(&user, now)?;
        self.audit_auth("login_success", &user.user_id);
        Ok(session)
    }

    /// Rescue an account whose password is lost. The person at the Mac
    /// proves they are its owner (Touch ID or the Mac login password, via
    /// macOS); ARXSHIP never sees that credential. The account is chosen
    /// by name and resolved here; no id from the caller is trusted.
    ///
    /// Only the account's credentials change: user id, principal id, and
    /// everything they own (forks, agents, workspaces, history) and all
    /// Drive data stay exactly as they are.
    pub(super) fn auth_rescue_account(
        &self,
        username: &str,
        new_password: &str,
        owner: &dyn crate::owner_auth::OwnerVerifier,
    ) -> Result<AccountRescued, StorageError> {
        let Ok(username) = Self::normalize_username(username) else {
            self.audit_auth("account_rescue_failure", "unknown");
            return Err(StorageError::unauthorized(RESCUE_FAILED));
        };

        // The policy depends only on what was typed, never on the account.
        crate::password_policy::check(new_password, &username)?;

        let (user_id, principal_id) = self.with_identity(|backend| backend.rescue_target(&username))?;

        // Refuse before asking macOS if the rescue could not be audited.
        self.drive_audit_available()?;

        if let Err(err) = owner.verify_owner(&format!(
            "reset the password for the ARXSHIP account \u{201c}{username}\u{201d}"
        )) {
            self.audit_auth("account_rescue_denied", &user_id);
            return Err(err);
        }

        self.with_identity(|backend| backend.rescue_locked(&username, &user_id, &principal_id, new_password))
    }

    /// The account to rescue, with its principal binding checked. Every
    /// problem is the same generic failure.
    fn rescue_target(&self, username: &str) -> Result<(String, String), StorageError> {
        let failed = |backend: &Self| {
            backend.audit_auth("account_rescue_failure", "unknown");
            StorageError::unauthorized(RESCUE_FAILED)
        };
        let Ok(user) = self.user_by_username(username) else {
            return Err(failed(self));
        };
        let Ok(principal) = self.read_principal_record(&user.principal_id) else {
            return Err(failed(self));
        };

        if principal.user_id != user.user_id
            || principal.principal_id != user.principal_id
            || principal.principal_kind != LOCAL_PRINCIPAL_KIND
            || user.username != username
        {
            return Err(failed(self));
        }

        Ok((user.user_id, user.principal_id))
    }

    fn rescue_locked(
        &self,
        username: &str,
        user_id: &str,
        principal_id: &str,
        new_password: &str,
    ) -> Result<AccountRescued, StorageError> {
        // Re-read under the lock: the account must still be the one verified.
        let user = self
            .user_by_username(username)
            .map_err(|_| StorageError::unauthorized(RESCUE_FAILED))?;

        if user.user_id != user_id || user.principal_id != principal_id {
            return Err(StorageError::unauthorized(RESCUE_FAILED));
        }

        // Checked only after the owner is verified, so it is never a way to
        // test guesses at the current password.
        if Self::verify_password(new_password, &user.password_hash) {
            return Err(StorageError::new("password_reused", PASSWORD_REUSED));
        }

        self.reset_credentials_locked(user, username, new_password, "account_rescued", None)
    }

    /// Reset a lost password with the account's recovery key. The key is
    /// checked against its Argon2id hash under a per-account attempt limit
    /// that lives in the vault (reopening ARXSHIP does not reset it). Every
    /// failure is the same generic answer, whether or not the account exists
    /// or has a key. A success uses the key up: a new one is issued.
    pub(super) fn auth_recover_with_key(
        &self,
        username: &str,
        recovery_key: &str,
        new_password: &str,
    ) -> Result<AccountRescued, StorageError> {
        let Ok(username) = Self::normalize_username(username) else {
            let _ = Self::verify_password(recovery_key, Self::dummy_password_hash());
            self.audit_auth("account_recovery_failure", "unknown");
            return Err(StorageError::unauthorized(RECOVERY_FAILED));
        };

        // The policy depends only on what was typed, never on the account.
        crate::password_policy::check(new_password, &username)?;

        // A reset that could not be audited is refused before the key is tried.
        self.drive_audit_available()?;

        self.with_identity(|backend| backend.recover_locked(&username, recovery_key, new_password))
    }

    fn recover_locked(
        &self,
        username: &str,
        recovery_key: &str,
        new_password: &str,
    ) -> Result<AccountRescued, StorageError> {
        let now = Self::auth_now();
        // Exactly one Argon2id verification on every path below.
        let refuse = |backend: &Self, actor: &str| {
            backend.audit_auth("account_recovery_failure", actor);
            StorageError::unauthorized(RECOVERY_FAILED)
        };

        let user = match self.user_by_username(username) {
            Ok(user) => user,
            Err(_) => {
                // No account: nothing to protect, so nothing is recorded. A
                // made-up name never takes a slot in the attempt store.
                let _ = Self::verify_password(recovery_key, Self::dummy_password_hash());
                return Err(refuse(self, "unknown"));
            }
        };

        let bound = self.read_principal_record(&user.principal_id).is_ok_and(|principal| {
            principal.user_id == user.user_id
                && principal.principal_id == user.principal_id
                && principal.principal_kind == LOCAL_PRINCIPAL_KIND
                && user.username == username
        });

        // The attempt store must be usable before a key is checked. If it is
        // not, recovery is refused, never run without a limit.
        let attempt = if bound { self.prepare_recovery_attempt(&user.user_id, now).ok() } else { None };
        let Some(mut attempt) = attempt else {
            let _ = Self::verify_password(recovery_key, Self::dummy_password_hash());
            return Err(refuse(self, &user.user_id));
        };

        if now.saturating_sub(attempt.window_started_unix) > AUTH_FAILURE_WINDOW_SECS {
            attempt.failures = 0;
            attempt.window_started_unix = now;
            attempt.blocked_until_unix = 0;
        }

        let blocked = attempt.blocked_until_unix > now;
        let matched = match (Self::canonical_recovery_key(recovery_key), user.recovery_hash.as_deref()) {
            (Some(canonical), Some(hash)) => Self::verify_password(&canonical, hash),
            _ => {
                let _ = Self::verify_password(recovery_key, Self::dummy_password_hash());
                false
            }
        };

        if blocked || !matched {
            if !blocked {
                attempt.failures = attempt.failures.saturating_add(1);

                if attempt.failures == 1 {
                    attempt.window_started_unix = now;
                }

                if attempt.failures >= AUTH_FAILURE_LIMIT {
                    attempt.blocked_until_unix = now.saturating_add(AUTH_BACKOFF_SECS);
                }

                let _ = self.write_recovery_attempt(&user.user_id, &attempt);
            }

            return Err(refuse(self, &user.user_id));
        }

        // The key is proven. Reuse is checked only now, so this is never a
        // way to test guesses at the current password. Nothing changes and
        // the key stays valid.
        if Self::verify_password(new_password, &user.password_hash) {
            return Err(StorageError::new("password_reused", PASSWORD_REUSED));
        }

        // Recovered with the phrase's key: it stays this account's key.
        let keep = if user.recovery_from_phrase { Self::canonical_recovery_key(recovery_key) } else { None };
        self.reset_credentials_locked(user, username, new_password, "account_recovered", keep)
    }

    /// The shared end of a rescue and a recovery: new password, new recovery
    /// key (the old one stops working), credential epoch + 1, sessions
    /// revoked, lockouts lifted, one flushed audit line without secrets.
    fn reset_credentials_locked(
        &self,
        mut user: UserRecord,
        username: &str,
        new_password: &str,
        event: &str,
        keep_phrase_key: Option<String>,
    ) -> Result<AccountRescued, StorageError> {
        let user_id = user.user_id.clone();
        let phrase = keep_phrase_key.is_some();
        let (recovery_key, canonical) = match keep_phrase_key {
            Some(canonical) => (String::new(), canonical),
            None => Self::new_recovery_key()?,
        };
        user.recovery_from_phrase = phrase;
        user.password_hash = Self::hash_password(new_password)?;
        user.recovery_hash = Some(Self::hash_password(&canonical)?);
        user.recovery_created_unix = Self::auth_now();
        user.credential_epoch = user.credential_epoch.saturating_add(1);

        // One atomic write: from here the old password, every older session
        // (by epoch), and any previous recovery key no longer work.
        let json = serde_json::to_vec_pretty(&user).map_err(|_| StorageError::io("Failed to store account"))?;
        let users = self.identity_dir("users", false)?;
        self.write_identity_replace(&users, &format!("{user_id}.json"), &json)?;

        // Cleanup that is safe to repeat: session files, this vault's
        // Keychain entry if it holds this account's session, and the lockouts.
        let revoked = self.revoke_user_sessions(&user_id);
        self.clear_keychain_session_of(&user_id, &revoked);
        let _ = self.clear_attempt(username);
        let _ = self.clear_recovery_attempt(&user_id);

        let audited = self
            .write_identity_audit(&format!("{event} {user_id} sessions_revoked={}", revoked.len()))
            .is_ok();

        Ok(AccountRescued {
            username: username.to_string(),
            recovery_key,
            sessions_revoked: revoked.len(),
            audited,
            phrase,
        })
    }

    /// Delete every session record of `user_id`. Returns the removed keys.
    fn revoke_user_sessions(&self, user_id: &str) -> Vec<String> {
        let Ok(records) = self.identity_dir("sessions", false) else {
            return Vec::new();
        };
        let mut revoked = Vec::new();

        for key in self.session_keys().unwrap_or_default() {
            let file = format!("{key}.json");

            if let Ok(record) = self.read_identity_json::<SessionRecord>(&records, &file) {
                if record.user_id == user_id && self.remove_identity_file(&records, &file).is_ok() {
                    revoked.push(key);
                }
            }
        }

        revoked
    }

    /// Clear this vault's Keychain entry when it holds one of the revoked
    /// sessions (or a session with no record). Another account's entry stays.
    fn clear_keychain_session_of(&self, _user_id: &str, revoked: &[String]) {
        let account = self.keychain_account();

        let Some(token) = session_secret::load(&account) else {
            return;
        };

        let key = Self::session_key(&token);
        let dangling = self
            .identity_dir("sessions", false)
            .map(|records| !records.join(format!("{key}.json")).exists())
            .unwrap_or(true);

        if revoked.contains(&key) || dangling {
            session_secret::clear(&account);
        }
    }

    /// Sign-out (phase 6.1): the Keychain entry goes first, so once it is
    /// gone no restart can resume this session, whatever fails next. The
    /// record is then removed (revoking the session everywhere it is read).
    /// Both are attempted; if either is not confirmed the sign-out is
    /// reported incomplete rather than done.
    fn logout_locked(&self, session_token: &str) -> Result<(), StorageError> {
        let record = self.read_session(session_token)?;
        let forgotten = self.auth_forget_keychain(session_token);
        let removed = self.remove_session_file(session_token);
        if removed.is_ok() && forgotten {
            // Nothing can resume it now; the marker has done its job, once
            // the removal is on disk (else the next sweep finishes it).
            if self.sessions_durable() {
                let _ = self.remove_revocation_marker(&Self::session_key(session_token));
            }
            self.audit_auth("logout", &record.user_id);
            self.sweep_revocations_locked();
            Ok(())
        } else {
            Err(StorageError::io(LOGOUT_INCOMPLETE))
        }
    }

    /// Clear this vault's Keychain entry if it holds `session_token`. True
    /// when, read back, it no longer does (another session's entry stays).
    /// Needs no identity lock: it touches only the Keychain.
    pub(super) fn auth_forget_keychain(&self, session_token: &str) -> bool {
        let account = self.keychain_account();
        match session_secret::load(&account) {
            Some(active) if active.as_str() == session_token => {
                session_secret::clear(&account);
                session_secret::load(&account).as_deref().map(String::as_str) != Some(session_token)
            }
            _ => true,
        }
    }

    fn resume_locked(&self) -> Result<AuthSession, StorageError> {
        self.remove_legacy_session_artifacts();
        // Finish any sign-out that did not complete (crash or I/O failure).
        self.sweep_revocations_locked();

        let token = match self.read_active_session() {
            Ok(token) => token,
            Err(err) => {
                let _ = self.clear_active_session_if("");
                return Err(err);
            }
        };

        match self.session_view(&token) {
            Ok(session) => Ok(session),
            Err(err) => {
                let _ = self.clear_active_session_if(&token);
                Err(err)
            }
        }
    }

    fn claim_locked(&self, session_token: &str, legacy_principal_id: &str) -> Result<(), StorageError> {
        if legacy_principal_id != LOCAL_PRINCIPAL_ID && legacy_principal_id != OTHER_LOCAL_PRINCIPAL_ID
        {
            return Err(StorageError::unauthorized("Legacy principal is not available"));
        }

        let principal_id = self.session_principal_locked(session_token)?;
        let actor = self.read_principal_record(&principal_id)?;
        let path = self.identity_file("principals", &format!("{legacy_principal_id}.json"))?;

        if path.exists() {
            return Err(StorageError::unauthorized("Legacy principal is not available"));
        }

        let record = PrincipalRecord {
            principal_id: legacy_principal_id.to_string(),
            user_id: actor.user_id.clone(),
            principal_kind: LOCAL_PRINCIPAL_KIND.to_string(),
        };
        let json = serde_json::to_vec_pretty(&record)
            .map_err(|_| StorageError::io("Failed to store account"))?;
        let principals = self.identity_dir("principals", true)?;
        self.write_identity_new(&principals, &format!("{legacy_principal_id}.json"), &json)?;
        self.audit_auth("legacy_claimed", &actor.user_id);
        Ok(())
    }

    fn session_principal_locked(&self, session_token: &str) -> Result<String, StorageError> {
        Ok(self.session_view(session_token)?.principal_id)
    }

    fn session_view(&self, session_token: &str) -> Result<AuthSession, StorageError> {
        let record = self.read_session(session_token)?;

        // Signed out, though cleanup did not finish: never usable again.
        if self.is_revoked(&record.session_hash) {
            let forgotten = self.auth_forget_keychain(session_token);
            if self.remove_session_file(session_token).is_ok() && forgotten {
                let _ = self.remove_revocation_marker(&record.session_hash);
            }
            return Err(StorageError::unauthorized(SESSION_INVALID));
        }

        if record.expires_unix <= Self::auth_now() {
            let _ = self.remove_session_file(session_token);
            self.audit_auth("session_expired", &record.user_id);
            return Err(StorageError::unauthorized(SESSION_INVALID));
        }

        let principal = self.read_principal_record(&record.principal_id)?;
        let user = self.read_user_record(&record.user_id)?;

        if principal.user_id != record.user_id
            || user.user_id != record.user_id
            || user.username.is_empty()
        {
            return Err(StorageError::unauthorized(SESSION_INVALID));
        }

        // Issued before the last credential reset: no longer valid.
        if record.credential_epoch != user.credential_epoch {
            let _ = self.remove_session_file(session_token);
            return Err(StorageError::unauthorized(SESSION_INVALID));
        }

        Ok(AuthSession {
            session_id: session_token.to_string(),
            user_id: record.user_id,
            username: user.username,
            principal_id: record.principal_id,
            expires_unix: record.expires_unix,
        })
    }

    fn issue_session(&self, user: &UserRecord, now: u64) -> Result<AuthSession, StorageError> {
        self.sweep_revocations_locked();
        self.purge_expired_sessions(now)?;
        let sessions = self.identity_dir("sessions", true)?;

        if self.session_keys()?.len() >= MAX_SESSIONS {
            return Err(StorageError::unsupported("Too many sessions"));
        }

        let expires_unix = now.saturating_add(SESSION_TTL_SECS);

        for _ in 0..4 {
            // A rejected candidate is wiped when the loop moves on.
            let mut session_id = Self::random_session_id()?;

            if !Self::valid_session_id(&session_id) || session_id.contains(&user.user_id) {
                continue;
            }

            let key = Self::session_key(&session_id);
            let record = SessionRecord {
                session_hash: key.clone(),
                user_id: user.user_id.clone(),
                principal_id: user.principal_id.clone(),
                created_unix: now,
                expires_unix,
                credential_epoch: user.credential_epoch,
            };
            let json = serde_json::to_vec_pretty(&record)
                .map_err(|_| StorageError::io("Failed to store session"))?;

            if self
                .write_identity_new(&sessions, &format!("{key}.json"), &json)
                .is_err()
            {
                continue;
            }

            self.write_active_session(&session_id)?;
            return Ok(AuthSession {
                // The buffer moves to the caller (which keeps it zeroizing);
                // no copy is left behind.
                session_id: std::mem::take(&mut *session_id),
                user_id: user.user_id.clone(),
                username: user.username.clone(),
                principal_id: user.principal_id.clone(),
                expires_unix,
            });
        }

        Err(StorageError::io("Failed to store session"))
    }

    fn purge_expired_sessions(&self, now: u64) -> Result<(), StorageError> {
        self.remove_legacy_session_artifacts();

        let Ok(records) = self.identity_dir("sessions", false) else {
            return Ok(());
        };

        for key in self.session_keys().unwrap_or_default() {
            let expired = match self.read_identity_json::<SessionRecord>(&records, &format!("{key}.json")) {
                Ok(record) => record.session_hash != key || record.expires_unix <= now,
                // A record that does not parse can never authenticate.
                Err(_) => true,
            };

            if expired {
                let _ = self.remove_identity_file(&records, &format!("{key}.json"));
            }
        }

        Ok(())
    }

    /// Session records are named by a 64-hex token hash.
    fn session_keys(&self) -> Result<Vec<String>, StorageError> {
        Ok(self
            .identity_ids("sessions", "")?
            .into_iter()
            .filter(|id| id.len() == 64 && id.chars().all(|c| c.is_ascii_hexdigit()))
            .collect())
    }

    /// Earlier builds stored the bearer token as a file name and in
    /// `active-session`. Those artifacts are removed, never honored.
    fn remove_legacy_session_artifacts(&self) {
        let Ok(home) = self.identity_home(false) else {
            return;
        };

        let _ = self.remove_identity_file(&home, "active-session");

        if let Ok(records) = self.identity_dir("sessions", false) {
            for legacy in self.identity_ids("sessions", "ses_").unwrap_or_default() {
                let _ = self.remove_identity_file(&records, &format!("{legacy}.json"));
            }
        }
    }

    fn session_key(session_token: &str) -> String {
        Self::content_hash(session_token.as_bytes())
    }

    /// The keychain account for this vault. A copied vault gets another one.
    fn keychain_account(&self) -> String {
        let root = fs::canonicalize(&self.vault_root).unwrap_or_else(|_| self.vault_root.clone());
        format!("vault-{}", Self::content_hash(root.to_string_lossy().as_bytes()))
    }

    /// After a restore (backup.rs): forget this vault's Keychain session, so
    /// the restored vault needs a fresh sign-in.
    pub(super) fn clear_vault_keychain(&self) {
        session_secret::clear(&self.keychain_account());
    }

    #[cfg(test)]
    pub(super) fn vault_keychain_holds_a_session(&self) -> bool {
        session_secret::load(&self.keychain_account()).is_some()
    }

    fn user_by_username(&self, username: &str) -> Result<UserRecord, StorageError> {
        let Some(user_id) = self.username_index(username)? else {
            return Err(StorageError::not_found("Account does not exist"));
        };

        self.read_user_record(&user_id)
    }

    fn username_index(&self, username: &str) -> Result<Option<String>, StorageError> {
        let names = match self.identity_dir("usernames", false) {
            Ok(names) => names,
            Err(err) if err.code == "not_found" => return Ok(None),
            Err(err) => return Err(err),
        };
        let file_name = format!("{}.json", Self::content_hash(username.as_bytes()));
        let path = names.join(&file_name);

        if !path.exists() {
            return Ok(None);
        }

        let index: UsernameIndex = self.read_identity_json(&names, &file_name)?;
        Ok(Some(index.user_id))
    }

    fn attempt_file(username: &str) -> String {
        format!("{}.json", Self::content_hash(username.as_bytes()))
    }

    fn read_attempt(&self, username: &str) -> Result<AuthAttempt, StorageError> {
        let attempts = self.identity_dir("attempts", false)?;
        self.read_identity_json(&attempts, &Self::attempt_file(username))
    }

    /// The account's current attempt record, after pruning the store.
    /// Errors (fail closed) when the store or this record is unusable.
    fn prepare_attempt(&self, username: &str, now: u64) -> Result<AuthAttempt, StorageError> {
        let attempts = self.identity_dir("attempts", true)?;
        self.prune_attempts(&attempts, now);

        let own = match self.read_attempt(username) {
            Ok(attempt) => Some(attempt),
            Err(err) if err.code == "not_found" => None,
            // A record that cannot be read could hide a lockout.
            Err(err) => return Err(err),
        };

        if own.is_none() && self.identity_ids("attempts", "")?.len() >= MAX_AUTH_ATTEMPT_FILES {
            return Err(StorageError::unsupported("Sign-in is unavailable"));
        }

        Ok(own.unwrap_or(AuthAttempt {
            failures: 0,
            window_started_unix: now,
            blocked_until_unix: 0,
        }))
    }

    /// Remove records that carry no state: those not belonging to an
    /// existing account (left by earlier builds) and those whose window
    /// has passed with no active lockout. Unreadable records are kept.
    fn prune_attempts(&self, attempts: &Path, now: u64) {
        let names = self.identity_dir("usernames", false).ok();

        for id in self.identity_ids("attempts", "").unwrap_or_default() {
            let file = format!("{id}.json");
            let is_account = names.as_ref().is_some_and(|names| names.join(&file).exists());

            let stale = if !is_account {
                true
            } else {
                match self.read_identity_json::<AuthAttempt>(attempts, &file) {
                    Ok(attempt) => {
                        now.saturating_sub(attempt.window_started_unix) > AUTH_FAILURE_WINDOW_SECS
                            && attempt.blocked_until_unix <= now
                    }
                    Err(_) => false,
                }
            };

            if stale {
                let _ = self.remove_identity_file(attempts, &file);
            }
        }
    }

    fn write_attempt(&self, username: &str, attempt: &AuthAttempt) -> Result<(), StorageError> {
        let attempts = self.identity_dir("attempts", true)?;
        let json = serde_json::to_vec(&attempt).map_err(|_| StorageError::io("Failed to store account"))?;
        self.write_identity_replace(&attempts, &Self::attempt_file(username), &json)
    }

    fn clear_attempt(&self, username: &str) -> Result<(), StorageError> {
        let attempts = self.identity_dir("attempts", false)?;
        self.remove_identity_file(&attempts, &Self::attempt_file(username))
    }

    /// Recovery-key attempts are kept apart from sign-in attempts, one record
    /// per existing account (named by its user id), so the store is bounded
    /// by the number of accounts.
    fn prepare_recovery_attempt(&self, user_id: &str, now: u64) -> Result<AuthAttempt, StorageError> {
        if !Self::valid_prefixed_id(user_id, "usr_") {
            return Err(StorageError::unauthorized(RECOVERY_FAILED));
        }

        let attempts = self.identity_dir("recovery-attempts", true)?;
        let users = self.identity_dir("users", false).ok();

        // Drop records of accounts that no longer exist and spent windows.
        for id in self.identity_ids("recovery-attempts", "").unwrap_or_default() {
            let file = format!("{id}.json");
            let is_account = users.as_ref().is_some_and(|users| users.join(&file).exists());
            let stale = !is_account
                || match self.read_identity_json::<AuthAttempt>(&attempts, &file) {
                    Ok(attempt) => {
                        now.saturating_sub(attempt.window_started_unix) > AUTH_FAILURE_WINDOW_SECS
                            && attempt.blocked_until_unix <= now
                    }
                    Err(_) => false,
                };

            if stale {
                let _ = self.remove_identity_file(&attempts, &file);
            }
        }

        match self.read_identity_json::<AuthAttempt>(&attempts, &format!("{user_id}.json")) {
            Ok(attempt) => Ok(attempt),
            Err(err) if err.code == "not_found" => {
                if self.identity_ids("recovery-attempts", "")?.len() >= MAX_AUTH_ATTEMPT_FILES {
                    return Err(StorageError::unsupported("Recovery is unavailable"));
                }
                Ok(AuthAttempt {
                    failures: 0,
                    window_started_unix: now,
                    blocked_until_unix: 0,
                })
            }
            // A record that cannot be read could hide a lockout.
            Err(err) => Err(err),
        }
    }

    fn write_recovery_attempt(&self, user_id: &str, attempt: &AuthAttempt) -> Result<(), StorageError> {
        let attempts = self.identity_dir("recovery-attempts", true)?;
        let json = serde_json::to_vec(&attempt).map_err(|_| StorageError::io("Failed to store account"))?;
        self.write_identity_replace(&attempts, &format!("{user_id}.json"), &json)
    }

    fn clear_recovery_attempt(&self, user_id: &str) -> Result<(), StorageError> {
        let attempts = self.identity_dir("recovery-attempts", false)?;
        self.remove_identity_file(&attempts, &format!("{user_id}.json"))
    }

    /// `session_view` without writes or the identity lock. Any reason to
    /// refuse is a refusal; `cleanup` says whether the locked path should
    /// remove something (expired, reset, or revoked session).
    fn session_view_unlocked(&self, session_token: &str) -> Result<AuthSession, SessionRefusal> {
        let refuse = |cleanup| Err(SessionRefusal { cleanup });
        // A record that cannot be read (removed mid-read, I/O) is a refusal.
        let Ok(record) = self.read_session(session_token) else {
            return refuse(false);
        };
        if self.is_revoked(&record.session_hash) || record.expires_unix <= Self::auth_now() {
            return refuse(true);
        }
        let (Ok(principal), Ok(user)) = (
            self.read_principal_record(&record.principal_id),
            self.read_user_record(&record.user_id),
        ) else {
            return refuse(false);
        };
        if principal.user_id != record.user_id || user.user_id != record.user_id || user.username.is_empty() {
            return refuse(false);
        }
        if record.credential_epoch != user.credential_epoch {
            return refuse(true);
        }
        Ok(AuthSession {
            session_id: session_token.to_string(),
            user_id: record.user_id,
            username: user.username,
            principal_id: record.principal_id,
            expires_unix: record.expires_unix,
        })
    }

    /// Whether `session_hash` was signed out. Fails closed: anything but a
    /// clear "no marker" (missing folder or file) counts as revoked.
    fn is_revoked(&self, session_hash: &str) -> bool {
        if session_hash.len() != 64 || !session_hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return true;
        }
        let directory = match self.identity_dir("revocations", false) {
            Ok(directory) => directory,
            Err(err) if err.code == "not_found" => return false,
            Err(_) => return true,
        };
        match fs::symlink_metadata(directory.join(format!("{session_hash}.json"))) {
            Ok(_) => true,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => true,
        }
    }

    /// Write the revocation marker for this session (no identity lock):
    /// non-secret (the session's SHA-256, as its record is named), durable
    /// (unique temporary file, fsync, rename, folder fsync). True once it is
    /// known to be durable (phase 6.3: a failed folder fsync is reported, and
    /// the marker it may have left stays); idempotent.
    pub(super) fn auth_mark_revoked(&self, session_token: &str) -> bool {
        if !Self::valid_session_id(session_token) {
            return false;
        }
        let key = Self::session_key(session_token);
        let Ok(directory) = self.identity_dir("revocations", true) else {
            return false;
        };
        let target = directory.join(format!("{key}.json"));
        if target.exists() {
            return true;
        }
        let Ok(random) = Self::random_bytes::<8>() else {
            return false;
        };
        let temporary = directory.join(format!(".{key}.{}.tmp", Self::encode_hex(&random)));
        let body = serde_json::json!({ "session_hash": key, "revoked_unix": Self::auth_now() }).to_string();
        let written = (|| -> std::io::Result<()> {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            options.mode(0o600);
            let mut file = options.open(&temporary)?;
            file.write_all(body.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &target)?;
            if self.sync_dir(&directory) {
                Ok(())
            } else {
                Err(std::io::Error::other("folder not synced"))
            }
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written.is_ok()
    }

    /// Flush a folder's entries (creations, renames, removals) to disk.
    fn sync_dir(&self, directory: &Path) -> bool {
        #[cfg(test)]
        if failing_dir_syncs().lock().unwrap().iter().any(|failing| directory.starts_with(failing)) {
            return false;
        }
        fs::File::open(directory).and_then(|folder| folder.sync_all()).is_ok()
    }

    /// Whether removals from the sessions folder are known durable (phase
    /// 6.3). Until then a revocation marker stays: after a power loss the
    /// record could reappear, and the backend would accept it again.
    fn sessions_durable(&self) -> bool {
        match self.identity_dir("sessions", false) {
            Ok(records) => self.sync_dir(&records),
            Err(err) => err.code == "not_found",
        }
    }

    /// False only when the record is known to be gone (fails toward true).
    fn session_record_may_exist(&self, session_token: &str) -> bool {
        if !Self::valid_session_id(session_token) {
            return false;
        }
        let directory = match self.identity_dir("sessions", false) {
            Ok(directory) => directory,
            Err(err) if err.code == "not_found" => return false,
            Err(_) => return true,
        };
        match fs::symlink_metadata(directory.join(format!("{}.json", Self::session_key(session_token)))) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
            _ => true,
        }
    }

    fn remove_revocation_marker(&self, session_hash: &str) -> Result<(), StorageError> {
        let directory = match self.identity_dir("revocations", false) {
            Ok(directory) => directory,
            Err(err) if err.code == "not_found" => return Ok(()),
            Err(err) => return Err(err),
        };
        self.remove_identity_file(&directory, &format!("{session_hash}.json"))
    }

    /// Finish sign-outs that did not complete, using only the markers (no
    /// secret is needed): remove a surviving record, clear a Keychain entry
    /// that holds the same session, then the marker. Under the lock.
    fn sweep_revocations_locked(&self) {
        let Ok(keys) = self.identity_ids("revocations", "") else {
            return;
        };
        let account = self.keychain_account();
        for key in keys.into_iter().filter(|key| key.len() == 64 && key.chars().all(|c| c.is_ascii_hexdigit())) {
            let record_gone = match self.identity_dir("sessions", false) {
                Ok(records) => self.remove_identity_file(&records, &format!("{key}.json")).is_ok(),
                Err(err) => err.code == "not_found",
            };
            let keychain_clear = match session_secret::load(&account) {
                Some(active) if Self::session_key(&active) == key => {
                    session_secret::clear(&account);
                    session_secret::load(&account).is_none_or(|active| Self::session_key(&active) != key)
                }
                _ => true,
            };
            if record_gone && keychain_clear && self.sessions_durable() {
                let _ = self.remove_revocation_marker(&key);
            }
        }
    }

    fn read_session(&self, session_token: &str) -> Result<SessionRecord, StorageError> {
        if !Self::valid_session_id(session_token) {
            return Err(StorageError::unauthorized(SESSION_INVALID));
        }

        let records = match self.identity_dir("sessions", false) {
            Ok(records) => records,
            Err(err) if err.code == "not_found" => {
                return Err(StorageError::unauthorized(SESSION_INVALID))
            }
            Err(err) => return Err(err),
        };
        let key = Self::session_key(session_token);
        let record: SessionRecord = match self.read_identity_json(&records, &format!("{key}.json")) {
            Ok(record) => record,
            Err(err) if err.code == "not_found" || err.code == "invalid_path" => {
                return Err(StorageError::unauthorized(SESSION_INVALID))
            }
            Err(err) => return Err(err),
        };

        if record.session_hash != key
            || !Self::valid_prefixed_id(&record.user_id, "usr_")
            || !Self::valid_principal_id(&record.principal_id)
        {
            return Err(StorageError::unauthorized(SESSION_INVALID));
        }

        Ok(record)
    }

    fn read_active_session(&self) -> Result<zeroize::Zeroizing<String>, StorageError> {
        let token = session_secret::load(&self.keychain_account())
            .ok_or_else(|| StorageError::unauthorized(SESSION_INVALID))?;

        if !Self::valid_session_id(&token) {
            return Err(StorageError::unauthorized(SESSION_INVALID));
        }

        Ok(token)
    }

    /// Best effort: without a keychain the session still works for this run
    /// and the next launch asks to sign in again.
    fn write_active_session(&self, session_token: &str) -> Result<(), StorageError> {
        let _ = session_secret::store(&self.keychain_account(), session_token);
        Ok(())
    }

    fn clear_active_session_if(&self, session_token: &str) -> Result<(), StorageError> {
        let account = self.keychain_account();

        if !session_token.is_empty() {
            match session_secret::load(&account) {
                Some(active) if active.as_str() == session_token => {}
                Some(_) => return Ok(()),
                None => return Ok(()),
            }
        }

        session_secret::clear(&account);
        Ok(())
    }

    fn remove_session_file(&self, session_token: &str) -> Result<(), StorageError> {
        if !Self::valid_session_id(session_token) {
            return Err(StorageError::unauthorized(SESSION_INVALID));
        }

        let records = self.identity_dir("sessions", false)?;
        self.remove_identity_file(&records, &format!("{}.json", Self::session_key(session_token)))
    }

    /// Test-only view of this vault's (in-memory) Keychain entry.
    #[cfg(test)]
    pub(crate) fn keychain_token_for_test(&self) -> Option<String> {
        session_secret::load(&self.keychain_account()).map(|token| token.to_string())
    }

    /// Test-only steps of a sign-out, to stop "the process" after each one.
    #[cfg(test)]
    pub(crate) fn mark_revoked_for_test(&self, session_token: &str) -> bool {
        self.auth_mark_revoked(session_token)
    }

    #[cfg(test)]
    pub(crate) fn remove_session_record_for_test(&self, session_token: &str) -> bool {
        self.remove_session_file(session_token).is_ok()
    }

    /// Test-only: make the next Keychain writes slow (a sign-in then holds
    /// the identity lock that long) and report when one has started.
    #[cfg(test)]
    pub(crate) fn slow_keychain_store_for_test(&self, milliseconds: u64) {
        session_secret::slow_store(&self.keychain_account(), milliseconds);
    }

    #[cfg(test)]
    pub(crate) fn keychain_store_started_for_test(&self) -> bool {
        session_secret::store_started(&self.keychain_account())
    }

    /// Test-only: make folder fsyncs inside this vault's identity store fail
    /// (an I/O error or a disk that cannot confirm durability).
    #[cfg(test)]
    pub(crate) fn fail_dir_sync_for_test(&self, failing: bool) {
        let home = self.identity_home(true).expect("identity home");
        let mut set = failing_dir_syncs().lock().unwrap();
        if failing {
            set.insert(home);
        } else {
            set.remove(&home);
        }
    }

    /// Test-only: make clearing this vault's Keychain entry fail silently,
    /// as a failed `security delete-generic-password` would.
    #[cfg(test)]
    pub(crate) fn fail_keychain_clear_for_test(&self, failing: bool) {
        session_secret::fail_clear(&self.keychain_account(), failing);
    }

    #[cfg(test)]
    fn cached_test_password_hash() -> Result<String, StorageError> {
        static HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();

        if let Some(hash) = HASH.get() {
            return Ok(hash.clone());
        }

        let hash = Self::hash_password("test-password")?;
        let _ = HASH.set(hash.clone());
        Ok(hash)
    }

    #[cfg(test)]
    fn install_bound_identity(
        &self,
        user_id: &str,
        username: &str,
        principal_id: &str,
    ) -> Result<(), StorageError> {
        let password_hash = Self::cached_test_password_hash()?;
        let user = UserRecord {
            user_id: user_id.to_string(),
            username: username.to_string(),
            principal_id: principal_id.to_string(),
            password_hash,
            created_unix: 1,
            recovery_hash: None,
            recovery_created_unix: 0,
            recovery_from_phrase: false,
            credential_epoch: 0,
        };
        let principal = PrincipalRecord {
            principal_id: principal_id.to_string(),
            user_id: user_id.to_string(),
            principal_kind: LOCAL_PRINCIPAL_KIND.to_string(),
        };
        let users = self.identity_dir("users", true)?;
        let principals = self.identity_dir("principals", true)?;
        let names = self.identity_dir("usernames", true)?;
        let user_json = serde_json::to_vec_pretty(&user).map_err(|_| StorageError::io("Failed to store account"))?;
        let principal_json =
            serde_json::to_vec_pretty(&principal).map_err(|_| StorageError::io("Failed to store account"))?;
        let index_json = serde_json::to_vec_pretty(&UsernameIndex {
            user_id: user_id.to_string(),
        })
        .map_err(|_| StorageError::io("Failed to store account"))?;
        self.write_identity_new(&users, &format!("{user_id}.json"), &user_json)?;
        self.write_identity_new(&principals, &format!("{principal_id}.json"), &principal_json)?;
        self.write_identity_new(
            &names,
            &format!("{}.json", Self::content_hash(username.as_bytes())),
            &index_json,
        )
    }

    fn identity_home(&self, create: bool) -> Result<PathBuf, StorageError> {
        let metadata = self.ensure_vault_child("metadata")?;
        let identity = metadata.join("identity");

        if !identity.exists() {
            if !create {
                return Err(StorageError::not_found("Account does not exist"));
            }

            fs::create_dir(&identity).map_err(|_| StorageError::io("Failed to store account"))?;
        }

        let canonical = self.canonicalize_existing(&identity)?;
        self.ensure_inside(&canonical, &metadata)?;

        if !canonical.is_dir() {
            return Err(StorageError::io("Failed to store account"));
        }

        Ok(canonical)
    }

    fn identity_dir(&self, name: &str, create: bool) -> Result<PathBuf, StorageError> {
        match name {
            "users" | "principals" | "sessions" | "attempts" | "recovery-attempts" | "usernames"
            | "revocations" => {}
            _ => return Err(StorageError::invalid_path("Invalid path")),
        }

        let home = self.identity_home(create)?;
        let path = home.join(name);

        if !path.exists() {
            if !create {
                return Err(StorageError::not_found("Account does not exist"));
            }

            fs::create_dir(&path).map_err(|_| StorageError::io("Failed to store account"))?;
        }

        let canonical = self.canonicalize_existing(&path)?;
        self.ensure_inside(&canonical, &home)?;

        if !canonical.is_dir() {
            return Err(StorageError::io("Failed to store account"));
        }

        Ok(canonical)
    }

    fn identity_exists(&self, folder: &str, file_name: &str) -> Result<bool, StorageError> {
        match self.identity_file(folder, file_name) {
            Ok(path) => Ok(path.exists()),
            Err(err) if err.code == "not_found" => Ok(false),
            Err(err) => Err(err),
        }
    }

    fn identity_file(&self, folder: &str, file_name: &str) -> Result<PathBuf, StorageError> {
        let directory = self.identity_dir(folder, false)?;
        let path = directory.join(file_name);

        if path.parent() != Some(directory.as_path()) || file_name.contains('/') || file_name.contains('\0')
        {
            return Err(StorageError::outside_root("Path is outside the allowed root"));
        }

        Ok(path)
    }

    fn identity_ids(&self, folder: &str, prefix: &str) -> Result<Vec<String>, StorageError> {
        let directory = match self.identity_dir(folder, false) {
            Ok(directory) => directory,
            Err(err) if err.code == "not_found" => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };
        let mut ids = Vec::new();

        for child in fs::read_dir(&directory).map_err(|_| StorageError::io("Failed to store account"))? {
            let child = child.map_err(|_| StorageError::io("Failed to store account"))?;
            let name = child.file_name().to_string_lossy().to_string();

            if Self::is_hidden(&name) || !name.ends_with(".json") {
                continue;
            }

            let Some(id) = name.strip_suffix(".json") else {
                continue;
            };

            if prefix.is_empty() || id.starts_with(prefix) {
                ids.push(id.to_string());
            }
        }

        Ok(ids)
    }

    fn read_identity_json<T: serde::de::DeserializeOwned>(
        &self,
        directory: &Path,
        file_name: &str,
    ) -> Result<T, StorageError> {
        let path = directory.join(file_name);

        if path.parent() != Some(directory) {
            return Err(StorageError::outside_root("Path is outside the allowed root"));
        }

        if !path.exists() {
            return Err(StorageError::not_found("Account does not exist"));
        }

        let bytes = self.read_limited(&path, directory)?;
        serde_json::from_slice(&bytes).map_err(|_| StorageError::invalid_path("Account record is invalid"))
    }

    fn read_limited(&self, path: &Path, root: &Path) -> Result<Vec<u8>, StorageError> {
        let canonical = self.canonicalize_existing(path)?;
        self.ensure_inside(&canonical, root)?;
        let file = fs::File::open(&canonical).map_err(|_| StorageError::io("Failed to read account"))?;
        let mut bytes = Vec::new();
        std::io::Read::take(file, MAX_IDENTITY_RECORD_BYTES.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|_| StorageError::io("Failed to read account"))?;

        if bytes.len() as u64 > MAX_IDENTITY_RECORD_BYTES {
            return Err(StorageError::invalid_path("Account record is invalid"));
        }

        Ok(bytes)
    }

    fn write_identity_new(&self, directory: &Path, file_name: &str, bytes: &[u8]) -> Result<(), StorageError> {
        self.write_identity_file(directory, file_name, bytes, true)
    }

    fn write_identity_replace(
        &self,
        directory: &Path,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        self.write_identity_file(directory, file_name, bytes, false)
    }

    fn write_identity_file(
        &self,
        directory: &Path,
        file_name: &str,
        bytes: &[u8],
        create_new: bool,
    ) -> Result<(), StorageError> {
        if file_name.is_empty()
            || file_name.starts_with('.')
            || file_name.contains('/')
            || file_name.contains('\0')
        {
            return Err(StorageError::invalid_path("Invalid path"));
        }

        let path = directory.join(file_name);

        if path.parent() != Some(directory) {
            return Err(StorageError::outside_root("Path is outside the allowed root"));
        }

        if create_new && path.exists() {
            return Err(StorageError::already_exists("Record id is already in use"));
        }

        let temporary_name = format!(".{file_name}.tmp");
        let temporary = directory.join(&temporary_name);

        if temporary.parent() != Some(directory) {
            return Err(StorageError::outside_root("Path is outside the allowed root"));
        }

        {
            let mut options = OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            options.mode(0o600);
            let mut file = options
                .open(&temporary)
                .map_err(|_| StorageError::io("Failed to store account"))?;

            if file.write_all(bytes).is_err() || file.sync_all().is_err() {
                let _ = fs::remove_file(&temporary);
                return Err(StorageError::io("Failed to store account"));
            }
        }

        if fs::rename(&temporary, &path).is_err() {
            let _ = fs::remove_file(&temporary);
            return Err(StorageError::io("Failed to store account"));
        }

        #[cfg(unix)]
        {
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        }

        let canonical = self.canonicalize_existing(&path)?;
        self.ensure_inside(&canonical, directory)?;
        Ok(())
    }

    fn remove_identity_file(&self, directory: &Path, file_name: &str) -> Result<(), StorageError> {
        let path = directory.join(file_name);

        if path.parent() != Some(directory) || !path.exists() {
            return Ok(());
        }

        let canonical = self.canonicalize_existing(&path)?;
        self.ensure_inside(&canonical, directory)?;
        fs::remove_file(&canonical).map_err(|_| StorageError::io("Failed to store account"))
    }

    fn audit_auth(&self, event: &str, user_id: &str) {
        if !matches!(
            event,
            "account_created"
                | "login_success"
                | "login_failure"
                | "logout"
                | "session_expired"
                | "legacy_claimed"
                | "account_rescue_denied"
                | "account_rescue_failure"
                | "account_recovery_failure"
        ) {
            return;
        }

        let actor = if Self::valid_prefixed_id(user_id, "usr_") {
            user_id
        } else {
            "unknown"
        };
        let line = format!("{} {event} {actor}\n", Self::auth_now());
        let Ok(home) = self.identity_home(true) else {
            return;
        };
        let path = home.join("audit.log");

        if path.parent() != Some(home.as_path()) {
            return;
        }

        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        options.mode(0o600);

        if let Ok(mut file) = options.open(&path) {
            let _ = file.write_all(line.as_bytes());
        }
    }

    /// Agent and automation audit line. The caller must not include file bytes.
    /// A line is never dropped: control characters (which could forge a new
    /// line) are escaped and an over-long body is cut and marked.
    pub(super) fn audit_action(&self, body: &str) {
        let line = format!("{} agent_action {}\n", Self::auth_now(), Self::audit_safe_body(body));
        let Ok(home) = self.identity_home(true) else {
            return;
        };
        let path = home.join("audit.log");

        if path.parent() != Some(home.as_path()) {
            return;
        }

        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        options.mode(0o600);

        if let Ok(mut file) = options.open(&path) {
            let _ = file.write_all(line.as_bytes());
        }
    }

    /// Finder/Drive mutation line, in the same append-only log as agent and
    /// auth events. Unlike those best-effort lines, a failed write is
    /// reported, so a mutation is never silently left unaudited. The line is
    /// flushed to disk before returning.
    pub(super) fn write_drive_audit(&self, body: &str) -> Result<(), StorageError> {
        let line = format!("{} drive_mutation {}\n", Self::auth_now(), Self::audit_safe_body(body));
        // B3: the chain starts (genesis) before the first line it covers.
        let chain = self.chain_prepare();
        let mut file = self.open_audit_log()?;
        file.write_all(line.as_bytes())
            .and_then(|_| file.sync_data())
            .map_err(|_| StorageError::new("audit_failed", super::AUDIT_FAILED))?;
        // The audit line is the record; a block that cannot be added is a gap
        // Verify Chain reports, never a reason to undo or hide the change.
        self.chain_record(chain, line.trim_end_matches('\n'));
        Ok(())
    }

    /// An identity event that must reach disk (account rescue). Flushed;
    /// a failed write is reported to the caller. Never includes secrets.
    fn write_identity_audit(&self, body: &str) -> Result<(), StorageError> {
        let line = format!("{} {}\n", Self::auth_now(), Self::audit_safe_body(body));
        let mut file = self.open_audit_log()?;
        file.write_all(line.as_bytes())
            .and_then(|_| file.sync_data())
            .map_err(|_| StorageError::new("audit_failed", super::AUDIT_FAILED))
    }

    /// Checked before a Drive mutation: if the log cannot be opened for
    /// append, the mutation is refused instead of running unaudited.
    pub(super) fn drive_audit_available(&self) -> Result<(), StorageError> {
        self.open_audit_log().map(|_| ())
    }

    fn open_audit_log(&self) -> Result<fs::File, StorageError> {
        let unavailable = || StorageError::new("audit_failed", super::AUDIT_UNAVAILABLE);
        let home = self.identity_home(true).map_err(|_| unavailable())?;
        let path = home.join("audit.log");

        if path.parent() != Some(home.as_path()) {
            return Err(unavailable());
        }

        // Never append through a link planted in place of the log.
        if fs::symlink_metadata(&path).is_ok_and(|meta| !meta.file_type().is_file()) {
            return Err(unavailable());
        }

        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        options.mode(0o600);
        options.open(&path).map_err(|_| unavailable())
    }

    pub(super) fn audit_safe_body(body: &str) -> String {
        const LIMIT: usize = 480;
        let mut safe: String = body
            .chars()
            .map(|character| if character.is_control() { '?' } else { character })
            .collect();

        if safe.len() > LIMIT {
            let mut cut = LIMIT - " truncated=1".len();
            while !safe.is_char_boundary(cut) {
                cut -= 1;
            }
            safe.truncate(cut);
            safe.push_str(" truncated=1");
        }

        safe
    }

    fn normalize_username(raw: &str) -> Result<String, StorageError> {
        let name = raw.trim().to_ascii_lowercase();
        let ok = (3..=32).contains(&name.len())
            && name
                .chars()
                .all(|character| character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_' || character == '-')
            && name
                .chars()
                .next()
                .is_some_and(|character| character.is_ascii_alphanumeric());

        if ok {
            Ok(name)
        } else {
            Err(StorageError::invalid_path("Account name is invalid"))
        }
    }

    /// Sign-in only: any password an account could have been given, under
    /// the current policy or the earlier 8-character rule. New passwords are
    /// judged by `password_policy::check`.
    fn acceptable_login_password(password: &str) -> bool {
        (LEGACY_MIN_PASSWORD_LEN..=crate::password_policy::max_bytes()).contains(&password.len())
            && !password.as_bytes().contains(&0)
    }

    fn hash_password(password: &str) -> Result<String, StorageError> {
        let salt_bytes = Self::random_bytes::<16>()?;
        let salt = SaltString::encode_b64(&salt_bytes)
            .map_err(|_| StorageError::io("Failed to store account"))?;
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|hash| hash.to_string())
            .map_err(|_| StorageError::io("Failed to store account"))
    }

    pub(super) fn verify_password(password: &str, encoded: &str) -> bool {
        let Ok(parsed) = PasswordHash::new(encoded) else {
            return false;
        };

        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    }

    fn dummy_password_hash() -> &'static str {
        static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        DUMMY.get_or_init(|| {
            Self::hash_password("arxship-dummy-verifier").unwrap_or_else(|_| String::new())
        })
    }

    fn random_bytes<const N: usize>() -> Result<[u8; N], StorageError> {
        let mut bytes = [0u8; N];
        getrandom::fill(&mut bytes).map_err(|_| StorageError::io("Failed to store session"))?;
        Ok(bytes)
    }

    /// A new recovery key: 128 random bits as 26 Crockford Base32 symbols
    /// plus one check symbol. Returns (shown form, canonical form). Only a
    /// hash of the canonical form is ever stored.
    pub(super) fn new_recovery_key() -> Result<(String, String), StorageError> {
        Ok(Self::recovery_key_from_bytes(Self::random_bytes::<16>()?))
    }

    /// An ARXK recovery key (shown form, canonical form) from 16 bytes: random
    /// for a new key, or derived from the recovery phrase (L1-5).
    pub(crate) fn recovery_key_from_bytes(bytes: [u8; 16]) -> (String, String) {
        let value = u128::from_be_bytes(bytes);
        let mut canonical = String::with_capacity(27);

        // 26 symbols carry 130 bits; the top two are zero.
        for index in (0..26).rev() {
            canonical.push(RECOVERY_ALPHABET[((value >> (index * 5)) & 31) as usize] as char);
        }

        canonical.push(Self::recovery_check_symbol(&canonical));
        (Self::display_recovery_key(&canonical), canonical)
    }

    fn recovery_check_symbol(data: &str) -> char {
        let sum = data.bytes().enumerate().fold(0usize, |sum, (index, byte)| {
            let value = RECOVERY_ALPHABET.iter().position(|symbol| *symbol == byte).unwrap_or(0);
            sum + (index + 1) * value
        });
        RECOVERY_ALPHABET[sum % 32] as char
    }

    fn display_recovery_key(canonical: &str) -> String {
        let groups: Vec<&str> = canonical
            .as_bytes()
            .chunks(5)
            .map(|chunk| std::str::from_utf8(chunk).unwrap_or(""))
            .collect();
        format!("ARXK-{}", groups.join("-"))
    }

    /// The canonical form of a typed or pasted key, or None if it is not a
    /// well-formed key (wrong length, unknown symbol, or bad check symbol).
    /// Accepts any case, dashes, spaces, and O/I/L for 0/1.
    pub(super) fn canonical_recovery_key(input: &str) -> Option<String> {
        let upper = input.trim().to_ascii_uppercase();
        let body = upper.strip_prefix("ARXK").unwrap_or(&upper);
        let mut canonical = String::with_capacity(27);

        for character in body.chars() {
            let symbol = match character {
                '-' | ' ' => continue,
                'O' => '0',
                'I' | 'L' => '1',
                other => other,
            };

            if !RECOVERY_ALPHABET.contains(&(symbol as u8)) || !symbol.is_ascii() {
                return None;
            }

            canonical.push(symbol);
        }

        if canonical.len() != 27 {
            return None;
        }

        let (data, check) = canonical.split_at(26);
        (Self::recovery_check_symbol(data).to_string() == check).then_some(canonical)
    }

    /// A new session token. The random bytes and the intermediate hex are
    /// wiped when dropped (phase 6.2); the returned token is the caller's.
    fn random_session_id() -> Result<zeroize::Zeroizing<String>, StorageError> {
        let bytes = zeroize::Zeroizing::new(Self::random_bytes::<32>()?);
        let hex = zeroize::Zeroizing::new(Self::encode_hex(&*bytes));
        Ok(zeroize::Zeroizing::new(format!("ses_{}", hex.as_str())))
    }

    fn encode_hex(bytes: &[u8]) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(bytes.len() * 2);

        for byte in bytes {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }

        out
    }

    fn valid_session_id(value: &str) -> bool {
        let Some(rest) = value.strip_prefix("ses_") else {
            return false;
        };

        rest.len() == 64 && rest.chars().all(|character| character.is_ascii_hexdigit())
    }

    pub(super) fn auth_now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0)
    }
}

/// The resume secret, held by the OS keychain (macOS `security`), never in
/// the vault. The secret is written through stdin, not the argument list.
/// Identity folders whose fsync fails in tests (see `fail_dir_sync_for_test`).
#[cfg(test)]
fn failing_dir_syncs() -> &'static std::sync::Mutex<std::collections::HashSet<PathBuf>> {
    static FAILING: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> =
        std::sync::OnceLock::new();
    FAILING.get_or_init(Default::default)
}

mod session_secret {
    const SERVICE: &str = "ARXSHIP Session";

    fn valid(value: &str) -> bool {
        !value.is_empty()
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }

    /// The signed-in user's login keychain, from the account database rather
    /// than $HOME, so a changed HOME never makes macOS offer to create or
    /// reset a keychain.
    #[cfg(all(target_os = "macos", not(test)))]
    fn login_keychain() -> Option<std::path::PathBuf> {
        use std::ffi::CStr;

        let mut record: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buffer = vec![0 as libc::c_char; 4096];
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        let status = unsafe {
            libc::getpwuid_r(libc::getuid(), &mut record, buffer.as_mut_ptr(), buffer.len(), &mut found)
        };

        if status != 0 || found.is_null() || record.pw_dir.is_null() {
            return None;
        }

        let home = unsafe { CStr::from_ptr(record.pw_dir) }.to_str().ok()?;
        let path = std::path::Path::new(home).join("Library/Keychains/login.keychain-db");
        path.is_file().then_some(path)
    }

    /// Runs `security` with a deadline. A keychain prompt (locked keychain)
    /// must never hold sign-in or the identity lock: past the deadline the
    /// call is abandoned and treated as "no keychain".
    #[cfg(all(target_os = "macos", not(test)))]
    fn security(args: &[&str], stdin: Option<&str>) -> Option<Vec<u8>> {
        use std::io::{Read, Write};
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let mut child = Command::new("/usr/bin/security")
            .args(args)
            .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;

        if let Some(input) = stdin {
            let mut pipe = child.stdin.take()?;
            if pipe.write_all(input.as_bytes()).is_err() {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }

        let deadline = Instant::now() + Duration::from_secs(5);

        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let mut output = Vec::new();
                    if let Some(mut stdout) = child.stdout.take() {
                        let _ = stdout.read_to_end(&mut output);
                    }
                    return status.success().then_some(output);
                }
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
    }

    #[cfg(all(target_os = "macos", not(test)))]
    pub(super) fn store(account: &str, token: &str) -> bool {
        if !valid(account) || !valid(token) {
            return false;
        }

        let Some(keychain) = login_keychain() else {
            return false;
        };
        let Some(keychain) = keychain.to_str().filter(|path| !path.contains('"')) else {
            return false;
        };
        // The secret goes through stdin, never the argument list. The
        // command text holding it is wiped when dropped (phase 6.2).
        let command = zeroize::Zeroizing::new(format!(
            "add-generic-password -U -s \"{SERVICE}\" -a {account} -w {token} \"{keychain}\"\n"
        ));

        security(&["-i"], Some(command.as_str())).is_some()
            && load(account).as_deref().map(String::as_str) == Some(token)
    }

    /// The stored token, in a buffer wiped when dropped; the raw output of
    /// `security` is wiped too (phase 6.2).
    #[cfg(all(target_os = "macos", not(test)))]
    pub(super) fn load(account: &str) -> Option<zeroize::Zeroizing<String>> {
        if !valid(account) {
            return None;
        }

        let keychain = login_keychain()?;
        let output = zeroize::Zeroizing::new(security(
            &["find-generic-password", "-s", SERVICE, "-a", account, "-w", keychain.to_str()?],
            None,
        )?);
        let token = zeroize::Zeroizing::new(std::str::from_utf8(&output).ok()?.trim().to_string());
        valid(&token).then_some(token)
    }

    #[cfg(all(target_os = "macos", not(test)))]
    pub(super) fn clear(account: &str) {
        if !valid(account) {
            return;
        }

        if let Some(keychain) = login_keychain() {
            if let Some(path) = keychain.to_str() {
                let _ = security(&["delete-generic-password", "-s", SERVICE, "-a", account, path], None);
            }
        }
    }

    // No keychain: nothing persists, so a restart asks to sign in again.
    #[cfg(all(not(target_os = "macos"), not(test)))]
    pub(super) fn store(_account: &str, _token: &str) -> bool {
        false
    }

    #[cfg(all(not(target_os = "macos"), not(test)))]
    pub(super) fn load(_account: &str) -> Option<zeroize::Zeroizing<String>> {
        None
    }

    #[cfg(all(not(target_os = "macos"), not(test)))]
    pub(super) fn clear(_account: &str) {}

    // Tests never touch the user's keychain.
    #[cfg(test)]
    fn memory() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
        static STORE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> =
            std::sync::OnceLock::new();
        STORE.get_or_init(Default::default)
    }

    /// Per-account test delays for Keychain writes, and which have started.
    #[cfg(test)]
    fn slow_stores() -> &'static std::sync::Mutex<(std::collections::HashMap<String, u64>, std::collections::HashSet<String>)> {
        static SLOW: std::sync::OnceLock<
            std::sync::Mutex<(std::collections::HashMap<String, u64>, std::collections::HashSet<String>)>,
        > = std::sync::OnceLock::new();
        SLOW.get_or_init(Default::default)
    }

    #[cfg(test)]
    pub(super) fn slow_store(account: &str, milliseconds: u64) {
        let mut slow = slow_stores().lock().unwrap();
        slow.1.remove(account);
        slow.0.insert(account.to_string(), milliseconds);
    }

    #[cfg(test)]
    pub(super) fn store_started(account: &str) -> bool {
        slow_stores().lock().unwrap().1.contains(account)
    }

    #[cfg(test)]
    pub(super) fn store(account: &str, token: &str) -> bool {
        if !valid(account) || !valid(token) {
            return false;
        }
        let delay = {
            let mut slow = slow_stores().lock().unwrap();
            let delay = slow.0.remove(account);
            if delay.is_some() {
                slow.1.insert(account.to_string());
            }
            delay
        };
        if let Some(delay) = delay {
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }
        memory().lock().unwrap().insert(account.to_string(), token.to_string());
        true
    }

    #[cfg(test)]
    pub(super) fn load(account: &str) -> Option<zeroize::Zeroizing<String>> {
        memory().lock().unwrap().get(account).cloned().map(zeroize::Zeroizing::new)
    }

    #[cfg(test)]
    fn failing_clears() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
        static FAILING: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
            std::sync::OnceLock::new();
        FAILING.get_or_init(Default::default)
    }

    #[cfg(test)]
    pub(super) fn fail_clear(account: &str, failing: bool) {
        let mut set = failing_clears().lock().unwrap();
        if failing {
            set.insert(account.to_string());
        } else {
            set.remove(account);
        }
    }

    #[cfg(test)]
    pub(super) fn clear(account: &str) {
        if failing_clears().lock().unwrap().contains(account) {
            return;
        }
        memory().lock().unwrap().remove(account);
    }
}
