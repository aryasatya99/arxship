"""B3 stage 2: ARXSHIP's own OpenTimestamps code (Rust, src-tauri/src/ots.rs)
is cross-checked against the reference library (python-opentimestamps,
test only, requirements-ots-test.lock).

- The golden proof is built here with the reference library; the Rust tests
  must produce the same bytes (src-tauri/tests/fixtures/ots/arxship-golden.ots).
- The official hello-world proof parses to its known Bitcoin attestation.

Exit 77 (SKIPPED) when the reference library is not installed. No network.
"""

import test_guard as _guard  # first: refuses any database but the test one

import hashlib
import sys
from pathlib import Path

try:
    from opentimestamps.core.notary import BitcoinBlockHeaderAttestation, PendingAttestation
    from opentimestamps.core.op import OpAppend, OpPrepend, OpSHA256
    from opentimestamps.core.serialize import BytesDeserializationContext, BytesSerializationContext
    from opentimestamps.core.timestamp import DetachedTimestampFile, Timestamp
except ImportError:
    print("SKIPPED: the OpenTimestamps reference library is not installed (pip install --require-hashes -r requirements-ots-test.lock)")
    sys.exit(77)

FIXTURES = Path(__file__).resolve().parents[1] / "src-tauri" / "tests" / "fixtures" / "ots"
passed = 0


def check(name, run):
    global passed
    run()
    passed += 1
    print(f"ok - {name}")


def golden() -> bytes:
    """The same proof the Rust test builds: a chain head, ARXSHIP's nonce
    (append 16 bytes, then SHA-256), two pending calendars, and a path to a
    Bitcoin block header attestation."""
    head = hashlib.sha256(b"arxship golden head").digest()
    stamp = Timestamp(head)
    commitment = stamp.ops.add(OpAppend(bytes(range(16)))).ops.add(OpSHA256())
    commitment.attestations.add(PendingAttestation("https://bob.btc.calendar.opentimestamps.org"))
    commitment.attestations.add(PendingAttestation("https://alice.btc.calendar.opentimestamps.org"))
    leaf = commitment.ops.add(OpPrepend(b"\x01" * 4)).ops.add(OpSHA256()).ops.add(OpAppend(b"\x02" * 3)).ops.add(OpSHA256())
    leaf.attestations.add(BitcoinBlockHeaderAttestation(800000))
    out = BytesSerializationContext()
    DetachedTimestampFile(OpSHA256(), stamp).serialize(out)
    return out.getbytes()


def the_golden_proof_matches_the_reference_library():
    expected = golden()
    path = FIXTURES / "arxship-golden.ots"
    assert path.read_bytes() == expected, "src-tauri/tests/fixtures/ots/arxship-golden.ots differs from the reference library"
    parsed = DetachedTimestampFile.deserialize(BytesDeserializationContext(expected))
    kinds = sorted(type(attestation).__name__ for _msg, attestation in parsed.timestamp.all_attestations())
    assert kinds == ["BitcoinBlockHeaderAttestation", "PendingAttestation", "PendingAttestation"], kinds


def the_official_example_has_its_bitcoin_attestation():
    proof = DetachedTimestampFile.deserialize(BytesDeserializationContext((FIXTURES / "hello-world.txt.ots").read_bytes()))
    assert proof.file_digest == hashlib.sha256((FIXTURES / "hello-world.txt").read_bytes()).digest()
    found = [(msg.hex(), attestation.height) for msg, attestation in proof.timestamp.all_attestations()
             if isinstance(attestation, BitcoinBlockHeaderAttestation)]
    assert found == [("007ee445d23ad061af4a36b809501fab1ac4f2d7e7a739817dd0cbb7ec661b8a", 358391)], found


if __name__ == "__main__" and "--write-golden" in sys.argv:
    (FIXTURES / "arxship-golden.ots").write_bytes(golden())
    print("written")
    sys.exit(0)

check("the golden proof matches the reference library", the_golden_proof_matches_the_reference_library)
check("the official example has its Bitcoin attestation", the_official_example_has_its_bitcoin_attestation)
print(f"\n{passed} OpenTimestamps cross-check tests passed (reference library, no network)")
