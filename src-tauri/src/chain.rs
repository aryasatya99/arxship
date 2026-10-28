//! Audit chain (B3, stage 1). Every Drive audit line (the one door all
//! Drive changes go through, `write_drive_audit`) also becomes a block:
//!
//!   {n, time, event = SHA-256(the audit line), prev = hash of block n-1,
//!    key = id of the device key, hash, sig = Ed25519(hash)}
//!
//! Blocks (`metadata/chain/blocks.jsonl`) hold hashes only. The event texts,
//! which name files, sit beside them in `events.jsonl`, local like the audit
//! log. Block 0 (genesis) names the device's public key and how many Drive
//! lines the audit log held before the chain began. The device key is an
//! Ed25519 seed in the macOS keychain; a vault whose key is gone (another
//! Mac, a cleared keychain) continues with a `device_key` block that names
//! the new key, which Verify reports.
//!
//! Verify checks numbering, links, hashes, signatures, every event, and
//! that the Drive lines of the audit log match the chain one for one, so a
//! removed newest block is caught too. What it cannot prove: someone with
//! this Mac and its keychain can rewrite the chain and the audit log
//! together. Anchoring the head in Bitcoin (next stage) closes that for
//! everything before the anchor. Every block is "Local only" until then.

use super::{LocalStorageBackend, StorageError};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use zeroize::Zeroizing;

const KEYCHAIN_SERVICE: &str = "ARXSHIP Chain Key";
const VERSION: &str = "arxship-chain-v1";
const GENESIS_PREV: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// One writer at a time, from before an audit line to its block.
static CHAIN_LOCK: Mutex<()> = Mutex::new(());
/// Device keys read this run, by vault (the keychain is slow to ask).
static KEYS: Mutex<Option<HashMap<PathBuf, Zeroizing<[u8; 32]>>>> = Mutex::new(None);

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Block {
    pub n: u64,
    pub time: String,
    pub event: String,
    pub prev: String,
    pub key: String,
    pub hash: String,
    pub sig: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct EventRecord {
    n: u64,
    text: String,
}

/// One row of the Chain view: no event text, only what the window shows.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ChainEntry {
    pub n: u64,
    pub time: String,
    /// The first 12 hex digits of the block hash.
    pub hash: String,
    pub mutation: String,
    pub result: String,
    pub anchor: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ChainProblem {
    pub block: u64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ChainReport {
    pub ok: bool,
    pub blocks: u64,
    pub head: String,
    pub problem: Option<ChainProblem>,
    /// Blocks that start a new device key.
    pub key_changes: Vec<u64>,
    /// Of those, the ones the previous key signed too (a deliberate switch,
    /// such as to the recovery phrase key); the others follow a lost key.
    pub cross_signed: Vec<u64>,
    pub message: String,
}

/// Held from before an audit line is written until its block is added.
pub struct ChainLock {
    _guard: MutexGuard<'static, ()>,
    dir: PathBuf,
    key: SigningKey,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok()).collect()
}

fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn key_id(key: &VerifyingKey) -> String {
    hex(key.as_bytes())[..16].to_string()
}

/// The exact bytes a block's hash is the SHA-256 of (and an anchor's proof
/// is over): `ots verify` checks this text as a file.
pub fn block_preimage(block: &Block) -> String {
    format!("{VERSION}\n{}\n{}\n{}\n{}\n{}", block.n, block.time, block.event, block.prev, block.key)
}

/// What the previous key signs when the chain switches to `new_public` (hex).
pub fn switch_message(new_public: &str) -> String {
    format!("arxship-chain-v1 key switch\n{new_public}")
}

pub fn block_hash(block: &Block) -> String {
    sha256_hex(block_preimage(block).as_bytes())
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// The value of ` key=` in an audit line: a JSON string or a bare word.
fn field(text: &str, key: &str) -> Option<String> {
    let at = text.find(&format!(" {key}="))? + key.len() + 2;
    let rest = &text[at..];
    if rest.starts_with('"') {
        serde_json::Deserializer::from_str(rest).into_iter::<String>().next()?.ok()
    } else {
        Some(rest.split(' ').next().unwrap_or_default().to_string())
    }
}

/// The values of a ` key=[...]` list field (imports name what arrived so).
fn list_field(text: &str, key: &str) -> Vec<String> {
    let Some(at) = text.find(&format!(" {key}=[")) else { return Vec::new() };
    let rest = &text[at + key.len() + 2..];
    serde_json::Deserializer::from_str(rest)
        .into_iter::<Vec<String>>()
        .next()
        .and_then(Result::ok)
        .unwrap_or_default()
}

/// Device public keys named in the chain: (block, key id, hex key).
pub(super) fn chain_keys(blocks: &[String], events: &[String]) -> Vec<(u64, String, String)> {
    let texts: HashMap<u64, String> = events
        .iter()
        .filter_map(|line| serde_json::from_str::<EventRecord>(line).ok())
        .map(|record| (record.n, record.text))
        .collect();
    blocks
        .iter()
        .filter_map(|line| serde_json::from_str::<Block>(line).ok())
        .filter_map(|block| {
            let text = texts.get(&block.n)?;
            is_chain_event(text).then(|| field(text, "public_key")).flatten().map(|key| (block.n, block.key.clone(), key))
        })
        .collect()
}

/// What an event is: the audit line's mutation, or the chain's own.
fn mutation_of(text: &str) -> String {
    match text.split(' ').nth(1) {
        Some("chain_genesis") => "chain_genesis".into(),
        Some("device_key") => "device_key".into(),
        _ => field(text, "mutation").unwrap_or_else(|| "?".into()),
    }
}

fn is_chain_event(text: &str) -> bool {
    matches!(text.split(' ').nth(1), Some("chain_genesis" | "device_key"))
}

fn read_lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path).map(|text| text.lines().map(str::to_string).collect()).unwrap_or_default()
}

/// The last line of a file, read from its end.
fn last_line(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let start = length.saturating_sub(16 * 1024);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut tail = String::new();
    file.read_to_string(&mut tail).ok()?;
    tail.lines().filter(|line| !line.trim().is_empty()).last().map(str::to_string)
}

fn append(path: &Path, line: &str) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(format!("{line}\n").as_bytes())?;
    file.sync_data()
}

/// The Drive lines of the audit log, in order.
fn audit_drive_lines(path: &Path) -> Vec<String> {
    read_lines(path).into_iter().filter(|line| line.split(' ').nth(1) == Some("drive_mutation")).collect()
}

impl LocalStorageBackend {
    fn chain_dir(&self) -> Result<PathBuf, StorageError> {
        let dir = self.ensure_vault_child("metadata")?.join("chain");
        fs::create_dir_all(&dir).map_err(|_| StorageError::io("The audit chain cannot be written"))?;
        Ok(dir)
    }

    fn audit_log_path(&self) -> Result<PathBuf, StorageError> {
        Ok(self.vault_root()?.join("metadata").join("identity").join("audit.log"))
    }

    fn chain_key_account(&self) -> Result<String, StorageError> {
        let root = self.vault_root()?;
        Ok(format!("chain-{}", &sha256_hex(root.to_string_lossy().as_bytes())[..32]))
    }

    /// This vault's device key, and whether it was made just now.
    fn chain_key(&self) -> Option<(SigningKey, bool)> {
        let root = self.vault_root().ok()?;
        let mut cache = KEYS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let cache = cache.get_or_insert_with(HashMap::new);
        if let Some(seed) = cache.get(&root) {
            return Some((SigningKey::from_bytes(seed), false));
        }
        let account = self.chain_key_account().ok()?;
        let stored = crate::keychain::load(KEYCHAIN_SERVICE, &account)
            .and_then(|text| unhex(&text))
            .and_then(|bytes| <[u8; 32]>::try_from(bytes.as_slice()).ok());
        let (seed, made) = match stored {
            Some(seed) => (Zeroizing::new(seed), false),
            None => {
                let mut seed = Zeroizing::new([0u8; 32]);
                getrandom::fill(seed.as_mut()).ok()?;
                let text = Zeroizing::new(hex(seed.as_ref()));
                if !crate::keychain::save(KEYCHAIN_SERVICE, &account, &text) {
                    return None;
                }
                (seed, true)
            }
        };
        let key = SigningKey::from_bytes(&seed);
        cache.insert(root, seed);
        Some((key, made))
    }

    #[cfg(test)]
    pub(crate) fn forget_chain_key_for_test(&self) {
        let root = self.vault_root().unwrap();
        KEYS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get_or_insert_with(HashMap::new).remove(&root);
        crate::keychain::clear(KEYCHAIN_SERVICE, &self.chain_key_account().unwrap());
    }

    /// L1-3: continue the chain with `new_key` (the recovery phrase key).
    /// The switch is a `device_key` block signed by the new key that also
    /// carries the previous key's signature over the new public key, so the
    /// earlier chain stays verifiable and the change is proven.
    pub(crate) fn switch_chain_key(&self, new_key: &SigningKey) -> Result<(), StorageError> {
        let failed = || StorageError::io("The audit chain key could not be switched");
        let _guard = CHAIN_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = self.chain_dir()?;
        let new_public = hex(new_key.verifying_key().as_bytes());
        if last_line(&dir.join("blocks.jsonl")).is_some() {
            let (old, _) = self.chain_key().ok_or_else(failed)?;
            if old.verifying_key() == new_key.verifying_key() {
                return Ok(());
            }
            let signature = hex(&old.sign(switch_message(&new_public).as_bytes()).to_bytes());
            let text = format!(
                "{} device_key public_key={new_public} previous_key={} previous_signature={signature}",
                now(),
                key_id(&old.verifying_key())
            );
            self.add_block(&dir, new_key, &text)?;
        }
        // From now on this Mac signs with the new key.
        let root = self.vault_root()?;
        let seed = Zeroizing::new(new_key.to_bytes());
        if !crate::keychain::save(KEYCHAIN_SERVICE, &self.chain_key_account()?, &Zeroizing::new(hex(seed.as_ref()))) {
            return Err(failed());
        }
        KEYS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get_or_insert_with(HashMap::new).insert(root, seed);
        Ok(())
    }

    /// L1-6: on a new Mac, sign with the recovery phrase's key again. When
    /// the chain's newest block already uses it (the usual case), nothing is
    /// added; otherwise the change is recorded as a new device key (the old
    /// key is not on this Mac to co-sign it).
    pub(crate) fn install_chain_key(&self, key: &SigningKey) -> Result<(), StorageError> {
        let failed = || StorageError::io("The audit chain key could not be installed");
        let _guard = CHAIN_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = self.chain_dir()?;
        let id = key_id(&key.verifying_key());
        if let Some(line) = last_line(&dir.join("blocks.jsonl")) {
            let last: Block = serde_json::from_str(&line).map_err(|_| failed())?;
            if last.key != id {
                let public = hex(key.verifying_key().as_bytes());
                self.add_block(&dir, key, &format!("{} device_key public_key={public}", now()))?;
            }
        }
        let root = self.vault_root()?;
        let seed = Zeroizing::new(key.to_bytes());
        if !crate::keychain::save(KEYCHAIN_SERVICE, &self.chain_key_account()?, &Zeroizing::new(hex(seed.as_ref()))) {
            return Err(failed());
        }
        KEYS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get_or_insert_with(HashMap::new).insert(root, seed);
        Ok(())
    }

    pub(super) fn add_block(&self, dir: &Path, key: &SigningKey, text: &str) -> Result<(), StorageError> {
        let failed = || StorageError::io("The audit chain cannot be written");
        let (n, prev) = match last_line(&dir.join("blocks.jsonl")) {
            Some(line) => {
                let last: Block = serde_json::from_str(&line).map_err(|_| failed())?;
                (last.n + 1, last.hash)
            }
            None => (0, GENESIS_PREV.to_string()),
        };
        let mut block = Block {
            n,
            time: now(),
            event: sha256_hex(text.as_bytes()),
            prev,
            key: key_id(&key.verifying_key()),
            hash: String::new(),
            sig: String::new(),
        };
        block.hash = block_hash(&block);
        block.sig = hex(&key.sign(block.hash.as_bytes()).to_bytes());
        let event = serde_json::to_string(&EventRecord { n, text: text.to_string() }).map_err(|_| failed())?;
        let line = serde_json::to_string(&block).map_err(|_| failed())?;
        append(&dir.join("events.jsonl"), &event).map_err(|_| failed())?;
        append(&dir.join("blocks.jsonl"), &line).map_err(|_| failed())
    }

    /// Before an audit line: the writer lock, the genesis block for a new
    /// chain, a `device_key` block when the key had to be made again.
    /// `None` when the chain cannot be written; the line still is.
    pub(super) fn chain_prepare(&self) -> Option<ChainLock> {
        let guard = CHAIN_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = self.chain_dir().ok()?;
        let (key, made) = self.chain_key()?;
        let public = hex(key.verifying_key().as_bytes());
        if last_line(&dir.join("blocks.jsonl")).is_none() {
            let before = self.audit_log_path().map(|path| audit_drive_lines(&path).len()).unwrap_or(0);
            let text = format!("{} chain_genesis version=1 public_key={public} audit_lines_before={before}", now());
            self.add_block(&dir, &key, &text).ok()?;
        } else if made {
            self.add_block(&dir, &key, &format!("{} device_key public_key={public}", now())).ok()?;
        }
        Some(ChainLock { _guard: guard, dir, key })
    }

    /// After an audit line: its block. A failure leaves a gap that Verify
    /// Chain reports (the audit line is the record and stays).
    pub(super) fn chain_record(&self, lock: Option<ChainLock>, audit_line: &str) {
        if let Some(lock) = lock {
            let _ = self.add_block(&lock.dir, &lock.key, audit_line);
        }
    }

    pub(super) fn chain_files(&self) -> Result<(Vec<String>, Vec<String>), StorageError> {
        let dir = self.ensure_vault_child("metadata")?.join("chain");
        Ok((read_lines(&dir.join("blocks.jsonl")), read_lines(&dir.join("events.jsonl"))))
    }

    /// Newest first. With `path`, the blocks about that Drive item, following
    /// it back through renames and moves.
    pub(super) fn chain_view_inner(&self, path: Option<&str>) -> Result<Vec<ChainEntry>, StorageError> {
        let (blocks, events) = self.chain_files()?;
        let texts: HashMap<u64, String> = events
            .iter()
            .filter_map(|line| serde_json::from_str::<EventRecord>(line).ok())
            .map(|record| (record.n, record.text))
            .collect();
        let anchors = self.anchor_state().map(|state| state.anchors).unwrap_or_default();
        let mut names: HashSet<String> = path.map(|path| HashSet::from([path.to_string()])).unwrap_or_default();
        let mut entries = Vec::new();
        for line in blocks.iter().rev() {
            let Ok(block) = serde_json::from_str::<Block>(line) else { continue };
            let text = texts.get(&block.n).cloned().unwrap_or_default();
            if path.is_some() {
                if is_chain_event(&text) {
                    continue;
                }
                let mut paths: Vec<String> = ["path", "from", "to", "source", "destination"]
                    .iter()
                    .filter_map(|key| field(&text, key))
                    .collect();
                paths.extend(list_field(&text, "paths"));
                if !paths.iter().any(|candidate| names.contains(candidate)) {
                    continue;
                }
                if let (Some(from), Some(to)) = (field(&text, "from"), field(&text, "to")) {
                    if names.contains(&to) {
                        names.insert(from);
                    }
                }
            }
            entries.push(ChainEntry {
                n: block.n,
                time: block.time.clone(),
                hash: block.hash.chars().take(12).collect(),
                mutation: mutation_of(&text),
                result: field(&text, "result").unwrap_or_default(),
                anchor: super::anchor::label_for(block.n, &anchors),
            });
        }
        Ok(entries)
    }

    pub(super) fn verify_chain_inner(&self) -> Result<ChainReport, StorageError> {
        let (blocks, events) = self.chain_files()?;
        if blocks.is_empty() && events.is_empty() {
            return Ok(ChainReport {
                ok: true,
                blocks: 0,
                head: String::new(),
                problem: None,
                key_changes: Vec::new(),
                cross_signed: Vec::new(),
                message: "No blocks yet: the chain starts with the first Drive change.".into(),
            });
        }
        let mut keys: HashMap<String, VerifyingKey> = HashMap::new();
        let mut key_changes = Vec::new();
        let mut cross_signed: Vec<u64> = Vec::new();
        let mut prev = GENESIS_PREV.to_string();
        let mut chained: Vec<(u64, String)> = Vec::new();
        let mut before = 0usize;
        let fail = |block: u64, reason: String, key_changes: Vec<u64>, head: String| ChainReport {
            ok: false,
            blocks: blocks.len() as u64,
            head,
            message: format!("Chain check failed at block #{block}: {reason}"),
            problem: Some(ChainProblem { block, reason }),
            key_changes,
            cross_signed: Vec::new(),
        };

        for (index, line) in blocks.iter().enumerate() {
            let at = index as u64;
            let Ok(block) = serde_json::from_str::<Block>(line) else {
                return Ok(fail(at, format!("block #{at} cannot be read"), key_changes, prev));
            };
            if block.n != at {
                return Ok(fail(at, format!("block #{at} is out of place (it says #{}): a block was removed or inserted", block.n), key_changes, prev));
            }
            if block.prev != prev {
                return Ok(fail(at, format!("block #{at} does not link to the block before it"), key_changes, prev));
            }
            if block_hash(&block) != block.hash {
                return Ok(fail(at, format!("block #{at} was changed: its hash does not match its contents"), key_changes, prev));
            }
            let record = events.get(index).and_then(|line| serde_json::from_str::<EventRecord>(line).ok());
            let Some(record) = record.filter(|record| record.n == at) else {
                return Ok(fail(at, format!("the event of block #{at} is missing or out of place"), key_changes, prev));
            };
            if sha256_hex(record.text.as_bytes()) != block.event {
                return Ok(fail(at, format!("the event of block #{at} was changed"), key_changes, prev));
            }
            let named_key = field(&record.text, "public_key")
                .and_then(|text| unhex(&text))
                .and_then(|bytes| <[u8; 32]>::try_from(bytes.as_slice()).ok())
                .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok());
            match mutation_of(&record.text).as_str() {
                "chain_genesis" if at == 0 => {
                    let Some(key) = named_key else {
                        return Ok(fail(at, "the genesis block names no valid key".into(), key_changes, prev));
                    };
                    before = field(&record.text, "audit_lines_before").and_then(|count| count.parse().ok()).unwrap_or(0);
                    keys.insert(key_id(&key), key);
                }
                "device_key" if at > 0 => {
                    let Some(key) = named_key else {
                        return Ok(fail(at, format!("block #{at} names no valid key"), key_changes, prev));
                    };
                    if let Some(signature) = field(&record.text, "previous_signature") {
                        let previous = field(&record.text, "previous_key").and_then(|id| keys.get(&id).copied());
                        let signature = unhex(&signature).and_then(|bytes| Signature::from_slice(&bytes).ok());
                        let message = switch_message(&hex(key.as_bytes()));
                        let signed = matches!((previous, signature), (Some(previous), Some(signature)) if previous.verify(message.as_bytes(), &signature).is_ok());
                        if !signed {
                            return Ok(fail(at, format!("block #{at} says the previous key signed this key change, but the previous key did not sign it"), key_changes, prev));
                        }
                        cross_signed.push(at);
                    }
                    keys.insert(key_id(&key), key);
                    key_changes.push(at);
                }
                "chain_genesis" | "device_key" => {
                    return Ok(fail(at, format!("block #{at} is a chain start in the wrong place"), key_changes, prev));
                }
                _ => chained.push((at, record.text.clone())),
            }
            let signature = unhex(&block.sig).and_then(|bytes| Signature::from_slice(&bytes).ok());
            let valid = match (keys.get(&block.key), signature) {
                (Some(key), Some(signature)) => key.verify(block.hash.as_bytes(), &signature).is_ok(),
                _ => false,
            };
            if !valid {
                return Ok(fail(at, format!("the signature of block #{at} does not match"), key_changes, prev));
            }
            prev = block.hash.clone();
        }
        let count = blocks.len() as u64;
        if events.len() > blocks.len() {
            return Ok(fail(count, "the event file has entries without blocks".into(), key_changes, prev));
        }

        let audit = audit_drive_lines(&self.audit_log_path()?);
        let audit = audit.get(before..).unwrap_or_default();
        for (index, line) in audit.iter().enumerate() {
            match chained.get(index) {
                None => {
                    let missing = audit.len() - index;
                    return Ok(fail(
                        count,
                        format!("the audit log has {missing} Drive event(s) that are not in the chain: newest blocks were removed or could not be added"),
                        key_changes,
                        prev,
                    ));
                }
                Some((block, text)) if text != line => {
                    return Ok(fail(*block, format!("block #{block} does not match its line in the audit log"), key_changes, prev));
                }
                Some(_) => {}
            }
        }
        if let Some((block, _)) = chained.get(audit.len()) {
            return Ok(fail(*block, format!("block #{block} has no line in the audit log"), key_changes, prev));
        }

        Ok(ChainReport {
            ok: true,
            blocks: count,
            head: prev,
            problem: None,
            key_changes,
            cross_signed,
            message: format!("Chain verified: {count} blocks, every signature and link checked, the audit log matches."),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::StorageBackend;
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn vault(tag: &str) -> (PathBuf, LocalStorageBackend) {
        let root = std::env::temp_dir().join(format!(
            "arxship-chain-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let backend = LocalStorageBackend::with_root(root.clone());
        backend.initialize().unwrap();
        (root, backend)
    }

    fn event(backend: &LocalStorageBackend, n: u32, body: &str) {
        backend
            .audit_drive_mutation(&format!("op=op_{n:032x} actor=\"tester\" drive=drive location=\"drive\" {body}"))
            .unwrap();
    }

    /// Three events: a create, a rename, a trash.
    fn three_events(backend: &LocalStorageBackend) {
        event(backend, 1, "mutation=create_folder result=success parent=\"\" name=\"Plans\" path=\"Plans\"");
        event(backend, 2, "mutation=rename result=success from=\"Plans/a.txt\" name=\"b.txt\" to=\"Plans/b.txt\"");
        event(backend, 3, "mutation=trash result=success path=\"Plans/b.txt\"");
    }

    fn blocks_file(root: &std::path::Path) -> PathBuf {
        root.join("metadata/chain/blocks.jsonl")
    }

    fn edit_lines(path: &std::path::Path, change: impl FnOnce(&mut Vec<String>)) {
        let mut lines: Vec<String> = fs::read_to_string(path).unwrap().lines().map(str::to_string).collect();
        change(&mut lines);
        fs::write(path, lines.join("\n") + "\n").unwrap();
    }

    fn problem(backend: &LocalStorageBackend) -> ChainProblem {
        let report = backend.verify_chain_inner().unwrap();
        assert!(!report.ok, "tampering was not detected: {report:?}");
        report.problem.expect("a failed check names the block")
    }

    #[test]
    fn every_drive_event_is_a_signed_block_and_the_chain_verifies() {
        let (root, backend) = vault("ok");
        three_events(&backend);
        let report = backend.verify_chain_inner().unwrap();
        assert!(report.ok, "{report:?}");
        assert_eq!(report.blocks, 4, "a genesis block and three events");
        assert_eq!(report.head.len(), 64);
        assert_eq!(report.message, "Chain verified: 4 blocks, every signature and link checked, the audit log matches.");

        let view = backend.chain_view_inner(None).unwrap();
        assert_eq!(view.iter().map(|entry| entry.n).collect::<Vec<_>>(), vec![3, 2, 1, 0], "newest first");
        assert_eq!(view[0].mutation, "trash");
        assert_eq!(view[3].mutation, "chain_genesis");
        assert!(view.iter().all(|entry| entry.anchor == "Local only" && entry.hash.len() == 12));
        let text = fs::read_to_string(blocks_file(&root)).unwrap();
        assert!(!text.contains("Plans"), "blocks hold hashes only; names stay in the event file");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_files_chain_follows_it_through_renames() {
        let (root, backend) = vault("file");
        // Imports name what arrived as a list: paths=[...].
        event(&backend, 0, "mutation=import result=success into=\"Plans\" files=2 paths=[\"Plans/x.txt\",\"Plans/a.txt\"]");
        three_events(&backend);
        event(&backend, 4, "mutation=create_folder result=success parent=\"\" name=\"Other\" path=\"Other\"");
        let view = backend.chain_view_inner(Some("Plans/b.txt")).unwrap();
        assert_eq!(view.iter().map(|entry| entry.mutation.as_str()).collect::<Vec<_>>(), vec!["trash", "rename", "import"]);
        let before = backend.chain_view_inner(Some("Plans/a.txt")).unwrap();
        assert_eq!(before.len(), 2, "the old name's own history: rename and import");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_changed_block_is_detected_even_with_a_recomputed_hash() {
        let (root, backend) = vault("change");
        three_events(&backend);
        edit_lines(&blocks_file(&root), |lines| lines[2] = lines[2].replace("\"time\":\"20", "\"time\":\"19"));
        let found = problem(&backend);
        assert_eq!(found.block, 2, "{found:?}");
        assert!(found.reason.contains("hash"), "{found:?}");

        // Recomputing the hash does not help: the signature no longer fits.
        let (root2, backend2) = vault("resign");
        three_events(&backend2);
        edit_lines(&blocks_file(&root2), |lines| {
            let mut block: Block = serde_json::from_str(&lines[2]).unwrap();
            block.time = "1999-01-01T00:00:00Z".into();
            block.hash = block_hash(&block);
            lines[2] = serde_json::to_string(&block).unwrap();
        });
        let found = problem(&backend2);
        assert_eq!(found.block, 2);
        assert!(found.reason.contains("signature"), "{found:?}");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&root2);
    }

    #[test]
    fn a_removed_or_inserted_block_is_detected() {
        let (root, backend) = vault("remove");
        three_events(&backend);
        edit_lines(&blocks_file(&root), |lines| {
            lines.remove(2);
        });
        assert_eq!(problem(&backend).block, 2);

        let (root2, backend2) = vault("insert");
        three_events(&backend2);
        edit_lines(&blocks_file(&root2), |lines| {
            let copy = lines[1].clone();
            lines.insert(2, copy);
        });
        assert_eq!(problem(&backend2).block, 2);

        // The newest block removed, with its event: the audit log still has it.
        let (root3, backend3) = vault("tail");
        three_events(&backend3);
        edit_lines(&blocks_file(&root3), |lines| {
            lines.pop();
        });
        edit_lines(&root3.join("metadata/chain/events.jsonl"), |lines| {
            lines.pop();
        });
        let found = problem(&backend3);
        assert!(found.reason.contains("audit log"), "{found:?}");
        for root in [root, root2, root3] {
            let _ = fs::remove_dir_all(root);
        }
    }

    #[test]
    fn a_changed_event_or_audit_line_is_detected() {
        let (root, backend) = vault("event");
        three_events(&backend);
        edit_lines(&root.join("metadata/chain/events.jsonl"), |lines| lines[3] = lines[3].replace("Plans/b.txt", "Plans/c.txt"));
        let found = problem(&backend);
        assert_eq!(found.block, 3);
        assert!(found.reason.contains("event"), "{found:?}");

        let (root2, backend2) = vault("audit");
        three_events(&backend2);
        edit_lines(&root2.join("metadata/identity/audit.log"), |lines| {
            let last = lines.len() - 1;
            lines[last] = lines[last].replace("result=success", "result=failed");
        });
        let found = problem(&backend2);
        assert!(found.reason.contains("audit log"), "{found:?}");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&root2);
    }

    #[test]
    fn a_lost_device_key_starts_a_new_key_in_the_chain() {
        let (root, backend) = vault("rotate");
        three_events(&backend);
        backend.forget_chain_key_for_test();
        event(&backend, 9, "mutation=create_folder result=success parent=\"\" name=\"After\" path=\"After\"");
        let report = backend.verify_chain_inner().unwrap();
        assert!(report.ok, "{report:?}");
        assert_eq!(report.blocks, 6, "genesis, three events, a new device key, one event");
        assert_eq!(report.key_changes, vec![4]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_switch_to_the_recovery_phrase_key_is_signed_by_both_keys() {
        let (root, backend) = vault("switch");
        three_events(&backend);
        let new_key = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32]);
        backend.switch_chain_key(&new_key).unwrap();
        event(&backend, 9, "mutation=create_folder result=success parent=\"\" name=\"After\" path=\"After\"");
        let report = backend.verify_chain_inner().unwrap();
        assert!(report.ok, "{report:?}");
        assert_eq!((report.key_changes.clone(), report.cross_signed.clone()), (vec![4], vec![4]));
        let last: Block = serde_json::from_str(fs::read_to_string(blocks_file(&root)).unwrap().lines().last().unwrap()).unwrap();
        assert_eq!(last.key, key_id(&new_key.verifying_key()), "later blocks are signed with the new key");
        // Switching to the key already in use adds nothing.
        backend.switch_chain_key(&new_key).unwrap();
        assert_eq!(backend.verify_chain_inner().unwrap().blocks, 6);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_key_switch_whose_old_signature_is_false_is_refused() {
        let (root, backend) = vault("forged");
        three_events(&backend);
        let dir = root.join("metadata/chain");
        let intruder = ed25519_dalek::SigningKey::from_bytes(&[5u8; 32]);
        let new_public = hex(intruder.verifying_key().as_bytes());
        let old_id = serde_json::from_str::<Block>(fs::read_to_string(blocks_file(&root)).unwrap().lines().next().unwrap()).unwrap().key;
        // Claims the old key signed it, with the intruder's own signature.
        let false_signature = hex(&intruder.sign(switch_message(&new_public).as_bytes()).to_bytes());
        let text = format!("{} device_key public_key={new_public} previous_key={old_id} previous_signature={false_signature}", now());
        backend.add_block(&dir, &intruder, &text).unwrap();
        let report = backend.verify_chain_inner().unwrap();
        assert!(!report.ok);
        assert!(report.problem.unwrap().reason.contains("previous key did not sign"), "{}", report.message);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_empty_vault_has_no_chain_yet_and_verifies() {
        let (root, backend) = vault("empty");
        let report = backend.verify_chain_inner().unwrap();
        assert!(report.ok && report.blocks == 0, "{report:?}");
        assert_eq!(report.message, "No blocks yet: the chain starts with the first Drive change.");
        let _ = fs::remove_dir_all(&root);
    }
}
