import { newPasswordError } from "./passwordPolicy.ts";

/**
 * Settings → Backup: what the window shows and allows. Rust decides and
 * does everything (commands/backup.rs): it opens the file dialogs, keeps the
 * paths, checks the password again, and sends progress. This module is the
 * pure part, so it can be tested without a window.
 */

export type PreviousVault = { name: string; created_utc: string | null; bytes: number };
export type BackupStatus = { last_backup_utc: string | null; file_name: string | null; previous: PreviousVault[] };
export type BackupTarget = { file_name: string; same_volume: boolean };
export type BackupPreview = {
  format_version: number;
  app_version: string;
  created_utc: string;
  embedding_model: string;
  files: number;
  bytes: number;
  /** Links out of the vault left out (absent in older backups). */
  skipped_outside_links?: number;
};
export type BackupProgress = {
  operation: "backup" | "restore";
  stage: string;
  done: number;
  total: number;
  can_cancel: boolean;
};

export const STALE_AFTER_DAYS = 7;

export const SAME_VOLUME_WARNING =
  "This backup does not protect your data if this Mac is lost or damaged. Also keep a copy on an external disk or in iCloud.";
export const PASSWORD_ACKNOWLEDGEMENT = "I understand this password cannot be recovered.";

const DAY_MS = 24 * 60 * 60 * 1000;

/** Whole days from `iso` to `now`; never negative. */
export function daysSince(iso: string, now: Date): number {
  const then = Date.parse(iso);
  if (Number.isNaN(then)) return Number.POSITIVE_INFINITY;
  return Math.max(0, Math.floor((now.getTime() - then) / DAY_MS));
}

export function lastBackupText(status: Pick<BackupStatus, "last_backup_utc">, now: Date): string {
  if (!status.last_backup_utc) return "Last backup: never";
  const days = daysSince(status.last_backup_utc, now);
  if (!Number.isFinite(days)) return "Last backup: unknown";
  if (days === 0) return "Last backup: today";
  return `Last backup: ${days} ${days === 1 ? "day" : "days"} ago`;
}

/** The reminder shown in Settings, or null when a backup is recent. */
export function backupBanner(status: Pick<BackupStatus, "last_backup_utc">, now: Date): string | null {
  if (!status.last_backup_utc) return "This vault has never been backed up. Back it up now.";
  const days = daysSince(status.last_backup_utc, now);
  if (days > STALE_AFTER_DAYS) {
    return Number.isFinite(days)
      ? `The last backup is ${days} days old. Back up again.`
      : "The last backup date is unreadable. Back up again.";
  }
  return null;
}

const RECOVERY_SYMBOLS = /^[0-9A-HJKMNP-TV-Z]{27}$/;

/**
 * True for anything Rust would read as a recovery key (any case, dashes,
 * spaces, O/I/L for 0/1). A backup password must not be one. Rust checks
 * the key's check symbol too; this errs on the side of refusing.
 */
export function looksLikeRecoveryKey(value: string): boolean {
  const upper = value.trim().toUpperCase();
  const body = (upper.startsWith("ARXK") ? upper.slice(4) : upper)
    .replace(/[- ]/g, "")
    .replace(/O/g, "0")
    .replace(/[IL]/g, "1");
  return RECOVERY_SYMBOLS.test(body);
}

/** Why Back Up cannot start yet, or null. Never includes the password. */
export function backupPasswordError(password: string, confirm: string, acknowledged: boolean): string | null {
  if (looksLikeRecoveryKey(password)) return "Choose a backup password that is not a recovery key.";
  const policy = newPasswordError(password, confirm, "");
  if (policy) return policy;
  if (!acknowledged) return "Confirm that you understand the password cannot be recovered.";
  return null;
}

export const STAGES: Record<BackupProgress["operation"], readonly (readonly [string, string])[]> = {
  backup: [
    ["snapshot", "Taking a snapshot of the vault"],
    ["writing", "Encrypting and saving"],
  ],
  restore: [
    ["verifying", "Verifying the backup"],
    ["extracting", "Unpacking"],
    ["checking", "Checking every file"],
    ["replacing", "Replacing the vault"],
  ],
};

export type ProgressView = {
  label: string;
  step: number;
  steps: number;
  /** 0–100 for the bar; null while a step has no byte count. */
  percent: number | null;
  canCancel: boolean;
};

export function progressView(event: BackupProgress): ProgressView {
  const stages = STAGES[event.operation];
  const index = stages.findIndex(([stage]) => stage === event.stage);
  const label = index >= 0 ? stages[index][1] : "Working";
  const percent = event.total > 0 ? Math.min(100, Math.round((event.done / event.total) * 100)) : null;
  return {
    label,
    step: index + 1,
    steps: stages.length,
    percent,
    // Once replacing starts, the restore always finishes.
    canCancel: event.can_cancel && event.stage !== "replacing",
  };
}

export function formatBytes(bytes: number): string {
  if (bytes < 1000) return `${bytes} bytes`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1000;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit += 1;
  }
  return `${value >= 100 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

export function formatDate(iso: string | null): string {
  if (!iso) return "Unknown date";
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "Unknown date";
  return date.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

/** The Restore preview: what the backup holds. */
export function previewRows(preview: BackupPreview): [string, string][] {
  return [
    ["Backed up", formatDate(preview.created_utc)],
    ["Files", String(preview.files)],
    ["Size", formatBytes(preview.bytes)],
    ["Made by", `ARXSHIP ${preview.app_version}`],
  ];
}

/** Settings → Verify backup…: what was checked. */
export function verifyRows(result: BackupPreview): [string, string][] {
  return [
    ["Backed up", formatDate(result.created_utc)],
    ["Files checked", String(result.files)],
    ["Size", formatBytes(result.bytes)],
    ["Made by", `ARXSHIP ${result.app_version}`],
    ["Format", `version ${result.format_version}`],
    ["Search model", result.embedding_model || "none recorded"],
    ["Links outside the vault skipped", String(result.skipped_outside_links ?? 0)],
  ];
}

/** After a backup: links out of the vault (a .venv, node_modules) were left out. */
export function skippedLinksWarning(count: number | undefined): string | null {
  if (!count) return null;
  return count === 1
    ? "1 link pointing outside the vault was skipped; it is not in the backup."
    : `${count} links pointing outside the vault were skipped; they are not in the backup.`;
}

export const VERIFY_OK = "Backup OK: every file matches its manifest. Nothing was changed.";
export const VERIFY_RUNNING = "Verifying… the whole backup is read; a large one takes a while.";

/** A failed check, in one sentence: Rust's own fixed message. */
export function verifyFailure(error: unknown): string {
  const message =
    error && typeof error === "object" && typeof (error as { message?: unknown }).message === "string"
      ? (error as { message: string }).message
      : "The backup could not be read.";
  return `Verify failed: ${message}`;
}

export function restoreConsequence(vaultName = "ARXSHIP-Vault"): string {
  return (
    `Replace the current vault with this backup. The current vault is kept beside it as ` +
    `${vaultName}.before-restore-… and is not deleted. You will need to sign in again.`
  );
}

export function deleteOldVaultMessage(vault: PreviousVault): string {
  return `Delete “${vault.name}” (${formatBytes(vault.bytes)}) permanently? This cannot be undone.`;
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#039;");
}

export function previewMarkup(preview: BackupPreview): string {
  return previewRows(preview)
    .map(([label, value]) => `<div class="backup-row"><span>${escapeHtml(label)}</span><strong>${escapeHtml(value)}</strong></div>`)
    .join("");
}

export function previousVaultsMarkup(previous: PreviousVault[]): string {
  if (previous.length === 0) return `<p class="version-empty">No earlier vaults are kept.</p>`;
  return previous
    .map(
      (vault, index) =>
        `<div class="backup-row backup-old-vault">` +
        `<span><strong>${escapeHtml(formatDate(vault.created_utc))}</strong> · ${escapeHtml(formatBytes(vault.bytes))}` +
        `<br><small>${escapeHtml(vault.name)}</small></span>` +
        `<button class="secondary-button" type="button" data-old-vault="${index}">Delete…</button></div>`,
    )
    .join("");
}

export type BackupFormView = { canStart: boolean; error: string | null; warning: string | null };

/** The Back Up form: Start only with a valid, confirmed, acknowledged password. */
export function backupFormView(form: {
  password: string;
  confirm: string;
  acknowledged: boolean;
  target: BackupTarget;
}): BackupFormView {
  const error = backupPasswordError(form.password, form.confirm, form.acknowledged);
  return {
    canStart: error === null,
    // Shown only once something is typed: an empty form is not an error.
    error: form.password.length === 0 && form.confirm.length === 0 ? null : error,
    warning: form.target.same_volume ? SAME_VOLUME_WARNING : null,
  };
}

// ------------------------------------------- Clean up search index (Ask)

/** Ask index rows of accounts this vault no longer has (after a restore). */
export type OrphanCounts = { users: number; documents: number; chunks: number };
export type ApiReply = { status: number; body: unknown };

export function isOrphanCounts(value: unknown): value is OrphanCounts {
  if (typeof value !== "object" || value === null) return false;
  const counts = value as Record<string, unknown>;
  return ["users", "documents", "chunks"].every(
    (key) => typeof counts[key] === "number" && Number.isInteger(counts[key]) && (counts[key] as number) >= 0,
  );
}

export function hasOrphans(counts: OrphanCounts): boolean {
  return counts.users > 0 || counts.documents > 0 || counts.chunks > 0;
}

function plural(count: number, one: string, many: string): string {
  return `${count} ${count === 1 ? one : many}`;
}

export function orphanSummary(counts: OrphanCounts): string {
  return (
    `${plural(counts.documents, "document", "documents")} (${plural(counts.chunks, "indexed passage", "indexed passages")}) ` +
    `from ${plural(counts.users, "account", "accounts")} this vault no longer has`
  );
}

export function orphanConfirmMessage(counts: OrphanCounts): string {
  return (
    `Remove ${orphanSummary(counts)} from the search index? ` +
    "Files in the vault and remote drives are not touched. This cannot be undone."
  );
}

/** What went wrong with a count or cleanup reply, or null if it is usable. */
export function indexReplyError(reply: ApiReply): string | null {
  if (reply.status >= 200 && reply.status < 300) return null;
  const detail = (reply.body as { detail?: unknown } | null)?.detail;
  if (reply.status === 409 && typeof detail === "string") return detail;
  if (reply.status === 401) return "Sign in again to clean up the search index.";
  return "The search index cannot be checked right now. Start the ARXSHIP API and try again.";
}
