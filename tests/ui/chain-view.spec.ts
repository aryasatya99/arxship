import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// B3 stage 1: the audit chain of the Drive (More → Audit Chain…) and of one
// item (context menu → Show Chain…), with Verify Chain. Every block is
// "Local only" until anchoring. Rust is mocked.

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const panel = (page: Page) => page.locator("#chain-panel");

test("the Drive's chain lists its blocks and verifies", async ({ page }) => {
  await start(page);
  await page.click("#more-button");
  await page.click("#more-chain");
  await expect(panel(page)).toHaveClass(/visible/);
  await expect(panel(page).locator("#chain-scope")).toHaveText("All Drive changes, newest first.");
  const rows = panel(page).locator(".chain-row");
  await expect(rows).toHaveCount(3);
  await expect(rows.first()).toContainText("#2");
  await expect(rows.first()).toContainText("Rename");
  await expect(rows.first()).toContainText("a1b2c3d4e5f6");
  await expect(rows.first()).toContainText("Local only");
  await expect(rows.last()).toContainText("Chain started");
  expect(await calls(page, "chain_view")).toEqual([{ relativePath: null }]);

  await panel(page).getByRole("button", { name: "Verify Chain" }).click();
  await expect(panel(page).locator("#chain-message")).toHaveText(
    "✓ Chain verified: 3 blocks, every signature and link checked, the audit log matches. Head abababababab. Not yet anchored in Bitcoin.",
  );

  await page.evaluate(() => {
    (window as any).__mock.state.chainReport = {
      ok: false, blocks: 3, head: "", problem: { block: 1, reason: "block #1 was changed" }, key_changes: [],
      message: "Chain check failed at block #1: block #1 was changed",
    };
  });
  await panel(page).getByRole("button", { name: "Verify Chain" }).click();
  await expect(panel(page).locator("#chain-message")).toHaveText("✗ Chain check failed at block #1: block #1 was changed");
});

test("one item's chain is opened from its context menu", async ({ page }) => {
  await start(page);
  const row = page.locator("#document-list .document-item", { has: page.locator(".document-name", { hasText: /^readme\.txt$/ }) });
  await row.click({ button: "right" });
  await page.locator("#context-menu").getByRole("button", { name: "Show Chain…" }).click();
  await expect(panel(page)).toHaveClass(/visible/);
  await expect(panel(page).locator("#chain-scope")).toHaveText("Changes to “readme.txt”, newest first.");
  expect(await calls(page, "chain_view")).toEqual([{ relativePath: "readme.txt" }]);
  await expect(panel(page).locator(".chain-row")).toHaveCount(1);
});
