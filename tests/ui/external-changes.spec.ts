import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// A Drive file saved in another app: Rust records a version once the change
// settles and sends "drive-items-changed"; the listing that shows the file
// refreshes (new size) and the status line names the version. Rust is mocked.

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const item = (page: Page, name: string) =>
  page.locator("#document-list .document-item", { has: page.locator(".document-name", { hasText: new RegExp(`^${name}$`) }) });
const listings = (page: Page) =>
  page.evaluate(() => (window as any).__mock.calls.filter((call: any) => call.cmd === "list_directory").length);

test("a file saved in another app refreshes the listing that shows it", async ({ page }) => {
  await start(page);
  await item(page, "Projects").dblclick();
  await expect(item(page, "brief.txt")).toContainText("300 B");
  const before = await listings(page);

  await page.evaluate(() => {
    const mock = (window as any).__mock;
    mock.state.drive.Projects[0].size_bytes = 4200;
    mock.emit("drive-items-changed", [{ relative_path: "Projects/brief.txt", version_id: "v2" }]);
  });
  await expect(item(page, "brief.txt")).toContainText("4.1 KB");
  await expect(page.locator("#status")).toHaveText("Saved v2 of “brief.txt” after it changed in another app.");
  expect(await listings(page)).toBe(before + 1);

  // A change in another folder does not reload this one.
  await page.evaluate(() => {
    (window as any).__mock.emit("drive-items-changed", [{ relative_path: "Notes/todo.txt", version_id: "v5" }]);
  });
  await page.waitForTimeout(600);
  expect(await listings(page)).toBe(before + 1);
});
