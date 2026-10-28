import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// L1-2: the recovery phrase ceremony. Warnings first (the crypto wallet one
// word for word), the 24 words once, then 4 of them typed back. Rust is
// mocked with a TEST phrase; no real phrase is ever made here.

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
  await page.click("#more-button");
  await page.click("#more-settings");
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const panel = (page: Page) => page.locator("#recovery-panel");

test("before the words are shown, the × closes without asking", async ({ page }) => {
  await start(page);
  await page.click("#recovery-create");
  await page.click("#recovery-cancel");
  await expect(panel(page)).not.toHaveClass(/visible/);
  await expect(page.locator(".modal")).toHaveCount(0);
});

test("a phrase is made after the warnings, shown once, and confirmed with four words", async ({ page }) => {
  await start(page);
  await expect(page.locator("#recovery-status")).toHaveText("Not set up. Create one to recover this vault on another Mac.");
  await page.click("#recovery-create");
  await expect(panel(page)).toHaveClass(/visible/);
  await expect(panel(page).locator("#recovery-warnings li").first()).toHaveText(
    "Never use a crypto wallet's recovery phrase (Bitcoin or any other) here, and never use this phrase in a wallet. If one leaks, the other leaks too.",
  );
  await expect(panel(page).locator("#recovery-warnings li")).toHaveCount(4);
  await expect(panel(page).locator("#recovery-passphrase-note")).toContainText("must be strong");
  await expect(page.locator("#recovery-show")).toBeDisabled();
  await page.check("#recovery-understand");
  await page.fill("#recovery-passphrase", "short");
  await page.fill("#recovery-passphrase-again", "short");
  await page.click("#recovery-show");
  await expect(panel(page).locator("#recovery-message")).toContainText("at least 12");
  expect(await calls(page, "begin_recovery_phrase")).toEqual([]);

  await page.fill("#recovery-passphrase", "");
  await page.fill("#recovery-passphrase-again", "");
  await page.click("#recovery-show");
  const cells = panel(page).locator("#recovery-words .recovery-word");
  await expect(cells).toHaveCount(24);
  await expect(cells.nth(0)).toHaveText("1abandon");
  await expect(cells.nth(23)).toHaveText("24art");
  await page.click("#recovery-written");
  await expect(cells).toHaveCount(0);
  await expect(panel(page).locator(".recovery-quiz label")).toHaveText(["Word #2", "Word #9", "Word #15", "Word #23"]);

  const inputs = panel(page).locator(".recovery-quiz input");
  await inputs.nth(0).fill("word2");
  await inputs.nth(1).fill("wrong");
  await inputs.nth(2).fill("word15");
  await inputs.nth(3).fill("word23");
  await page.click("#recovery-confirm");
  await expect(panel(page).locator("#recovery-message")).toHaveText("Word 9 does not match. Look at your paper again.");
  await inputs.nth(1).fill("word9");
  await page.click("#recovery-confirm");
  await expect(panel(page)).not.toHaveClass(/visible/);
  await expect(page.locator("#recovery-status")).toContainText("without a passphrase (id 012dd1a3)");
  expect((await calls(page, "confirm_recovery_phrase")).at(-1)).toEqual({ answers: ["word2", "word9", "word15", "word23"], passphrase: "" });
  expect(await page.content()).not.toContain("word17");
  await expect(page.locator("#recovery-create")).toBeDisabled();
});

test("cancelling asks first once the words are shown, then forgets them", async ({ page }) => {
  await start(page);
  await page.click("#recovery-create");
  await page.check("#recovery-understand");
  await page.click("#recovery-show");
  await expect(panel(page).locator("#recovery-words .recovery-word")).toHaveCount(24);
  // The × is not a quiet "close": it asks, and keeping on is the default.
  await page.click("#recovery-cancel");
  const ask = page.locator(".modal");
  await expect(ask).toContainText("Cancel the recovery phrase? The words you wrote down will not be used");
  await ask.getByRole("button", { name: "Keep Going" }).click();
  await expect(panel(page)).toHaveClass(/visible/);
  await expect(panel(page).locator("#recovery-words .recovery-word")).toHaveCount(24);
  expect(await calls(page, "cancel_recovery_phrase")).toHaveLength(0);
  await page.click("#recovery-written");
  await page.click("#recovery-cancel");
  await page.locator(".modal").getByRole("button", { name: "Cancel Phrase" }).click();
  await expect(panel(page)).not.toHaveClass(/visible/);
  expect(await calls(page, "cancel_recovery_phrase")).toHaveLength(1);
  expect(await page.content()).not.toContain("word17");
});
