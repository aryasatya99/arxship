import {
  backupBanner,
  backupFormView,
  backupPasswordError,
  daysSince,
  deleteOldVaultMessage,
  formatBytes,
  hasOrphans,
  indexReplyError,
  isOrphanCounts,
  lastBackupText,
  orphanConfirmMessage,
  looksLikeRecoveryKey,
  PASSWORD_ACKNOWLEDGEMENT,
  previewMarkup,
  previousVaultsMarkup,
  progressView,
  restoreConsequence,
  SAME_VOLUME_WARNING,
  VERIFY_OK,
  verifyFailure,
  verifyRows,
  skippedLinksWarning,
  STAGES,
  type BackupProgress,
} from "./backup.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

const NOW = new Date("2026-10-22T12:00:00Z");
const STRONG = "violet-Anchor-7391-drift";
const KEY = "ARXK-7QH2M-9KD4R-XW3PB-T6YNC-0FJ8S-4V";
const away = { file_name: "a.arxbackup", same_volume: false };

test("the last backup line counts whole days", () => {
  assert(lastBackupText({ last_backup_utc: null }, NOW) === "Last backup: never", "never");
  assert(lastBackupText({ last_backup_utc: "2026-10-22T08:00:00Z" }, NOW) === "Last backup: today", "today");
  assert(lastBackupText({ last_backup_utc: "2026-10-21T11:00:00Z" }, NOW) === "Last backup: 1 day ago", "1 day");
  assert(lastBackupText({ last_backup_utc: "2026-10-12T12:00:00Z" }, NOW) === "Last backup: 10 days ago", "10 days");
  assert(daysSince("2026-10-23T00:00:00Z", NOW) === 0, "a clock behind is not negative");
  assert(lastBackupText({ last_backup_utc: "not a date" }, NOW) === "Last backup: unknown", "unreadable");
});

test("the banner shows after more than 7 days, or when never backed up", () => {
  assert(backupBanner({ last_backup_utc: null }, NOW)?.includes("never been backed up") === true, "never");
  assert(backupBanner({ last_backup_utc: "2026-10-15T12:00:00Z" }, NOW) === null, "exactly 7 days: no banner");
  assert(backupBanner({ last_backup_utc: "2026-10-14T11:00:00Z" }, NOW)?.includes("8 days old") === true, "8 days");
  assert(backupBanner({ last_backup_utc: "2026-10-22T01:00:00Z" }, NOW) === null, "today");
  assert(backupBanner({ last_backup_utc: "garbage" }, NOW) !== null, "an unreadable date reminds");
});

test("a backup password follows the policy, matches, and is acknowledged", () => {
  assert(backupPasswordError(STRONG, STRONG, true) === null, "a good password");
  assert(backupPasswordError("password", "password", true)?.startsWith("Choose a stronger password") === true, "weak");
  assert(backupPasswordError(STRONG, STRONG + "x", true) === "The passwords do not match.", "mismatch");
  assert(backupPasswordError(STRONG, STRONG, false)?.includes("cannot be recovered") === true, "the box is required");
  assert(!(backupPasswordError(STRONG, STRONG, false) ?? "").includes(STRONG), "no password in a message");
});

test("a recovery key in any spelling is refused as a backup password", () => {
  for (const spelling of [KEY, KEY.toLowerCase(), KEY.replace(/-/g, ""), KEY.replace(/-/g, " "), KEY.slice(5)]) {
    assert(looksLikeRecoveryKey(spelling), `not seen as a key: ${spelling}`);
    assert(backupPasswordError(spelling, spelling, true) === "Choose a backup password that is not a recovery key.", spelling);
  }
  assert(!looksLikeRecoveryKey(STRONG), "an ordinary password");
  assert(!looksLikeRecoveryKey("ARXK-SHORT"), "too short");
});

test("the form starts only when valid and warns about the vault's own disk", () => {
  const empty = backupFormView({ password: "", confirm: "", acknowledged: false, target: away });
  assert(!empty.canStart && empty.error === null && empty.warning === null, "an empty form is quiet");
  const unticked = backupFormView({ password: STRONG, confirm: STRONG, acknowledged: false, target: away });
  assert(!unticked.canStart && unticked.error !== null, "the acknowledgement is required");
  const ready = backupFormView({ password: STRONG, confirm: STRONG, acknowledged: true, target: away });
  assert(ready.canStart && ready.error === null && ready.warning === null, "ready, another disk");
  const sameDisk = backupFormView({ password: STRONG, confirm: STRONG, acknowledged: true, target: { ...away, same_volume: true } });
  assert(sameDisk.canStart, "the warning does not block");
  assert(sameDisk.warning === SAME_VOLUME_WARNING, "same-disk warning");
  assert(PASSWORD_ACKNOWLEDGEMENT === "I understand this password cannot be recovered.", "the box text");
});

test("Cancel works until a restore starts replacing the vault", () => {
  const at = (operation: BackupProgress["operation"], stage: string, done = 0, total = 0) =>
    progressView({ operation, stage, done, total, can_cancel: stage !== "replacing" });
  for (const [stage] of STAGES.backup) assert(at("backup", stage).canCancel, `backup ${stage}`);
  for (const stage of ["verifying", "extracting", "checking"]) assert(at("restore", stage).canCancel, `restore ${stage}`);
  assert(!at("restore", "replacing").canCancel, "replacing cannot be cancelled");
  // Even if Rust said otherwise, the window keeps Cancel off while replacing.
  assert(!progressView({ operation: "restore", stage: "replacing", done: 0, total: 0, can_cancel: true }).canCancel, "never on");
});

test("progress names the step and the share done", () => {
  const view = progressView({ operation: "restore", stage: "extracting", done: 150, total: 300, can_cancel: true });
  assert(view.step === 2 && view.steps === 4 && view.percent === 50 && view.label === "Unpacking", JSON.stringify(view));
  assert(progressView({ operation: "backup", stage: "snapshot", done: 0, total: 0, can_cancel: true }).percent === null, "no bytes yet");
  assert(progressView({ operation: "backup", stage: "writing", done: 400, total: 300, can_cancel: true }).percent === 100, "capped");
});

test("the restore preview and consequences are explicit and escaped", () => {
  const markup = previewMarkup({ format_version: 1, app_version: "0.1.0<b>", created_utc: "2026-10-20T09:00:00Z", embedding_model: "nomic-embed-text", files: 42, bytes: 3_200_000 });
  assert(markup.includes("42") && markup.includes("3.2 MB") && markup.includes("ARXSHIP 0.1.0&lt;b&gt;"), markup);
  assert(!markup.includes("<b>"), "escaped");
  const consequence = restoreConsequence();
  assert(consequence.includes("ARXSHIP-Vault.before-restore-") && consequence.includes("sign in again"), consequence);
});

test("old vaults list with a permanent delete", () => {
  assert(previousVaultsMarkup([]).includes("No earlier vaults"), "empty");
  const vault = { name: "ARXSHIP-Vault.before-restore-20261020T090000Z", created_utc: "2026-10-20T09:00:00Z", bytes: 12_000_000 };
  const markup = previousVaultsMarkup([vault]);
  assert(markup.includes('data-old-vault="0"') && markup.includes("12.0 MB") && markup.includes(vault.name), markup);
  const message = deleteOldVaultMessage(vault);
  assert(message.includes("permanently") && message.includes("cannot be undone"), message);
  assert(formatBytes(999) === "999 bytes" && formatBytes(1_500) === "1.5 KB" && formatBytes(250_000_000) === "250 MB", "sizes");
});

test("the index cleanup shows counts first and explains what is left alone", () => {
  const counts = { users: 1, documents: 2, chunks: 5 };
  assert(isOrphanCounts(counts) && hasOrphans(counts), "counts");
  assert(!hasOrphans({ users: 0, documents: 0, chunks: 0 }), "nothing to clean");
  for (const bad of [null, {}, { users: -1, documents: 0, chunks: 0 }, { users: 1.5, documents: 0, chunks: 0 }, { users: "1", documents: 0, chunks: 0 }]) {
    assert(!isOrphanCounts(bad), `accepted ${JSON.stringify(bad)}`);
  }
  const message = orphanConfirmMessage(counts);
  assert(message.includes("2 documents (5 indexed passages) from 1 account this vault no longer has"), message);
  assert(message.includes("not touched") && message.includes("cannot be undone"), message);
  assert(orphanConfirmMessage({ users: 1, documents: 1, chunks: 1 }).includes("1 document (1 indexed passage) from 1 account"), "singular");
});

test("index replies: refusals are shown as the API words them", () => {
  assert(indexReplyError({ status: 200, body: {} }) === null, "ok");
  assert(indexReplyError({ status: 409, body: { detail: "The vault's accounts cannot be read." } }) === "The vault's accounts cannot be read.", "409");
  assert(indexReplyError({ status: 401, body: null })?.includes("Sign in again") === true, "401");
  assert(indexReplyError({ status: 503, body: null })?.includes("Start the ARXSHIP API") === true, "down");
});

test("Verify shows what was checked and fails with Rust's own message", () => {
  const rows = verifyRows({
    format_version: 1, app_version: "0.1.0", created_utc: "2026-10-23T00:00:00Z",
    embedding_model: "nomic-embed-text", files: 3000, bytes: 300_000_000,
  });
  const labels = rows.map(([label]) => label).join(",");
  assert(labels === "Backed up,Files checked,Size,Made by,Format,Search model,Links outside the vault skipped", labels);
  assert(rows[6][1] === "0", "an older backup without the count shows 0");
  assert(rows[1][1] === "3000" && rows[4][1] === "version 1" && rows[5][1] === "nomic-embed-text", JSON.stringify(rows));
  assert(verifyRows({ format_version: 1, app_version: "0.1.0", created_utc: "x", embedding_model: "", files: 0, bytes: 0 })[5][1] === "none recorded", "no model");
  assert(VERIFY_OK.includes("Nothing was changed"), VERIFY_OK);
  assert(verifyFailure({ code: "wrong_password", message: "The password does not open this backup." }) ===
    "Verify failed: The password does not open this backup.", "wrong password");
  assert(verifyFailure("boom") === "Verify failed: The backup could not be read.", "unknown error");
});

test("skipped links: a warning only when there were some", () => {
  assert(skippedLinksWarning(0) === null && skippedLinksWarning(undefined) === null, "none");
  assert(skippedLinksWarning(1) === "1 link pointing outside the vault was skipped; it is not in the backup.", "one");
  assert(skippedLinksWarning(12) === "12 links pointing outside the vault were skipped; they are not in the backup.", "many");
  const rows = verifyRows({ format_version: 1, app_version: "0.1.0", created_utc: "x", embedding_model: "m", files: 1, bytes: 1, skipped_outside_links: 3 });
  assert(rows[6][1] === "3", JSON.stringify(rows));
});

console.log(`${passed} passed`);
