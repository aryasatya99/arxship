import { LEGACY_MIN_LENGTH, MAX_BYTES, newPasswordError, utf8Length } from "./passwordPolicy.ts";

export type CredentialCommand = {
  command: "register_account" | "login";
  username: string;
  password: string;
};

/** Sign-out names no session: Rust signs out its own (phase 6). */
export type LogoutCommand = { command: "logout" };

export type AccountCommand = CredentialCommand | LogoutCommand | { command: "resume_session" };

export function normalizeAccountName(username: string): string {
  return username.trim().toLowerCase();
}

const ACCOUNT_NAME = /^[a-z0-9][a-z0-9_-]{2,31}$/;

/** Sign-in: any password an existing account could have (Rust re-checks). */
export function loginRequest(username: string, password: string): CredentialCommand | { error: string } {
  const name = normalizeAccountName(username);

  if (!ACCOUNT_NAME.test(name) || password.length < LEGACY_MIN_LENGTH || utf8Length(password) > MAX_BYTES) {
    return { error: "Sign in failed" };
  }

  return { command: "login", username: name, password };
}

/** A new account: the password must meet the policy and be confirmed. */
export function registerRequest(
  username: string,
  password: string,
  confirmPassword: string,
): CredentialCommand | { error: string } {
  const name = normalizeAccountName(username);

  if (!ACCOUNT_NAME.test(name)) {
    return { error: "Use 3 to 32 letters, numbers, - or _ for the account name, starting with a letter or number." };
  }
  const weak = newPasswordError(password, confirmPassword, name);
  if (weak) return { error: weak };
  return { command: "register_account", username: name, password };
}

/** How a lost password is reset: the account's recovery key, the recovery
 *  phrase (L1-5), or the Mac owner (Touch ID). */
export type RecoveryMethod = "key" | "phrase" | "mac";

export type RescueCommand =
  | { command: "rescue_account"; username: string; newPassword: string }
  | { command: "recover_with_key"; username: string; recoveryKey: string; newPassword: string }
  | { command: "recover_with_phrase"; username: string; phrase: string; passphrase: string; newPassword: string };

/** The longest recovery key input accepted (the shown key is 37 characters). */
const MAX_RECOVERY_KEY_INPUT = 64;

/**
 * A password reset: the account is chosen only by the typed name; Rust
 * resolves and checks it. The new password meets the same policy as a new
 * account and must be confirmed.
 */
export function rescueRequest(
  username: string,
  newPassword: string,
  confirmPassword: string,
  method: RecoveryMethod = "mac",
  recoveryKey = "",
  phrase = "",
  passphrase = "",
): RescueCommand | { error: string } {
  const name = normalizeAccountName(username);

  if (!ACCOUNT_NAME.test(name)) return { error: "Enter the account name." };
  const key = recoveryKey.trim();
  if (method === "key" && (key.length === 0 || key.length > MAX_RECOVERY_KEY_INPUT)) {
    return { error: "Enter your recovery key." };
  }
  const words = phrase.trim().split(/\s+/).filter(Boolean).join(" ");
  if (method === "phrase" && !words) return { error: "Enter your 24-word recovery phrase." };
  const weak = newPasswordError(newPassword, confirmPassword, name);
  if (weak) return { error: weak };

  if (method === "phrase") return { command: "recover_with_phrase", username: name, phrase: words, passphrase, newPassword };
  return method === "key"
    ? { command: "recover_with_key", username: name, recoveryKey: key, newPassword }
    : { command: "rescue_account", username: name, newPassword };
}

/** Exactly the arguments that cross to Rust for a reset: no id, principal, or session. */
export function rescueArgs(request: RescueCommand): Record<string, string> {
  if (request.command === "recover_with_phrase") {
    return { username: request.username, phrase: request.phrase, passphrase: request.passphrase, newPassword: request.newPassword };
  }
  return request.command === "recover_with_key"
    ? { username: request.username, recoveryKey: request.recoveryKey, newPassword: request.newPassword }
    : { username: request.username, newPassword: request.newPassword };
}

/**
 * The confirmation shown before macOS is asked. It names exactly the
 * account that was typed (normalized as Rust does) and never the account
 * that is signed in. Whether the account exists is decided only in Rust,
 * after this step and before macOS is asked, with a generic error.
 */
export function rescueConfirmation(
  request: RescueCommand,
  signedInAs: string,
): { target: string; note: string } {
  const current = normalizeAccountName(signedInAs);
  const note = !current
    ? "No account is signed in on this Mac right now."
    : current === request.username
      ? "This is the account signed in now. It will be signed out."
      : `You are signed in as ${current}. ${current} is not changed.`;
  return { target: request.username, note };
}

/** A recovery key as Rust shows it: ARXK- then 27 Crockford Base32 symbols in groups. */
export const RECOVERY_KEY = /^ARXK(-[0-9A-HJKMNP-TV-Z]{5}){5}-[0-9A-HJKMNP-TV-Z]{2}$/;

export function logoutRequest(signedIn: boolean): LogoutCommand | { error: string } {
  if (!signedIn) return { error: "Sign in to continue" };
  return { command: "logout" };
}

export function commandCarriesPrincipal(value: object): boolean {
  return Object.keys(value).some((key) => key.toLowerCase().includes("principal"));
}

/** Rust refuses every Drive change without a valid session. */
export const SIGN_IN_TO_CHANGE = "Sign in to make changes.";

export function sessionErrorText(message: string): string {
  return message === "Session is not valid" ? SIGN_IN_TO_CHANGE : message;
}
