//! L1 recovery phrase: 24 English BIP39 words (+ an optional passphrase)
//! from which ARXSHIP derives its keys. The phrase itself is never stored.
//!
//!   words → BIP39 seed (PBKDF2-HMAC-SHA512, 2048 rounds, "mnemonic"+passphrase)
//!         → with a passphrase: Argon2id (64 MiB, 3 passes, 1 lane; frozen)
//!         → HKDF-SHA256 extract (salt "ARXSHIP L1 v1") → one expand per label
//!
//! Data keys (Private Vault, blocks) are random and only WRAPPED with a key
//! encryption key from a `kek` label (XChaCha20-Poly1305, the label as
//! associated data), so a new phrase re-wraps them without re-encrypting
//! data. Backups use age, whose file key is random per file, for the X25519
//! identity of the backup KEK. The chain and node signing keys are derived
//! directly (a change of key is cross-signed). The labels are versioned and
//! never change; the vectors in tests/fixtures/l1 are frozen and checked by
//! this file and by an independent implementation (backend/test_l1_vectors.py).

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

pub const LABEL_KEK_PRIVATE_VAULT: &str = "arxship/v1/kek/private-vault";
pub const LABEL_KEK_BLOCKS: &str = "arxship/v1/kek/blocks";
pub const LABEL_KEK_BACKUP: &str = "arxship/v1/kek/backup";
pub const LABEL_SIGN_CHAIN: &str = "arxship/v1/sign/chain";
pub const LABEL_SIGN_NODE: &str = "arxship/v1/sign/node";
pub const LABEL_ACCOUNT_RECOVERY: &str = "arxship/v1/account-recovery";
pub const LABEL_CHECK: &str = "arxship/v1/check";
/// Labels whose key wraps data keys.
const WRAPPING_LABELS: [&str; 2] = [LABEL_KEK_PRIVATE_VAULT, LABEL_KEK_BLOCKS];

const HKDF_SALT: &[u8] = b"ARXSHIP L1 v1";
const ARGON2_SALT: &[u8] = b"arxship/v1/passphrase-argon2id";
const ARGON2_MEMORY_KIB: u32 = 65_536;
const ARGON2_PASSES: u32 = 3;
const ARGON2_LANES: u32 = 1;
const WORDS: usize = 24;

/// A reason safe to show; it never repeats a word of the phrase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedError(pub String);

fn error(reason: impl Into<String>) -> SeedError {
    SeedError(reason.into())
}

/// 24 normalised words (lowercase, single spaces). Wiped when dropped.
pub struct Phrase(Zeroizing<String>);

/// The HKDF pseudorandom key every key is expanded from. Wiped when dropped.
pub struct Root(Zeroizing<[u8; 32]>);

/// A data key wrapped for one purpose.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Wrapped {
    pub label: String,
    pub nonce: String,
    pub ciphertext: String,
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

impl Phrase {
    /// 256 bits from the operating system's random source.
    pub fn generate() -> Result<Self, SeedError> {
        let mut entropy = Zeroizing::new([0u8; 32]);
        getrandom::fill(entropy.as_mut()).map_err(|_| error("No randomness is available"))?;
        let mut mnemonic = bip39::Mnemonic::from_entropy_in(bip39::Language::English, entropy.as_ref())
            .map_err(|_| error("The phrase could not be made"))?;
        let phrase = Phrase(Zeroizing::new(mnemonic.words().collect::<Vec<_>>().join(" ")));
        mnemonic.zeroize();
        Ok(phrase)
    }

    /// Words as typed: spacing and capitals are forgiven; the count, every
    /// word, and the checksum are checked.
    pub fn parse(text: &str) -> Result<Self, SeedError> {
        let normalised = Zeroizing::new(text.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>().join(" "));
        let count = normalised.split(' ').filter(|word| !word.is_empty()).count();
        if count != WORDS {
            return Err(error(format!("A recovery phrase has 24 words; this has {count}.")));
        }
        for (index, word) in normalised.split(' ').enumerate() {
            if bip39::Language::English.find_word(word).is_none() {
                return Err(error(format!("Word {} is not in the word list. Check its spelling.", index + 1)));
            }
        }
        let mut mnemonic = bip39::Mnemonic::parse_in_normalized(bip39::Language::English, &normalised)
            .map_err(|_| error("These words do not form a valid phrase (checksum). Check each word and their order."))?;
        mnemonic.zeroize();
        Ok(Phrase(normalised))
    }

    pub fn words(&self) -> Vec<String> {
        self.0.split(' ').map(str::to_string).collect()
    }
}

impl Root {
    /// The keys of this phrase and passphrase. A passphrase adds Argon2id, so
    /// guessing it is slow even for someone holding the 24 words.
    pub fn derive(phrase: &Phrase, passphrase: &str) -> Result<Self, SeedError> {
        let mut mnemonic = bip39::Mnemonic::parse_in_normalized(bip39::Language::English, &phrase.0)
            .map_err(|_| error("These words do not form a valid phrase."))?;
        let seed = Zeroizing::new(mnemonic.to_seed(passphrase));
        mnemonic.zeroize();
        let mut ikm = Zeroizing::new(Vec::new());
        if passphrase.is_empty() {
            ikm.extend_from_slice(seed.as_ref());
        } else {
            let params = argon2::Params::new(ARGON2_MEMORY_KIB, ARGON2_PASSES, ARGON2_LANES, Some(32))
                .map_err(|_| error("The passphrase could not be processed"))?;
            let hasher = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
            let mut out = Zeroizing::new([0u8; 32]);
            hasher
                .hash_password_into(seed.as_ref(), ARGON2_SALT, out.as_mut())
                .map_err(|_| error("The passphrase could not be processed"))?;
            ikm.extend_from_slice(out.as_ref());
        }
        let (prk, _) = Hkdf::<Sha256>::extract(Some(HKDF_SALT), &ikm);
        let mut root = Zeroizing::new([0u8; 32]);
        root.copy_from_slice(&prk);
        Ok(Root(root))
    }

    /// The 32-byte key for one versioned label.
    pub fn key(&self, label: &str) -> Zeroizing<[u8; 32]> {
        let hkdf = Hkdf::<Sha256>::from_prk(self.0.as_ref()).expect("a 32-byte PRK");
        let mut out = Zeroizing::new([0u8; 32]);
        hkdf.expand(label.as_bytes(), out.as_mut()).expect("32 bytes fit");
        out
    }

    /// Stored to recognise this phrase (and passphrase) later; reveals nothing usable.
    pub fn verifier(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(b"arxship/v1/verifier\n");
        hasher.update(&self.key(LABEL_CHECK)[..]);
        hex(&hasher.finalize())
    }

    pub fn chain_signing_key(&self) -> ed25519_dalek::SigningKey {
        ed25519_dalek::SigningKey::from_bytes(&self.key(LABEL_SIGN_CHAIN))
    }

    pub fn node_signing_key(&self) -> ed25519_dalek::SigningKey {
        ed25519_dalek::SigningKey::from_bytes(&self.key(LABEL_SIGN_NODE))
    }

    /// The age X25519 identity backups are encrypted to (its recipient).
    pub fn backup_identity(&self) -> Result<age::x25519::Identity, SeedError> {
        let hrp = bech32::Hrp::parse("age-secret-key-").map_err(|_| error("The backup key could not be made"))?;
        let encoded = Zeroizing::new(
            bech32::encode::<bech32::Bech32>(hrp, self.key(LABEL_KEK_BACKUP).as_ref())
                .map_err(|_| error("The backup key could not be made"))?
                .to_uppercase(),
        );
        encoded.parse::<age::x25519::Identity>().map_err(|_| error("The backup key could not be made"))
    }

    /// L1-5: the account recovery key derived from the phrase, as an ARXK
    /// key (shown form, canonical form): it replaces the random one.
    pub fn account_recovery_key(&self) -> (Zeroizing<String>, Zeroizing<String>) {
        let key = self.key(LABEL_ACCOUNT_RECOVERY);
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&key[..16]);
        let (shown, canonical) = crate::storage::LocalStorageBackend::recovery_key_from_bytes(bytes);
        bytes.zeroize();
        (Zeroizing::new(shown), Zeroizing::new(canonical))
    }

    /// Wrap a random data key for one purpose.
    pub fn wrap(&self, label: &str, dek: &[u8; 32]) -> Result<Wrapped, SeedError> {
        let mut nonce = [0u8; 24];
        getrandom::fill(&mut nonce).map_err(|_| error("No randomness is available"))?;
        seal(self, label, dek, &nonce)
    }

    pub fn unwrap(&self, wrapped: &Wrapped) -> Result<Zeroizing<[u8; 32]>, SeedError> {
        let refused = || error("This key cannot be opened with this phrase.");
        if !WRAPPING_LABELS.contains(&wrapped.label.as_str()) {
            return Err(refused());
        }
        let nonce: [u8; 24] = unhex(&wrapped.nonce).and_then(|bytes| bytes.try_into().ok()).ok_or_else(refused)?;
        let ciphertext = unhex(&wrapped.ciphertext).ok_or_else(refused)?;
        let cipher = XChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(&self.key(&wrapped.label)[..]));
        let plain = Zeroizing::new(
            cipher
                .decrypt(XNonce::from_slice(&nonce), Payload { msg: &ciphertext, aad: wrapped.label.as_bytes() })
                .map_err(|_| refused())?,
        );
        let mut dek = Zeroizing::new([0u8; 32]);
        if plain.len() != 32 {
            return Err(refused());
        }
        dek.copy_from_slice(&plain);
        Ok(dek)
    }
}

fn seal(root: &Root, label: &str, dek: &[u8; 32], nonce: &[u8; 24]) -> Result<Wrapped, SeedError> {
    if !WRAPPING_LABELS.contains(&label) {
        return Err(error("Only the v1 key encryption labels wrap keys"));
    }
    let cipher = XChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(&root.key(label)[..]));
    let ciphertext = cipher
        .encrypt(XNonce::from_slice(nonce), Payload { msg: dek, aad: label.as_bytes() })
        .map_err(|_| error("The key could not be wrapped"))?;
    Ok(Wrapped { label: label.to_string(), nonce: hex(nonce), ciphertext: hex(&ciphertext) })
}

#[cfg(test)]
pub(crate) fn wrap_with_nonce(root: &Root, label: &str, dek: &[u8; 32], nonce: &[u8; 24]) -> Result<Wrapped, SeedError> {
    seal(root, label, dek, nonce)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFFICIAL: &str = include_str!("../tests/fixtures/l1/bip39-vectors.json");
    const FROZEN: &str = include_str!("../tests/fixtures/l1/l1-vectors.json");
    const LABELS: [&str; 7] = [
        LABEL_KEK_PRIVATE_VAULT, LABEL_KEK_BLOCKS, LABEL_KEK_BACKUP, LABEL_SIGN_CHAIN, LABEL_SIGN_NODE, LABEL_ACCOUNT_RECOVERY, LABEL_CHECK,
    ];

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn the_official_bip39_vectors_hold() {
        let vectors: serde_json::Value = serde_json::from_str(OFFICIAL).unwrap();
        let mut twenty_four = 0;
        for vector in vectors["english"].as_array().unwrap() {
            let (phrase, seed) = (vector[1].as_str().unwrap(), vector[2].as_str().unwrap());
            let mnemonic = bip39::Mnemonic::parse_in_normalized(bip39::Language::English, phrase).unwrap();
            assert_eq!(hex(&mnemonic.to_seed("TREZOR")), seed, "{phrase}");
            if phrase.split(' ').count() == 24 {
                twenty_four += 1;
                assert!(Phrase::parse(phrase).is_ok(), "{phrase}");
            }
        }
        assert_eq!(twenty_four, 8);
    }

    #[test]
    fn the_frozen_derivation_vectors_hold() {
        let frozen: serde_json::Value = serde_json::from_str(FROZEN).unwrap();
        assert_eq!(frozen["labels"].as_array().unwrap().iter().map(|label| label.as_str().unwrap()).collect::<Vec<_>>(), LABELS.to_vec());
        for case in frozen["cases"].as_array().unwrap() {
            let phrase = Phrase::parse(case["phrase"].as_str().unwrap()).unwrap();
            let root = Root::derive(&phrase, case["passphrase"].as_str().unwrap()).unwrap();
            for label in LABELS {
                assert_eq!(hex(root.key(label).as_ref()), case["keys"][label].as_str().unwrap(), "{label}");
            }
            assert_eq!(root.verifier(), case["verifier"].as_str().unwrap());
            // Values only Rust computes, frozen once and never changed.
            assert_eq!(hex(root.chain_signing_key().verifying_key().as_bytes()), case["chain_public_key"].as_str().unwrap_or("missing"));
            assert_eq!(hex(root.node_signing_key().verifying_key().as_bytes()), case["node_public_key"].as_str().unwrap_or("missing"));
            assert_eq!(root.backup_identity().unwrap().to_public().to_string(), case["age_recipient"].as_str().unwrap_or("missing"));
            let wrapped = wrap_with_nonce(&root, LABEL_KEK_PRIVATE_VAULT, &[0x11; 32], &[0x22; 24]).unwrap();
            assert_eq!(wrapped.ciphertext, case["wrapped_0x11"].as_str().unwrap_or("missing"));
        }
    }

    #[test]
    fn a_generated_phrase_is_24_english_words_that_parse_back() {
        let phrase = Phrase::generate().unwrap();
        let words = phrase.words();
        assert_eq!(words.len(), 24);
        assert!(Phrase::parse(&words.join(" ")).is_ok());
        assert!(Phrase::parse(&format!("  {}  ", words.join("   ").to_uppercase())).is_ok(), "spacing and capitals are forgiven");
        assert_ne!(Phrase::generate().unwrap().words(), words, "random each time");
    }

    #[test]
    fn a_wrong_phrase_is_refused_with_a_reason() {
        let abandon = format!("{}art", "abandon ".repeat(23));
        let cases = [
            (format!("{}abandon", "abandon ".repeat(23)), "checksum"),
            ("abandon ".repeat(11) + "about", "24 words"),
            (abandon.replace("art", "artt"), "not in the word list"),
            (abandon.replacen("abandon", "abandono", 1), "Word 1"),
        ];
        for (text, why) in cases {
            match Phrase::parse(&text) {
                Err(SeedError(reason)) => assert!(reason.contains(why), "{why}: {reason}"),
                Ok(_) => panic!("accepted: {why}"),
            }
        }
    }

    #[test]
    fn a_data_key_is_wrapped_and_unwrapped_only_with_its_phrase_and_label() {
        let phrase = Phrase::parse(&format!("{}art", "abandon ".repeat(23))).unwrap();
        let root = Root::derive(&phrase, "").unwrap();
        let dek = [7u8; 32];
        let wrapped = root.wrap(LABEL_KEK_PRIVATE_VAULT, &dek).unwrap();
        assert_eq!(*root.unwrap(&wrapped).unwrap(), dek);
        assert_ne!(root.wrap(LABEL_KEK_PRIVATE_VAULT, &dek).unwrap().nonce, wrapped.nonce, "a fresh nonce each time");

        let other = Root::derive(&Phrase::parse(&format!("{}vote", "zoo ".repeat(23))).unwrap(), "").unwrap();
        assert!(other.unwrap(&wrapped).is_err(), "another phrase cannot unwrap it");
        let passphrase = Root::derive(&phrase, "correct horse battery staple 2026").unwrap();
        assert!(passphrase.unwrap(&wrapped).is_err(), "the same words with a passphrase are another key");
        let mut moved = wrapped.clone();
        moved.label = LABEL_KEK_BLOCKS.into();
        assert!(root.unwrap(&moved).is_err(), "a key wrapped for one purpose does not open as another");
        let mut changed = wrapped.clone();
        changed.ciphertext.replace_range(0..2, if &changed.ciphertext[0..2] == "00" { "01" } else { "00" });
        assert!(root.unwrap(&changed).is_err(), "a changed byte is refused");
        assert!(root.wrap("arxship/v2/kek/private-vault", &dek).is_err(), "only the frozen v1 labels");
    }
}

