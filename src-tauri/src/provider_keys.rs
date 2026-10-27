//! API keys of cloud AI providers (F4-M1): kept in the macOS login keychain
//! (`/usr/bin/security`, the secret through stdin), never in the vault,
//! `.env`, a log, or the window. The window sees only whether a key is
//! saved and its last four characters. Rust adds the key as one request
//! header, only to loopback API calls that chose that provider; the API uses
//! it for that request and keeps nothing.

use zeroize::Zeroizing;

use crate::storage::{StorageBackend, StorageError};

/// Providers that take a key here.
pub const KEYED_PROVIDERS: &[&str] = &["claude"];
/// The request header the API reads the Claude key from (loopback only).
pub const CLAUDE_KEY_HEADER: &str = "X-Arxship-Anthropic-Key";
/// The model chosen in Settings, and "per-request limit;left this month" (USD).
pub const CLAUDE_MODEL_HEADER: &str = "X-Arxship-Claude-Model";
pub const CLAUDE_BUDGET_HEADER: &str = "X-Arxship-Claude-Budget";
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

/// The headers for an API request whose payload chose Claude, if its key
/// is saved: the key, the model, and the spending limits. Limits that cannot
/// be read are sent as zero, so the API refuses rather than spends.
pub fn headers_for(payload: &serde_json::Value) -> Vec<(&'static str, Zeroizing<String>)> {
    if payload.get("provider").and_then(|value| value.as_str()) != Some("claude") {
        return Vec::new();
    }
    let Some(key) = load("claude") else { return Vec::new() };
    let budget = budget_backend().and_then(|backend| backend.ai_budget().ok());
    let (model, limits) = match budget {
        Some(budget) => (budget.model.clone(), format!("{:.4};{:.4}", budget.per_request_usd, budget.remaining_usd())),
        None => ("claude-sonnet-5-5".to_string(), "0;0".to_string()),
    };
    vec![
        (CLAUDE_KEY_HEADER, key),
        (CLAUDE_MODEL_HEADER, Zeroizing::new(model)),
        (CLAUDE_BUDGET_HEADER, Zeroizing::new(limits)),
    ]
}

/// Record what a Claude request cost (`cost_usd` in the API's reply).
pub fn record_cost(payload: &serde_json::Value, cost: Option<f64>) {
    if payload.get("provider").and_then(|value| value.as_str()) != Some("claude") {
        return;
    }
    let believable = cost.filter(|cost| cost.is_finite() && *cost > 0.0 && *cost <= 100.0);
    if let (Some(cost), Some(backend)) = (believable, budget_backend()) {
        let _ = backend.record_ai_spend(cost);
    }
}

/// Where the limits and the ledger live: this Mac's vault. Tests point it
/// at a scratch vault and never reach the real one.
#[cfg(not(test))]
fn budget_backend() -> Option<crate::storage::LocalStorageBackend> {
    crate::storage::LocalStorageBackend::new().ok()
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_VAULT: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn budget_backend() -> Option<crate::storage::LocalStorageBackend> {
    TEST_VAULT.with(|vault| vault.borrow().clone()).map(crate::storage::LocalStorageBackend::with_root)
}

/// Tests: a fresh scratch vault for this thread's limits and ledger.
#[cfg(test)]
pub(crate) fn use_scratch_budget_vault(tag: &str) -> crate::storage::LocalStorageBackend {
    let root = std::env::temp_dir().join(format!(
        "arxship-budget-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let backend = crate::storage::LocalStorageBackend::with_root(root.clone());
    backend.initialize().unwrap();
    TEST_VAULT.with(|vault| *vault.borrow_mut() = Some(root));
    backend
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

        let headers = headers_for(&serde_json::json!({ "provider": "claude" }));
        assert_eq!((headers[0].0, headers[0].1.as_str()), (CLAUDE_KEY_HEADER, KEY));
        // No readable limits: zero, so the API refuses rather than spends.
        assert_eq!(headers[2].1.as_str(), "0;0");
        assert!(headers_for(&serde_json::json!({ "provider": "ollama" })).is_empty());
        assert!(headers_for(&serde_json::json!({})).is_empty(), "no provider: no key");

        clear("claude").unwrap();
        assert!(!status("claude").unwrap().configured);
        assert!(headers_for(&serde_json::json!({ "provider": "claude" })).is_empty());
    }

    #[test]
    fn claude_requests_carry_the_model_and_limits_and_their_cost_is_recorded() {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let vault = use_scratch_budget_vault("headers");
        save("claude", KEY).unwrap();
        vault.set_ai_budget(0.75, 5.0, "claude-opus-5-5").unwrap();
        vault.record_ai_spend(1.5).unwrap();
        let claude = serde_json::json!({ "provider": "claude" });
        let headers: Vec<_> = headers_for(&claude).into_iter().map(|(name, value)| (name, value.to_string())).collect();
        assert_eq!(headers[1], (CLAUDE_MODEL_HEADER, "claude-opus-5-5".to_string()));
        assert_eq!(headers[2], (CLAUDE_BUDGET_HEADER, "0.7500;3.5000".to_string()));

        record_cost(&claude, Some(0.25));
        for ignored in [None, Some(0.0), Some(-1.0), Some(f64::NAN), Some(500.0)] {
            record_cost(&claude, ignored);
        }
        record_cost(&serde_json::json!({ "provider": "ollama" }), Some(0.25));
        assert!((vault.ai_budget().unwrap().spent_usd - 1.75).abs() < 1e-9);
        clear("claude").unwrap();
    }
}
