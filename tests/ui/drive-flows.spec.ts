import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// The window's riskiest flows that had no test: what a sign-out or an
// expired session leaves on screen, Drive changes and Trash, sign-out while
// Ask answers, and late listings or search results. Rust is mocked with a
// small in-memory Drive (tests/ui/tauri-mock.ts).

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
  await expect(names(page)).toContainText(["Projects", "Notes", "readme.txt"]);
}

const names = (page: Page) => page.locator("#document-list .document-name");
const item = (page: Page, name: string) => page.locator("#document-list .document-item", { has: page.locator(".document-name", { hasText: new RegExp(`^${name}$`) }) });
const status = (page: Page) => page.locator("#status");
const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const mock = (page: Page, change: string) => page.evaluate(change);

async function dialog(page: Page, value: string | null, confirm = "OK"): Promise<void> {
  const box = page.locator(".modal");
  await expect(box).toBeVisible();
  if (value !== null) await box.locator("input").fill(value);
  await box.getByRole("button", { name: confirm }).click();
  await expect(box).toHaveCount(0);
}

async function contextMenu(page: Page, name: string, action: string): Promise<void> {
  await item(page, name).click({ button: "right" });
  await page.locator("#context-menu").getByText(action, { exact: true }).click();
}

async function signOut(page: Page): Promise<void> {
  await page.click("#more-button");
  await page.click("#account-button");
  await page.click("#account-sign-out");
}

/** Nothing private on screen: no Drive names, no Ask text, no Inspector. */
async function expectNothingPrivate(page: Page, privateText: string[]): Promise<void> {
  await expect(page.locator("#account-button")).toHaveText("Sign in");
  const shown = await page.locator("body").innerText();
  for (const text of privateText) expect(shown, `"${text}" is still on screen`).not.toContain(text);
}

test("1. sign-out clears every private thing on screen", async ({ page }) => {
  await start(page);
  await item(page, "Projects").dblclick();
  await expect(names(page)).toHaveText(["brief.txt", "plan.md"]);
  await item(page, "brief.txt").click();
  await expect(page.locator("#inspector-content")).toContainText("brief.txt");

  await signOut(page);
  await expectNothingPrivate(page, ["brief.txt", "plan.md", "readme.txt", "Notes"]);
  await expect(names(page)).toHaveCount(0);
  expect(await calls(page, "logout")).toHaveLength(1);
  await expect(page.locator("#breadcrumb-bar")).not.toContainText("Projects");
});

test("1b. a session refused by Rust locks the window at once", async ({ page }) => {
  await start(page);
  await mock(page, `window.__mock.state.failNext.list_directory = { code: "unauthorized", message: "Session is not valid" }`);
  await item(page, "Notes").dblclick();
  // ("Projects" stays: it is the sidebar's fixed shortcut, not Drive data.)
  await expectNothingPrivate(page, ["readme.txt", "todo.txt", "Notes"]);
  await expect(names(page)).toHaveCount(0);
});

test("2. create, rename, move to Trash, and restore update the listing; a Rust error is shown", async ({ page }) => {
  await start(page);

  await page.click("#more-button");
  await page.click("#more-new-folder");
  await dialog(page, "Archive");
  await expect(item(page, "Archive")).toBeVisible();
  await expect(status(page)).toHaveText('Created folder "Archive".');

  // The same name again: Rust refuses; the window says so and keeps working.
  await page.click("#more-button");
  await page.click("#more-new-folder");
  await dialog(page, "Archive");
  await expect(status(page)).toHaveText("Folder error: An item with this name already exists");
  await expect(item(page, "Archive")).toHaveCount(1);

  await contextMenu(page, "Archive", "Rename");
  await dialog(page, "Archive 2026");
  await expect(item(page, "Archive 2026")).toBeVisible();
  await expect(item(page, "Archive")).toHaveCount(0);

  await contextMenu(page, "readme.txt", "Move to Trash");
  await dialog(page, null, "Move to Trash");
  await expect(item(page, "readme.txt")).toHaveCount(0);
  await expect(status(page)).toHaveText("Moved to Trash.");

  await page.locator('.sidebar-item[data-location="trash"]').click();
  await expect(names(page)).toHaveText(["readme.txt"]);
  await contextMenu(page, "readme.txt", "Restore");
  await expect(names(page)).toHaveCount(0);

  await page.locator('.sidebar-item[data-location="drive"]').first().click();
  await expect(item(page, "readme.txt")).toBeVisible();
  expect((await calls(page, "restore_item")).map((args: any) => args.trashName)).toEqual(["readme.txt"]);
});

test("3. a sign-out while Ask answers leaves no answer behind", async ({ page }) => {
  await start(page);
  await page.evaluate(() => {
    (window as any).__mock.state.askScripts = [[
      { event: { type: "phase", phase: "indexing" } },
      { event: { type: "phase", phase: "searching" } },
      { event: { type: "sources", sources: [{ location: "drive", relative_path: "Projects/brief.txt" }] } },
      { event: { type: "phase", phase: "thinking" } },
      { pause: true },
      { event: { type: "answer", text: "PRIVATE ANSWER TEXT", indexing: { complete: true } } },
      { event: { type: "done" } },
    ]];
    (window as any).__mock.state.askKeepsSending = true;
  });
  await page.click("#ask-button");
  await page.fill("#ai-input", "What does the brief say?");
  await page.click("#ai-send");
  await page.waitForFunction(() => (window as any).__mock.askPaused());
  await expect(page.locator("#ai-result")).toContainText("Projects/brief.txt");

  await signOut(page);
  await page.evaluate(() => (window as any).__mock.releaseAsk());
  await page.waitForTimeout(200);
  await expectNothingPrivate(page, ["PRIVATE ANSWER TEXT", "What does the brief say?", "Projects/brief.txt"]);
});

test("4. a slow listing of a folder left behind never replaces the current one", async ({ page }) => {
  await start(page);
  await mock(page, `window.__mock.state.listDelay["Projects"] = 600`);
  await item(page, "Projects").dblclick();
  // Before Projects answers, go to Notes instead.
  await page.waitForTimeout(50);
  await item(page, "Notes").dblclick();
  await expect(names(page)).toHaveText(["todo.txt"]);
  await page.waitForTimeout(800);
  await expect(names(page)).toHaveText(["todo.txt"]);
  await expect(page.locator("#breadcrumb-bar")).toContainText("Notes");
  await expect(page.locator("#breadcrumb-bar")).not.toContainText("Projects");
});

test("5. search results of an earlier query never replace the current ones", async ({ page }) => {
  await start(page);
  await mock(page, `window.__mock.state.searchDelay["brief"] = 600`);
  await page.fill("#search-input", "brief");
  await page.waitForTimeout(50);
  await page.fill("#search-input", "todo");
  await expect(names(page)).toHaveText(["todo.txt"]);
  await page.waitForTimeout(800);
  await expect(names(page)).toHaveText(["todo.txt"]);

  // Cleared: the folder's own listing comes back.
  await page.fill("#search-input", "");
  await expect(names(page)).toContainText(["Projects", "Notes", "readme.txt"]);
});

test("6. a context menu opened near the window's bottom-right corner stays inside the window", async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 600 });
  await start(page);
  // A right-click at the very corner of the window, as on an item in the bottom row.
  await item(page, "readme.txt").evaluate((element) => {
    element.dispatchEvent(new MouseEvent("contextmenu", { clientX: 780, clientY: 590, bubbles: true, cancelable: true }));
  });
  const menu = page.locator("#context-menu");
  await expect(menu).toBeVisible();
  const box = (await menu.boundingBox())!;
  expect(box.y + box.height).toBeLessThanOrEqual(600);
  expect(box.x + box.width).toBeLessThanOrEqual(800);
  await expect(menu.getByText("Move to Trash", { exact: true })).toBeInViewport();
});

test("7. search results are counted once in the footer, and names are not selectable in WebKit", async ({ page }) => {
  await start(page);
  await page.fill("#search-input", "todo");
  await expect(names(page)).toHaveText(["todo.txt"]);
  await expect(page.locator("#footer-count")).toContainText("1 result");
  await expect(page.locator("#status")).toHaveText("Ready");
  const css = await page.evaluate(async () => (await (await fetch("/src/styles.css")).text()));
  const block = css.slice(css.indexOf(".document-item {"), css.indexOf("}", css.indexOf(".document-item {")));
  expect(block).toContain("-webkit-user-select: none");
});
