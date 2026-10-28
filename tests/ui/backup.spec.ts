import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// Settings → Back Up and Restore, end to end in the window, with Rust
// mocked. Screenshots go to test-results/ui/screenshots/.
const SHOTS = "test-results/ui/screenshots";
const STRONG = "violet-Anchor-7391-drift";
const RESTORE_PASSWORD = "harbor-Lamp-5826-quiet";

async function openSettings(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
  await page.click("#more-button");
  await page.click("#more-settings");
  await expect(page.locator("#settings-panel")).toHaveClass(/visible/);
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const release = (page: Page) => page.evaluate(() => (window as any).__mock.release());
const paused = (page: Page) => page.evaluate(() => (window as any).__mock.paused());

test("Back Up: status, password rules, same-disk warning, progress, and Cancel", async ({ page }) => {
  await openSettings(page);
  await expect(page.locator("#backup-last")).toHaveText("Last backup: 10 days ago");
  await expect(page.locator("#backup-banner")).toBeVisible();
  await expect(page.locator("#backup-banner")).toContainText("10 days old");
  await expect(page.locator("#backup-old-vaults")).toContainText("12.4 MB");
  await page.screenshot({ path: `${SHOTS}/1-settings.png` });

  await page.click("#backup-start");
  await expect(page.locator("#backup-form")).toBeVisible();
  await expect(page.locator("#backup-file-name")).toHaveText("ARXSHIP-2026-10-22.arxbackup");
  await expect(page.locator("#backup-same-volume")).toHaveText(
    "This backup does not protect your data if this Mac is lost or damaged. Also keep a copy on an external disk or in iCloud.",
  );
  const submit = page.locator("#backup-submit");
  await expect(submit).toBeDisabled();

  await page.fill("#backup-password", "password");
  await page.fill("#backup-confirm", "password");
  await expect(page.locator("#backup-form-message")).toContainText("Choose a stronger password");
  await expect(submit).toBeDisabled();

  await page.fill("#backup-password", STRONG);
  await page.fill("#backup-confirm", STRONG + "x");
  await expect(page.locator("#backup-match")).toHaveText("Passwords do not match");
  await page.fill("#backup-confirm", STRONG);
  await expect(page.locator("#backup-form-message")).toContainText("cannot be recovered");
  await expect(submit).toBeDisabled();
  await page.check("#backup-acknowledge");
  await expect(submit).toBeEnabled();
  await page.screenshot({ path: `${SHOTS}/2-backup-form.png` });

  await submit.click();
  await expect(page.locator("#backup-progress")).toBeVisible();
  await expect.poll(() => paused(page)).toBe(true);
  await expect(page.locator("#backup-progress-label")).toHaveText("Encrypting and saving — 50%");
  await expect(page.locator("#backup-progress-step")).toHaveText("Step 2 of 2");
  await expect(page.locator("#backup-progress-cancel")).toBeEnabled();
  await page.screenshot({ path: `${SHOTS}/3-backup-progress.png` });
  await release(page);
  await expect(page.locator("#backup-result-message")).toContainText("Backup saved as ARXSHIP-2026-10-22.arxbackup: 3000 files, 300 MB.");
  await expect(page.locator("#backup-result-message")).toContainText("also keep a copy elsewhere");
  await expect(page.locator("#backup-result-warning")).toBeHidden();
  expect((await calls(page, "start_vault_backup"))[0]).toEqual({ password: STRONG, usePhrase: false });
  // The typed password is gone from the form.
  await expect(page.locator("#backup-password")).toHaveValue("");

  await page.click("#backup-result-done");
  await expect(page.locator("#backup-last")).toHaveText("Last backup: today");
  await expect(page.locator("#backup-banner")).toBeHidden();

  // A second backup, cancelled while it writes.
  await page.click("#backup-start");
  await page.fill("#backup-password", STRONG);
  await page.fill("#backup-confirm", STRONG);
  await page.check("#backup-acknowledge");
  await page.click("#backup-submit");
  await expect.poll(() => paused(page)).toBe(true);
  await page.click("#backup-progress-cancel");
  await expect(page.locator("#backup-result-message")).toHaveText("Backup cancelled. Nothing was saved.");
  expect(await calls(page, "cancel_vault_operation")).toHaveLength(1);
});

test("a backup that left links out of the vault behind says how many, after it finishes", async ({ page }) => {
  await openSettings(page);
  await page.evaluate(() => {
    const state = (window as any).__mock.state;
    state.pauseBackupAt = null;
    state.skippedLinks = 2;
  });
  await page.click("#backup-start");
  await page.fill("#backup-password", STRONG);
  await page.fill("#backup-confirm", STRONG);
  await page.check("#backup-acknowledge");
  await page.click("#backup-submit");
  await expect(page.locator("#backup-result-message")).toContainText("Backup saved as");
  await expect(page.locator("#backup-result-warning")).toBeVisible();
  await expect(page.locator("#backup-result-warning")).toHaveText(
    "2 links pointing outside the vault were skipped; they are not in the backup.",
  );
  await page.screenshot({ path: `${SHOTS}/13-backup-skipped-links.png` });

  // The next backup without such links shows no warning.
  await page.click("#backup-result-done");
  await page.evaluate(() => ((window as any).__mock.state.skippedLinks = 0));
  await page.click("#backup-start");
  await page.fill("#backup-password", STRONG);
  await page.fill("#backup-confirm", STRONG);
  await page.check("#backup-acknowledge");
  await page.click("#backup-submit");
  await expect(page.locator("#backup-result-message")).toContainText("Backup saved as");
  await expect(page.locator("#backup-result-warning")).toBeHidden();
});

test("Restore: password, manifest summary, explicit consent, no Cancel while replacing, then sign-in", async ({ page }) => {
  await openSettings(page);
  await page.click("#restore-start");
  await expect(page.locator("#restore-form")).toBeVisible();
  await expect(page.locator("#restore-file-name")).toHaveText("ARXSHIP-2026-10-20.arxbackup");

  await page.fill("#restore-password", "wrong-Password-1234-x");
  await page.click("#restore-open");
  await expect(page.locator("#restore-form-message")).toHaveText("The password does not open this backup.");

  await page.fill("#restore-password", RESTORE_PASSWORD);
  await page.click("#restore-open");
  await expect(page.locator("#restore-confirm")).toBeVisible();
  const preview = page.locator("#restore-preview");
  await expect(preview).toContainText("3000");
  await expect(preview).toContainText("300 MB");
  await expect(preview).toContainText("ARXSHIP 0.1.0");
  await expect(page.locator("#restore-consequence")).toContainText("ARXSHIP-Vault.before-restore-");
  await expect(page.locator("#restore-consequence")).toContainText("sign in again");
  const replace = page.locator("#restore-submit");
  await expect(replace).toBeDisabled();
  await page.check("#restore-acknowledge");
  await expect(replace).toBeEnabled();
  await page.screenshot({ path: `${SHOTS}/4-restore-confirm.png` });

  await replace.click();
  await expect.poll(() => paused(page)).toBe(true);
  await expect(page.locator("#backup-progress-label")).toHaveText("Replacing the vault");
  await expect(page.locator("#backup-progress-step")).toHaveText("Step 4 of 4");
  await expect(page.locator("#backup-progress-cancel")).toBeDisabled();
  // The sheet stays open while the vault is replaced.
  await expect(page.locator("#close-settings-panel")).toBeDisabled();
  await page.click("#close-settings-panel", { force: true });
  await expect(page.locator("#settings-panel")).toHaveClass(/visible/);
  await page.screenshot({ path: `${SHOTS}/5-restore-replacing.png` });
  await release(page);

  await expect(page.locator("#settings-panel")).not.toHaveClass(/visible/);
  await expect(page.locator("#account-panel")).toHaveClass(/visible/);
  await expect(page.locator("#account-message")).toHaveText("The vault was restored. Sign in with an account from the backup.");
  await expect(page.locator("#account-button")).toHaveText("Sign in");
  expect((await calls(page, "start_vault_restore"))[0]).toEqual({ password: RESTORE_PASSWORD });
  await page.screenshot({ path: `${SHOTS}/6-after-restore-sign-in.png` });
});

test("Restore can be cancelled before replacing; an earlier vault is deleted only after confirming", async ({ page }) => {
  await openSettings(page);
  await page.evaluate(() => ((window as any).__mock.state.pauseRestoreAt = null));
  await page.click("#restore-start");
  await page.fill("#restore-password", RESTORE_PASSWORD);
  await page.click("#restore-open");
  await page.check("#restore-acknowledge");
  await page.click("#restore-submit");
  await page.click("#backup-progress-cancel");
  await expect(page.locator("#backup-result-message")).toHaveText("Restore cancelled. The vault was not changed.");
  await expect(page.locator("#account-button")).toHaveText("naufal");

  await page.click("#backup-result-done");
  await page.click("[data-old-vault='0']");
  const dialog = page.locator(".modal").filter({ hasText: "Delete this earlier vault?" });
  await expect(dialog).toContainText("permanently");
  await expect(dialog).toContainText("cannot be undone");
  await page.screenshot({ path: `${SHOTS}/7-delete-old-vault.png` });
  await dialog.getByRole("button", { name: "Delete Permanently" }).click();
  await expect(page.locator("#backup-old-vaults")).toContainText("No earlier vaults are kept.");
  expect(await calls(page, "delete_previous_vault")).toEqual([{ name: "ARXSHIP-Vault.before-restore-20261001T080000Z" }]);
});
