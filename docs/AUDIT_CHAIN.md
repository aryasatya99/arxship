# Audit Chain and Bitcoin anchoring (B3)

## The chain (stage 1, local)

Every Drive change that goes into the audit log is also a block in
`metadata/chain/blocks.jsonl`. A block holds:
- its number and time;
- the SHA-256 of the event text;
- the hash of the block before it;
- the id of the signing key;
- its own hash;
- an Ed25519 signature made with this vault's device key in the macOS
  keychain ("ARXSHIP Chain Key").

The event texts, which name files, sit beside the blocks in `events.jsonl`.
**Verify Chain** (More → Audit Chain…) checks numbering, links, hashes,
signatures and events, and matches the audit log line for line.

**Changes of key** are `device_key` blocks:
- When the recovery phrase is set up (L1), the chain switches to the key
  derived from the phrase. The block is signed by the new key and carries
  the previous key's Ed25519 signature over
  `arxship-chain-v1 key switch\n<new public key hex>`. Verify Chain checks
  it and reports the block as "signed by the previous key".
- A block that claims such a signature but does not have a valid one
  fails.
- A change after a lost key (no previous signature) is accepted and
  reported.

## Anchoring in Bitcoin (stage 2)

Settings → Audit Chain → **Anchor to Bitcoin (OpenTimestamps)**. It is
**off by default**.

When it is on, ARXSHIP anchors the chain's newest block at these times:
- once a day while the app runs and someone is signed in (checked every
  10 minutes);
- after every backup;
- when you choose **Anchor Now**.

Automatic anchors happen at most once an hour, and only when there is a
new block.

- **What is sent:** one 32-byte hash, SHA-256(newest block hash ‖ 16 random
  bytes). The random bytes keep the block hash itself private. No file
  contents, file names, account or device names are sent. The calendar
  servers do see this Mac's IP address and when it asked.
- **Where:** only the hosts in `src-tauri/anchoring.json`, over HTTPS:
  - calendars alice.btc.calendar.opentimestamps.org,
    bob.btc.calendar.opentimestamps.org and
    finney.calendar.eternitywall.com;
  - explorers mempool.space and blockstream.info.

  The anchoring module refuses every other host, never follows a redirect,
  limits answers to 10 KB, and gives up after 10 s (connect) or 30 s.
  Failures wait 30 min, then 1 h, 2 h … up to 6 h, so being offline just
  queues the anchor.
- **Statuses, per block**, from the anchors that cover it (an anchor covers
  its block and every earlier one):
  - **Local only**: not anchored yet.
  - **Pending Bitcoin**: calendars hold it; Bitcoin has not confirmed it yet
    (usually a few hours). ARXSHIP asks the calendars about once an hour.
  - **Pending verification**: the proof reaches a Bitcoin block, but the
    two explorers did not both serve the same block header with the
    proof's merkle root (one was unreachable, they disagreed, or the root
    differs).
  - **Anchored in Bitcoin block #N (date)**: both explorers served the same
    header, and its merkle root is what the proof computes.
- **Trust:** without your own Bitcoin node, "Anchored" relies on the two
  explorers agreeing. Checking against your own Bitcoin Core node is a
  later option.
- **What it proves, and what it does not:**
  - It proves that the anchored blocks, and everything before them, existed
    in this form no later than that block's time.
  - It does not stop anyone who controls this Mac from reading files; that
    is what encryption and the Private Vault (B1) are for.
  - Blocks after the newest anchor are not covered yet.
- **Proofs** are kept in `metadata/chain/proofs/block-N.ots` (the standard
  OpenTimestamps format, upgraded in place). The record is
  `metadata/chain/anchors.json`.

## Export proof

More → Audit Chain… → **Export Proof…** writes a folder outside the vault
named `ARXSHIP-chain-proof-<time>`. It holds:
- `blocks.jsonl`;
- `public-keys.txt`;
- `proofs/block-N.txt` (the exact text whose SHA-256 is block N's hash) and
  `proofs/block-N.txt.ots`;
- `verify_chain.py` (standard library; it checks signatures when
  `cryptography` is installed);
- a README.

**Include event details** is off by default, because event details name
files. The export is recorded in the audit log, without its location.

## Checking it yourself

In ARXSHIP:
1. Settings → Audit Chain shows the newest anchor's status.
2. More → Audit Chain… shows each block's status. Verify Chain re-checks
   the chain.

Without ARXSHIP (a few hours after Anchor Now):

1. Export Proof… to a folder, then in that folder run:

       python3 verify_chain.py
       pip install opentimestamps-client
       ots upgrade proofs/block-N.txt.ots      # completes a pending proof
       ots info proofs/block-N.txt.ots         # shows the Bitcoin block and merkle root

2. Open that block at https://mempool.space/block-height/N and at
   https://blockstream.info/block-height/N. The merkle root shown there is
   the one `ots info` prints for the Bitcoin attestation, with its bytes
   reversed. `ots verify proofs/block-N.txt.ots` does this check against
   your own Bitcoin Core node, if you run one.

## Tests

- `src-tauri/src/ots.rs`: the format.
  - A proof is byte-for-byte what the reference library
    (python-opentimestamps) writes; `backend/test_ots_crosscheck.py` builds
    the same golden proof with it.
  - The official 2015 example parses.
  - Broken or hostile input is refused: truncated, trailing data, wrong
    magic or version, too deep, too many parts, over-long fields, malformed
    numbers, odd calendar addresses, unsupported operations.
- `src-tauri/src/anchor_tests.rs`, with a fake calendar and fake explorers:
  - off by default;
  - one 32-byte hash per calendar;
  - offline queue with backoff;
  - upgrade, with 404 while pending and broken answers refused;
  - explorers that disagree, are down, or agree on a wrong merkle root: not
    anchored;
  - the network allowlist;
  - the daily schedule;
  - a broken chain is never anchored;
  - export without event details.
- Network check, local only:

      cargo test --lib real_calendars -- --ignored

  It sends one random hash to the real calendars, and the reference client
  reads ARXSHIP's proof and asks the calendar about it. CI reports it as
  SKIPPED.
