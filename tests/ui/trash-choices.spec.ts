import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// Trash: a restore onto a taken name can keep both; an entry whose name
// starts with a dot is shown ("hidden name") and comes back only under a
// new name, or is deleted permanently after asking.
async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const item = (page: Page, name: string) =>
  page.locator("#document-list .document-item", { has: page.locator(".document-name", { hasText: new RegExp(`^${name.replace(/[.]/g, "\\.")}`) }) });
const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);

async function openTrash(page: Page): Promise<void> {
  await page.locator('.sidebar-item[data-location="trash"]').click();
}

async function menu(page: Page, name: string, action: string): Promise<void> {
  await item(page, name).click({ button: "right" });
  await page.locator("#context-menu").getByText(action, { exact: true }).click();
}

test("a restore onto a taken name offers Keep Both, which restores as name 2", async ({ page }) => {
  await start(page);
  await menu(page, "readme.txt", "Move to Trash");
  await page.locator(".modal").getByRole("button", { name: "Move to Trash" }).click();
  await page.evaluate(() => (window as any).__mock.state.drive[""].push({ name: "readme.txt", kind: "file", size_bytes: 5 }));

  await openTrash(page);
  await menu(page, "readme.txt", "Restore");
  const dialog = page.locator(".modal");
  await expect(dialog).toContainText("an item with this name already exists in its original location");
  await dialog.getByRole("button", { name: "Keep Both" }).click();
  await expect(page.locator("#status")).toHaveText("Restored to ARXSHIP Drive / readme 2.txt.");
  expect((await calls(page, "restore_item")).map((args: any) => args.choice ?? "original")).toEqual(["original", "keep_both"]);

  await page.locator('.sidebar-item[data-location="drive"]').first().click();
  await expect(item(page, "readme 2.txt")).toBeVisible();
  await expect(item(page, "readme.txt")).toBeVisible();
});

test("cancelling Keep Both leaves the item in Trash with the clear message", async ({ page }) => {
  await start(page);
  await menu(page, "readme.txt", "Move to Trash");
  await page.locator(".modal").getByRole("button", { name: "Move to Trash" }).click();
  await page.evaluate(() => (window as any).__mock.state.drive[""].push({ name: "readme.txt", kind: "file", size_bytes: 5 }));
  await openTrash(page);
  await menu(page, "readme.txt", "Restore");
  await page.locator(".modal").getByRole("button", { name: "Cancel" }).click();
  await expect(page.locator("#status")).toHaveText("Restore error: An item with this name already exists in the original location");
  await expect(item(page, "readme.txt")).toBeVisible();
});

test("a dot-named Trash entry is shown, restored only under a new name, or deleted after asking", async ({ page }) => {
  await start(page);
  await page.evaluate(() => {
    const trash = (window as any).__mock.state.trash;
    trash.push({ name: ".venv", location: "drive", original_path: "Projects/.venv", kind: "folder", size_bytes: 0, modified_unix: 0 });
    trash.push({ name: ".cache", location: "drive", original_path: ".cache", kind: "folder", size_bytes: 0, modified_unix: 0 });
  });
  await openTrash(page);
  await expect(item(page, ".venv")).toBeVisible();
  await expect(item(page, ".venv").locator(".hidden-name-badge")).toHaveText("hidden name");

  // No plain Restore for a hidden name.
  await item(page, ".venv").click({ button: "right" });
  const menuBox = page.locator("#context-menu");
  await expect(menuBox.getByText("Restore", { exact: true })).toHaveCount(0);
  await expect(menuBox.getByText("Restore As…", { exact: true })).toBeVisible();
  await menuBox.getByText("Restore As…", { exact: true }).click();
  const dialog = page.locator(".modal");
  await expect(dialog.locator("input")).toHaveValue("venv");
  await dialog.locator("input").fill(".still-hidden");
  await dialog.getByRole("button", { name: "OK" }).click();
  await expect(page.locator("#status")).toHaveText("Restore error: Names that start with a dot are hidden in ARXSHIP. Choose another name.");

  await menu(page, ".venv", "Restore As…");
  await page.locator(".modal input").fill("venv-restored");
  await page.locator(".modal").getByRole("button", { name: "OK" }).click();
  await expect(page.locator("#status")).toHaveText("Restored to ARXSHIP Drive / Projects/venv-restored.");

  // Delete permanently asks first; Cancel deletes nothing.
  await menu(page, ".cache", "Delete Permanently…");
  await expect(page.locator(".modal")).toContainText("Delete “.cache” permanently? This cannot be undone.");
  await page.locator(".modal").getByRole("button", { name: "Cancel" }).click();
  expect(await calls(page, "delete_trash_item")).toHaveLength(0);
  await menu(page, ".cache", "Delete Permanently…");
  await page.locator(".modal").getByRole("button", { name: "Delete Permanently" }).click();
  await expect(page.locator("#status")).toHaveText("Deleted permanently.");
  expect(await calls(page, "delete_trash_item")).toEqual([{ trashName: ".cache" }]);
  await expect(item(page, ".cache")).toHaveCount(0);
});
