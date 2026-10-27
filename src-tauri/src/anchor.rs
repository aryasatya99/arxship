//! Anchoring the audit chain in Bitcoin with OpenTimestamps (B3 stage 2).
//!
//! Off until the person turns it on. Then the chain's head is anchored once
//! a day while the app runs, after every backup, and on "Anchor now"
//! (automatic runs at most once an hour). An anchor sends one 32-byte hash,
//! SHA-256(head ‖ random nonce), to every calendar in `anchoring.json`; no
//! content, file name or identity leaves the Mac, though a calendar sees the
//! Mac's IP address. Calendars answer "pending"; the proof is upgraded hourly
//! until it reaches a Bitcoin block, then checked against that block's header
//! from TWO explorers: only when both serve the same header whose merkle root
//! is the proof's result is the anchor "Anchored". Without one's own Bitcoin
//! node this relies on the explorers; a node is a later option.
//!
//! Network: only the hosts in `anchoring.json` (HTTPS), no redirects,
//! bounded answers, timeouts; failures wait with growing backoff, so being
//! offline just queues the work. Proofs live in `metadata/chain/proofs/`.

use super::chain::{block_preimage, chain_keys, Block};
use super::{LocalStorageBackend, StorageError};
use crate::ots::{Attestation, DetachedFile, Op, Timestamp};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const CONFIG: &str = include_str!("../anchoring.json");
const DAY: i64 = 24 * 3600;
const HOUR: i64 = 3600;
const MAX_CALENDAR_ANSWER: u64 = 10_000;
const MAX_EXPLORER_ANSWER: u64 = 1_000;
/// One anchoring step at a time (state is read, changed, written).
static ANCHOR_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AnchorConfig {
    pub calendars: Vec<String>,
    pub explorers: Vec<String>,
    pub min_calendars: usize,
    /// Tests only: plain HTTP to 127.0.0.1.
    #[serde(skip)]
    pub loopback_http: bool,
}

impl AnchorConfig {
    pub fn production() -> Self {
        Self::parse(CONFIG).expect("anchoring.json is valid")
    }

    /// HTTPS hosts only (no path, user or query), two explorers, and at
    /// least `min_calendars` (≥ 2) calendars.
    pub fn parse(text: &str) -> Result<Self, String> {
        let config: AnchorConfig = serde_json::from_str(text).map_err(|_| "anchoring.json cannot be read".to_string())?;
        let plain = |url: &String| {
            url.strip_prefix("https://")
                .is_some_and(|host| !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        };
        if !config.calendars.iter().chain(&config.explorers).all(plain) {
            return Err("anchoring.json may list only https:// hosts".into());
        }
        if config.min_calendars < 2 || config.calendars.len() < config.min_calendars || config.explorers.len() < 2 {
            return Err("anchoring.json needs at least two calendars and two explorers".into());
        }
        Ok(config)
    }
}

/// HTTP for anchoring: only the configured origins, never a redirect.
pub struct Net {
    origins: Vec<String>,
    loopback_http: bool,
    agent: ureq::Agent,
}

fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    (!authority.is_empty() && !authority.contains('@')).then(|| format!("{}://{}", scheme.to_ascii_lowercase(), authority.to_ascii_lowercase()))
}

impl Net {
    pub fn new(config: &AnchorConfig) -> Self {
        let origins = config.calendars.iter().chain(&config.explorers).filter_map(|url| origin(url)).collect();
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .user_agent("ARXSHIP-anchoring")
            .build();
        Self { origins, loopback_http: config.loopback_http, agent }
    }

    fn check(&self, url: &str) -> Result<(), String> {
        let Some(found) = origin(url) else { return Err("That address is not on the list of anchoring hosts".into()) };
        let scheme_ok = found.starts_with("https://") || (self.loopback_http && found.starts_with("http://127.0.0.1:"));
        if !scheme_ok || !self.origins.contains(&found) {
            return Err(format!("{found} is not on the list of anchoring hosts"));
        }
        Ok(())
    }

    fn finish(&self, result: Result<ureq::Response, ureq::Error>, limit: u64) -> Result<(u16, Vec<u8>), String> {
        let response = match result {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(ureq::Error::Transport(_)) => return Err("unreachable".into()),
        };
        let status = response.status();
        let mut body = Vec::new();
        response.into_reader().take(limit + 1).read_to_end(&mut body).map_err(|_| "the answer broke off".to_string())?;
        if body.len() as u64 > limit {
            return Err("the answer is too large".into());
        }
        Ok((status, body))
    }

    pub fn get(&self, url: &str) -> Result<(u16, Vec<u8>), String> {
        self.check(url)?;
        let request = self.agent.get(url).set("Accept", "application/vnd.opentimestamps.v1");
        self.finish(request.call(), MAX_CALENDAR_ANSWER)
    }

    fn get_small(&self, url: &str) -> Result<(u16, Vec<u8>), String> {
        self.check(url)?;
        self.finish(self.agent.get(url).call(), MAX_EXPLORER_ANSWER)
    }

    pub fn post(&self, url: &str, body: &[u8]) -> Result<(u16, Vec<u8>), String> {
        self.check(url)?;
        let request = self.agent.post(url).set("Accept", "application/vnd.opentimestamps.v1");
        self.finish(request.send_bytes(body), MAX_CALENDAR_ANSWER)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorStatus {
    /// No calendar has answered yet (offline, or all busy).
    Queued,
    /// Calendars hold it; waiting for a Bitcoin block.
    Pending,
    /// The proof reaches a Bitcoin block; the explorers have not confirmed it.
    Bitcoin,
    /// Two explorers serve the block header the proof ends in.
    Anchored,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorReason {
    Daily,
    Manual,
    Backup,
}

impl AnchorReason {
    fn word(self) -> &'static str {
        match self {
            AnchorReason::Daily => "daily",
            AnchorReason::Manual => "manual",
            AnchorReason::Backup => "backup",
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Anchor {
    /// The chain block that was anchored (and every block before it).
    pub head: u64,
    pub head_hash: String,
    pub created: i64,
    pub reason: String,
    pub nonce: String,
    pub commitment: String,
    /// Calendars that accepted it.
    pub calendars: Vec<String>,
    pub status: AnchorStatus,
    pub block_height: Option<u64>,
    pub block_time: Option<i64>,
    pub attempts: u32,
    pub next_attempt: i64,
    pub last_error: String,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AnchorState {
    pub enabled: bool,
    pub last_daily: i64,
    pub anchors: Vec<Anchor>,
}

/// What the window shows.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnchorSummary {
    pub head: u64,
    pub status: String,
    pub created: i64,
    pub reason: String,
    pub calendars: usize,
    pub last_error: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AnchorReport {
    pub enabled: bool,
    pub message: String,
    pub calendars: Vec<String>,
    pub explorers: Vec<String>,
    pub anchors: Vec<AnchorSummary>,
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

fn date(time: i64) -> String {
    chrono::DateTime::from_timestamp(time, 0).map(|moment| moment.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

fn status_label(anchor: &Anchor) -> String {
    match (anchor.status, anchor.block_height, anchor.block_time) {
        (AnchorStatus::Anchored, Some(height), Some(time)) => format!("Anchored in Bitcoin block #{height} ({})", date(time)),
        (AnchorStatus::Bitcoin, ..) => "Pending verification".into(),
        _ => "Pending Bitcoin".into(),
    }
}

/// A block's status: the best of the anchors that cover it (head ≥ block).
pub fn label_for(block: u64, anchors: &[Anchor]) -> String {
    let covering: Vec<&Anchor> = anchors.iter().filter(|anchor| anchor.head >= block).collect();
    let rank = |anchor: &&Anchor| match anchor.status {
        AnchorStatus::Anchored => 3,
        AnchorStatus::Bitcoin => 2,
        _ => 1,
    };
    covering
        .iter()
        .max_by_key(|anchor| (rank(anchor), std::cmp::Reverse(anchor.block_height.unwrap_or(u64::MAX))))
        .map(|anchor| status_label(anchor))
        .unwrap_or_else(|| "Local only".into())
}

/// Wait after an attempt that did not finish: 30 min, 1 h, 2 h … at most 6 h.
fn backoff(attempts: u32) -> i64 {
    (900_i64 << attempts.min(5)).min(6 * HOUR)
}

/// Bitcoin's double SHA-256, shown reversed as a block hash.
fn block_hash_hex(header: &[u8]) -> String {
    let mut hash: Vec<u8> = Sha256::digest(Sha256::digest(header)).to_vec();
    hash.reverse();
    hex(&hash)
}

impl LocalStorageBackend {
    fn chain_folder(&self) -> Result<PathBuf, StorageError> {
        let folder = self.ensure_vault_child("metadata")?.join("chain");
        std::fs::create_dir_all(folder.join("proofs")).map_err(|_| StorageError::io("Anchoring cannot be saved"))?;
        Ok(folder)
    }

    pub(crate) fn anchor_state(&self) -> Result<AnchorState, StorageError> {
        let path = self.ensure_vault_child("metadata")?.join("chain").join("anchors.json");
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| StorageError::io("The anchoring record cannot be read")),
            Err(_) => Ok(AnchorState::default()),
        }
    }

    fn save_anchor_state(&self, state: &AnchorState) -> Result<(), StorageError> {
        let folder = self.chain_folder()?;
        let temporary = folder.join(".anchors.json.tmp");
        let json = serde_json::to_vec_pretty(state).map_err(|_| StorageError::io("Anchoring cannot be saved"))?;
        std::fs::write(&temporary, json).map_err(|_| StorageError::io("Anchoring cannot be saved"))?;
        std::fs::rename(&temporary, folder.join("anchors.json")).map_err(|_| StorageError::io("Anchoring cannot be saved"))
    }

    pub(crate) fn anchor_proof(&self, head: u64) -> Option<Vec<u8>> {
        std::fs::read(self.chain_folder().ok()?.join("proofs").join(format!("block-{head}.ots"))).ok()
    }

    fn save_proof(&self, head: u64, proof: &DetachedFile) -> Result<(), StorageError> {
        let folder = self.chain_folder()?.join("proofs");
        let temporary = folder.join(format!(".block-{head}.ots.tmp"));
        std::fs::write(&temporary, proof.serialize()).map_err(|_| StorageError::io("The proof cannot be saved"))?;
        std::fs::rename(&temporary, folder.join(format!("block-{head}.ots"))).map_err(|_| StorageError::io("The proof cannot be saved"))
    }

    pub(crate) fn set_anchoring(&self, enabled: bool) -> Result<(), StorageError> {
        let _lock = ANCHOR_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut state = self.anchor_state()?;
        state.enabled = enabled;
        self.save_anchor_state(&state)
    }

    pub(crate) fn anchor_report(&self, config: &AnchorConfig, message: String) -> Result<AnchorReport, StorageError> {
        let state = self.anchor_state()?;
        Ok(AnchorReport {
            enabled: state.enabled,
            message,
            calendars: config.calendars.clone(),
            explorers: config.explorers.clone(),
            anchors: state
                .anchors
                .iter()
                .rev()
                .map(|anchor| AnchorSummary {
                    head: anchor.head,
                    status: status_label(anchor),
                    created: anchor.created,
                    reason: anchor.reason.clone(),
                    calendars: anchor.calendars.len(),
                    last_error: anchor.last_error.clone(),
                })
                .collect(),
        })
    }

    /// Anchor the chain's head now (Anchor now, a backup, or the daily run).
    pub(crate) fn anchor_head(&self, reason: AnchorReason, config: &AnchorConfig, now: i64) -> Result<AnchorReport, StorageError> {
        let _lock = ANCHOR_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let message = self.anchor_head_locked(reason, config, now)?;
        self.anchor_report(config, message)
    }

    fn anchor_head_locked(&self, reason: AnchorReason, config: &AnchorConfig, now: i64) -> Result<String, StorageError> {
        let mut state = self.anchor_state()?;
        if !state.enabled {
            return Err(StorageError::invalid_path("Anchoring is off. Turn it on in Settings → Audit Chain."));
        }
        let report = self.verify_chain_inner()?;
        if !report.ok {
            return Err(StorageError::invalid_path(&format!("Verify Chain fails, so the chain is not anchored: {}", report.message)));
        }
        if report.blocks == 0 {
            return Err(StorageError::invalid_path("There are no blocks to anchor yet."));
        }
        let head = report.blocks - 1;
        if state.anchors.iter().any(|anchor| anchor.head == head) {
            return Ok(format!("Block #{head} is already anchored or waiting for Bitcoin."));
        }
        if reason == AnchorReason::Daily && state.anchors.iter().any(|anchor| now - anchor.created < HOUR) {
            return Ok("Anchored less than an hour ago; the daily anchor waits.".into());
        }
        let digest = unhex(&report.head).filter(|bytes| bytes.len() == 32).ok_or_else(|| StorageError::io("The chain head is not a hash"))?;
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| StorageError::io("Anchoring could not start"))?;
        let commitment = Sha256::digest([digest.as_slice(), &nonce].concat()).to_vec();
        let mut anchor = Anchor {
            head,
            head_hash: report.head.clone(),
            created: now,
            reason: reason.word().into(),
            nonce: hex(&nonce),
            commitment: hex(&commitment),
            calendars: Vec::new(),
            status: AnchorStatus::Queued,
            block_height: None,
            block_time: None,
            attempts: 0,
            next_attempt: now,
            last_error: String::new(),
        };
        self.submit(&mut anchor, config, &Net::new(config), now);
        let message = match anchor.status {
            AnchorStatus::Queued => format!("Block #{head} is queued: no calendar answered yet. It is sent again later."),
            _ => format!("Block #{head} was sent to {} calendar(s); Bitcoin confirmation takes a few hours.", anchor.calendars.len()),
        };
        state.anchors.push(anchor);
        self.save_anchor_state(&state)?;
        Ok(message)
    }

    /// The proof as saved, or its start: head → append nonce → SHA-256.
    fn proof_of(&self, anchor: &Anchor) -> Option<DetachedFile> {
        if let Some(proof) = self.anchor_proof(anchor.head).and_then(|bytes| DetachedFile::parse(&bytes).ok()) {
            return Some(proof);
        }
        let digest: [u8; 32] = unhex(&anchor.head_hash)?.try_into().ok()?;
        let mut stamp = Timestamp::new(digest.to_vec());
        stamp.add_op(Op::Append(unhex(&anchor.nonce)?)).ok()?.add_op(Op::Sha256).ok()?;
        Some(DetachedFile { digest, timestamp: stamp })
    }

    /// Send the commitment to the calendars that have not accepted it.
    fn submit(&self, anchor: &mut Anchor, config: &AnchorConfig, net: &Net, now: i64) {
        let Some(mut proof) = self.proof_of(anchor) else { return };
        let Some(commitment) = unhex(&anchor.commitment) else { return };
        let mut errors = Vec::new();
        for calendar in &config.calendars {
            if anchor.calendars.contains(calendar) {
                continue;
            }
            let answer = net.post(&format!("{calendar}/digest"), &commitment).and_then(|(status, body)| match status {
                200 => Timestamp::parse(&body, &commitment).map_err(|error| error.0),
                other => Err(format!("answered {other}")),
            });
            match answer {
                Ok(stamp) if !stamp.all_attestations().is_empty() => {
                    if let Some(node) = proof.timestamp.node_mut(&commitment) {
                        if node.merge(&stamp).is_ok() {
                            anchor.calendars.push(calendar.clone());
                        }
                    }
                }
                Ok(_) => errors.push(format!("{calendar}: the answer holds no attestation")),
                Err(error) => errors.push(format!("{calendar}: {error}")),
            }
        }
        if !anchor.calendars.is_empty() {
            let _ = self.save_proof(anchor.head, &proof);
            if anchor.status == AnchorStatus::Queued {
                anchor.status = AnchorStatus::Pending;
                anchor.attempts = 0;
            }
        }
        anchor.last_error = errors.join("; ");
        if anchor.calendars.len() < config.min_calendars {
            anchor.attempts += 1;
            anchor.next_attempt = now + backoff(anchor.attempts);
        } else {
            anchor.next_attempt = now + HOUR;
        }
    }

    /// Ask each pending calendar (on the list) whether Bitcoin confirmed it.
    fn upgrade(&self, anchor: &mut Anchor, net: &Net, now: i64) {
        let Some(mut proof) = self.proof_of(anchor) else { return };
        let pending: Vec<(Vec<u8>, String)> = proof
            .timestamp
            .all_attestations()
            .into_iter()
            .filter_map(|(msg, attestation)| match attestation {
                Attestation::Pending(uri) => Some((msg, uri)),
                _ => None,
            })
            .collect();
        let mut errors = Vec::new();
        let mut changed = false;
        for (msg, uri) in pending {
            let answer = net.get(&format!("{}/timestamp/{}", uri.trim_end_matches('/'), hex(&msg))).and_then(|(status, body)| match status {
                200 => Timestamp::parse(&body, &msg).map(Some).map_err(|error| error.0),
                404 => Ok(None),
                other => Err(format!("answered {other}")),
            });
            match answer {
                Ok(Some(stamp)) => {
                    if let Some(node) = proof.timestamp.node_mut(&msg) {
                        changed |= node.merge(&stamp).is_ok();
                    }
                }
                Ok(None) => {}
                Err(error) => errors.push(format!("{uri}: {error}")),
            }
        }
        if changed {
            let _ = self.save_proof(anchor.head, &proof);
        }
        anchor.last_error = errors.join("; ");
        if proof.timestamp.all_attestations().iter().any(|(_, attestation)| matches!(attestation, Attestation::Bitcoin(_))) {
            anchor.status = AnchorStatus::Bitcoin;
            anchor.attempts = 0;
            anchor.next_attempt = now;
        } else {
            anchor.attempts += 1;
            anchor.next_attempt = now + HOUR.max(backoff(anchor.attempts)).min(6 * HOUR);
        }
    }

    /// Anchored only when every explorer serves the same header for the
    /// block and its merkle root is what the proof computes.
    fn verify_bitcoin(&self, anchor: &mut Anchor, config: &AnchorConfig, net: &Net, now: i64) {
        let Some(proof) = self.proof_of(anchor) else { return };
        let mut attested: Vec<(u64, Vec<u8>)> = proof
            .timestamp
            .all_attestations()
            .into_iter()
            .filter_map(|(msg, attestation)| match attestation {
                Attestation::Bitcoin(height) => Some((height, msg)),
                _ => None,
            })
            .collect();
        attested.sort();
        let mut problems = Vec::new();
        for (height, msg) in attested {
            let mut headers = Vec::new();
            for explorer in &config.explorers {
                match fetch_header(net, explorer, height) {
                    Ok(header) => headers.push(header),
                    Err(error) => problems.push(format!("{explorer}: {error}")),
                }
            }
            if headers.len() != config.explorers.len() {
                continue;
            }
            if headers.windows(2).any(|pair| pair[0] != pair[1]) {
                problems.push(format!("the explorers disagree about block {height}"));
                continue;
            }
            let header = &headers[0];
            if msg.len() != 32 || header[36..68] != msg[..] {
                problems.push(format!("block {height} does not hold this proof's merkle root"));
                continue;
            }
            anchor.status = AnchorStatus::Anchored;
            anchor.block_height = Some(height);
            anchor.block_time = Some(i64::from(u32::from_le_bytes([header[68], header[69], header[70], header[71]])));
            anchor.last_error.clear();
            return;
        }
        anchor.last_error = format!("Pending verification: {}", problems.join("; "));
        anchor.attempts += 1;
        anchor.next_attempt = now + backoff(anchor.attempts);
    }

    /// The scheduler's step: the daily anchor, then every anchor that is due.
    pub(crate) fn anchor_maintenance(&self, config: &AnchorConfig, now: i64) {
        let Ok(state) = self.anchor_state() else { return };
        if !state.enabled {
            return;
        }
        if now - state.last_daily >= DAY {
            let _ = self.anchor_head(AnchorReason::Daily, config, now);
            let _lock = ANCHOR_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Ok(mut state) = self.anchor_state() {
                state.last_daily = now;
                let _ = self.save_anchor_state(&state);
            }
        }
        let _lock = ANCHOR_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Ok(mut state) = self.anchor_state() else { return };
        let net = Net::new(config);
        for anchor in state.anchors.iter_mut().filter(|anchor| anchor.next_attempt <= now) {
            match anchor.status {
                AnchorStatus::Queued => self.submit(anchor, config, &net, now),
                AnchorStatus::Pending => {
                    if anchor.calendars.len() < config.min_calendars {
                        self.submit(anchor, config, &net, now);
                    }
                    self.upgrade(anchor, &net, now);
                    // Reached a Bitcoin block: check it with the explorers now.
                    if anchor.status == AnchorStatus::Bitcoin {
                        self.verify_bitcoin(anchor, config, &net, now);
                    }
                }
                AnchorStatus::Bitcoin => self.verify_bitcoin(anchor, config, &net, now),
                AnchorStatus::Anchored => {}
            }
        }
        let _ = self.save_anchor_state(&state);
    }

    /// A folder anyone can check without ARXSHIP: blocks, public keys, each
    /// anchored block's text with its .ots proof, a checker, and a README.
    /// Event texts (which name files) only when asked for.
    pub(crate) fn export_chain_proof(&self, destination: &Path, include_events: bool, now: i64) -> Result<PathBuf, StorageError> {
        let failed = || StorageError::io("The proof could not be exported");
        let destination = destination.canonicalize().map_err(|_| StorageError::invalid_path("Choose an existing folder"))?;
        let vault = self.vault_root()?.canonicalize().map_err(|_| failed())?;
        if destination.starts_with(&vault) {
            return Err(StorageError::invalid_path("Export the proof outside the vault"));
        }
        let (blocks, events) = self.chain_files()?;
        let stamp = chrono::DateTime::from_timestamp(now, 0).map(|moment| moment.format("%Y%m%d-%H%M%S").to_string()).unwrap_or_default();
        let folder = destination.join(format!("ARXSHIP-chain-proof-{stamp}"));
        std::fs::create_dir(&folder).map_err(|_| StorageError::conflict("A proof folder with that time already exists"))?;
        std::fs::create_dir(folder.join("proofs")).map_err(|_| failed())?;
        let write = |name: &str, bytes: &[u8]| std::fs::write(folder.join(name), bytes).map_err(|_| failed());

        write("blocks.jsonl", (blocks.join("\n") + "\n").as_bytes())?;
        if include_events {
            write("events.jsonl", (events.join("\n") + "\n").as_bytes())?;
        }
        let keys: String = chain_keys(&blocks, &events)
            .iter()
            .map(|(block, id, key)| format!("{id} {key} block-{block}\n"))
            .collect();
        write("public-keys.txt", keys.as_bytes())?;

        let parsed: Vec<Block> = blocks.iter().filter_map(|line| serde_json::from_str(line).ok()).collect();
        let state = self.anchor_state()?;
        let mut rows = String::new();
        for anchor in &state.anchors {
            let (Some(block), Some(proof)) = (parsed.iter().find(|block| block.n == anchor.head), self.anchor_proof(anchor.head)) else {
                continue;
            };
            write(&format!("proofs/block-{}.txt", anchor.head), block_preimage(block).as_bytes())?;
            write(&format!("proofs/block-{}.txt.ots", anchor.head), &proof)?;
            rows.push_str(&format!("| #{} | {} | proofs/block-{}.txt.ots |\n", anchor.head, status_label(anchor), anchor.head));
        }
        write("verify_chain.py", VERIFY_SCRIPT.as_bytes())?;
        write("README.md", readme(parsed.len(), &rows, include_events).as_bytes())?;
        Ok(folder)
    }
}

fn fetch_header(net: &Net, explorer: &str, height: u64) -> Result<Vec<u8>, String> {
    let (status, body) = net.get_small(&format!("{explorer}/api/block-height/{height}"))?;
    let hash = String::from_utf8(body).map_err(|_| "a bad block hash".to_string())?.trim().to_ascii_lowercase();
    if status != 200 || hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("no block hash for block {height}"));
    }
    let (status, body) = net.get_small(&format!("{explorer}/api/block/{hash}/header"))?;
    let header = String::from_utf8(body).ok().and_then(|text| unhex(text.trim())).filter(|header| header.len() == 80);
    match header {
        Some(header) if status == 200 && block_hash_hex(&header) == hash => Ok(header),
        _ => Err(format!("no valid header for block {height}")),
    }
}

fn readme(blocks: usize, rows: &str, include_events: bool) -> String {
    let anchors = if rows.is_empty() { "No anchored blocks yet.\n".to_string() } else { format!("| Block | Status | Proof |\n|---|---|---|\n{rows}") };
    let events = if include_events {
        "`events.jsonl` holds each block's event text (it names files and actors). Its SHA-256 is each block's `event`."
    } else {
        "Event details were left out: they name files. The blocks hold only their SHA-256."
    };
    format!(
        "# ARXSHIP audit chain proof\n\n\
This folder lets anyone check an ARXSHIP Drive's audit chain without ARXSHIP.\n\n\
- `blocks.jsonl`: {blocks} blocks. Each has `n`, `time`, `event` (SHA-256 of the event text), `prev` (the previous block's hash), \
`key` (the signing key's id), `hash` and `sig` (Ed25519 over the hash text).\n\
- `public-keys.txt`: the device keys (key id, public key in hex, the block that introduced it).\n\
- {events}\n\
- `proofs/block-N.txt`: the exact text whose SHA-256 is block N's hash; `proofs/block-N.txt.ots`: its OpenTimestamps proof.\n\n\
## 1. Check the chain\n\n\
    python3 verify_chain.py\n\n\
It recomputes every hash as SHA-256 of `arxship-chain-v1\\nN\\nTIME\\nEVENT\\nPREV\\nKEY`, checks each link, and checks the \
signatures when the `cryptography` package is installed.\n\n\
## 2. Check the anchors in Bitcoin\n\n\
{anchors}\n\
With the OpenTimestamps client (`pip install opentimestamps-client`):\n\n\
    ots verify proofs/block-N.txt.ots\n\n\
`ots verify` asks a Bitcoin Core node for the block header. Without a node, run `ots info proofs/block-N.txt.ots`: \
it shows the Bitcoin block height and the merkle root the proof computes; compare that with the block's merkle root at two \
independent explorers (for example mempool.space and blockstream.info). ARXSHIP does the same with two explorers; \
a block it shows as \"Anchored\" was served identically by both.\n\n\
A \"Pending\" proof is not finished yet: `ots upgrade proofs/block-N.txt.ots` completes it once Bitcoin has confirmed it.\n\n\
## What this proves\n\n\
An anchored block, and every block before it, existed in this form no later than that Bitcoin block's time. \
It does not keep anyone who controls the Mac from reading files, and blocks after the newest anchor are not covered yet.\n"
    )
}

const VERIFY_SCRIPT: &str = r#"#!/usr/bin/env python3
"""Check an exported ARXSHIP audit chain: hashes, links, block texts, and
signatures (when the `cryptography` package is installed). Standard library
otherwise. Run it inside the exported folder."""
import hashlib, json, os, sys

blocks = [json.loads(line) for line in open("blocks.jsonl") if line.strip()]
keys = {}
for line in open("public-keys.txt"):
    parts = line.split()
    if len(parts) >= 2:
        keys[parts[0]] = bytes.fromhex(parts[1])
prev = "0" * 64
for index, block in enumerate(blocks):
    if block["n"] != index:
        sys.exit(f"block {index}: out of place")
    if block["prev"] != prev:
        sys.exit(f"block {index}: does not link to the block before it")
    text = f"arxship-chain-v1\n{block['n']}\n{block['time']}\n{block['event']}\n{block['prev']}\n{block['key']}"
    if hashlib.sha256(text.encode()).hexdigest() != block["hash"]:
        sys.exit(f"block {index}: hash does not match")
    proof_text = os.path.join("proofs", f"block-{index}.txt")
    if os.path.exists(proof_text) and open(proof_text, "rb").read() != text.encode():
        sys.exit(f"block {index}: {proof_text} differs from the block")
    prev = block["hash"]
print(f"links and hashes OK ({len(blocks)} blocks)")
try:
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
except ImportError:
    print("signatures not checked: pip install cryptography to check them")
    sys.exit(0)
for block in blocks:
    key = keys.get(block["key"])
    if key is None:
        sys.exit(f"block {block['n']}: signed by an unknown key")
    Ed25519PublicKey.from_public_bytes(key).verify(bytes.fromhex(block["sig"]), block["hash"].encode())
print("signatures OK")
"#;

#[cfg(test)]
#[path = "anchor_tests.rs"]
mod tests;
