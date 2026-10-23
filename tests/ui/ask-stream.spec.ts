import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// Ask ARXSHIP with progress (streaming M2). Rust is mocked: each question
// plays a script of events through the Tauri channel.
const SHOTS = "test-results/ui/screenshots";

const phase = (name: string) => ({ event: { type: "phase", phase: name } });
const sources = { event: { type: "sources", sources: [{ location: "drive", relative_path: "Projects/brief.txt" }] } };
const answer = (text: string) => ({ event: { type: "answer", text, indexing: { complete: true, current: 1, pending: 0, failed: 0, documents: [] } } });
const done = { event: { type: "done" } };
const pause = { pause: true };

async function start(page: Page, scripts: unknown[][], keepsSending = false): Promise<void> {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });
  await page.evaluate(([scripts, keepsSending]) => {
    const mock = (window as any).__mock;
    mock.state.askScripts = scripts;
    mock.state.askKeepsSending = keepsSending;
  }, [scripts, keepsSending] as const);
  await page.click("#ask-button");
  await expect(page.locator("#ai-panel")).toHaveClass(/visible/);
}

async function ask(page: Page, question: string): Promise<void> {
  await page.fill("#ai-input", question);
  await page.click("#ai-send");
}

const card = (page: Page) => page.locator("#ai-result");
const step = (page: Page, name: string) => card(page).locator(`.ai-phase[data-phase="${name}"]`);
const calls = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as any).__mock.calls.filter((call: any) => call.cmd === name).map((call: any) => call.args), cmd);
const releaseAsk = (page: Page) => page.evaluate(() => (window as any).__mock.releaseAsk());
const askPaused = (page: Page) => page.waitForFunction(() => (window as any).__mock.askPaused());

test("phases show in order, Thinking then Writing answer, then the whole answer", async ({ page }) => {
  await start(page, [[
    phase("indexing"), pause, phase("searching"), sources, phase("thinking"), pause, phase("writing"), pause,
    answer("The reference is AR-1. [Source 1]"), done,
  ]]);
  await ask(page, "What is the reference?");
  const states = () => card(page).locator(".ai-phase").evaluateAll((items) => items.map((item) => `${item.textContent}:${(item as HTMLElement).dataset.state}`));

  await askPaused(page);
  expect(await states()).toEqual(["Indexing your documents…:current", "Finding sources…:pending", "Thinking…:pending", "Writing answer…:pending"]);
  await expect(page.locator("#ai-stop")).toBeVisible();
  await page.screenshot({ path: `${SHOTS}/9-ask-indexing.png` });

  await releaseAsk(page);
  await expect(step(page, "thinking")).toHaveAttribute("data-state", "current");
  expect(await states()).toEqual(["Indexing your documents…:done", "Finding sources…:done", "Thinking…:current", "Writing answer…:pending"]);
  await expect(card(page).locator(".ai-sources")).toContainText("Projects/brief.txt");
  await page.screenshot({ path: `${SHOTS}/10-ask-thinking.png` });

  await releaseAsk(page);
  await expect(step(page, "writing")).toHaveAttribute("data-state", "current");
  expect(await states()).toEqual(["Indexing your documents…:done", "Finding sources…:done", "Thinking…:done", "Writing answer…:current"]);
  await expect(card(page).locator(".ai-answer")).toHaveCount(0);

  await releaseAsk(page);
  await expect(card(page).locator(".ai-answer")).toHaveText("The reference is AR-1. [Source 1]");
  await expect(card(page)).toContainText("Answered by");
  await expect(page.locator("#ai-stop")).toHaveCount(0);
  expect((await calls(page, "ask_chat_stream"))[0].payload.prompt).toBe("What is the reference?");
});

test("Stop cancels the question and nothing that arrives later is shown", async ({ page }) => {
  await start(page, [[phase("indexing"), phase("searching"), sources, phase("thinking"), pause, answer("Too late."), done]], true);
  await ask(page, "What is the reference?");
  await askPaused(page);
  await page.click("#ai-stop");

  await expect(card(page).locator(".ai-stream-problem")).toHaveText("Stopped.");
  await expect(page.locator("#ai-stop")).toHaveCount(0);
  const id = (await calls(page, "ask_chat_stream"))[0].id;
  expect(await calls(page, "ask_cancel")).toEqual([{ id }]);

  await releaseAsk(page);
  await page.waitForTimeout(150);
  await expect(card(page)).not.toContainText("Too late.");
  await expect(card(page).locator(".ai-stream-problem")).toHaveText("Stopped.");
});

test("an error mid-stream says the answer stopped and keeps what was shown", async ({ page }) => {
  await start(page, [[
    phase("indexing"), phase("searching"), sources, phase("thinking"),
    { event: { type: "error", code: "provider_unavailable", message: "Ollama Local is unavailable." } },
  ]]);
  await ask(page, "What is the reference?");

  await expect(card(page).locator(".ai-stream-problem")).toHaveText("Answer stopped. Ollama Local is unavailable.");
  await expect(step(page, "thinking")).toHaveAttribute("data-state", "current");
  await expect(card(page).locator(".ai-sources")).toContainText("Projects/brief.txt");
  await expect(card(page).locator(".ai-answer")).toHaveCount(0);
  await expect(page.locator("#ai-stop")).toHaveCount(0);
  await page.screenshot({ path: `${SHOTS}/11-ask-error.png` });
});

test("a second question cancels the first, whose late events never show", async ({ page }) => {
  await start(page, [
    [phase("indexing"), pause, phase("searching"), sources, phase("thinking"), answer("FIRST ANSWER"), done],
    [phase("indexing"), phase("searching"), sources, phase("thinking"), answer("SECOND ANSWER"), done],
  ], true);
  await ask(page, "First question?");
  await askPaused(page);
  await expect(page.locator("#ai-input")).toBeEnabled();

  await ask(page, "Second question?");
  await expect(card(page).locator(".ai-answer")).toHaveText("SECOND ANSWER");
  const [first, second] = await calls(page, "ask_chat_stream");
  expect(second.id).not.toBe(first.id);
  expect(await calls(page, "ask_cancel")).toEqual([{ id: first.id }]);

  // The first question goes on sending (as if Rust had not stopped it): the window drops it.
  await releaseAsk(page);
  await page.waitForTimeout(150);
  await expect(page.locator("#ai-result")).toHaveCount(1);
  await expect(card(page).locator(".ai-answer")).toHaveText("SECOND ANSWER");
  await expect(page.locator("#ai-question")).toHaveText("Second question?");
  await expect(page.locator(".ai-panel")).not.toContainText("FIRST ANSWER");
});

test("answer and source text are shown as text, never as HTML", async ({ page }) => {
  const html = `<img src=x onerror="window.__pwned=1"><b>bold</b>`;
  await start(page, [[
    phase("indexing"), phase("searching"),
    { event: { type: "sources", sources: [{ location: "drive", relative_path: `<script>window.__pwned=2</script>.txt` }] } },
    phase("thinking"), answer(html), done,
  ]]);
  await ask(page, "What is the reference?");

  await expect(card(page).locator(".ai-answer")).toHaveText(html);
  await expect(card(page).locator("img, b, script")).toHaveCount(0);
  await expect(card(page).locator(".ai-sources")).toContainText("<script>window.__pwned=2</script>.txt");
  expect(await page.evaluate(() => (window as any).__pwned)).toBeUndefined();
});

test("a refusal before the stream keeps its message (too large)", async ({ page }) => {
  await start(page, [[{ refuse: { status: 413, body: { detail: "too large" } } }]]);
  await ask(page, "What is the reference?");
  await expect(card(page)).toContainText("Too much text in this scope for one question.");
  await expect(page.locator("#ai-stop")).toHaveCount(0);
});

test("after a long question the answer is scrolled into view when it arrives", async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 600 });
  await start(page, [[phase("indexing"), phase("searching"), sources, phase("thinking"), phase("writing"), answer("THE ANSWER"), done]]);
  await ask(page, `Summarize ${"very ".repeat(400)}briefly.`);
  await expect(card(page).locator(".ai-answer")).toHaveText("THE ANSWER");
  await expect(card(page).locator(".ai-answer")).toBeInViewport();
});

test("PDF/DOCX that Ask could not read: a count, Extract now, then Ask again", async ({ page }) => {
  const reply = [phase("indexing"), phase("searching"), sources, phase("thinking"), phase("writing"), answer("No vendor reference found."), done];
  await start(page, [reply, reply]);
  await page.evaluate(() => {
    const state = (window as any).__mock.state;
    state.unextracted = [
      { location: "drive", relative_path: "Projects/memo.docx", name: "memo.docx" },
      { location: "drive", relative_path: "Projects/scan.pdf", name: "scan.pdf" },
      { location: "drive", relative_path: "Projects/broken.pdf", name: "broken.pdf" },
    ];
    state.extractFails = ["Projects/broken.pdf"];
  });
  await ask(page, "What is the vendor reference?");
  const notice = page.locator("#ai-extract-notice");
  await expect(notice).toContainText("3 documents need text extraction");
  await expect(notice).not.toContainText("memo.docx");

  await notice.getByRole("button", { name: "Extract now" }).click();
  await expect(notice).toContainText("Text extracted from 2 documents; 1 could not be extracted. Ask again to include them.");
  expect((await calls(page, "extract_document_text")).map((args: any) => args.relativePath)).toEqual([
    "Projects/memo.docx", "Projects/scan.pdf", "Projects/broken.pdf",
  ]);

  await notice.getByRole("button", { name: "Ask again" }).click();
  await expect.poll(async () => (await calls(page, "ask_chat_stream")).length).toBe(2);
  expect((await calls(page, "ask_chat_stream"))[1].payload.prompt).toBe("What is the vendor reference?");
  // Only the broken one is left: the new question says so.
  await expect(page.locator("#ai-extract-notice")).toContainText("1 document needs text extraction");
});

test("no notice when everything in scope is readable", async ({ page }) => {
  await start(page, [[phase("indexing"), phase("searching"), sources, phase("thinking"), answer("Fine."), done]]);
  await ask(page, "What is the reference?");
  await expect(card(page).locator(".ai-answer")).toHaveText("Fine.");
  await expect(page.locator("#ai-extract-notice")).toHaveCount(0);
});
