import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// B3 stage 2: anchoring in Bitcoin is off until turned on in Settings; it
// says what is sent and who sees what; Anchor Now; Export Proof without
// event details by default. Rust is mocked; nothing is sent anywhere.

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);

test("anchoring is off until turned on, says what is sent, and anchors on request", async ({ page }) => {
  await start(page);
  await page.click("#more-button");
  await page.click("#more-settings");
  await expect(page.locator("#anchor-enabled")).not.toBeChecked();
  await expect(page.locator("#anchor-status")).toHaveText("Off. Nothing is sent.");
  await expect(page.locator("#anchor-now")).toBeDisabled();
  await expect(page.locator("#anchor-explainer")).toContainText("only a 32-byte hash");
  await expect(page.locator("#anchor-explainer")).toContainText("IP address");
  await expect(page.locator("#anchor-explainer")).toContainText("two explorers");
  await expect(page.locator("#anchor-hosts")).toContainText("Calendars: alice.btc.calendar.opentimestamps.org");

  await page.check("#anchor-enabled");
  await expect(page.locator("#anchor-status")).toHaveText("On. No anchor yet: use Anchor Now, or wait for the daily anchor.");
  expect(await calls(page, "set_anchoring")).toEqual([{ enabled: true }]);
  await page.click("#anchor-now");
  await expect(page.locator("#anchor-status")).toContainText("Newest anchor: block #6 — Pending Bitcoin (2 calendars).");
  expect(await calls(page, "anchor_now")).toHaveLength(1);

  await page.uncheck("#anchor-enabled");
  await expect(page.locator("#anchor-status")).toHaveText("Off. Nothing is sent.");
});

test("the chain panel shows each block's anchor status and exports a proof without event details", async ({ page }) => {
  await start(page);
  await page.evaluate(() => { (window as any).__mock.state.chain[0].anchor = "Pending Bitcoin"; });
  await page.click("#more-button");
  await page.click("#more-chain");
  const rows = page.locator("#chain-panel .chain-row");
  await expect(rows.first()).toContainText("Pending Bitcoin");
  await expect(rows.nth(1)).toContainText("Local only");
  await expect(page.locator("#export-events")).not.toBeChecked();
  await page.click("#chain-export");
  await expect(page.locator("#chain-message")).toHaveText(
    "Exported to “ARXSHIP-chain-proof-20261027-120000” (without event details). Its README explains how to check it with ots verify.",
  );
  expect(await calls(page, "export_chain_proof")).toEqual([{ includeEvents: false }]);
});
