//! Mac-owner verification for account rescue.
//!
//! macOS asks the person at the Mac to prove they are its owner (Touch ID or
//! the Mac login password) through LocalAuthentication. ARXSHIP never sees,
//! stores, or forwards the OS credential: the system answers only yes or no.

use crate::storage::StorageError;

pub const OWNER_AUTH_FAILED: &str = "Mac owner verification did not succeed. Nothing was changed.";

/// Proves the person at this Mac is its owner. `reason` is shown by macOS.
pub trait OwnerVerifier {
    fn verify_owner(&self, reason: &str) -> Result<(), StorageError>;
}

/// The real verifier: LocalAuthentication `deviceOwnerAuthentication`.
pub struct MacOwnerVerifier;

#[cfg(target_os = "macos")]
impl OwnerVerifier for MacOwnerVerifier {
    fn verify_owner(&self, reason: &str) -> Result<(), StorageError> {
        use std::sync::mpsc;
        use std::time::Duration;

        use block2::RcBlock;
        use objc2::runtime::Bool;
        use objc2_foundation::{NSError, NSString};
        use objc2_local_authentication::{LAContext, LAPolicy};

        let denied = || StorageError::unauthorized(OWNER_AUTH_FAILED);
        let policy = LAPolicy::DeviceOwnerAuthentication;
        let context = unsafe { LAContext::new() };

        // No owner authentication configured (or unavailable): fail closed.
        if unsafe { context.canEvaluatePolicy_error(policy) }.is_err() {
            return Err(denied());
        }

        let (sender, receiver) = mpsc::channel::<bool>();
        let reply = RcBlock::new(move |success: Bool, _error: *mut NSError| {
            let _ = sender.send(success.as_bool());
        });
        let reason = NSString::from_str(reason);
        unsafe { context.evaluatePolicy_localizedReason_reply(policy, &reason, &reply) };

        // The prompt is bounded: an abandoned prompt is cancelled, not left open.
        let verified = receiver.recv_timeout(Duration::from_secs(180)).unwrap_or(false);
        unsafe { context.invalidate() };

        if verified {
            Ok(())
        } else {
            Err(denied())
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl OwnerVerifier for MacOwnerVerifier {
    fn verify_owner(&self, _reason: &str) -> Result<(), StorageError> {
        Err(StorageError::unsupported("Account rescue needs macOS owner verification"))
    }
}
