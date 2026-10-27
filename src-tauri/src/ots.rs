//! OpenTimestamps proofs (B3 stage 2), written for ARXSHIP: the `.ots`
//! format of python-opentimestamps (the reference), byte for byte, with a
//! strict reader. Only what Bitcoin calendars use is supported: append,
//! prepend, reverse, hexlify, SHA-256 and RIPEMD-160 (early proofs); pending (calendar) and Bitcoin
//! block header attestations, other attestations kept as unknown. Anything
//! else, a proof over 64 KiB, deeper than 256 operations, with more than
//! 1,000 parts, an over-long field, a malformed number or calendar address,
//! or bytes after the end, is refused with a reason.
//!
//! A test checks that the same proof built with the reference library gives
//! the same bytes (backend/test_ots_crosscheck.py, tests/fixtures/ots).

use sha2::{Digest, Sha256};
use std::cmp::Ordering;

pub const MAX_PROOF_BYTES: usize = 64 * 1024;
const MAGIC: &[u8] = b"\x00OpenTimestamps\x00\x00Proof\x00\xbf\x89\xe2\xe8\x84\xe8\x92\x94";
const MAJOR_VERSION: u8 = 1;
const MAX_DEPTH: usize = 256;
const MAX_PARTS: usize = 1000;
const MAX_MSG: usize = 4096;
const MAX_PAYLOAD: usize = 8192;
const MAX_URI: usize = 1000;
const URI_CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._/:";
const PENDING_TAG: [u8; 8] = [0x83, 0xdf, 0xe3, 0x0d, 0x2e, 0xf9, 0x0c, 0x8e];
const BITCOIN_TAG: [u8; 8] = [0x05, 0x88, 0x96, 0x0d, 0x73, 0xd7, 0x19, 0x01];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtsError(pub String);

fn error(reason: &str) -> OtsError {
    OtsError(reason.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Append(Vec<u8>),
    Prepend(Vec<u8>),
    Reverse,
    Hexlify,
    Sha256,
    Ripemd160,
}

impl Op {
    fn tag(&self) -> u8 {
        match self {
            Op::Append(_) => 0xf0,
            Op::Prepend(_) => 0xf1,
            Op::Reverse => 0xf2,
            Op::Hexlify => 0xf3,
            Op::Sha256 => 0x08,
            Op::Ripemd160 => 0x03,
        }
    }

    fn argument(&self) -> &[u8] {
        match self {
            Op::Append(argument) | Op::Prepend(argument) => argument,
            _ => &[],
        }
    }

    /// The reference orders operations by tag, then argument.
    fn order(&self, other: &Op) -> Ordering {
        (self.tag(), self.argument()).cmp(&(other.tag(), other.argument()))
    }

    pub fn apply(&self, msg: &[u8]) -> Result<Vec<u8>, OtsError> {
        if msg.len() > MAX_MSG {
            return Err(error("A proof message is too long"));
        }
        let result = match self {
            Op::Append(argument) => [msg, argument.as_slice()].concat(),
            Op::Prepend(argument) => [argument.as_slice(), msg].concat(),
            Op::Reverse if !msg.is_empty() => msg.iter().rev().copied().collect(),
            Op::Hexlify if !msg.is_empty() && msg.len() <= MAX_MSG / 2 => {
                msg.iter().map(|byte| format!("{byte:02x}")).collect::<String>().into_bytes()
            }
            Op::Sha256 => Sha256::digest(msg).to_vec(),
            Op::Ripemd160 => {
                use ripemd::Digest as _;
                ripemd::Ripemd160::digest(msg).to_vec()
            }
            _ => return Err(error("A proof operation has nothing to work on")),
        };
        if result.len() > MAX_MSG {
            return Err(error("A proof operation result is too long"));
        }
        Ok(result)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Attestation {
    /// A calendar that will complete the proof later.
    Pending(String),
    /// The message is the merkle root of this Bitcoin block (internal byte order).
    Bitcoin(u64),
    Unknown([u8; 8], Vec<u8>),
}

impl Attestation {
    fn tag(&self) -> [u8; 8] {
        match self {
            Attestation::Pending(_) => PENDING_TAG,
            Attestation::Bitcoin(_) => BITCOIN_TAG,
            Attestation::Unknown(tag, _) => *tag,
        }
    }

    fn payload(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Attestation::Pending(uri) => write_varbytes(&mut out, uri.as_bytes()),
            Attestation::Bitcoin(height) => write_varuint(&mut out, *height),
            Attestation::Unknown(_, payload) => out.extend_from_slice(payload),
        }
        out
    }

    /// The reference: same kind by URI, height, or (tag, payload); else by tag.
    fn order(&self, other: &Attestation) -> Ordering {
        match (self, other) {
            (Attestation::Pending(a), Attestation::Pending(b)) => a.cmp(b),
            (Attestation::Bitcoin(a), Attestation::Bitcoin(b)) => a.cmp(b),
            (Attestation::Unknown(ta, pa), Attestation::Unknown(tb, pb)) => (ta, pa).cmp(&(tb, pb)),
            _ => self.tag().cmp(&other.tag()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timestamp {
    pub msg: Vec<u8>,
    /// Kept in the reference's order, without repeats.
    pub attestations: Vec<Attestation>,
    /// Kept in the reference's order; one child per operation.
    pub ops: Vec<(Op, Timestamp)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetachedFile {
    /// SHA-256 of the stamped file (for ARXSHIP: the chain head's preimage).
    pub digest: [u8; 32],
    pub timestamp: Timestamp,
}

fn write_varuint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn write_varbytes(out: &mut Vec<u8>, bytes: &[u8]) {
    write_varuint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    parts: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0, parts: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], OtsError> {
        let end = self.at.checked_add(count).filter(|end| *end <= self.bytes.len()).ok_or_else(|| error("The proof ends early"))?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn byte(&mut self) -> Result<u8, OtsError> {
        Ok(self.take(1)?[0])
    }

    /// LEB128, at most 9 bytes (63 bits), as the reference reads it.
    fn varuint(&mut self) -> Result<u64, OtsError> {
        let mut value = 0u64;
        for index in 0..9 {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << (7 * index);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(error("A number in the proof is malformed"))
    }

    fn varbytes(&mut self, max: usize, min: usize) -> Result<&'a [u8], OtsError> {
        let length = self.varuint()?;
        if length > max as u64 {
            return Err(error("A field in the proof is too long"));
        }
        if length < min as u64 {
            return Err(error("A field in the proof is too short"));
        }
        self.take(length as usize)
    }

    fn end(&self) -> Result<(), OtsError> {
        if self.at == self.bytes.len() {
            Ok(())
        } else {
            Err(error("The proof has trailing data after its end"))
        }
    }

    fn attestation(&mut self) -> Result<Attestation, OtsError> {
        let tag: [u8; 8] = self.take(8)?.try_into().map_err(|_| error("The proof ends early"))?;
        let payload = self.varbytes(MAX_PAYLOAD, 0)?;
        let mut inner = Reader::new(payload);
        let attestation = match tag {
            PENDING_TAG => {
                let uri = inner.varbytes(MAX_URI, 0)?;
                if !uri.iter().all(|byte| URI_CHARS.contains(byte)) {
                    return Err(error("A calendar address in the proof has characters no calendar uses"));
                }
                Attestation::Pending(String::from_utf8(uri.to_vec()).map_err(|_| error("A calendar address in the proof is not text"))?)
            }
            BITCOIN_TAG => Attestation::Bitcoin(inner.varuint()?),
            _ => return Ok(Attestation::Unknown(tag, payload.to_vec())),
        };
        inner.end()?;
        Ok(attestation)
    }

    fn op(&mut self, tag: u8) -> Result<Op, OtsError> {
        Ok(match tag {
            0xf0 => Op::Append(self.varbytes(MAX_MSG, 1)?.to_vec()),
            0xf1 => Op::Prepend(self.varbytes(MAX_MSG, 1)?.to_vec()),
            0xf2 => Op::Reverse,
            0xf3 => Op::Hexlify,
            0x08 => Op::Sha256,
            0x03 => Op::Ripemd160,
            _ => return Err(error("The proof uses an unsupported operation")),
        })
    }

    fn timestamp(&mut self, msg: Vec<u8>, depth: usize) -> Result<Timestamp, OtsError> {
        if depth == 0 {
            return Err(error("The proof is too deep"));
        }
        let mut stamp = Timestamp::new(msg);
        let mut tag = self.byte()?;
        while tag == 0xff {
            let next = self.byte()?;
            self.element(&mut stamp, next, depth)?;
            tag = self.byte()?;
        }
        self.element(&mut stamp, tag, depth)?;
        Ok(stamp)
    }

    fn element(&mut self, stamp: &mut Timestamp, tag: u8, depth: usize) -> Result<(), OtsError> {
        self.parts += 1;
        if self.parts > MAX_PARTS {
            return Err(error("The proof is too large (too many parts)"));
        }
        if tag == 0x00 {
            let attestation = self.attestation()?;
            stamp.add_attestation(attestation);
        } else {
            let op = self.op(tag)?;
            let result = op.apply(&stamp.msg)?;
            let child = self.timestamp(result, depth - 1)?;
            stamp.add_op(op)?.merge(&child)?;
        }
        Ok(())
    }
}

impl Timestamp {
    pub fn new(msg: Vec<u8>) -> Self {
        Self { msg, attestations: Vec::new(), ops: Vec::new() }
    }

    /// The child for `op` (made if new), in the reference's order.
    pub fn add_op(&mut self, op: Op) -> Result<&mut Timestamp, OtsError> {
        let index = match self.ops.iter().position(|(existing, _)| *existing == op) {
            Some(index) => index,
            None => {
                let child = Timestamp::new(op.apply(&self.msg)?);
                let at = self.ops.partition_point(|(existing, _)| existing.order(&op) == Ordering::Less);
                self.ops.insert(at, (op, child));
                at
            }
        };
        Ok(&mut self.ops[index].1)
    }

    pub fn add_attestation(&mut self, attestation: Attestation) {
        if !self.attestations.contains(&attestation) {
            let at = self.attestations.partition_point(|existing| existing.order(&attestation) == Ordering::Less);
            self.attestations.insert(at, attestation);
        }
    }

    /// A calendar's answer for `msg`: one whole timestamp, nothing after it.
    pub fn parse(bytes: &[u8], msg: &[u8]) -> Result<Self, OtsError> {
        if bytes.len() > MAX_PROOF_BYTES {
            return Err(error("The proof is too large"));
        }
        let mut reader = Reader::new(bytes);
        let stamp = reader.timestamp(msg.to_vec(), MAX_DEPTH)?;
        reader.end()?;
        Ok(stamp)
    }

    /// The reference's serialisation (python-opentimestamps Timestamp.serialize);
    /// the app writes whole files, tests build calendar answers with it.
    #[cfg(test)]
    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut Vec<u8>) {
        let write_attestation = |out: &mut Vec<u8>, attestation: &Attestation| {
            out.extend_from_slice(&attestation.tag());
            write_varbytes(out, &attestation.payload());
        };
        let count = self.attestations.len();
        if count > 1 {
            for attestation in &self.attestations[..count - 1] {
                out.extend_from_slice(&[0xff, 0x00]);
                write_attestation(out, attestation);
            }
        }
        if self.ops.is_empty() {
            if let Some(last) = self.attestations.last() {
                out.push(0x00);
                write_attestation(out, last);
            }
            return;
        }
        if let Some(last) = self.attestations.last() {
            out.extend_from_slice(&[0xff, 0x00]);
            write_attestation(out, last);
        }
        for (index, (op, child)) in self.ops.iter().enumerate() {
            if index + 1 < self.ops.len() {
                out.push(0xff);
            }
            out.push(op.tag());
            if matches!(op, Op::Append(_) | Op::Prepend(_)) {
                write_varbytes(out, op.argument());
            }
            child.write(out);
        }
    }

    /// Add what `other` (for the same message) has and this lacks.
    pub fn merge(&mut self, other: &Timestamp) -> Result<(), OtsError> {
        if self.msg != other.msg {
            return Err(error("A proof part is for a different message"));
        }
        for attestation in &other.attestations {
            self.add_attestation(attestation.clone());
        }
        for (op, child) in &other.ops {
            self.add_op(op.clone())?.merge(child)?;
        }
        Ok(())
    }

    /// The part of the proof whose message is `msg`.
    pub fn node_mut(&mut self, msg: &[u8]) -> Option<&mut Timestamp> {
        if self.msg == msg {
            return Some(self);
        }
        self.ops.iter_mut().find_map(|(_, child)| child.node_mut(msg))
    }

    /// Every attestation with the message it attests.
    pub fn all_attestations(&self) -> Vec<(Vec<u8>, Attestation)> {
        let mut found: Vec<(Vec<u8>, Attestation)> =
            self.attestations.iter().map(|attestation| (self.msg.clone(), attestation.clone())).collect();
        for (_, child) in &self.ops {
            found.extend(child.all_attestations());
        }
        found
    }
}

impl DetachedFile {
    pub fn parse(bytes: &[u8]) -> Result<Self, OtsError> {
        if bytes.len() > MAX_PROOF_BYTES {
            return Err(error("The proof is too large"));
        }
        let mut reader = Reader::new(bytes);
        if reader.take(MAGIC.len()).ok() != Some(MAGIC) {
            return Err(error("This is not an OpenTimestamps proof"));
        }
        if reader.byte()? != MAJOR_VERSION {
            return Err(error("This proof's format version is not supported"));
        }
        if reader.byte()? != 0x08 {
            return Err(error("Only proofs of a SHA-256 file hash are supported"));
        }
        let digest: [u8; 32] = reader.take(32)?.try_into().map_err(|_| error("The proof ends early"))?;
        let timestamp = reader.timestamp(digest.to_vec(), MAX_DEPTH)?;
        reader.end()?;
        Ok(Self { digest, timestamp })
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.push(MAJOR_VERSION);
        out.push(0x08);
        out.extend_from_slice(&self.digest);
        self.timestamp.write(&mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    const GOLDEN: &[u8] = include_bytes!("../tests/fixtures/ots/arxship-golden.ots");
    const HELLO: &[u8] = include_bytes!("../tests/fixtures/ots/hello-world.txt.ots");
    const HELLO_TXT: &[u8] = include_bytes!("../tests/fixtures/ots/hello-world.txt");

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The proof backend/test_ots_crosscheck.py builds with the reference library.
    fn golden() -> DetachedFile {
        let head: [u8; 32] = Sha256::digest(b"arxship golden head").into();
        let mut stamp = Timestamp::new(head.to_vec());
        let commitment = stamp.add_op(Op::Append((0u8..16).collect())).unwrap().add_op(Op::Sha256).unwrap();
        commitment.add_attestation(Attestation::Pending("https://bob.btc.calendar.opentimestamps.org".into()));
        commitment.add_attestation(Attestation::Pending("https://alice.btc.calendar.opentimestamps.org".into()));
        let leaf = commitment
            .add_op(Op::Prepend(vec![1; 4])).unwrap()
            .add_op(Op::Sha256).unwrap()
            .add_op(Op::Append(vec![2; 3])).unwrap()
            .add_op(Op::Sha256).unwrap();
        leaf.add_attestation(Attestation::Bitcoin(800_000));
        DetachedFile { digest: head, timestamp: stamp }
    }

    #[test]
    fn a_proof_is_byte_for_byte_what_the_reference_library_writes() {
        assert_eq!(golden().serialize(), GOLDEN, "same bytes as python-opentimestamps");
        let parsed = DetachedFile::parse(GOLDEN).unwrap();
        assert_eq!(parsed, golden());
        assert_eq!(parsed.serialize(), GOLDEN);
        let kinds: Vec<_> = parsed.timestamp.all_attestations().into_iter().map(|(_, attestation)| attestation).collect();
        assert_eq!(kinds.len(), 3);
        assert!(kinds.contains(&Attestation::Bitcoin(800_000)));
    }

    #[test]
    fn the_official_example_parses_to_its_bitcoin_block() {
        let proof = DetachedFile::parse(HELLO).unwrap();
        assert_eq!(proof.digest.to_vec(), Sha256::digest(HELLO_TXT).to_vec());
        let bitcoin: Vec<_> = proof
            .timestamp
            .all_attestations()
            .into_iter()
            .filter_map(|(msg, attestation)| matches!(attestation, Attestation::Bitcoin(_)).then(|| (hex(&msg), attestation)))
            .collect();
        assert_eq!(bitcoin, vec![("007ee445d23ad061af4a36b809501fab1ac4f2d7e7a739817dd0cbb7ec661b8a".to_string(), Attestation::Bitcoin(358_391))]);
        assert_eq!(proof.serialize(), HELLO, "re-serialised unchanged");
    }

    #[test]
    fn merging_an_upgrade_grafts_it_at_its_message() {
        let mut proof = golden();
        let commitment = proof.timestamp.ops[0].1.ops[0].1.msg.clone();
        let mut upgrade = Timestamp::new(commitment.clone());
        upgrade.add_op(Op::Prepend(vec![9; 2])).unwrap().add_op(Op::Sha256).unwrap().add_attestation(Attestation::Bitcoin(900_001));
        proof.timestamp.node_mut(&commitment).unwrap().merge(&upgrade).unwrap();
        let heights: Vec<_> = proof
            .timestamp
            .all_attestations()
            .into_iter()
            .filter_map(|(_, attestation)| match attestation { Attestation::Bitcoin(height) => Some(height), _ => None })
            .collect();
        assert_eq!(heights.len(), 2);
        assert!(proof.timestamp.node_mut(&commitment).unwrap().merge(&Timestamp::new(vec![0; 32])).is_err(), "a different message is refused");
        assert_eq!(DetachedFile::parse(&proof.serialize()).unwrap(), proof);
    }

    fn refused(bytes: &[u8], why: &str) {
        match DetachedFile::parse(bytes) {
            Err(OtsError(reason)) => assert!(reason.contains(why), "{why}: got {reason}"),
            Ok(_) => panic!("accepted: {why}"),
        }
    }

    #[test]
    fn broken_or_hostile_proofs_are_refused() {
        refused(&GOLDEN[..GOLDEN.len() - 1], "ends early");
        refused(&[GOLDEN, b"x"].concat(), "trailing");
        refused(&[b"\x01".as_slice(), &GOLDEN[1..]].concat(), "not an OpenTimestamps proof");
        let mut version = GOLDEN.to_vec();
        version[31] = 2;
        refused(&version, "version");
        let mut sha1 = GOLDEN.to_vec();
        sha1[32] = 0x02;
        refused(&sha1, "SHA-256");
        refused(&vec![0u8; 70 * 1024], "too large");

        let header = &GOLDEN[..65];
        // A chain of 300 appends is deeper than any real proof.
        let mut deep = header.to_vec();
        for _ in 0..300 {
            deep.extend_from_slice(&[0xf0, 0x01, 0x41]);
        }
        deep.extend_from_slice(&[0x00, 0x05, 0x88, 0x96, 0x0d, 0x73, 0xd7, 0x19, 0x01, 0x01, 0x00]);
        refused(&deep, "too deep");
        // A 10-byte varuint, an argument over 4096 bytes, an unknown op.
        refused(&[header, &[0xf0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]].concat(), "number");
        refused(&[header, &[0xf0, 0x81, 0x40]].concat(), "too long");
        refused(&[header, &[0x67]].concat(), "unsupported");
        // A pending URI with a character no calendar uses.
        let mut uri = header.to_vec();
        uri.extend_from_slice(&[0x00, 0x83, 0xdf, 0xe3, 0x0d, 0x2e, 0xf9, 0x0c, 0x8e, 0x06, 0x05]);
        uri.extend_from_slice(b"a b\"c");
        refused(&uri, "address");
        // Many siblings: a node limit stops a wide bomb.
        let mut wide = header.to_vec();
        for index in 0..5000u32 {
            wide.push(0xff);
            wide.extend_from_slice(&[0xf0, 0x04]);
            wide.extend_from_slice(&index.to_be_bytes());
            wide.extend_from_slice(&[0x00, 0x05, 0x88, 0x96, 0x0d, 0x73, 0xd7, 0x19, 0x01, 0x01, 0x00]);
        }
        refused(&wide, "too large");
    }

    #[test]
    fn a_calendar_reply_parses_only_as_a_whole_timestamp() {
        let commitment = vec![7u8; 32];
        let mut reply = Timestamp::new(commitment.clone());
        reply.add_attestation(Attestation::Pending("https://alice.btc.calendar.opentimestamps.org".into()));
        let bytes = reply.serialize();
        assert_eq!(Timestamp::parse(&bytes, &commitment).unwrap(), reply);
        assert!(Timestamp::parse(&[bytes.as_slice(), b"\x00"].concat(), &commitment).is_err(), "trailing bytes");
        assert!(Timestamp::parse(&[], &commitment).is_err(), "empty");
        assert!(Timestamp::parse(b"<html>busy</html>", &commitment).is_err());
    }
}
