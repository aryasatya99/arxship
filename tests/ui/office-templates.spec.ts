import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// F4 templates: a local model drafts a spreadsheet; the window shows its
// structure, then proposes the file for review as an agent change. Nothing
// is written to the Drive here. Rust and the API are mocked.

async function start(page: Page): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
}

const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const panel = (page: Page) => page.locator("#template-panel");

async function openPanel(page: Page): Promise<void> {
  await page.click("#more-button");
  await page.click("#more-new-template");
  await expect(panel(page)).toHaveClass(/visible/);
}

test("draft a spreadsheet, review its structure, propose it for review", async ({ page }) => {
  await start(page);
  await openPanel(page);
  await panel(page).locator("#template-name").fill("Budget");
  await panel(page).locator("#template-prompt").fill("A monthly household budget with planned and actual columns");
  await panel(page).getByRole("button", { name: "Draft" }).click();

  await expect(panel(page).locator("#template-review")).toContainText("Sheet “Month”: Item, Planned, Actual (3 rows)");
  await expect(panel(page).locator("#template-review")).toContainText("Formula =SUM(B2:B4)");
  await expect(panel(page).locator("#template-message")).toHaveText(
    "Drafted by qwen3:4b in 42 s after 2 tries. Check it, then propose it for review.",
  );
  expect(await calls(page, "office_draft")).toEqual([
    { payload: { kind: "spreadsheet", prompt: "A monthly household budget with planned and actual columns", provider: "ollama" } },
  ]);

  await panel(page).getByRole("button", { name: "Propose for Review" }).click();
  await expect(panel(page)).not.toHaveClass(/visible/);
  expect(await calls(page, "stage_office_file")).toEqual([{ relativePath: "Budget.xlsx", fileBase64: "UEsDBA==" }]);
  expect(await calls(page, "grant_workspace_permission")).toContainEqual({
    workspaceId: "ws_0123456789abcdef", scope: "file", operation: "create", location: "drive", relativePath: "Budget.xlsx",
  });
  const submitted = await calls(page, "submit_agent_action");
  expect(submitted).toHaveLength(1);
  const proposal = JSON.parse(submitted[0].proposalJson);
  expect(proposal).toMatchObject({
    action_type: "create_file", relative_path: "Budget.xlsx", expected_version: "",
    parameters: { content_office_sha256: "a".repeat(64) },
  });
  await expect(page.locator("#status")).toHaveText("Budget.xlsx is proposed for review. Accept it, then Merge, to add it to the Drive.");
});

test("a failed draft says so kindly, and a bad name is refused before anything runs", async ({ page }) => {
  await start(page);
  await page.evaluate(() => { (window as any).__mock.state.officeFails = true; });
  await openPanel(page);
  await panel(page).locator("#template-name").fill(".hidden");
  await panel(page).locator("#template-prompt").fill("something");
  await panel(page).getByRole("button", { name: "Draft" }).click();
  await expect(panel(page).locator("#template-message")).toHaveText("A name cannot start with a dot.");
  expect(await calls(page, "office_draft")).toHaveLength(0);

  await panel(page).locator("#template-name").fill("Plan");
  await panel(page).getByRole("button", { name: "Draft" }).click();
  await expect(panel(page).locator("#template-message")).toHaveText("The template could not be made. Try a more specific request.");
  await expect(panel(page).getByRole("button", { name: "Propose for Review" })).toBeDisabled();
});

test("documents and presentations get their own extension and review", async ({ page }) => {
  await start(page);
  await openPanel(page);
  await panel(page).locator("#template-kind").selectOption("presentation");
  await panel(page).locator("#template-name").fill("Launch");
  await panel(page).locator("#template-prompt").fill("A five slide launch plan");
  await panel(page).getByRole("button", { name: "Draft" }).click();
  await expect(panel(page).locator("#template-review")).toContainText("Slide 1: Goals (3 points)");
  await expect(panel(page).locator("#template-review")).toContainText("Slide 2: Next steps (1 point)");
  await panel(page).getByRole("button", { name: "Propose for Review" }).click();
  expect((await calls(page, "stage_office_file"))[0].relativePath).toBe("Launch.pptx");

  await openPanel(page);
  await panel(page).locator("#template-kind").selectOption("document");
  await panel(page).locator("#template-name").fill("Leave");
  await panel(page).locator("#template-prompt").fill("A formal leave request letter");
  await panel(page).getByRole("button", { name: "Draft" }).click();
  await expect(panel(page).locator("#template-review")).toContainText("Section: Details");
  await panel(page).getByRole("button", { name: "Propose for Review" }).click();
  expect((await calls(page, "stage_office_file"))[1].relativePath).toBe("Leave.docx");
});
