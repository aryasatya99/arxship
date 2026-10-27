//! Secrets in the macOS login keychain, through `/usr/bin/security` with the
//! secret on stdin (never on a command line). Used for cloud provider keys
//! and the audit chain's device key. Tests and other systems use an
//! in-memory store and never touch the real keychain.

use zeroize::Zeroizing;

#[cfg(all(target_os = "macos", not(test)))]
mod store {
    use super::Zeroizing;

    fn security(args: &[&str], stdin: Option<&str>) -> Option<Zeroizing<Vec<u8>>> {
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
        // A keychain prompt never holds the app: past the deadline it is abandoned.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let mut output = Zeroizing::new(Vec::new());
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

    pub fn save(service: &str, account: &str, secret: &str) -> bool {
        let command = Zeroizing::new(format!("add-generic-password -U -s \"{service}\" -a {account} -w {secret}\n"));
        security(&["-i"], Some(command.as_str())).is_some()
            && load(service, account).as_deref().map(String::as_str) == Some(secret)
    }

    pub fn load(service: &str, account: &str) -> Option<Zeroizing<String>> {
        let output = security(&["find-generic-password", "-s", service, "-a", account, "-w"], None)?;
        Some(Zeroizing::new(std::str::from_utf8(&output).ok()?.trim().to_string()))
    }

    pub fn clear(service: &str, account: &str) {
        let _ = security(&["delete-generic-password", "-s", service, "-a", account], None);
    }
}

/// Tests (and other systems): an in-memory store, never the real keychain.
#[cfg(any(test, not(target_os = "macos")))]
mod store {
    use super::Zeroizing;
    use std::collections::HashMap;
    use std::sync::Mutex;

    static SECRETS: Mutex<Option<HashMap<(String, String), String>>> = Mutex::new(None);

    pub fn save(service: &str, account: &str, secret: &str) -> bool {
        SECRETS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert((service.to_string(), account.to_string()), secret.to_string());
        true
    }

    pub fn load(service: &str, account: &str) -> Option<Zeroizing<String>> {
        SECRETS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()?
            .get(&(service.to_string(), account.to_string()))
            .cloned()
            .map(Zeroizing::new)
    }

    pub fn clear(service: &str, account: &str) {
        if let Some(secrets) = SECRETS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            secrets.remove(&(service.to_string(), account.to_string()));
        }
    }
}

/// Service and account are ARXSHIP's own fixed words (no quotes, no
/// spaces in the account); the secret must be URL-safe text.
pub fn save(service: &str, account: &str, secret: &str) -> bool {
    store::save(service, account, secret)
}

pub fn load(service: &str, account: &str) -> Option<Zeroizing<String>> {
    store::load(service, account)
}

pub fn clear(service: &str, account: &str) {
    store::clear(service, account)
}
