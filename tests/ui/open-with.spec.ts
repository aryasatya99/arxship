import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// "Open With…": the apps macOS lists (default first, with icons), opening in
// the chosen one, and the note that a folder opened as a project is not
// versioned automatically. Rust is mocked.

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const item = (page: Page, name: string) =>
  page.locator("#document-list .document-item", { has: page.locator(".document-name", { hasText: new RegExp(`^${name}$`) }) });
const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const panel = (page: Page) => page.locator("#open-with-panel");

test("Open With lists the apps and opens the file in the chosen one", async ({ page }) => {
  await start(page);
  await item(page, "readme.txt").click({ button: "right" });
  await page.locator("#context-menu").getByRole("button", { name: "Open With…" }).click();
  await expect(panel(page)).toHaveClass(/visible/);
  const apps = panel(page).locator(".open-with-app");
  await expect(apps).toHaveCount(3);
  await expect(apps.first()).toContainText("Preview");
  await expect(apps.first()).toContainText("Default");
  await expect(apps.first().locator("img")).toHaveAttribute("src", "data:image/png;base64,iVBORw0KGgo=");
  expect(await calls(page, "open_with_apps")).toEqual([{ location: "drive", relativePath: "readme.txt" }]);

  await apps.nth(1).click();
  await expect(panel(page)).not.toHaveClass(/visible/);
  expect(await calls(page, "open_item_with_app")).toEqual([
    { location: "drive", relativePath: "readme.txt", bundleId: "com.microsoft.VSCode" },
  ]);
  await expect(page.locator("#status")).toHaveText("Opened “readme.txt” in Visual Studio Code.");
});

test("a folder opens as a project, with the note that it is not versioned", async ({ page }) => {
  await start(page);
  await item(page, "Projects").click({ button: "right" });
  await page.locator("#context-menu").getByRole("button", { name: "Open With…" }).click();
  await panel(page).locator(".open-with-app").nth(1).click();
  await expect(page.locator("#status")).toHaveText(
    "Opened “Projects” in Visual Studio Code as a project. Files in a project are not versioned automatically; use Git for their history.",
  );
});

test("a refused Open With is shown, and Cancel opens nothing", async ({ page }) => {
  await start(page);
  await item(page, "readme.txt").click({ button: "right" });
  await page.locator("#context-menu").getByRole("button", { name: "Open With…" }).click();
  await panel(page).getByRole("button", { name: "Cancel" }).click();
  expect(await calls(page, "open_item_with_app")).toHaveLength(0);

  await page.evaluate(() => {
    (window as any).__mock.state.failNext.open_item_with_app = {
      code: "unsupported",
      message: "ARXSHIP does not open this item in that app. Open it from Finder if you trust it.",
    };
  });
  await item(page, "readme.txt").click({ button: "right" });
  await page.locator("#context-menu").getByRole("button", { name: "Open With…" }).click();
  await panel(page).locator(".open-with-app").first().click();
  await expect(page.locator("#status")).toHaveText(
    "Open error: ARXSHIP does not open this item in that app. Open it from Finder if you trust it.",
  );
});

test("Share says a copy leaves the vault, then shows the picker; only for files", async ({ page }) => {
  await start(page);
  await item(page, "Projects").click({ button: "right" });
  await expect(page.locator("#context-menu").getByRole("button", { name: "Share…" })).toHaveCount(0);
  await page.keyboard.press("Escape");

  await item(page, "readme.txt").click({ button: "right" });
  await page.locator("#context-menu").getByRole("button", { name: "Share…" }).click();
  const dialog = page.locator(".modal");
  await expect(dialog).toContainText("A copy of “readme.txt” will leave the vault");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(await calls(page, "share_item")).toHaveLength(0);

  await item(page, "readme.txt").click({ button: "right" });
  await page.locator("#context-menu").getByRole("button", { name: "Share…" }).click();
  await page.locator(".modal").getByRole("button", { name: "Continue" }).click();
  expect(await calls(page, "share_item")).toEqual([{ location: "drive", relativePath: "readme.txt" }]);
});

test("an AI or cloud app gets a warning first; Cancel opens nothing", async ({ page }) => {
  await start(page);
  await item(page, "readme.txt").click({ button: "right" });
  await page.locator("#context-menu").getByRole("button", { name: "Open With…" }).click();
  const cloud = panel(page).locator(".open-with-app", { hasText: "Cloud Helper" });
  await expect(cloud).toContainText("May upload");
  await cloud.click();
  const dialog = page.locator(".modal");
  await expect(dialog).toContainText("This app may upload the file to an online service.");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(await calls(page, "open_item_with_app")).toHaveLength(0);

  await item(page, "readme.txt").click({ button: "right" });
  await page.locator("#context-menu").getByRole("button", { name: "Open With…" }).click();
  await panel(page).locator(".open-with-app", { hasText: "Cloud Helper" }).click();
  await page.locator(".modal").getByRole("button", { name: "Open Anyway" }).click();
  expect(await calls(page, "open_item_with_app")).toEqual([
    { location: "drive", relativePath: "readme.txt", bundleId: "com.example.cloudai" },
  ]);
  // Other apps open without the warning.
  await item(page, "readme.txt").click({ button: "right" });
  await page.locator("#context-menu").getByRole("button", { name: "Open With…" }).click();
  await panel(page).locator(".open-with-app").first().click();
  await expect(page.locator(".modal")).toHaveCount(0);
  expect(await calls(page, "open_item_with_app")).toHaveLength(2);
});
