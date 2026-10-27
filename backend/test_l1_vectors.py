"""L1 recovery phrase: the frozen derivation vectors, recomputed here with an
independent implementation (Python standard library PBKDF2 and HMAC for
HKDF per RFC 5869, argon2-cffi for Argon2id). The Rust code
(src-tauri/src/seed.rs) must match the same fixture byte for byte, so two
implementations agree on every key. Labels are versioned and never change:
if this test fails, the code changed, not the vectors.

  python test_l1_vectors.py --write   (only to create the fixture once)
"""

import test_guard as _guard  # first: refuses any database but the test one

import hashlib
import hmac
import json
import sys
import unicodedata
from pathlib import Path

import argon2.low_level as argon2

FIXTURE = Path(__file__).resolve().parents[1] / "src-tauri" / "tests" / "fixtures" / "l1" / "l1-vectors.json"
OFFICIAL = FIXTURE.with_name("bip39-vectors.json")

HKDF_SALT = b"ARXSHIP L1 v1"
ARGON2_SALT = b"arxship/v1/passphrase-argon2id"
ARGON2 = {"time_cost": 3, "memory_cost": 65536, "parallelism": 1, "hash_len": 32}
LABELS = [
    "arxship/v1/kek/private-vault",
    "arxship/v1/kek/blocks",
    "arxship/v1/kek/backup",
    "arxship/v1/sign/chain",
    "arxship/v1/sign/node",
    "arxship/v1/account-recovery",
    "arxship/v1/check",
]
CASES = [
    ("abandon " * 23 + "art", ""),
    ("abandon " * 23 + "art", "correct horse battery staple 2026"),
    ("zoo " * 23 + "vote", ""),
]
passed = 0


def check(name, run):
    global passed
    run()
    passed += 1
    print(f"ok - {name}")


def bip39_seed(phrase: str, passphrase: str) -> bytes:
    words = unicodedata.normalize("NFKD", phrase)
    salt = unicodedata.normalize("NFKD", "mnemonic" + passphrase)
    return hashlib.pbkdf2_hmac("sha512", words.encode(), salt.encode(), 2048)


def hkdf_extract(salt: bytes, ikm: bytes) -> bytes:
    return hmac.new(salt, ikm, hashlib.sha256).digest()


def hkdf_expand(prk: bytes, info: bytes, length: int = 32) -> bytes:
    out, block, counter = b"", b"", 1
    while len(out) < length:
        block = hmac.new(prk, block + info + bytes([counter]), hashlib.sha256).digest()
        out += block
        counter += 1
    return out[:length]


def derive(phrase: str, passphrase: str) -> dict:
    seed = bip39_seed(phrase, passphrase)
    ikm = seed if not passphrase else argon2.hash_secret_raw(seed, ARGON2_SALT, type=argon2.Type.ID, version=19, **ARGON2)
    prk = hkdf_extract(HKDF_SALT, ikm)
    keys = {label: hkdf_expand(prk, label.encode()).hex() for label in LABELS}
    check_key = bytes.fromhex(keys["arxship/v1/check"])
    return {
        "phrase": phrase,
        "passphrase": passphrase,
        "bip39_seed": seed.hex(),
        "ikm": ikm.hex(),
        "prk": prk.hex(),
        "keys": keys,
        "verifier": hashlib.sha256(b"arxship/v1/verifier\n" + check_key).hexdigest(),
    }


def the_official_bip39_vectors_hold():
    for _entropy, phrase, seed, _xprv in json.loads(OFFICIAL.read_text())["english"]:
        assert bip39_seed(phrase, "TREZOR").hex() == seed, phrase


def the_frozen_vectors_are_recomputed_exactly():
    frozen = json.loads(FIXTURE.read_text())
    assert frozen["argon2id"] == ARGON2 and frozen["hkdf_salt"] == HKDF_SALT.decode() and frozen["labels"] == LABELS
    for case, (phrase, passphrase) in zip(frozen["cases"], CASES, strict=True):
        assert {key: case[key] for key in derive(phrase, passphrase)} == derive(phrase, passphrase), phrase[:20]


if __name__ == "__main__" and "--write" in sys.argv:
    existing = json.loads(FIXTURE.read_text()) if FIXTURE.exists() else {}
    existing.update({
        "about": "ARXSHIP L1 derivation vectors. Frozen: never edit. Python (backend/test_l1_vectors.py) and Rust (src-tauri/src/seed.rs) must both reproduce them.",
        "hkdf_salt": HKDF_SALT.decode(),
        "argon2id": ARGON2,
        "argon2_salt": ARGON2_SALT.decode(),
        "labels": LABELS,
        "cases": [{**old, **derive(p, pw)} for old, (p, pw) in zip(existing.get("cases", [{}] * len(CASES)), CASES, strict=True)],
    })
    FIXTURE.write_text(json.dumps(existing, indent=2) + "\n")
    print("written")
    sys.exit(0)

check("the official BIP39 vectors hold (independent implementation)", the_official_bip39_vectors_hold)
check("the frozen L1 vectors are recomputed exactly", the_frozen_vectors_are_recomputed_exactly)
print(f"\n{passed} L1 vector tests passed")
