import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// Settings → Clean up search index, and the offer after a restore. The
// counts are shown before anything is removed; Rust and the API are mocked.
const SHOTS = "test-results/ui/screenshots";
const RESTORE_PASSWORD = "harbor-Lamp-5826-quiet";

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

async function openSettings(page: Page): Promise<void> {
  await page.click("#more-button");
  await page.click("#more-settings");
  await expect(page.locator("#settings-panel")).toHaveClass(/visible/);
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const dialog = (page: Page) => page.locator(".modal");

test("Settings counts first, cleans only after confirming, and reports a refused vault", async ({ page }) => {
  await start(page);
  await openSettings(page);

  // Dismissed: counted, nothing removed.
  await page.click("#index-cleanup");
  await expect(dialog(page)).toContainText("Remove 2 documents (5 indexed passages) from 1 account this vault no longer has");
  await expect(dialog(page)).toContainText("cannot be undone");
  await dialog(page).getByRole("button", { name: "Cancel" }).click();
  expect(await calls(page, "index_orphans_cleanup")).toHaveLength(0);

  // Confirmed: exactly the counted rows.
  await page.click("#index-cleanup");
  await expect(dialog(page)).toContainText("2 documents");
  await page.screenshot({ path: `${SHOTS}/8-index-cleanup-confirm.png` });
  await dialog(page).getByRole("button", { name: "Clean Up" }).click();
  await expect(page.locator("#index-cleanup-message")).toHaveText("Removed 2 documents from the search index.");
  expect(await calls(page, "index_orphans_cleanup")).toEqual([{ users: 1, documents: 2, chunks: 5 }]);

  // Nothing left: no dialog.
  await page.click("#index-cleanup");
  await expect(page.locator("#index-cleanup-message")).toHaveText("The search index has nothing to clean up.");
  await expect(dialog(page)).toHaveCount(0);

  // The vault cannot be read: refused, no dialog, nothing removed.
  await page.evaluate(() => {
    const mock = (window as any).__mock;
    mock.state.orphans = { users: 3, documents: 3, chunks: 3 };
    mock.state.vaultUnreadable = true;
  });
  await page.click("#index-cleanup");
  await expect(page.locator("#index-cleanup-message")).toHaveText("The vault's accounts cannot be read.");
  await expect(dialog(page)).toHaveCount(0);
  expect(await calls(page, "index_orphans_cleanup")).toHaveLength(1);
});

test("after a restore, signing in again offers the cleanup with its counts", async ({ page }) => {
  await start(page);
  await page.evaluate(() => ((window as any).__mock.state.pauseRestoreAt = null));
  await openSettings(page);
  await page.click("#restore-start");
  await page.fill("#restore-password", RESTORE_PASSWORD);
  await page.click("#restore-open");
  await page.check("#restore-acknowledge");
  await page.click("#restore-submit");
  await expect(page.locator("#account-panel")).toHaveClass(/visible/);
  expect(await calls(page, "index_orphans_count")).toHaveLength(0);

  await page.fill("#account-name", "naufal");
  await page.fill("#account-password", "quiet-Harbor-5826-lamp");
  await page.click("#account-sign-in");
  await expect(page.locator("#account-button")).toHaveText("naufal");
  await expect(dialog(page)).toContainText("Clean up the search index after the restore?");
  await expect(dialog(page)).toContainText("2 documents (5 indexed passages) from 1 account");
  await page.screenshot({ path: `${SHOTS}/9-offer-after-restore.png` });
  await dialog(page).getByRole("button", { name: "Clean Up" }).click();
  await expect.poll(() => calls(page, "index_orphans_cleanup")).toEqual([{ users: 1, documents: 2, chunks: 5 }]);

  // Offered once: a later sign-in does not ask again.
  await page.evaluate(() => ((window as any).__mock.state.orphans = { users: 1, documents: 1, chunks: 1 }));
  await page.click("#more-button");
  await page.click(".more-account");
  await page.fill("#account-name", "naufal");
  await page.fill("#account-password", "quiet-Harbor-5826-lamp");
  await page.click("#account-sign-in");
  await expect(page.locator("#account-panel")).not.toHaveClass(/visible/);
  expect(await calls(page, "index_orphans_count")).toHaveLength(1);
});
