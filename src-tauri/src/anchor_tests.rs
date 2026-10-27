//! B3 stage 2 tests: a local fake calendar and fake block explorers. No
//! real network is used.

use super::super::StorageBackend;
use super::*;
use crate::ots::{Attestation, DetachedFile, Op, Timestamp};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

type Routes = Arc<Mutex<HashMap<String, (u16, Vec<u8>)>>>;

/// A small HTTP/1.1 server: "METHOD /path" → (status, body); records requests.
struct Fake {
    url: String,
    routes: Routes,
    requests: Arc<Mutex<Vec<(String, Vec<u8>)>>>,
    stop: Arc<AtomicBool>,
}

impl Fake {
    fn start() -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let routes: Routes = Arc::default();
        let requests: Arc<Mutex<Vec<(String, Vec<u8>)>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (r, q, s) = (routes.clone(), requests.clone(), stop.clone());
        std::thread::spawn(move || {
            while !s.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => serve(stream, &r, &q),
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
                }
            }
        });
        Fake { url, routes, requests, stop }
    }

    fn route(&self, key: &str, status: u16, body: impl Into<Vec<u8>>) {
        self.routes.lock().unwrap().insert(key.to_string(), (status, body.into()));
    }

    fn requests(&self) -> Vec<(String, Vec<u8>)> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn serve(mut stream: TcpStream, routes: &Routes, requests: &Arc<Mutex<Vec<(String, Vec<u8>)>>>) {
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
    let mut data = Vec::new();
    let mut buffer = [0u8; 4096];
    let (head_end, length) = loop {
        let Ok(read) = stream.read(&mut buffer) else { return };
        if read == 0 {
            return;
        }
        data.extend_from_slice(&buffer[..read]);
        if let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..end]).to_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:").map(|value| value.trim().parse::<usize>().unwrap_or(0)))
                .unwrap_or(0);
            break (end + 4, length);
        }
    };
    while data.len() < head_end + length {
        let Ok(read) = stream.read(&mut buffer) else { return };
        if read == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..read]);
    }
    let line = String::from_utf8_lossy(&data[..head_end]).lines().next().unwrap_or_default().to_string();
    let key: String = line.split(' ').take(2).collect::<Vec<_>>().join(" ");
    requests.lock().unwrap().push((key.clone(), data[head_end..].to_vec()));
    let (status, body) = routes.lock().unwrap().get(&key).cloned().unwrap_or((404, b"not found".to_vec()));
    let _ = stream.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
    let _ = stream.write_all(&body);
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn vault(tag: &str) -> (std::path::PathBuf, LocalStorageBackend) {
    let root = std::env::temp_dir().join(format!(
        "arxship-anchor-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let backend = LocalStorageBackend::with_root(root.clone());
    backend.initialize().unwrap();
    for n in 1..=3u32 {
        backend
            .audit_drive_mutation(&format!("op=op_{n:032x} actor=\"tester\" drive=drive location=\"drive\" mutation=create_folder result=success path=\"F{n}\""))
            .unwrap();
    }
    (root, backend)
}

/// Two live calendars and one that never answers; two explorers.
fn config(calendars: &[&Fake], explorers: &[&Fake]) -> AnchorConfig {
    let mut list: Vec<String> = calendars.iter().map(|fake| fake.url.clone()).collect();
    list.push("http://127.0.0.1:9".into());
    AnchorConfig {
        calendars: list,
        explorers: explorers.iter().map(|fake| fake.url.clone()).collect(),
        min_calendars: 2,
        loopback_http: true,
    }
}

/// What a calendar answers to a submitted commitment: pending at itself.
fn pending_reply(calendar: &Fake, commitment: &[u8]) -> Vec<u8> {
    let mut stamp = Timestamp::new(commitment.to_vec());
    stamp.add_attestation(Attestation::Pending(calendar.url.clone()));
    stamp.serialize()
}

/// The commitment the anchor sent (the request body).
fn sent_commitment(calendar: &Fake) -> Vec<u8> {
    calendar.requests().into_iter().find(|(key, _)| key == "POST /digest").expect("submitted").1
}

/// A completed path from the commitment to a Bitcoin block, and its header.
fn bitcoin_path(commitment: &[u8], height: u64, time: u32) -> (Vec<u8>, Vec<u8>) {
    let mut upgrade = Timestamp::new(commitment.to_vec());
    let leaf = upgrade.add_op(Op::Prepend(vec![1; 4])).unwrap().add_op(Op::Sha256).unwrap();
    let merkle = leaf.msg.clone();
    leaf.add_attestation(Attestation::Bitcoin(height));
    let mut header = vec![0u8; 4];
    header.extend_from_slice(&[0x11; 32]);
    header.extend_from_slice(&merkle);
    header.extend_from_slice(&time.to_le_bytes());
    header.extend_from_slice(&[0u8; 8]);
    (upgrade.serialize(), header)
}

fn serve_header(explorer: &Fake, height: u64, header: &[u8]) {
    let mut hash: Vec<u8> = Sha256::digest(Sha256::digest(header)).to_vec();
    hash.reverse();
    explorer.route(&format!("GET /api/block-height/{height}"), 200, hex(&hash));
    explorer.route(&format!("GET /api/block/{}/header", hex(&hash)), 200, hex(header));
}

const NOW: i64 = 1_800_000_000;

#[test]
fn anchoring_is_off_until_turned_on() {
    let (root, backend) = vault("off");
    let calendar = Fake::start();
    let cfg = config(&[&calendar], &[]);
    let refused = backend.anchor_head(AnchorReason::Manual, &cfg, NOW).unwrap_err();
    assert!(refused.message.contains("Anchoring is off"), "{}", refused.message);
    backend.anchor_maintenance(&cfg, NOW + 90_000);
    assert!(calendar.requests().is_empty(), "nothing is sent while anchoring is off");
    assert!(!backend.anchor_state().unwrap().enabled);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_head_is_sent_as_one_hash_to_each_calendar_and_becomes_pending() {
    let (root, backend) = vault("submit");
    let (a, b) = (Fake::start(), Fake::start());
    let cfg = config(&[&a, &b], &[]);
    backend.set_anchoring(true).unwrap();
    // Calendars answer whatever commitment arrives: route it after the fact.
    a.route("POST /digest", 503, "busy");
    b.route("POST /digest", 503, "busy");
    let first = backend.anchor_head(AnchorReason::Manual, &cfg, NOW).unwrap();
    assert_eq!(first.anchors[0].status, "Pending Bitcoin", "queued until a calendar answers");
    let commitment = sent_commitment(&a);
    assert_eq!(commitment.len(), 32, "only a 32-byte hash is sent");
    assert_ne!(hex(&commitment), backend.verify_chain().unwrap().head, "a nonce hides the head itself");
    a.route("POST /digest", 200, pending_reply(&a, &commitment));
    b.route("POST /digest", 200, pending_reply(&b, &commitment));

    // Retried with backoff: not before its time, then sent again.
    backend.anchor_maintenance(&cfg, NOW + 60);
    assert_eq!(a.requests().len(), 1, "no retry before the backoff");
    backend.anchor_maintenance(&cfg, NOW + 3600);
    let state = backend.anchor_state().unwrap();
    let anchor = &state.anchors[0];
    assert_eq!(anchor.status, AnchorStatus::Pending);
    assert_eq!(anchor.calendars.len(), 2, "{anchor:?}");
    let proof = DetachedFile::parse(&backend.anchor_proof(anchor.head).unwrap()).unwrap();
    assert_eq!(hex(&proof.digest), anchor.head_hash);
    let pending = proof.timestamp.all_attestations().into_iter().filter(|(_, att)| matches!(att, Attestation::Pending(_))).count();
    assert_eq!(pending, 2);
    let view = backend.chain_view(None).unwrap();
    assert!(view.iter().all(|entry| entry.anchor == "Pending Bitcoin"), "{view:?}");

    // The same head is not sent again.
    let again = backend.anchor_head(AnchorReason::Manual, &cfg, NOW + 7200).unwrap();
    assert!(again.message.contains("already"), "{}", again.message);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_upgrade_to_a_bitcoin_block_is_anchored_only_when_two_explorers_agree() {
    let (root, backend) = vault("upgrade");
    let (a, b, explorer1, explorer2) = (Fake::start(), Fake::start(), Fake::start(), Fake::start());
    let cfg = config(&[&a, &b], &[&explorer1, &explorer2]);
    backend.set_anchoring(true).unwrap();
    a.route("POST /digest", 503, "");
    b.route("POST /digest", 503, "");
    backend.anchor_head(AnchorReason::Manual, &cfg, NOW).unwrap();
    let commitment = sent_commitment(&a);
    a.route("POST /digest", 200, pending_reply(&a, &commitment));
    b.route("POST /digest", 200, pending_reply(&b, &commitment));
    backend.anchor_maintenance(&cfg, NOW + 3600);

    // Not confirmed yet: the calendar answers 404.
    let upgrade_key = format!("GET /timestamp/{}", hex(&commitment));
    a.route(&upgrade_key, 404, "Pending confirmation in Bitcoin blockchain");
    backend.anchor_maintenance(&cfg, NOW + 7 * 3600);
    assert_eq!(backend.anchor_state().unwrap().anchors[0].status, AnchorStatus::Pending);

    // A broken answer is refused and changes nothing.
    a.route(&upgrade_key, 200, b"\x00\x05garbage".to_vec());
    backend.anchor_maintenance(&cfg, NOW + 14 * 3600);
    let state = backend.anchor_state().unwrap();
    assert_eq!(state.anchors[0].status, AnchorStatus::Pending);
    assert!(state.anchors[0].last_error.contains("proof"), "{}", state.anchors[0].last_error);

    // Confirmed: the path ends in block 860000, but the explorers disagree.
    let (path, header) = bitcoin_path(&commitment, 860_000, 1_790_000_000);
    a.route(&upgrade_key, 200, path);
    serve_header(&explorer1, 860_000, &header);
    let mut other = header.clone();
    other[68] ^= 1;
    serve_header(&explorer2, 860_000, &other);
    backend.anchor_maintenance(&cfg, NOW + 30 * 3600);
    let state = backend.anchor_state().unwrap();
    assert_eq!(state.anchors[0].status, AnchorStatus::Bitcoin, "not anchored while the explorers disagree");
    assert!(backend.chain_view(None).unwrap().iter().all(|entry| entry.anchor == "Pending verification"));

    // One explorer down: still not anchored.
    explorer2.routes.lock().unwrap().clear();
    backend.anchor_maintenance(&cfg, NOW + 60 * 3600);
    assert_eq!(backend.anchor_state().unwrap().anchors[0].status, AnchorStatus::Bitcoin);

    // Both agree on a header whose merkle root is not the proof's: not anchored.
    let mut wrong = header.clone();
    wrong[40] ^= 1;
    serve_header(&explorer1, 860_000, &wrong);
    serve_header(&explorer2, 860_000, &wrong);
    backend.anchor_maintenance(&cfg, NOW + 75 * 3600);
    let state = backend.anchor_state().unwrap();
    assert_eq!(state.anchors[0].status, AnchorStatus::Bitcoin);
    assert!(state.anchors[0].last_error.contains("merkle root"), "{}", state.anchors[0].last_error);

    // Both serve the same header whose merkle root is the proof's message.
    serve_header(&explorer1, 860_000, &header);
    serve_header(&explorer2, 860_000, &header);
    backend.anchor_maintenance(&cfg, NOW + 90 * 3600);
    let state = backend.anchor_state().unwrap();
    assert_eq!(state.anchors[0].status, AnchorStatus::Anchored);
    assert_eq!(state.anchors[0].block_height, Some(860_000));
    let view = backend.chain_view(None).unwrap();
    assert!(view.iter().all(|entry| entry.anchor == "Anchored in Bitcoin block #860000 (2026-09-21)"), "{view:?}");
    let proof = DetachedFile::parse(&backend.anchor_proof(state.anchors[0].head).unwrap()).unwrap();
    assert!(proof.timestamp.all_attestations().iter().any(|(_, att)| *att == Attestation::Bitcoin(860_000)), "the complete proof is kept");

    // A newer block is Local only until it is anchored itself.
    backend
        .audit_drive_mutation("op=op_99 actor=\"tester\" drive=drive location=\"drive\" mutation=create_folder result=success path=\"Later\"")
        .unwrap();
    let view = backend.chain_view(None).unwrap();
    assert_eq!(view[0].anchor, "Local only");
    assert!(view[1].anchor.starts_with("Anchored"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn only_configured_hosts_are_contacted() {
    let calendar = Fake::start();
    let cfg = config(&[&calendar], &[]);
    let net = Net::new(&cfg);
    assert!(net.get(&format!("{}/timestamp/00", calendar.url)).is_ok());
    for refused in [
        "https://evil.example.com/digest",
        "http://example.com/digest",
        "http://127.0.0.1:1/digest",
        "ftp://127.0.0.1/x",
        "https://alice.btc.calendar.opentimestamps.org.evil.com/digest",
    ] {
        let error = net.get(refused).unwrap_err();
        assert!(error.contains("not on the list"), "{refused}: {error}");
    }
    // A redirect is never followed off the list.
    calendar.route("GET /moved", 302, "");
    assert!(net.get(&format!("{}/moved", calendar.url)).unwrap().0 == 302);
    // Production: HTTPS only, at least two calendars and two explorers.
    let production = AnchorConfig::production();
    assert!(production.calendars.len() >= 2 && production.explorers.len() >= 2);
    assert!(production.calendars.iter().chain(&production.explorers).all(|url| url.starts_with("https://")));
    assert!(!production.loopback_http);
    assert!(AnchorConfig::parse(r#"{"calendars":["http://x.org"],"explorers":["https://a","https://b"],"min_calendars":1}"#).is_err());
}

#[test]
fn a_hostile_calendar_answer_is_refused() {
    let (root, backend) = vault("hostile");
    let (a, b) = (Fake::start(), Fake::start());
    let cfg = config(&[&a, &b], &[]);
    backend.set_anchoring(true).unwrap();
    a.route("POST /digest", 200, vec![0xffu8; 20_000]);
    b.route("POST /digest", 200, "<html>hello</html>");
    backend.anchor_head(AnchorReason::Manual, &cfg, NOW).unwrap();
    let state = backend.anchor_state().unwrap();
    assert!(state.anchors[0].calendars.is_empty(), "nothing accepted");
    assert!(backend.anchor_proof(state.anchors[0].head).is_none(), "no proof from garbage");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_daily_anchor_runs_at_most_once_a_day_and_only_for_a_new_head() {
    let (root, backend) = vault("daily");
    let (a, b) = (Fake::start(), Fake::start());
    let cfg = config(&[&a, &b], &[]);
    backend.set_anchoring(true).unwrap();
    a.route("POST /digest", 503, "");
    b.route("POST /digest", 503, "");
    backend.anchor_maintenance(&cfg, NOW);
    assert_eq!(backend.anchor_state().unwrap().anchors.len(), 1, "the first run anchors");
    backend
        .audit_drive_mutation("op=op_98 actor=\"tester\" drive=drive location=\"drive\" mutation=create_folder result=success path=\"New\"")
        .unwrap();
    backend.anchor_maintenance(&cfg, NOW + 3 * 3600);
    assert_eq!(backend.anchor_state().unwrap().anchors.len(), 1, "not again within a day");
    backend.anchor_maintenance(&cfg, NOW + 25 * 3600);
    assert_eq!(backend.anchor_state().unwrap().anchors.len(), 2, "a day later, for the new head");
    backend.anchor_maintenance(&cfg, NOW + 50 * 3600);
    assert_eq!(backend.anchor_state().unwrap().anchors.len(), 2, "no new head, no new anchor");
    // A backup or Anchor now does not wait for the day, but needs a new head.
    backend
        .audit_drive_mutation("op=op_97 actor=\"tester\" drive=drive location=\"drive\" mutation=backup result=success file=\"x\"")
        .unwrap();
    backend.anchor_head(AnchorReason::Backup, &cfg, NOW + 50 * 3600 + 10).unwrap();
    assert_eq!(backend.anchor_state().unwrap().anchors.len(), 3);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_broken_chain_is_never_anchored() {
    let (root, backend) = vault("broken");
    let calendar = Fake::start();
    let cfg = config(&[&calendar], &[]);
    backend.set_anchoring(true).unwrap();
    let blocks = root.join("metadata/chain/blocks.jsonl");
    let text = std::fs::read_to_string(&blocks).unwrap().replace("\"time\":\"20", "\"time\":\"19");
    std::fs::write(&blocks, text).unwrap();
    let refused = backend.anchor_head(AnchorReason::Manual, &cfg, NOW).unwrap_err();
    assert!(refused.message.contains("Verify Chain"), "{}", refused.message);
    assert!(calendar.requests().is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_exported_proof_can_be_checked_without_arxship() {
    let (root, backend) = vault("export");
    let (a, b) = (Fake::start(), Fake::start());
    let cfg = config(&[&a, &b], &[]);
    backend.set_anchoring(true).unwrap();
    a.route("POST /digest", 503, "");
    b.route("POST /digest", 503, "");
    backend.anchor_head(AnchorReason::Manual, &cfg, NOW).unwrap();
    let commitment = sent_commitment(&a);
    a.route("POST /digest", 200, pending_reply(&a, &commitment));
    b.route("POST /digest", 200, pending_reply(&b, &commitment));
    backend.anchor_maintenance(&cfg, NOW + 3600);
    let head = backend.anchor_state().unwrap().anchors[0].head;

    let outside = std::env::temp_dir().join(format!("arxship-export-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    let folder = backend.export_chain_proof(&outside, false, NOW).unwrap();
    let names: Vec<String> = walk(&folder);
    for expected in ["README.md", "public-keys.txt", "blocks.jsonl", "verify_chain.py", &format!("proofs/block-{head}.txt"), &format!("proofs/block-{head}.txt.ots")] {
        assert!(names.contains(&expected.to_string()), "{expected} in {names:?}");
    }
    assert!(!names.contains(&"events.jsonl".to_string()), "event details are left out by default");
    let everything: String = names.iter().map(|name| std::fs::read_to_string(folder.join(name)).unwrap_or_default()).collect();
    assert!(!everything.contains("F1") && !everything.contains("tester"), "no names or actors without event details");
    // The proof is over the block file: ots verify block-N.txt.ots finds it.
    let block = std::fs::read(folder.join(format!("proofs/block-{head}.txt"))).unwrap();
    let proof = DetachedFile::parse(&std::fs::read(folder.join(format!("proofs/block-{head}.txt.ots"))).unwrap()).unwrap();
    assert_eq!(proof.digest.to_vec(), Sha256::digest(&block).to_vec());
    let readme = std::fs::read_to_string(folder.join("README.md")).unwrap();
    assert!(readme.contains("ots verify") && readme.contains("Pending"), "{readme}");

    let with_events = backend.export_chain_proof(&outside, true, NOW + 5).unwrap();
    assert!(walk(&with_events).contains(&"events.jsonl".to_string()));
    // Never into the vault.
    assert!(backend.export_chain_proof(&root.join("documents"), false, NOW + 10).is_err());

    // The standalone checker agrees (python3 is on every Mac and CI runner).
    if let Ok(output) = std::process::Command::new("python3").arg("-I").arg(folder.join("verify_chain.py")).current_dir(&folder).output() {
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && text.contains("links and hashes OK"), "{text} {}", String::from_utf8_lossy(&output.stderr));
    }
    let _ = std::fs::remove_dir_all(outside);
    let _ = std::fs::remove_dir_all(root);
}

fn walk(folder: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                found.push(path.strip_prefix(folder).unwrap().to_string_lossy().to_string());
            }
        }
    }
    found
}

/// Local only: the real calendars and the reference client. CI has no
/// network for this, so it is skipped there explicitly (cargo test --ignored).
#[test]
#[ignore = "network: sends one random 32-byte hash to the real OpenTimestamps calendars; run locally with: cargo test --lib real_calendars -- --ignored"]
fn real_calendars_accept_a_hash_and_the_reference_client_reads_the_proof() {
    let (root, backend) = vault("real");
    let config = AnchorConfig::production();
    backend.set_anchoring(true).unwrap();
    let report = backend.anchor_head(AnchorReason::Manual, &config, chrono::Utc::now().timestamp()).unwrap();
    let state = backend.anchor_state().unwrap();
    assert_eq!(state.anchors[0].status, AnchorStatus::Pending, "{report:?}");
    assert!(state.anchors[0].calendars.len() >= 2, "{:?}", state.anchors[0]);
    let proof_path = root.join("metadata/chain/proofs").join(format!("block-{}.ots", state.anchors[0].head));
    let python = std::env::var("ARXSHIP_OTS_PYTHON").unwrap_or_else(|_| "../backend/.venv/bin/python".into());
    let script = r#"
import sys
from opentimestamps.core.timestamp import DetachedTimestampFile
from opentimestamps.core.serialize import BytesDeserializationContext
from opentimestamps.core.notary import PendingAttestation
from opentimestamps.calendar import RemoteCalendar, CommitmentNotFoundError
proof = DetachedTimestampFile.deserialize(BytesDeserializationContext(open(sys.argv[1], "rb").read()))
pending = [(msg, att) for msg, att in proof.timestamp.all_attestations() if isinstance(att, PendingAttestation)]
assert len(pending) >= 2, pending
msg, att = pending[0]
try:
    RemoteCalendar(att.uri).get_timestamp(msg)
    print("calendar already has a timestamp")
except CommitmentNotFoundError:
    print("calendar knows the commitment: pending")
print(f"reference client read {len(pending)} pending attestations")
"#;
    let output = std::process::Command::new(&python).arg("-I").arg("-c").arg(script).arg(&proof_path).output().expect("the reference library's python");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}\n{}", String::from_utf8_lossy(&output.stderr));
    assert!(text.contains("pending attestations"), "{text}");
    println!("{text}");
    let _ = std::fs::remove_dir_all(root);
}
