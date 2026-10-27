import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// F4-M1: the Claude key is entered in Settings and kept by Rust in the
// keychain. The window only learns whether one is saved and its last four
// characters. Rust is mocked; no API is called.

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);

test("save and remove the Claude key; the window never shows it", async ({ page }) => {
  await start(page);
  await page.click("#more-button");
  await page.click("#more-settings");
  const status = page.locator("#claude-key-status");
  await expect(status).toHaveText("Not configured. Ollama (on this Mac) stays the default model.");

  const key = "sk-ant-api03-TESTONLY-uitest-WXYZ";
  await page.fill("#claude-key", "not-a-key");
  await page.click("#claude-key-save");
  await expect(page.locator("#claude-key-message")).toHaveText("That does not look like an Anthropic API key (it starts with sk-ant-)");

  await page.fill("#claude-key", key);
  await expect(page.locator("#claude-key")).toHaveAttribute("type", "password");
  await page.click("#claude-key-save");
  await expect(status).toHaveText("Key saved (ends in WXYZ). Not tested with the real Claude API yet.");
  await expect(page.locator("#claude-key")).toHaveValue("");
  expect((await calls(page, "save_provider_key")).at(-1)).toEqual({ provider: "claude", key });
  expect(await page.content()).not.toContain(key);

  await page.click("#claude-key-clear");
  await expect(status).toHaveText("Not configured. Ollama (on this Mac) stays the default model.");
  expect(await calls(page, "clear_provider_key")).toEqual([{ provider: "claude" }]);
});
