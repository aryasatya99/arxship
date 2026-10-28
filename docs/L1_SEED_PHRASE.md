# L1: recovery phrase (seed): design, not approved yet

Status 2026-10-28: **approved with changes and built (L1-1 … L1-6),
tested with test phrases only.** The ceremony on a real vault is done by
its owner. Changes from the approval:

- **Envelope encryption.** Data keys (Private Vault, blocks) are random and
  wrapped with KEKs from the phrase, so a new phrase re-wraps them.
  Backups use age, whose file key is random per backup, for the backup
  KEK's X25519 identity.
- **Warning first:** never a crypto wallet's phrase here, never this phrase
  in a wallet. The UI text is English like the rest of the app.
- **A passphrase** (at least 12 characters) adds Argon2id: 64 MiB, 3
  passes, 1 lane, frozen.
- **Backups go to the phrase by default.** Passwords stay optional, and old
  password backups open as before.
- **Frozen vectors:** `src-tauri/tests/fixtures/l1/l1-vectors.json`,
  reproduced by Rust (`seed.rs`) and by an independent Python
  implementation (`backend/test_l1_vectors.py`).

Not built yet: "Replace phrase" and "Check recovery phrase" (later).

Original status: design only, no code. Order: B2 ✓ → **L1** → B1 →
drag from Private → B4 → L4 (own node network) → L5 (open source,
reproducible build).

## What exists today

- The account recovery key is random and kept only as an Argon2 hash. It
  resets the account password and encrypts nothing.
- The audit chain key is a random Ed25519 seed in the keychain.
- `.arxbackup` is age with a passphrase (scrypt), separate from everything
  else.
- Lose the Mac, and the chain key is gone (a new key starts in the chain).
  Each backup needs its own password.

## Key hierarchy

    24 words (BIP39, 256-bit entropy + checksum)  [+ optional passphrase]
      → BIP39 seed: PBKDF2-HMAC-SHA512, 2048 rounds, salt "mnemonic"+passphrase (64 bytes)
      → HKDF-SHA256(ikm = seed, salt = "ARXSHIP L1 v1"), then one expand per purpose:
          "arxship/v1/kek/private-vault" 32 B  wraps the Private Vault data key (B1)
          "arxship/v1/kek/blocks"      32 B   wraps the block store data key (B4)
          "arxship/v1/kek/backup"      32 B   age X25519 identity for .arxbackup
          "arxship/v1/sign/chain"      32 B   Ed25519 seed for the audit chain
          "arxship/v1/sign/node"       32 B   Ed25519 identity for the own-node network (L4)
          "arxship/v1/account-recovery" 32 B  replaces the recovery key (Argon2-hashed as today)
          "arxship/v1/check"           32 B   verifier: SHA-256 of it is stored, to recognise the right phrase

- Domain labels keep every purpose's key independent: one leaked
  subkey reveals neither the seed nor the others.
- Labels are versioned ("v1") and never change once shipped. A new scheme
  gets new labels.
- **The phrase is never stored.** Day to day, the derived keys this Mac
  needs are kept as today: in the keychain, or wrapped in the vault. The
  phrase is needed only on a new Mac, or to unwrap after losing the
  keychain.
- **Same phrase, same keys on any Mac.** The chain key and the backup
  identity come back by themselves after recovery, with no rotation block.
- **The optional passphrase (25th word)** gives completely different keys.
  A typo is caught by the verifier, which shows "this is not the phrase of
  this vault" instead of giving silently wrong keys.

## The ceremony (once per vault)

1. Settings → Recovery Phrase → "Create recovery phrase". The phrase uses
   macOS randomness, through the bip39 crate.
2. The 24 words are shown **once**, numbered, in a window that cannot be
   captured (`NSWindow.sharingType = .none`: screenshots and screen
   recording show it blank). There is no copy button and no clipboard.
   Leaving that step cancels the phrase.
3. **Confirm**: type 4 random words (for example #3, #11, #17, #22). Only
   then does ARXSHIP derive and store the keys and switch features over.
4. The window and the phrase in memory are cleared (zeroize). Nothing goes
   to logs, the audit log (only "recovery_phrase created" plus the verifier
   id), or the API.

## Migration

- **Account recovery key:** after confirmation, the account's recovery hash
  becomes Argon2(account-recovery key). The old recovery key stops working
  (stated on screen before confirming). Rescue by the Mac owner (Touch
  ID / password) stays.
- **Audit chain key:**
  - A `device_key` block switches to the seed-derived key. The block is
    signed by **both** the old and the new key (cross-signed), so the old
    chain stays verifiable and the change is proven, not just announced.
  - Export proof lists both keys.
  - After that, a new Mac re-derives the same key: no rotation needed.
- **Backups:** age cannot mix a passphrase (scrypt) recipient with others,
  so each backup is one or the other:
  - Default after L1: encrypted to the seed's X25519 recipient.
  - Choice: a password, as today.
  - Without ARXSHIP, open a seed backup with
    `age -d -i identity.txt backup.arxbackup | tar x`. Settings → Recovery
    Phrase → "Export age identity…" writes `identity.txt` (an
    `AGE-SECRET-KEY-1…` derived from the phrase), only after typing the
    phrase again.
  - Old password backups keep opening as today.
- **Private Vault (B1) and the block store (B4)** are built on the
  "private-vault" and "blocks" keys from the start. The PIN (and later
  Touch ID) only unlocks this Mac's copy.

## A new Mac

1. Install ARXSHIP, then "Restore with recovery phrase".
2. Type the 24 words (+ passphrase), and choose a backup (or, later, the B4
   repository).
3. ARXSHIP derives the keys, checks the verifier stored in the backup, and
   restores the vault.
4. The chain continues with the same key, the Private Vault opens with the
   PIN set on this Mac, and the account recovery key works again.

## Threats

- **Phrase stolen:** whoever has it can open backups and the Private Vault
  and sign the chain as you.
  - Mitigations: the optional passphrase (stored apart from the words);
    paper or metal kept offline.
  - "Replace phrase" makes a new phrase and re-wraps every key. Old
    backups stay openable with the old phrase, so delete them or keep them
    as safely.
- **Phrase lost:** while this Mac still holds the keys, make a new phrase
  (Replace phrase). With both the Mac and the phrase gone, encrypted data
  and seed backups cannot be recovered. The screen says so before
  creation.
- **Phishing:** ARXSHIP asks for the phrase only in its own Restore and
  Confirm screens, never by email, web, chat, or support. The ceremony
  states this. ARXSHIP never sends the phrase over the network (code
  review + test: the phrase never reaches the API or logs).
- **Screen-reading malware / screen sharing:** the display window is
  excluded from capture, there is no clipboard, and the words appear for
  only one step. Malware with full control of the Mac at that moment can
  still read the screen; that is out of reach for any app. Recommend
  creating the phrase with screen sharing off.
- **Keyloggers at restore:** words are typed; an optional on-screen word
  picker (choose from the BIP39 list) reduces keystrokes. It does not stop
  a full compromise.

## Storing the phrase

- Write the 24 words, numbered, by hand on paper. Better: stamp them on
  steel or titanium (fire and water).
- Keep two copies in two places, for example home and a safe deposit box.
- Never photograph it, put it in cloud notes, email, a password manager on
  the same Mac, or any file.
- Store the passphrase separately from the words.
- Test it once: "Check recovery phrase" asks for the words and compares
  with the verifier, without restoring anything.

## Libraries

| Need | Crate | License | Notes |
|---|---|---|---|
| BIP39 words, checksum, seed | `bip39` 3.0.0 (rust-bitcoin) | CC0-1.0 | Maintained (Sept 2026), used by Bitcoin wallets; no published independent audit. Tests: the official BIP39 test vectors (trezor/python-mnemonic `vectors.json`, passphrase "TREZOR"), all 24-word cases. `tiny-bip39` (MIT/Apache) is older and less active. |
| HKDF-SHA256 | `hkdf` 0.13 (RustCrypto) | MIT/Apache-2.0 | Widely used; tests: RFC 5869 vectors A.1–A.3, plus ARXSHIP's own fixed vectors per label. |
| Ed25519 | `ed25519-dalek` 2.2 (already used) | BSD-3-Clause | Dalek audited by Quarkslab (2019); tests: RFC 8032 vectors. |
| age identity | `age` 0.12.1 (already used) + `bech32` 0.12 | MIT/Apache, MIT | The 32-byte key is encoded as `AGE-SECRET-KEY-1…` and parsed by age itself; tested by decrypting with the `age` CLI in CI (as today). |
| Wiping | `zeroize` (already used) | MIT/Apache | |

## Milestones

| | What | Tests | Size |
|---|---|---|---|
| L1-1 | Derivation core: generate and parse 24 words, seed, HKDF labels, verifier | BIP39, RFC 5869 and RFC 8032 vectors; ARXSHIP label vectors frozen in a fixture | S/M |
| L1-2 | Ceremony: show once (capture-proof), confirm 4 words, keys stored, phrase wiped | Playwright (mocked); Rust: nothing persisted but the verifier and the keys; phrase never in logs or API | M |
| L1-3 | Chain key: cross-signed switch to the seed key | Verify Chain accepts it and refuses a single-signed switch; export lists both keys | S/M |
| L1-4 | Backups to the seed (age X25519); Export age identity; restore with phrase | Round trip; the `age` CLI opens it; a wrong phrase is refused by the verifier | M |
| L1-5 | Account recovery from the phrase (old key retired) | Recover with the phrase; the old key refused after the switch | M |
| L1-6 | New Mac end to end (scratch vault, other HOME) | Back up → wipe → restore with phrase → chain verifies with the same key | M |

**Total size: M–L.**

## Risks

- **Getting the derivation wrong** would make keys unrecoverable later.
  Mitigation: frozen vectors in CI, versioned labels, and never changing a
  label.
- **Data loss** when the phrase and the Mac are both lost (stated, not
  fixable).
- **Phrase in memory:** zeroize; never in a `String` that is logged or
  serialised; a test scans logs and API traffic.
- **Migration:** keep old paths readable (password backups, the old chain
  key, the old recovery key until the switch).
- **A passphrase typo:** caught by the verifier.
