import {
  MAX_BYTES,
  MIN_LENGTH,
  newPasswordError,
  passwordChecklist,
  passwordProblems,
  passwordStrength,
  RECOMMENDED_LENGTH,
} from "./passwordPolicy.ts";
import vectors from "./password-policy.vectors.json" with { type: "json" };

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

const met = (password: string, id: string, username = "someone") =>
  passwordChecklist(password, username).find((requirement) => requirement.id === id)?.met;

test("the UI checks the same vectors Rust enforces", () => {
  assert(vectors.length >= 20, "vectors present");
  for (const vector of vectors) {
    const got = [...passwordProblems(vector.password, vector.username)].sort().join();
    const want = [...vector.problems].sort().join();
    assert(got === want, `vector ${JSON.stringify(vector.problems)}: got ${got}`);
  }
});

test("the policy numbers", () => {
  assert(MIN_LENGTH === 12 && RECOMMENDED_LENGTH >= 14, "12 minimum, 14+ recommended");
  assert(MAX_BYTES >= 1024, "no unnecessary maximum");
});

test("a password with every class at exactly the minimum passes", () => {
  const exact = "Tq7#mvRw2pLx";
  assert([...exact].length === MIN_LENGTH, "12 characters");
  assert(passwordProblems(exact, "someone").length === 0, "accepted");
  assert(passwordChecklist(exact, "someone").every((requirement) => requirement.met), "every check shown met");
});

test("each missing class is shown unmet", () => {
  assert(met("tq7#mvrw2plxz", "upper") === false, "uppercase");
  assert(met("TQ7#MVRW2PLXZ", "lower") === false, "lowercase");
  assert(met("Tqz#mvRwkpLxz", "number") === false, "number");
  assert(met("Tq7kmvRw2pLxz", "symbol") === false, "symbol");
  assert(met("Tq7#mvRw2pL", "length") === false, "shorter than the minimum");
  assert(met("Tq7#mvRw2pLx", "length") === true, "at the minimum");
});

test("long passphrases are supported", () => {
  const phrase = `Seven violet herons cross the 4th quiet river ${"at dawn ".repeat(30)}`;
  assert(phrase.length > 128, "longer than the old cap");
  assert(passwordProblems(phrase, "someone").length === 0, "accepted");
  assert(passwordStrength(phrase, "someone").label === "Very strong", "rated");
  assert(passwordProblems(`Aa1 ${"x".repeat(MAX_BYTES)}`, "someone").includes("too_long"), "bounded only far above use");
});

test("common, derived, and personal passwords are refused", () => {
  for (const weak of ["Password123!", "P@ssw0rd2024!", "Welcome123!!", "Qwerty12345!", "Summer2026!!", "123456789Ab!", "Aa1!Aa1!Aa1!Aa1!"]) {
    assert(passwordProblems(weak, "someone").length > 0, `refused: ${weak}`);
    assert(met(weak, "uncommon") === false, `shown: ${weak}`);
    assert(passwordStrength(weak, "someone").label === "Too weak", `meter: ${weak}`);
  }
  assert(passwordProblems("Mallard-Pond-77!", "mallard").includes("contains_name"), "account name");
});

test("no fixed pattern is required", () => {
  for (const good of ["Tq7#mvRw2pLx", "lantern 9 Orbit quietly", "Ж7!жёлтыйДом", "Clover99#Field", "xX 4 ~~ kettle drum"]) {
    assert(passwordProblems(good, "someone").length === 0, `accepted: ${good}`);
  }
});

test("confirmation must match and errors never repeat the password", () => {
  assert(newPasswordError("Tq7#mvRw2pLx", "Tq7#mvRw2pLx", "someone") === null, "match");
  assert(newPasswordError("Tq7#mvRw2pLx", "Tq7#mvRw2pLX", "someone") === "The passwords do not match.", "mismatch");
  const weak = newPasswordError("secretive", "secretive", "someone");
  assert(!!weak && !weak.includes("secretive"), "no echo");
});

test("the strength meter rises with length and variety", () => {
  assert(passwordStrength("", "someone").label === "", "empty");
  const twelve = passwordStrength("Tq7#mvRw2pLx", "someone");
  const fourteen = passwordStrength("Tq7#mvRw2pLxK9", "someone");
  const twenty = passwordStrength("Tq7#mvRw2pLxK9-harbor", "someone");
  assert(twelve.label === "Fair", `12: ${twelve.label}`);
  assert(fourteen.score > twelve.score, "14 is stronger");
  assert(twenty.score >= fourteen.score && twenty.score === 4, "long is very strong");
});

console.log(`\n${passed} password policy tests passed`);
