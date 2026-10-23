import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// Settings → Verify backup…: read-only. The password opens the backup and
// every file is checked; a wrong password or a damaged file says so. No
// Restore command is ever called.
const SHOTS = "test-results/ui/screenshots";
const PASSWORD = "harbor-Lamp-5826-quiet";

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
  await page.click("#more-button");
  await page.click("#more-settings");
  await expect(page.locator("#settings-panel")).toHaveClass(/visible/);
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const message = (page: Page) => page.locator("#verify-message");

test("Verify reads the chosen backup and shows what was checked; a wrong password can be retried", async ({ page }) => {
  await start(page);
  await page.click("#verify-start");
  await expect(page.locator("#verify-form")).toBeVisible();
  await expect(page.locator("#verify-file-name")).toHaveText("ARXSHIP-2026-10-23.arxbackup");

  await page.fill("#verify-password", "not-the-password");
  await page.click("#verify-submit");
  await expect(message(page)).toHaveText("Verify failed: The password does not open this backup.");
  await expect(page.locator("#verify-result")).toBeHidden();
  await expect(page.locator("#verify-password")).toHaveValue("");

  await page.fill("#verify-password", PASSWORD);
  await page.click("#verify-submit");
  await expect(message(page)).toHaveText("Backup OK: every file matches its manifest. Nothing was changed.");
  await expect(page.locator("#verify-result")).toBeVisible();
  await expect(page.locator("#verify-result")).toContainText("Files checked3000");
  await expect(page.locator("#verify-result")).toContainText("Search modelnomic-embed-text");
  await expect(page.locator("#verify-result")).toContainText("Links outside the vault skipped0");
  await expect(page.locator("#verify-password")).toHaveValue("");
  await page.screenshot({ path: `${SHOTS}/12-verify-ok.png` });

  expect(await calls(page, "verify_backup_file")).toEqual([{ password: "not-the-password" }, { password: PASSWORD }]);
  for (const command of ["choose_backup_file", "inspect_backup", "start_vault_restore", "start_vault_backup"]) {
    expect(await calls(page, command), command).toHaveLength(0);
  }

  await page.click("#verify-cancel-form");
  await expect(page.locator("#settings-overview")).toBeVisible();
});

test("Verify shows how many links out of the vault the backup left out", async ({ page }) => {
  await start(page);
  await page.evaluate(() => ((window as any).__mock.state.skippedLinks = 5));
  await page.click("#verify-start");
  await page.fill("#verify-password", PASSWORD);
  await page.click("#verify-submit");
  await expect(message(page)).toHaveText("Backup OK: every file matches its manifest. Nothing was changed.");
  await expect(page.locator("#verify-result")).toContainText("Links outside the vault skipped5");
});

test("a damaged backup fails with a clear message; cancelling the file dialog changes nothing", async ({ page }) => {
  await start(page);
  await page.evaluate(() => ((window as any).__mock.state.verifyFile = null));
  await page.click("#verify-start");
  await expect(page.locator("#settings-overview")).toBeVisible();
  await expect(page.locator("#verify-form")).toBeHidden();

  await page.evaluate(() => {
    const state = (window as any).__mock.state;
    state.verifyFile = "ARXSHIP-damaged.arxbackup";
    state.verifyCorrupt = true;
  });
  await page.click("#verify-start");
  await page.fill("#verify-password", PASSWORD);
  await page.click("#verify-submit");
  await expect(message(page)).toHaveText("Verify failed: The backup is damaged, incomplete, or not safe to open.");
  await expect(page.locator("#verify-result")).toBeHidden();
});
