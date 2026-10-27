import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// F4-M2: Claude's model, limits and spending in Settings, and the privacy
// preview before anything goes to Anthropic, where the person can still
// pick Ollama for this one request. Rust is mocked; no API is called.

async function start(page: Page, provider?: string): Promise<void> {
  await page.addInitScript(installTauriMock);
  if (provider) await page.addInitScript((id) => window.localStorage.setItem("arxship.ask.provider", id), provider);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const panel = (page: Page) => page.locator("#template-panel");

async function draftTemplate(page: Page): Promise<void> {
  await page.click("#more-button");
  await page.click("#more-new-template");
  await panel(page).locator("#template-name").fill("Budget");
  await panel(page).locator("#template-prompt").fill("A monthly budget");
  await panel(page).getByRole("button", { name: "Draft" }).click();
}

test("Settings shows Claude's model, prices with their date, limits and spending", async ({ page }) => {
  await start(page);
  await page.click("#more-button");
  await page.click("#more-settings");
  await expect(page.locator("#claude-model")).toHaveValue("claude-sonnet-5-5");
  await expect(page.locator("#claude-per-request")).toHaveValue("0.50");
  await expect(page.locator("#claude-monthly")).toHaveValue("10.00");
  await expect(page.locator("#claude-spent")).toHaveText("Spent in 2026-10: $1.25 of $10.00 ($8.75 left).");
  await expect(page.locator("#claude-prices")).toContainText("Claude Sonnet 5.5: $2.00 input / $10.00 output per million tokens");
  await expect(page.locator("#claude-prices")).toContainText("checked 2026-10-27");

  await page.fill("#claude-per-request", "0");
  await page.click("#claude-budget-save");
  await expect(page.locator("#claude-budget-message")).toHaveText("The per-request limit must be more than $0 and at most $100.");
  expect(await calls(page, "set_ai_budget")).toEqual([]);

  await page.fill("#claude-per-request", "1,5");
  await page.fill("#claude-monthly", "25");
  await page.selectOption("#claude-model", "claude-opus-5-5");
  await page.click("#claude-budget-save");
  await expect(page.locator("#claude-budget-message")).toHaveText("Saved.");
  expect(await calls(page, "set_ai_budget")).toEqual([{ perRequestUsd: 1.5, monthlyUsd: 25, model: "claude-opus-5-5" }]);
  await expect(page.locator("#claude-spent")).toHaveText("Spent in 2026-10: $1.25 of $25.00 ($23.75 left).");
});

test("before Claude, a preview shows what is sent and the cost; Ollama can be chosen instead", async ({ page }) => {
  await start(page, "claude");
  await draftTemplate(page);
  const dialog = page.locator(".modal");
  await expect(dialog.locator(".modal-title")).toHaveText("Send to Claude (Anthropic)?");
  await expect(dialog).toContainText("Your request (nothing from your files).");
  await expect(dialog).toContainText("“A monthly budget”");
  await expect(dialog).toContainText("Model: Claude Sonnet 5.5.");
  await expect(dialog).toContainText("never more than your $0.50 per request limit. $8.75 left this month.");

  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toHaveCount(0);
  expect(await calls(page, "office_draft")).toEqual([]);

  await panel(page).getByRole("button", { name: "Draft" }).click();
  await page.locator(".modal").getByRole("button", { name: "Use Ollama Instead" }).click();
  await expect(panel(page).locator("#template-review")).toContainText("Sheet “Month”");
  await panel(page).getByRole("button", { name: "Draft" }).click();
  await page.locator(".modal").getByRole("button", { name: "Send to Claude" }).click();
  await expect.poll(async () => (await calls(page, "office_draft")).length).toBe(2);
  const sent = await calls(page, "office_draft");
  expect(sent.map((call: any) => call.payload.provider)).toEqual(["ollama", "claude"]);
});

test("with the monthly limit used up, Claude cannot be chosen", async ({ page }) => {
  await start(page, "claude");
  await page.evaluate(() => { (window as any).__mock.state.aiBudget.spent_usd = 10; });
  await draftTemplate(page);
  const dialog = page.locator(".modal");
  await expect(dialog).toContainText("Your monthly Claude limit is used up. Raise it in Settings or use Ollama.");
  await expect(dialog.getByRole("button", { name: "Send to Claude" })).toHaveCount(0);
  await dialog.getByRole("button", { name: "Use Ollama Instead" }).click();
  await expect.poll(async () => (await calls(page, "office_draft")).map((call: any) => call.payload.provider)).toEqual(["ollama"]);
});

test("a question for Claude is previewed first; Cancel sends nothing", async ({ page }) => {
  await start(page, "claude");
  await page.click("#ask-button");
  await page.fill("#ai-input", "What does the brief say?");
  await page.click("#ai-send");
  const dialog = page.locator(".modal");
  await expect(dialog).toContainText("Up to 5 short excerpts from indexed files in this scope");
  await expect(dialog).toContainText("“What does the brief say?”");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toHaveCount(0);
  expect(await calls(page, "ask_chat_stream")).toEqual([]);
  expect(await calls(page, "collect_rag_sources")).toEqual([]);
  await expect(page.locator("#ai-input")).toBeEnabled();
});
