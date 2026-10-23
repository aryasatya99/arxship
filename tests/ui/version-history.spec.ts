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

test("Settings only previews a clean-up; removing needs the button and a confirmation", async ({ page }) => {
  await start(page);
  await page.click("#more-button");
  await page.click("#more-settings");
  await expect(page.locator("#version-storage")).toHaveText("Versions use 2.4 MB: 7 versions of 3 files.");
  await expect(page.locator("#version-preview")).toHaveText(
    "2 old versions (600 KB) would be removed by the 50 versions / 30 days rule. Nothing is removed until you choose Clean Up.",
  );
  await expect(page.locator("#version-auto-text")).toHaveText("Off: versions are never removed automatically.");
  await expect(page.locator("#version-auto-cleanup")).not.toBeChecked();
  // Opening Settings removed nothing.
  expect(await calls(page, "clean_up_versions")).toHaveLength(0);
  expect(await calls(page, "set_version_auto_cleanup")).toHaveLength(0);

  // Cancel: nothing removed.
  await page.click("#version-cleanup");
  const dialog = page.locator(".modal");
  await expect(dialog).toContainText("Permanently remove 2 old versions (600 KB)?");
  await expect(dialog).toContainText("cannot be undone");
  await expect(dialog).toContainText("Back Up");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(await calls(page, "clean_up_versions")).toHaveLength(0);

  // Confirm: exactly what the preview showed.
  await page.click("#version-cleanup");
  await page.locator(".modal").getByRole("button", { name: "Remove Versions" }).click();
  await expect(page.locator("#version-preview")).toHaveText("No versions would be removed by the 50 versions / 30 days rule.");
  expect(await calls(page, "clean_up_versions")).toEqual([{ expectedVersions: 2, expectedBytes: 600_000 }]);
  await expect(page.locator("#version-cleanup")).toBeDisabled();

  // Automatic clean-up is a separate, explicit choice.
  await page.check("#version-auto-cleanup");
  expect(await calls(page, "set_version_auto_cleanup")).toEqual([{ enabled: true }]);
  await expect(page.locator("#version-auto-text")).toContainText("Older versions are removed only by Clean Up.");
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
