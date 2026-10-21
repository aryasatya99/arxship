import policy from "./password-policy.json" with { type: "json" };

/**
 * The ARXSHIP password policy as shown to the user while typing. It reads
 * the same src/password-policy.json that Rust enforces, and the same test
 * vectors run against both, so the checklist and the real check agree.
 * Rust decides; this is UX only. Nothing here sends, stores, or logs the
 * password: every check is a pure function run in this page.
 */

export const MIN_LENGTH: number = policy.min_length;
export const RECOMMENDED_LENGTH: number = policy.recommended_length;
export const MAX_BYTES: number = policy.max_bytes;
/** Sign-in accepts passwords from before the current policy (Rust: LEGACY_MIN_PASSWORD_LEN). */
export const LEGACY_MIN_LENGTH = 8;

export type Problem =
  | "too_short"
  | "too_long"
  | "control"
  | "no_upper"
  | "no_lower"
  | "no_number"
  | "no_symbol"
  | "common"
  | "contains_name"
  | "repetitive";

const COMMON = new Set(policy.common.map((word) => asciiLower(word)));

const UPPER = /\p{Uppercase}/u;
const LOWER = /\p{Lowercase}/u;
const NUMBER = /\p{N}/u;
const LETTER = /\p{Alphabetic}/u;
const CONTROL = /\p{Cc}/u;

/** Rust's to_ascii_lowercase: only A-Z change. */
function asciiLower(text: string): string {
  return text.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
}

function isSymbol(character: string): boolean {
  return !LETTER.test(character) && !NUMBER.test(character) && !CONTROL.test(character);
}

export function utf8Length(text: string): number {
  return new TextEncoder().encode(text).length;
}

const LEET: Record<string, string> = { "0": "o", "1": "i", "!": "i", "3": "e", "4": "a", "@": "a", "5": "s", $: "s", "7": "t", "8": "b" };

/** Mirrors password_policy::skeleton. */
function skeleton(password: string): string {
  const chars = [...asciiLower(password)];
  let start = 0;
  let end = chars.length;
  while (start < end && !LETTER.test(chars[start])) start += 1;
  while (end > start && !LETTER.test(chars[end - 1])) end -= 1;
  let out = "";
  for (const character of chars.slice(start, end)) {
    if (LETTER.test(character)) out += character;
    else if (character in LEET) out += LEET[character];
  }
  return out;
}

/** Mirrors password_policy::is_common. */
function isCommon(word: string): boolean {
  if (word === "" || COMMON.has(word)) return true;
  const chars = [...word];
  for (let size = 1; size < chars.length; size += 1) {
    if (chars.length % size !== 0) continue;
    const unit = chars.slice(0, size).join("");
    let repeated = true;
    for (let at = size; at < chars.length; at += size) {
      if (chars.slice(at, at + size).join("") !== unit) {
        repeated = false;
        break;
      }
    }
    if (repeated && COMMON.has(unit)) return true;
  }
  return false;
}

/** Mirrors password_policy::unpredictable_len. */
function unpredictableLength(password: string): number {
  const chars = [...asciiLower(password)];
  const removed = new Array<boolean>(chars.length).fill(false);
  const alnum = (character: string) => /^[0-9a-z]$/.test(character);
  const step = (a: string, b: string, by: number) =>
    alnum(a) && alnum(b) && (b.codePointAt(0) ?? 0) - (a.codePointAt(0) ?? 0) === by;

  for (let start = 0; start < chars.length; start += 1) {
    for (const by of [0, 1, -1]) {
      let end = start;
      while (end + 1 < chars.length && (by === 0 ? chars[end + 1] === chars[end] : step(chars[end], chars[end + 1], by))) {
        end += 1;
      }
      if (end - start + 1 >= 3) removed.fill(true, start, end + 1);
    }
  }
  return removed.filter((flag) => !flag).length;
}

/** Every unmet requirement for a new password. Mirrors password_policy::problems. */
export function passwordProblems(password: string, username: string): Problem[] {
  const chars = [...password];
  const found: Problem[] = [];
  if (chars.length < policy.min_length) found.push("too_short");
  if (utf8Length(password) > policy.max_bytes) found.push("too_long");
  if (chars.some((character) => CONTROL.test(character))) found.push("control");
  if (!chars.some((character) => UPPER.test(character))) found.push("no_upper");
  if (!chars.some((character) => LOWER.test(character))) found.push("no_lower");
  if (!chars.some((character) => NUMBER.test(character))) found.push("no_number");
  if (!chars.some(isSymbol)) found.push("no_symbol");
  if (isCommon(skeleton(password))) found.push("common");

  const lower = asciiLower(password);
  const name = asciiLower(username.trim());
  if ((name.length >= 3 && lower.includes(name)) || policy.context_words.some((word) => lower.includes(word))) {
    found.push("contains_name");
  }
  if (new Set(chars).size < policy.min_unique || unpredictableLength(password) < policy.min_unpredictable) {
    found.push("repetitive");
  }
  return found;
}

/** The checklist shown under a new password, in display order. */
export type Requirement = { id: string; label: string; met: boolean };

export function passwordChecklist(password: string, username: string): Requirement[] {
  const problems = new Set(passwordProblems(password, username));
  const typed = password.length > 0;
  return [
    { id: "length", label: `${MIN_LENGTH}+ characters (${RECOMMENDED_LENGTH}+ recommended)`, met: !problems.has("too_short") && !problems.has("too_long") },
    { id: "upper", label: "Uppercase letter", met: !problems.has("no_upper") },
    { id: "lower", label: "Lowercase letter", met: !problems.has("no_lower") },
    { id: "number", label: "Number", met: !problems.has("no_number") },
    { id: "symbol", label: "Symbol or space", met: !problems.has("no_symbol") },
    {
      id: "uncommon",
      label: "Not a common password, sequence, or the account name",
      met:
        typed &&
        !problems.has("common") &&
        !problems.has("contains_name") &&
        !problems.has("repetitive") &&
        !problems.has("control"),
    },
  ];
}

export type Strength = { score: 0 | 1 | 2 | 3 | 4; label: string };

/**
 * A rough, local strength estimate for the meter. UX only: acceptance is
 * decided by passwordProblems (and, authoritatively, by Rust).
 */
export function passwordStrength(password: string, username: string): Strength {
  if (password.length === 0) return { score: 0, label: "" };
  if (passwordProblems(password, username).length > 0) return { score: 0, label: "Too weak" };

  const chars = [...password];
  let pool = 0;
  if (chars.some((c) => /[a-z]/.test(c))) pool += 26;
  if (chars.some((c) => /[A-Z]/.test(c))) pool += 26;
  if (chars.some((c) => /[0-9]/.test(c))) pool += 10;
  if (chars.some((c) => /[^\p{Alphabetic}\p{N}]/u.test(c))) pool += 33;
  if (chars.some((c) => c.codePointAt(0)! > 127 && /[\p{Alphabetic}\p{N}]/u.test(c))) pool += 100;
  const bits = unpredictableLength(password) * Math.log2(Math.max(pool, 2));

  if (bits < 80 || chars.length < RECOMMENDED_LENGTH) return { score: 2, label: "Fair" };
  if (bits < 100) return { score: 3, label: "Strong" };
  return { score: 4, label: "Very strong" };
}

/** The same text Rust gives, for messages shown before anything is sent. */
export function problemText(problem: Problem): string {
  switch (problem) {
    case "too_short":
      return `use at least ${MIN_LENGTH} characters`;
    case "too_long":
      return "use a shorter password";
    case "control":
      return "remove invisible control characters";
    case "no_upper":
      return "add an uppercase letter";
    case "no_lower":
      return "add a lowercase letter";
    case "no_number":
      return "add a number";
    case "no_symbol":
      return "add a symbol or space";
    case "common":
      return "avoid common passwords and words";
    case "contains_name":
      return "don't include the account name or ARXSHIP";
    case "repetitive":
      return `use at least ${policy.min_unique} different characters and avoid runs like aaa, 1234, or abcd`;
  }
}

/** Ok, or one message listing what to change. Never includes the password. */
export function newPasswordError(password: string, confirm: string, username: string): string | null {
  const problems = passwordProblems(password, username);
  if (problems.length > 0) return `Choose a stronger password: ${problems.map(problemText).join(", ")}.`;
  if (password !== confirm) return "The passwords do not match.";
  return null;
}
