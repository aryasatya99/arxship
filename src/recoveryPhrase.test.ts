import { RECOVERY_WARNINGS, checkPassphrase, quizLabel, recoveryStatusText } from "./recoveryPhrase.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

assert(
  RECOVERY_WARNINGS[0] === "Never use a crypto wallet's recovery phrase (Bitcoin or any other) here, and never use this phrase in a wallet. If one leaks, the other leaks too.",
  "the crypto wallet warning comes first, word for word",
);
assert(RECOVERY_WARNINGS.some((line) => line.includes("cannot be recovered")), "losing both is said plainly");
assert(RECOVERY_WARNINGS.some((line) => line.includes("screen sharing")), "screen sharing off");

assert(checkPassphrase("", "") === "", "no passphrase is fine");
assert(checkPassphrase("short", "short").includes("at least 12"), "too short");
assert(checkPassphrase("a long enough passphrase", "a long enough passfrase").includes("do not match"), "typed twice");
assert(checkPassphrase("a long enough passphrase", "a long enough passphrase") === "", "ok");

assert(quizLabel(7) === "Word #7", "quiz label");
assert(recoveryStatusText({ configured: false, passphrase: false, created: 0, verifier: "" }) === "Not set up. Create one to recover this vault on another Mac.", "none");
assert(
  recoveryStatusText({ configured: true, passphrase: true, created: 1_800_000_000, verifier: "012dd1a3" }, () => "15 Jan 2027") ===
    "Set up on 15 Jan 2027, with a passphrase (id 012dd1a3). The phrase is not stored anywhere on this Mac.",
  "configured",
);
console.log("recoveryPhrase tests passed");
