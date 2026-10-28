import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// L1-4: with a recovery phrase, a backup is made to it by default (no
// password); Verify and Restore open a backup with the typed phrase; the
// age identity is exported after typing the phrase. Rust is mocked, with
// a TEST phrase only.

const PHRASE = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

async function start(page: Page, configured = true): Promise<void> {
  await page.addInitScript(installTauriMock);
  if (configured) {
    await page.addInitScript(() => {
      (window as any).__mock.state.recovery = { configured: true, passphrase: false, created: 1_800_000_000, verifier: "012dd1a3" };
      (window as any).__mock.state.pauseBackupAt = null;
    });
  }
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
  await page.click("#more-button");
  await page.click("#more-settings");
  await expect(page.locator("#settings-panel")).toHaveClass(/visible/);
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);

test("a backup goes to the recovery phrase by default, without a password", async ({ page }) => {
  await start(page);
  await page.click("#backup-start");
  await expect(page.locator("#backup-key-choice")).toBeVisible();
  await expect(page.locator("#backup-key-phrase")).toBeChecked();
  await expect(page.locator("#backup-password-fields")).toBeHidden();
  await expect(page.locator("#backup-submit")).toBeEnabled();
  await page.click("#backup-submit");
  await expect(page.locator("#backup-result-message")).toContainText("Backup saved as ARXSHIP-2026-10-22.arxbackup");
  expect(await calls(page, "start_vault_backup")).toEqual([{ password: "", usePhrase: true }]);
});

test("a password can still be chosen; without a phrase only the password is offered", async ({ page }) => {
  await start(page);
  await page.click("#backup-start");
  await page.check("#backup-key-password");
  await expect(page.locator("#backup-password-fields")).toBeVisible();
  await expect(page.locator("#backup-submit")).toBeDisabled();

  const bare = await page.context().newPage();
  await start(bare, false);
  await bare.click("#backup-start");
  await expect(bare.locator("#backup-key-choice")).toBeHidden();
  await expect(bare.locator("#backup-password-fields")).toBeVisible();
});

test("Verify and Restore open a backup with the typed phrase", async ({ page }) => {
  await start(page);
  await page.click("#verify-start");
  await page.locator("#verify-form details summary").click();
  await page.fill("#verify-phrase", PHRASE);
  await page.click("#verify-submit");
  await expect(page.locator("#verify-result")).toBeVisible();
  expect(await calls(page, "verify_backup_file")).toEqual([{ password: "", phrase: PHRASE, passphrase: "" }]);
  await expect(page.locator("#verify-phrase")).toHaveValue("");
  await page.click("#verify-cancel-form");

  await page.click("#restore-start");
  await page.locator("#restore-form details summary").click();
  await page.fill("#restore-phrase", PHRASE);
  await page.click("#restore-open");
  await expect(page.locator("#restore-confirm")).toBeVisible();
  expect(await calls(page, "inspect_backup")).toEqual([{ password: "", phrase: PHRASE, passphrase: "" }]);
  await expect(page.locator("#restore-phrase")).toHaveValue("");
  await page.check("#restore-acknowledge");
  await page.click("#restore-submit");
  await expect.poll(() => calls(page, "start_vault_restore")).toEqual([{ password: "", phrase: PHRASE, passphrase: "" }]);
});

test("the age identity is exported after typing the phrase", async ({ page }) => {
  await start(page);
  await page.click("#identity-export-open");
  await page.fill("#identity-phrase", PHRASE);
  await page.click("#identity-export");
  await expect(page.locator("#identity-message")).toHaveText(
    "Saved arxship-backup-identity.txt. It opens your recovery-phrase backups with age; keep it as safe as the phrase.",
  );
  expect(await calls(page, "export_backup_identity")).toEqual([{ phrase: PHRASE, passphrase: "" }]);
  await expect(page.locator("#identity-phrase")).toHaveValue("");
});
