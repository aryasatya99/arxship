import { describeConsole, describeError, installWindowErrorLog, type WindowErrorReport } from "./windowErrors.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;
function test(name: string, body: () => void): void {
  body();
  passed += 1;
  console.log(`ok ${name}`);
}

test("an Error sends its name, message, and frames, not the error itself", () => {
  const error = new TypeError("x is undefined");
  error.stack = "TypeError: x is undefined\n    at render (http://localhost:1420/src/main.ts:10:5)\n    at go (http://localhost:1420/src/main.ts:20:1)";
  const report = describeError("error", error, "http://localhost:1420/src/main.ts:10:5");
  assert(report.name === "TypeError" && report.message === "x is undefined", JSON.stringify(report));
  assert(report.stack.length === 2 && report.stack[0] === "render (http://localhost:1420/src/main.ts:10:5)", report.stack.join("|"));
});

test("a Rust error names its code; other values send no data", () => {
  const storage = describeError("unhandledrejection", { code: "unauthorized", message: "Session is not valid", path: "Diary.txt" });
  assert(storage.name === "StorageError_unauthorized" && storage.message === "Session is not valid", JSON.stringify(storage));
  assert(!JSON.stringify(storage).includes("Diary"), "fields other than code and message are not sent");
  const item = describeError("unhandledrejection", { name: "Q3 salaries.xlsx", size: 5 });
  assert(item.name === "Object" && item.message === "" && !JSON.stringify(item).includes("salaries"), JSON.stringify(item));
  assert(describeError("error", 42).message === "", "a number is not sent");
});

test("console.error keeps its text and errors, never the objects logged with them", () => {
  const report = describeConsole(["[ARXSHIP] RAG error:", new Error("ARXSHIP API is not reachable"), { prompt: "my secret question" }]);
  assert(report.kind === "console" && report.name === "Error", JSON.stringify(report));
  assert(report.message === "[ARXSHIP] RAG error: ARXSHIP API is not reachable", report.message);
  assert(!JSON.stringify(report).includes("secret question"), "logged objects are left out");
});

test("long text is clipped", () => {
  assert(describeError("error", "x".repeat(2000)).message.length === 501, "clipped to 500 and a mark");
});

test("installed: errors, rejections, and console.error are reported once each", () => {
  const listeners: Record<string, (event: unknown) => void> = {};
  const target = { addEventListener: (name: string, handler: (event: unknown) => void) => (listeners[name] = handler) };
  const printed: unknown[][] = [];
  const log = { error: (...args: unknown[]) => void printed.push(args) };
  const sent: WindowErrorReport[] = [];
  installWindowErrorLog((report) => sent.push(report), target as unknown as Window, log as unknown as Console);

  listeners.error({ error: new Error("boom"), filename: "http://localhost:1420/src/main.ts", lineno: 3, colno: 4 });
  listeners.unhandledrejection({ reason: { code: "io", message: "ARXSHIP API is not reachable" } });
  log.error("[ARXSHIP] failed", new Error("bad"));
  assert(sent.map((report) => report.kind).join(",") === "error,unhandledrejection,console", JSON.stringify(sent));
  assert(sent[0].location === "http://localhost:1420/src/main.ts:3:4", sent[0].location);
  assert(printed.length === 1, "console.error still prints");
});

test("a failing sender never breaks the window or loops", () => {
  const listeners: Record<string, (event: unknown) => void> = {};
  const target = { addEventListener: (name: string, handler: (event: unknown) => void) => (listeners[name] = handler) };
  let calls = 0;
  const log = { error: (..._args: unknown[]) => {} };
  installWindowErrorLog(() => {
    calls += 1;
    log.error("while sending");
    throw new Error("send failed");
  }, target as unknown as Window, log as unknown as Console);
  listeners.error({ error: new Error("first") });
  assert(calls === 1, `sent ${calls} times`);
});

console.log(`${passed} passed`);
