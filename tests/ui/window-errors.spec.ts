import { test, expect } from "@playwright/test";
import { installTauriMock } from "./tauri-mock";

// Errors in the window reach Rust's log command (src-tauri/src/app_log.rs),
// with names, messages and places only: never the data around them.
test("uncaught errors, rejected promises and console.error are logged without data", async ({ page }) => {
  await page.addInitScript(installTauriMock);
  await page.goto("/");
  await expect(page.locator("#account-button")).toHaveText("naufal", { timeout: 10_000 });

  await page.evaluate(() => {
    setTimeout(() => {
      throw new TypeError("boom while rendering");
    });
    void Promise.reject({ code: "io", message: "ARXSHIP API is not reachable", path: "Diary 2026.txt" });
    console.error("[ARXSHIP] test failure", new Error("inner"), { prompt: "my private question" });
  });

  const logged = async () =>
    page.evaluate(() => (window as any).__mock.calls.filter((call: any) => call.cmd === "log_window_error").map((call: any) => call.args));
  await expect.poll(async () => (await logged()).length).toBeGreaterThanOrEqual(3);
  const reports = await logged();
  const kinds = reports.map((report: any) => report.kind).sort();
  expect(kinds).toEqual(["console", "error", "unhandledrejection"]);

  const thrown = reports.find((report: any) => report.kind === "error");
  expect(thrown.name).toBe("TypeError");
  expect(thrown.message).toBe("boom while rendering");
  expect(thrown.stack.length).toBeGreaterThan(0);

  const rejected = reports.find((report: any) => report.kind === "unhandledrejection");
  expect(rejected).toMatchObject({ name: "StorageError_io", message: "ARXSHIP API is not reachable" });

  const consoled = reports.find((report: any) => report.kind === "console");
  expect(consoled.message).toBe("[ARXSHIP] test failure inner");
  expect(JSON.stringify(reports)).not.toContain("Diary");
  expect(JSON.stringify(reports)).not.toContain("private question");
});
