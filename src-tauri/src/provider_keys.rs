//! API keys of cloud AI providers (F4-M1): kept in the macOS login keychain
//! (`/usr/bin/security`, the secret through stdin), never in the vault,
//! `.env`, a log, or the window. The window sees only whether a key is
//! saved and its last four characters. Rust adds the key as one request
//! header, only to loopback API calls that chose that provider; the API uses
//! it for that request and keeps nothing.

use zeroize::Zeroizing;

use crate::storage::StorageError;

/// Providers that take a key here.
pub const KEYED_PROVIDERS: &[&str] = &["claude"];
/// The request header the API reads the Claude key from (loopback only).
pub const CLAUDE_KEY_HEADER: &str = "X-Arxship-Anthropic-Key";
const SERVICE: &str = "ARXSHIP AI Provider";
const MAX_KEY_CHARS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KeyStatus {
    pub provider: String,
    pub configured: bool,
    /// The last four characters, or "".
    pub last4: String,
}

pub fn keyed_provider(provider: &str) -> Result<&'static str, StorageError> {
    KEYED_PROVIDERS
        .iter()
        .copied()
        .find(|known| *known == provider)
        .ok_or_else(|| StorageError::invalid_path("This provider does not take a key"))
}

/// An Anthropic API key: `sk-ant-` and URL-safe characters, nothing else
/// (it travels in a header and through `security`'s stdin).
pub fn valid_key(provider: &str, key: &str) -> bool {
    provider == "claude"
        && key.starts_with("sk-ant-")
        && key.len() > 20
        && key.len() <= MAX_KEY_CHARS
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn save(provider: &str, key: &str) -> Result<(), StorageError> {
    let provider = keyed_provider(provider)?;
    let key = key.trim();
    if !valid_key(provider, key) {
        return Err(StorageError::invalid_name("That does not look like an Anthropic API key (it starts with sk-ant-)"));
    }
    if !store::save(provider, key) {
        return Err(StorageError::io("The key could not be saved in the keychain"));
    }
    Ok(())
}

pub fn clear(provider: &str) -> Result<(), StorageError> {
    store::clear(keyed_provider(provider)?);
    Ok(())
}

pub fn load(provider: &str) -> Option<Zeroizing<String>> {
    let provider = keyed_provider(provider).ok()?;
    store::load(provider).filter(|key| valid_key(provider, key))
}

pub fn status(provider: &str) -> Result<KeyStatus, StorageError> {
    let provider = keyed_provider(provider)?;
    let key = load(provider);
    Ok(KeyStatus {
        provider: provider.to_string(),
        configured: key.is_some(),
        last4: key
            .map(|key| key.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect())
            .unwrap_or_default(),
    })
}

/// The header to add to an API request whose payload chose a keyed
/// provider, if its key is saved.
pub fn header_for(payload: &serde_json::Value) -> Option<(&'static str, Zeroizing<String>)> {
    match payload.get("provider").and_then(|value| value.as_str()) {
        Some("claude") => load("claude").map(|key| (CLAUDE_KEY_HEADER, key)),
        _ => None,
    }
}

#[cfg(all(target_os = "macos", not(test)))]
mod store {
    use super::{Zeroizing, SERVICE};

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

    pub fn save(account: &str, key: &str) -> bool {
        let command = Zeroizing::new(format!("add-generic-password -U -s \"{SERVICE}\" -a {account} -w {key}\n"));
        security(&["-i"], Some(command.as_str())).is_some() && load(account).as_deref().map(String::as_str) == Some(key)
    }

    pub fn load(account: &str) -> Option<Zeroizing<String>> {
        let output = security(&["find-generic-password", "-s", SERVICE, "-a", account, "-w"], None)?;
        Some(Zeroizing::new(std::str::from_utf8(&output).ok()?.trim().to_string()))
    }

    pub fn clear(account: &str) {
        let _ = security(&["delete-generic-password", "-s", SERVICE, "-a", account], None);
    }
}

/// Tests (and other systems): an in-memory store, never the real keychain.
#[cfg(any(test, not(target_os = "macos")))]
mod store {
    use super::Zeroizing;
    use std::collections::HashMap;
    use std::sync::Mutex;

    static KEYS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

    pub fn save(account: &str, key: &str) -> bool {
        KEYS.lock().unwrap().get_or_insert_with(HashMap::new).insert(account.to_string(), key.to_string());
        true
    }

    pub fn load(account: &str) -> Option<Zeroizing<String>> {
        KEYS.lock().unwrap().as_ref()?.get(account).cloned().map(Zeroizing::new)
    }

    pub fn clear(account: &str) {
        if let Some(keys) = KEYS.lock().unwrap().as_mut() {
            keys.remove(account);
        }
    }
}

/// Tests that save keys take this first: the test store is one map.
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "sk-ant-api03-TESTONLY-abcdefghijklmnop-WXYZ";

    #[test]
    fn a_key_is_checked_saved_shown_by_its_last_four_and_cleared() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        clear("claude").unwrap();
        assert_eq!(status("claude").unwrap(), KeyStatus { provider: "claude".into(), configured: false, last4: String::new() });
        for bad in ["", "sk-live-123456789012345678", "sk-ant-short", "sk-ant-api03-has space-0000000000", "sk-ant-api03-\"quote\"-00000000000"] {
            assert_eq!(save("claude", bad).unwrap_err().code, "invalid_name", "{bad}");
        }
        assert!(save("ollama", KEY).is_err(), "only keyed providers");
        save("claude", &format!("  {KEY}\n")).unwrap();
        let shown = status("claude").unwrap();
        assert_eq!((shown.configured, shown.last4.as_str()), (true, "WXYZ"));
        assert!(!serde_json::to_string(&shown).unwrap().contains("TESTONLY"), "the key never reaches the window");

        let (header, value) = header_for(&serde_json::json!({ "provider": "claude" })).unwrap();
        assert_eq!((header, value.as_str()), (CLAUDE_KEY_HEADER, KEY));
        assert!(header_for(&serde_json::json!({ "provider": "ollama" })).is_none());
        assert!(header_for(&serde_json::json!({})).is_none(), "no provider: no key");

        clear("claude").unwrap();
        assert!(!status("claude").unwrap().configured);
        assert!(header_for(&serde_json::json!({ "provider": "claude" })).is_none());
    }
}
