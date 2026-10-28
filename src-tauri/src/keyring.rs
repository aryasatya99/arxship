//! L1: what a vault keeps after its recovery phrase was created.
//!
//! `metadata/keys/keyring.json` (in the vault, and so in every backup) holds
//! no secret that opens anything by itself: the phrase's verifier, the
//! random data keys WRAPPED with the phrase's key encryption keys, the age
//! recipient backups are encrypted to, and the public signing keys. This
//! Mac keeps the unwrapped data keys in the keychain for daily use; another
//! Mac gets them back from the phrase.

use super::{LocalStorageBackend, StorageError};
use crate::seed::{Root, Wrapped, LABEL_KEK_BLOCKS, LABEL_KEK_PRIVATE_VAULT};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const KEYCHAIN_SERVICE: &str = "ARXSHIP Vault Keys";

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Keyring {
    pub version: u32,
    pub created: i64,
    /// Recognises the phrase (and passphrase); opens nothing.
    pub verifier: String,
    pub passphrase: bool,
    pub private_vault: Wrapped,
    pub blocks: Wrapped,
    /// age X25519 recipient (public) for new backups.
    pub backup_recipient: String,
    pub chain_public_key: String,
    pub node_public_key: String,
}

/// The unwrapped data keys this Mac uses. Wiped when dropped.
pub struct DataKeys {
    pub private_vault: Zeroizing<[u8; 32]>,
    pub blocks: Zeroizing<[u8; 32]>,
}

/// What the window may know.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct RecoveryStatus {
    pub configured: bool,
    pub passphrase: bool,
    pub created: i64,
    /// The verifier's first 8 hex digits, to tell phrases apart.
    pub verifier: String,
}

impl RecoveryStatus {
    pub fn none() -> Self {
        Self { configured: false, passphrase: false, created: 0, verifier: String::new() }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex32(text: &str) -> Option<Zeroizing<[u8; 32]>> {
    if text.len() != 64 {
        return None;
    }
    let mut out = Zeroizing::new([0u8; 32]);
    for (index, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

impl Keyring {
    /// A new keyring for `root`: fresh random data keys, wrapped.
    pub fn create(root: &Root, passphrase: bool, now: i64) -> Result<(Keyring, DataKeys), StorageError> {
        let failed = || StorageError::io("The recovery keys could not be made");
        let mut private_vault = Zeroizing::new([0u8; 32]);
        let mut blocks = Zeroizing::new([0u8; 32]);
        getrandom::fill(private_vault.as_mut()).map_err(|_| failed())?;
        getrandom::fill(blocks.as_mut()).map_err(|_| failed())?;
        let keyring = Keyring {
            version: 1,
            created: now,
            verifier: root.verifier(),
            passphrase,
            private_vault: root.wrap(LABEL_KEK_PRIVATE_VAULT, &private_vault).map_err(|_| failed())?,
            blocks: root.wrap(LABEL_KEK_BLOCKS, &blocks).map_err(|_| failed())?,
            backup_recipient: root.backup_identity().map_err(|_| failed())?.to_public().to_string(),
            chain_public_key: hex(root.chain_signing_key().verifying_key().as_bytes()),
            node_public_key: hex(root.node_signing_key().verifying_key().as_bytes()),
        };
        Ok((keyring, DataKeys { private_vault, blocks }))
    }

    pub fn status(&self) -> RecoveryStatus {
        RecoveryStatus { configured: true, passphrase: self.passphrase, created: self.created, verifier: self.verifier[..8].to_string() }
    }
}

impl LocalStorageBackend {
    fn keyring_path(&self) -> Result<std::path::PathBuf, StorageError> {
        Ok(self.ensure_vault_child("metadata")?.join("keys").join("keyring.json"))
    }

    fn keys_account(&self) -> Result<String, StorageError> {
        let root = self.vault_root()?;
        Ok(format!("keys-{}", &hex(&Sha256::digest(root.to_string_lossy().as_bytes()))[..32]))
    }

    /// Which vault a recovery phrase ceremony belongs to.
    pub(crate) fn ceremony_vault(&self) -> Result<std::path::PathBuf, StorageError> {
        self.vault_root()
    }

    pub(crate) fn keyring(&self) -> Result<Option<Keyring>, StorageError> {
        match std::fs::read(self.keyring_path()?) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|_| StorageError::io("The recovery keyring cannot be read")),
            Err(_) => Ok(None),
        }
    }

    pub(crate) fn save_keyring(&self, keyring: &Keyring) -> Result<(), StorageError> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        let failed = || StorageError::io("The recovery keyring cannot be saved");
        let path = self.keyring_path()?;
        let folder = path.parent().ok_or_else(failed)?;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder).map_err(|_| failed())?;
        let temporary = folder.join(".keyring.json.tmp");
        std::fs::write(&temporary, serde_json::to_vec_pretty(keyring).map_err(|_| failed())?).map_err(|_| failed())?;
        std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600)).map_err(|_| failed())?;
        std::fs::rename(&temporary, &path).map_err(|_| failed())
    }

    /// L1-6: after restoring on another Mac, the phrase (and passphrase)
    /// gives this Mac its keys again: checked against the keyring's verifier,
    /// the data keys are unwrapped into the keychain, and the audit chain
    /// signs with the phrase's key.
    pub(crate) fn install_keys_from_phrase(&self, words: &str, passphrase: &str) -> Result<(), StorageError> {
        let keyring = self.keyring()?.ok_or_else(|| StorageError::invalid_name("This vault has no recovery phrase."))?;
        let phrase = crate::seed::Phrase::parse(words).map_err(|error| StorageError::invalid_name(&error.0))?;
        let root = Root::derive(&phrase, passphrase).map_err(|error| StorageError::io(&error.0))?;
        if root.verifier() != keyring.verifier {
            return Err(StorageError::invalid_name("That is not the recovery phrase of this vault."));
        }
        let unwrap = |wrapped: &Wrapped| root.unwrap(wrapped).map_err(|error| StorageError::io(&error.0));
        let keys = DataKeys { private_vault: unwrap(&keyring.private_vault)?, blocks: unwrap(&keyring.blocks)? };
        self.store_data_keys(&keys)?;
        self.install_chain_key(&root.chain_signing_key())
    }

    /// This Mac's data keys, from the keychain.
    pub(crate) fn data_keys(&self) -> Option<DataKeys> {
        let stored = crate::keychain::load(KEYCHAIN_SERVICE, &self.keys_account().ok()?)?;
        let (private_vault, blocks) = stored.split_once(':')?;
        Some(DataKeys { private_vault: unhex32(private_vault)?, blocks: unhex32(blocks)? })
    }

    pub(crate) fn store_data_keys(&self, keys: &DataKeys) -> Result<(), StorageError> {
        let text = Zeroizing::new(format!("{}:{}", hex(keys.private_vault.as_ref()), hex(keys.blocks.as_ref())));
        if crate::keychain::save(KEYCHAIN_SERVICE, &self.keys_account()?, &text) {
            Ok(())
        } else {
            Err(StorageError::io("The data keys could not be kept in the keychain"))
        }
    }
}
