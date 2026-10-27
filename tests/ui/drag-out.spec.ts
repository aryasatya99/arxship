import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// B2: a drag that leaves the window continues as a native drag out (Rust,
// mocked here): a Drive file after a version, or a read-only copy of a
// version. Folders and Trash do not drag out; a drop back on ARXSHIP during
// the drag is not an import.

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const row = (page: Page, name: string) =>
  page.locator("#document-list .document-item", { has: page.locator(".document-name", { hasText: new RegExp(`^${name}$`) }) });

/** Press on the element, move a little inside, then past the window's left edge. */
async function dragOutOf(page: Page, selector: string, name?: string) {
  await page.evaluate(([css, label]) => {
    const all = [...document.querySelectorAll<HTMLElement>(css)];
    const element = label ? all.find((el) => el.textContent?.includes(label)) : all[0];
    if (!element) throw new Error(`no ${css}`);
    const box = element.getBoundingClientRect();
    const at = (x: number, y: number) => ({ clientX: x, clientY: y, pointerId: 7, button: 0, bubbles: true, isPrimary: true });
    const x = box.left + 20;
    const y = box.top + box.height / 2;
    element.dispatchEvent(new PointerEvent("pointerdown", at(x, y)));
    document.dispatchEvent(new PointerEvent("pointermove", at(x + 30, y + 5)));
    document.dispatchEvent(new PointerEvent("pointermove", at(-15, y)));
  }, [selector, name ?? ""] as const);
}

test("a Drive file leaves the window as a native drag out", async ({ page }) => {
  await start(page);
  await dragOutOf(page, "#document-list .document-item", "readme.txt");
  await expect.poll(() => calls(page, "start_drag_out")).toEqual([{ relativePath: "readme.txt", versionId: null }]);
  await expect(page.locator("#status")).toHaveText("Dragged “readme.txt” out as a copy. A version was saved first.");
  await expect(page.locator(".drag-ghost")).toHaveCount(0);
});

test("a folder does not drag out", async ({ page }) => {
  await start(page);
  await dragOutOf(page, "#document-list .document-item", "Projects");
  await page.waitForTimeout(200);
  expect(await calls(page, "start_drag_out")).toEqual([]);
});

test("a version leaves the window as a read-only copy", async ({ page }) => {
  await start(page);
  await row(page, "readme.txt").click();
  await page.click("#inspector-versions");
  await expect(page.locator(".version-row").first()).toBeVisible();
  await dragOutOf(page, ".version-row", "v_older");
  await expect.poll(() => calls(page, "start_drag_out")).toEqual([{ relativePath: "readme.txt", versionId: "v_older" }]);
  await expect(page.locator("#status")).toHaveText("Dragged a read-only copy of a version of “readme.txt”.");
});

test("an item in Trash does not drag out", async ({ page }) => {
  await start(page);
  await row(page, "readme.txt").click({ button: "right" });
  await page.locator("#context-menu").getByText("Move to Trash", { exact: true }).click();
  await page.locator(".modal").getByRole("button", { name: "Move to Trash" }).click();
  await expect(row(page, "readme.txt")).toHaveCount(0);
  await page.click('.sidebar-item[data-location="trash"]');
  await expect(page.locator("#document-list .document-item").first()).toBeVisible();
  await dragOutOf(page, "#document-list .document-item");
  await page.waitForTimeout(200);
  expect(await calls(page, "start_drag_out")).toEqual([]);
});
