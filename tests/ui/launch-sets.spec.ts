import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// Launch Sets (F3): named lists of Drive items, each with the app it opens
// in. Managed in More → Launch Sets…; items come from the selection. Rust
// is mocked.

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const item = (page: Page, name: string) =>
  page.locator("#document-list .document-item", { has: page.locator(".document-name", { hasText: new RegExp(`^${name}$`) }) });
const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const panel = (page: Page) => page.locator("#launch-sets-panel");
const sets = (page: Page) => panel(page).locator(".launch-set");
const dialog = (page: Page) => page.locator(".modal");

async function openPanel(page: Page): Promise<void> {
  await page.click("#more-button");
  await page.click("#more-launch-sets");
  await expect(panel(page)).toHaveClass(/visible/);
}

test("create, rename and delete a Launch Set", async ({ page }) => {
  await start(page);
  await openPanel(page);
  await expect(panel(page)).toContainText("No Launch Sets yet.");

  await panel(page).getByRole("button", { name: "New Set…" }).click();
  await dialog(page).locator("input").fill("Monday");
  await dialog(page).getByRole("button", { name: "Create" }).click();
  await expect(sets(page)).toHaveCount(1);
  await expect(sets(page).first().locator(".launch-set-name")).toHaveText("Monday");

  await sets(page).first().getByRole("button", { name: "Rename…" }).click();
  await dialog(page).locator("input").fill("Monday morning");
  await dialog(page).getByRole("button", { name: "Rename" }).click();
  await expect(sets(page).first().locator(".launch-set-name")).toHaveText("Monday morning");

  await sets(page).first().getByRole("button", { name: "Delete…" }).click();
  await expect(dialog(page)).toContainText("Delete the Launch Set “Monday morning”? Its files are not touched.");
  await dialog(page).getByRole("button", { name: "Delete" }).click();
  await expect(sets(page)).toHaveCount(0);
  expect(await calls(page, "delete_launch_set")).toHaveLength(1);
});

test("add the selection to a set, choose an app per item, remove an item", async ({ page }) => {
  await start(page);
  await page.evaluate(() => {
    (window as any).__mock.state.launchSets.push({
      id: "ls_0000000000000009", name: "Work", items: [
        { relative_path: "Old/gone.txt", bundle_id: "", status: "missing", kind: "" },
        { relative_path: "Old/trashed.txt", bundle_id: "", status: "in_trash", kind: "" },
      ],
    });
  });
  await item(page, "readme.txt").click();
  await item(page, "Projects").click({ modifiers: ["Meta"] });
  await item(page, "readme.txt").click({ button: "right" });
  await page.locator("#context-menu").getByRole("button", { name: "Add to Launch Set…" }).click();
  await expect(panel(page)).toContainText("Add 2 items to a Launch Set:");
  await sets(page).first().getByRole("button", { name: "Add Here" }).click();
  expect(await calls(page, "add_launch_items")).toEqual([
    { id: "ls_0000000000000009", relativePaths: ["Projects", "readme.txt"] },
  ]);

  const rows = sets(page).first().locator(".launch-item");
  await expect(rows).toHaveCount(4);
  await expect(rows.nth(0)).toContainText("Missing");
  await expect(rows.nth(1)).toContainText("In Trash");
  await expect(rows.nth(3)).toContainText("readme.txt");
  await expect(rows.nth(3).locator(".launch-item-app")).toHaveText("Default App");

  // The app comes from the Open With list.
  await rows.nth(3).locator(".launch-item-app").click();
  await expect(page.locator("#open-with-panel")).toHaveClass(/visible/);
  await page.locator("#open-with-panel .open-with-app", { hasText: "Visual Studio Code" }).click();
  expect(await calls(page, "set_launch_item_app")).toEqual([
    { id: "ls_0000000000000009", relativePath: "readme.txt", bundleId: "com.microsoft.VSCode" },
  ]);
  expect(await calls(page, "open_item_with_app")).toHaveLength(0);
  await expect(rows.nth(3).locator(".launch-item-app")).toHaveText("Visual Studio Code");

  // Back to the default app.
  await rows.nth(3).locator(".launch-item-app").click();
  await page.locator("#open-with-panel").getByRole("button", { name: "Use Default App" }).click();
  await expect(rows.nth(3).locator(".launch-item-app")).toHaveText("Default App");

  await rows.nth(0).getByRole("button", { name: "Remove from set" }).click();
  await expect(rows).toHaveCount(3);
  expect(await calls(page, "remove_launch_items")).toEqual([{ id: "ls_0000000000000009", relativePaths: ["Old/gone.txt"] }]);
});

test("Open All opens each item in order, asks about a missing app and an AI app, and sums up", async ({ page }) => {
  await start(page);
  await page.evaluate(() => {
    const mock = (window as any).__mock;
    mock.state.drive.Projects.push({ name: "deck.key", kind: "file", size_bytes: 5 });
    mock.state.launchSets.push({
      id: "ls_0000000000000009", name: "Morning", items: [
        { relative_path: "readme.txt", bundle_id: "", status: "available", kind: "file" },
        { relative_path: "Projects", bundle_id: "com.microsoft.VSCode", status: "available", kind: "folder" },
        { relative_path: "Old/trashed.txt", bundle_id: "", status: "in_trash", kind: "" },
        { relative_path: "Projects/brief.txt", bundle_id: "com.example.Gone", status: "available", kind: "file" },
        { relative_path: "Projects/plan.md", bundle_id: "com.example.cloudai", status: "available", kind: "file" },
        { relative_path: "Projects/deck.key", bundle_id: "com.apple.Preview", status: "available", kind: "file" },
      ],
    });
  });
  await openPanel(page);
  const set = sets(page).first();
  await expect(set.locator(".launch-item").nth(3).locator(".launch-item-app")).toHaveText("Not installed");
  // The last item will be refused by Rust.
  await page.evaluate(() => {
    (window as any).__mock.state.failNextAfter = 3;
  });
  await set.getByRole("button", { name: "Open All" }).click();

  // An app that is not installed: open with the default app instead.
  await expect(dialog(page)).toContainText("The app chosen for “brief.txt” is not installed on this Mac.");
  await dialog(page).getByRole("button", { name: "Open with Default" }).click();
  // An AI app: the warning, then Skip.
  await expect(dialog(page)).toContainText("This app may upload the file to an online service.");
  await dialog(page).getByRole("button", { name: "Cancel" }).click();

  await expect(panel(page).locator("#launch-sets-message")).toHaveText(
    "Opened 3 of 6 items. Skipped 2: trashed.txt (In Trash), plan.md (not opened in Cloud Helper). Could not open 1: deck.key: ARXSHIP does not open this item in that app. Open it from Finder if you trust it.",
  );
  const opened = await calls(page, "open_item_with_app");
  expect(opened.map((call: any) => [call.relativePath, call.bundleId])).toEqual([
    ["readme.txt", "com.apple.Preview"],
    ["Projects", "com.microsoft.VSCode"],
    ["Projects/brief.txt", "com.apple.Preview"],
    ["Projects/deck.key", "com.apple.Preview"],
  ]);
});
