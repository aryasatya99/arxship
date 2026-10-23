import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// Version History before Open: Settings shows the retention rules and the
// space versions use; a file is not opened when no version could be saved.
// Rust is mocked (tests/ui/tauri-mock.ts).

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const item = (page: Page, name: string) =>
  page.locator("#document-list .document-item", { has: page.locator(".document-name", { hasText: new RegExp(`^${name}$`) }) });

test("Settings shows how much space versions use and what is kept", async ({ page }) => {
  await start(page);
  await page.click("#more-button");
  await page.click("#more-settings");
  await expect(page.locator("#version-storage")).toHaveText("Versions use 2.4 MB: 7 versions of 3 files.");
  await expect(page.locator("#version-retention")).toHaveText(
    "Each file keeps up to 50 versions, none older than 30 days. The newest version and restored or merged versions are always kept.",
  );
  expect(await calls(page, "version_storage")).toHaveLength(1);
});

test("a file that could not be saved as a version first is not opened", async ({ page }) => {
  await start(page);
  const refusal =
    "ARXSHIP could not save a version of this file before opening it, so it was not opened. Without that version, changes made in another app could not be undone.";
  await page.evaluate((message) => {
    (window as any).__mock.state.failNext.open_item = { code: "io", message };
  }, refusal);
  await item(page, "readme.txt").dblclick();
  await expect(page.locator("#status")).toHaveText(`Open error: ${refusal}`);
});
