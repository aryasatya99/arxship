import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// Multi-selection (⌘-click, ⇧-click, ⌘A), tags for many items, and Group By
// with a per-folder setting. Rust is mocked (tests/ui/tauri-mock.ts). The
// single-item paths (Inspector, Ask, rename, drag) must work as before.

async function start(page: Page, setup?: string): Promise<void> {
  await page.addInitScript(installTauriMock);
  if (setup) await page.addInitScript(setup);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const names = (page: Page) => page.locator("#document-list .document-name");
const item = (page: Page, name: string) =>
  page.locator("#document-list .document-item", { has: page.locator(".document-name", { hasText: new RegExp(`^${name}$`) }) });
const selected = (page: Page) => page.locator("#document-list .document-item.selected .document-name");
const status = (page: Page) => page.locator("#status");
const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const headers = (page: Page) => page.locator("#document-list .group-header");
const menu = (page: Page) => page.locator("#context-menu");
async function groupBy(page: Page, value: string): Promise<void> {
  await page.click("#group-by");
  await page.click(`#group-by-menu [data-group-by="${value}"]`);
}
const groupByValue = (page: Page) => page.locator("#group-by");

async function openProjects(page: Page, files: string[]): Promise<void> {
  await page.evaluate((list) => {
    const drive = (window as any).__mock.state.drive;
    drive.Projects = list.map((name: string) => ({ name, kind: "file", size_bytes: 100 }));
  }, files);
  await item(page, "Projects").dblclick();
  await expect(names(page)).toHaveCount(files.length);
}

test("⌘-click, ⇧-click and ⌘A select many; a plain click selects one again", async ({ page }) => {
  await start(page);
  await openProjects(page, ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]);

  await item(page, "b.txt").click();
  await expect(page.locator("#inspector-content")).toContainText("b.txt");
  await item(page, "d.txt").click({ modifiers: ["Meta"] });
  await expect(selected(page)).toHaveText(["b.txt", "d.txt"]);
  await expect(page.locator("#inspector-content")).toContainText("2 items selected");

  await item(page, "a.txt").click();
  await item(page, "c.txt").click({ modifiers: ["Shift"] });
  await expect(selected(page)).toHaveText(["a.txt", "b.txt", "c.txt"]);
  await item(page, "b.txt").click({ modifiers: ["Meta"] });
  await expect(selected(page)).toHaveText(["a.txt", "c.txt"]);

  await page.locator("#document-list").click({ position: { x: 5, y: 5 }, force: true }).catch(() => undefined);
  await page.keyboard.press("Meta+a");
  await expect(selected(page)).toHaveCount(5);
  // In the search field ⌘A selects its text, not the files.
  await item(page, "e.txt").click();
  await page.locator("#search-input").focus();
  await page.keyboard.press("Meta+a");
  await expect(selected(page)).toHaveText(["e.txt"]);

  // ⌘⌫ with several selected does not move only one of them.
  await page.locator("#search-input").blur();
  await item(page, "a.txt").click({ modifiers: ["Meta"] });
  await page.keyboard.press("Meta+Backspace");
  await expect(status(page)).toHaveText("Select one item to move it to Trash.");
  expect(await calls(page, "delete_item")).toHaveLength(0);
});

test("tags are added to and removed from all selected items in one call", async ({ page }) => {
  await start(page);
  await openProjects(page, ["a.txt", "b.txt", "c.txt"]);
  await page.evaluate(() => {
    (window as any).__mock.state.tags["Projects/b.txt"] = ["red"];
  });

  await item(page, "a.txt").click();
  await item(page, "c.txt").click({ modifiers: ["Shift"] });
  await item(page, "b.txt").click({ button: "right" });
  await expect(menu(page)).toContainText("3 items selected");
  await expect(menu(page)).not.toContainText("Rename");
  await menu(page).getByRole("button", { name: "Add Tag “Blue”" }).click();
  await expect(status(page)).toHaveText("Added tag “Blue” to 3 items.");
  expect(await calls(page, "set_items_tag")).toEqual([
    { location: "drive", relativePaths: ["Projects/a.txt", "Projects/b.txt", "Projects/c.txt"], tag: "blue", enabled: true },
  ]);
  await expect(item(page, "a.txt").locator(".grid-tags")).toHaveAttribute("title", "Blue");
  await expect(item(page, "b.txt").locator(".grid-tags")).toHaveAttribute("title", "Red, Blue");

  // All carry Blue now: the menu offers Remove.
  await item(page, "a.txt").click({ button: "right" });
  await menu(page).getByRole("button", { name: "Remove Tag “Blue”" }).click();
  await expect(status(page)).toHaveText("Removed tag “Blue” from 3 items.");
  await expect(item(page, "a.txt").locator(".grid-tags")).toHaveCount(0);
  await expect(item(page, "b.txt").locator(".grid-tags")).toHaveAttribute("title", "Red");

  // A refused change shows the error and changes nothing on screen.
  await page.evaluate(() => {
    (window as any).__mock.state.failNext.set_items_tag = { code: "not_found", message: "Item does not exist" };
  });
  await item(page, "a.txt").click({ button: "right" });
  await menu(page).getByRole("button", { name: "Add Tag “Green”" }).click();
  await expect(status(page)).toHaveText("Tag error: Item does not exist");
  await expect(item(page, "a.txt").locator(".grid-tags")).toHaveCount(0);
});

test("Group By kind, date and tags; collapsing; the setting is kept per folder", async ({ page }) => {
  await start(page);
  const day = 24 * 60 * 60;
  await page.evaluate((day) => {
    const now = Math.floor(Date.now() / 1000);
    const drive = (window as any).__mock.state.drive;
    drive.Projects = [
      { name: "deck.pptx", kind: "file", size_bytes: 1, modified_unix: now - 400 * day },
      { name: "Sub", kind: "folder", size_bytes: 0, modified_unix: now },
      { name: "sheet.xlsx", kind: "file", size_bytes: 1, modified_unix: now - day },
      { name: "notes.txt", kind: "file", size_bytes: 1, modified_unix: now },
    ];
    (window as any).__mock.state.tags["Projects/notes.txt"] = ["green"];
  }, day);
  await item(page, "Projects").dblclick();
  await expect(names(page)).toHaveCount(4);
  await expect(headers(page)).toHaveCount(0);

  await groupBy(page, "kind");
  await expect(headers(page)).toHaveText(["▾ Folders · 1", "▾ Documents · 1", "▾ Spreadsheets · 1", "▾ Presentations · 1"]);
  await expect(names(page)).toHaveText(["Sub", "notes.txt", "sheet.xlsx", "deck.pptx"]);
  expect(await calls(page, "set_view_group_by")).toEqual([{ location: "drive", relativePath: "Projects", groupBy: "kind" }]);

  // Collapse a group: its items are hidden, the others stay.
  await headers(page).nth(1).click();
  await expect(headers(page).nth(1)).toHaveText("▸ Documents · 1");
  await expect(names(page)).toHaveText(["Sub", "sheet.xlsx", "deck.pptx"]);
  await headers(page).nth(1).click();
  await expect(names(page)).toHaveCount(4);

  await groupBy(page, "date");
  await expect(headers(page).first()).toHaveText("▾ Today · 2");
  await expect(headers(page).nth(1)).toHaveText("▾ Yesterday · 1");
  await groupBy(page, "tags");
  await expect(headers(page)).toHaveText(["▾ Green · 1", "▾ No Tags · 3"]);
  // Folder grouping is for results across folders only.
  await page.click("#group-by");
  await expect(page.locator('#group-by-menu [data-group-by="folder"]')).toBeDisabled();
  await page.keyboard.press("Escape");

  // Leaving and coming back restores the folder's setting; another folder has its own.
  await page.click("#nav-back");
  await expect(item(page, "Notes")).toBeVisible();
  await expect(groupByValue(page)).toHaveAttribute("data-group-by", "none");
  await expect(headers(page)).toHaveCount(0);
  await item(page, "Projects").dblclick();
  await expect(groupByValue(page)).toHaveAttribute("data-group-by", "tags");
  await expect(headers(page)).toHaveText(["▾ Green · 1", "▾ No Tags · 3"]);

  // Grouped rows still select, open the Inspector, and rename as one item.
  await item(page, "sheet.xlsx").click();
  await expect(page.locator("#inspector-content")).toContainText("sheet.xlsx");
  await groupBy(page, "none");
  await expect(headers(page)).toHaveCount(0);
  expect((await calls(page, "set_view_group_by")).at(-1)).toEqual({ location: "drive", relativePath: "Projects", groupBy: "none" });
});

test("search results can be grouped by folder", async ({ page }) => {
  await start(page);
  await page.fill("#search-input", "t");
  await page.selectOption("#search-scope", "drive");
  await page.keyboard.press("Enter");
  await expect(names(page).first()).toBeVisible();
  await page.click("#group-by");
  await expect(page.locator('#group-by-menu [data-group-by="folder"]')).toBeEnabled();
  await page.keyboard.press("Escape");
  await groupBy(page, "folder");
  await expect(headers(page).first()).toContainText("ARXSHIP Drive");
  expect((await calls(page, "set_view_group_by")).at(-1)).toEqual({ location: "search", relativePath: "", groupBy: "folder" });
});

test("dragging one item still moves exactly that item", async ({ page }) => {
  await start(page);
  await item(page, "readme.txt").click();
  await item(page, "Projects").click({ modifiers: ["Meta"] });
  const from = await item(page, "readme.txt").boundingBox();
  const to = await item(page, "Notes").boundingBox();
  if (!from || !to) throw new Error("rows have no box");
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2 + 20, from.y + from.height / 2 + 5, { steps: 4 });
  await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, { steps: 8 });
  await page.mouse.up();
  await expect(status(page)).toHaveText("Moved readme.txt to Notes");
  expect(await calls(page, "move_item")).toEqual([
    { location: "drive", sourceRelativePath: "readme.txt", destinationRelativePath: "Notes" },
  ]);
});

test("5,000 files render grouped within budget", async ({ page }) => {
  await start(
    page,
    `{
      const now = Math.floor(Date.now() / 1000);
      const kinds = ["pdf", "png", "xlsx", "txt", "zip"];
      const drive = window.__mock.state.drive;
      drive.Big = Array.from({ length: 5000 }, (_, index) => ({
        name: "file-" + String(index).padStart(4, "0") + "." + kinds[index % kinds.length],
        kind: "file",
        size_bytes: 1000 + index,
        modified_unix: now - (index % 60) * 86400,
      }));
      drive[""].push({ name: "Big", kind: "folder", size_bytes: 0 });
    }`,
  );
  await item(page, "Big").dblclick();
  await expect(names(page)).toHaveCount(5000, { timeout: 20_000 });
  const plain = await page.evaluate(() => performance.getEntriesByName("arxship-listing-render").at(-1)?.duration ?? -1);
  await groupBy(page, "date");
  await expect(headers(page).first()).toBeVisible();
  const grouped = await page.evaluate(() => performance.getEntriesByName("arxship-listing-render").at(-1)?.duration ?? -1);
  // With layout: switch grouping and force the browser to lay the grid out.
  const withLayout = await page.evaluate(() => {
    const list = document.querySelector<HTMLElement>("#document-list")!;
    const timings: Record<string, number> = {};
    for (const value of ["none", "kind", "date"]) {
      const started = performance.now();
      document.querySelector<HTMLButtonElement>(`#group-by-menu [data-group-by="${value}"]`)!.click();
      void list.scrollHeight;
      void list.lastElementChild?.getBoundingClientRect();
      timings[value] = performance.now() - started;
    }
    return timings;
  });
  console.log(`render of 5,000 files: ${plain.toFixed(1)} ms plain, ${grouped.toFixed(1)} ms grouped by date (DOM only)`);
  console.log(`with layout: ${Object.entries(withLayout).map(([key, ms]) => `${key} ${ms.toFixed(1)} ms`).join(", ")}`);
  expect(plain).toBeGreaterThan(0);
  expect(grouped).toBeGreaterThan(0);
  // Budget ~100 ms (headroom for a slower CI machine).
  for (const ms of Object.values(withLayout)) expect(ms).toBeLessThan(250);
});

test("Group By is written only when the person picks it: not on open, start, or typing", async ({ page }) => {
  await start(page);
  await item(page, "Projects").dblclick();
  await expect(names(page)).toHaveCount(2);
  await page.click("#nav-back");
  await expect(item(page, "Notes")).toBeVisible();
  await page.reload();
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
  await item(page, "Notes").dblclick();
  // Letters that start option names, with the control focused: no change.
  await page.locator("#group-by").focus();
  await page.keyboard.type("kdtfn");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Escape");
  await page.locator("body").press("k");
  expect(await calls(page, "set_view_group_by")).toHaveLength(0);
  await expect(headers(page)).toHaveCount(0);
  await expect(groupByValue(page)).toHaveAttribute("data-group-by", "none");
});

test("every row names itself to accessibility, also rows not yet drawn", async ({ page }) => {
  // Rows use content-visibility: auto, so a row outside the view is not
  // rendered and its text is not in the accessibility tree. Its label is.
  await start(
    page,
    `{
      const drive = window.__mock.state.drive;
      drive.Many = Array.from({ length: 300 }, (_, index) => ({
        name: "row-" + String(index).padStart(3, "0") + ".txt", kind: "file", size_bytes: 10,
      }));
      drive[""].push({ name: "Many", kind: "folder", size_bytes: 0 });
    }`,
  );
  await expect(item(page, "Projects")).toHaveAttribute("aria-label", "Projects, Folder");
  await expect(item(page, "readme.txt")).toHaveAttribute("aria-label", "readme.txt, 120 B");
  await item(page, "Many").dblclick();
  await expect(names(page)).toHaveCount(300);
  // The last row, far below the view, still has its name.
  await expect(page.getByRole("article", { name: "row-299.txt, 10 B" })).toHaveCount(1);
  const unlabeled = await page.locator("#document-list .document-item:not([aria-label])").count();
  expect(unlabeled).toBe(0);
});
