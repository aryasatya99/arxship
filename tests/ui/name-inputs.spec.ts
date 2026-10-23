import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// Names are typed exactly: macOS must not autocorrect or capitalize them
// (a typed "sub" became a folder "Sub"; "bugtest" was offered as "Biggest").
async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

async function expectExact(page: Page, selector: string): Promise<void> {
  const input = page.locator(selector);
  await expect(input, selector).toHaveAttribute("autocapitalize", "off");
  await expect(input, selector).toHaveAttribute("autocorrect", "off");
  await expect(input, selector).toHaveAttribute("spellcheck", "false");
}

test("name, path, search, and username fields are typed exactly", async ({ page }) => {
  await start(page);
  await expectExact(page, "#search-input");
  await expectExact(page, "#account-name");

  await page.click("#more-button");
  await page.click("#more-new-folder");
  await expectExact(page, ".modal input");
  await page.locator(".modal").getByRole("button", { name: "Cancel" }).click();
  await expect(page.locator(".modal")).toHaveCount(0);
});
