/**
 * L1: the recovery phrase ceremony as the window shows it. Rust makes the
 * phrase, checks the typed words, and keeps only the result; the window
 * shows the 24 words once and forgets them.
 */

export type RecoveryStatus = {
  configured: boolean;
  passphrase: boolean;
  created: number;
  /** The verifier's first 8 hex digits. */
  verifier: string;
};

/** Shown, all of them, before a phrase is made. The first is required word for word. */
export const RECOVERY_WARNINGS = [
  "Never use a crypto wallet's recovery phrase (Bitcoin or any other) here, and never use this phrase in a wallet. If one leaks, the other leaks too.",
  "The 24 words are shown once. Write them on paper, numbered, now; never photograph them or type them into another app, note, or cloud service.",
  "If you lose both the words and this Mac, your encrypted data and backups cannot be recovered. Nobody, including ARXSHIP, can reset the phrase.",
  "Turn screen sharing and screen recording off before you continue. ARXSHIP only ever asks for the phrase here and in Restore, never by email, web, or chat.",
];

export const PASSPHRASE_NOTE =
  "Optional. A passphrase is a second secret added to the words: the same words with another passphrase give completely different keys. It must be strong and you must keep it apart from the words; forgetting it is the same as losing the phrase.";

export function checkPassphrase(first: string, second: string): string {
  if (!first && !second) return "";
  if ([...first].length < 12) return "A passphrase needs at least 12 characters (leave both fields empty for none).";
  if (first !== second) return "The two passphrases do not match.";
  return "";
}

export function quizLabel(position: number): string {
  return `Word #${position}`;
}

export function recoveryStatusText(status: RecoveryStatus, formatDate: (unix: number) => string = (unix) => new Date(unix * 1000).toLocaleDateString()): string {
  if (!status.configured) return "Not set up. Create one to recover this vault on another Mac.";
  const passphrase = status.passphrase ? "with a passphrase" : "without a passphrase";
  return `Set up on ${formatDate(status.created)}, ${passphrase} (id ${status.verifier}). The phrase is not stored anywhere on this Mac.`;
}
