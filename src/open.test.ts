import { initialHistory, type HistoryStacks } from "./navigation.ts";
import {
  applyOpenOutcome,
  canonicalOpenRequest,
  clickRow,
  failedOpen,
  folderNavigationTarget,
  interpretOpenResult,
  type GridView,
  type OpenEntry,
} from "./open.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

const folder: GridView = {
  rows: [
    { id: 1, name: "Projects", relativePath: "Projects", kind: "folder" },
    { id: 2, name: "notes.txt", relativePath: "notes.txt", kind: "file" },
  ],
  selectedPath: null,
};

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

test("single click selects a folder without replacing rows", () => {
  const next = clickRow(folder, 1);
  assert(next.rows === folder.rows, "row list kept");
  assert(next.rows[0] === folder.rows[0], "folder row kept");
  assert(next.selectedPath === "Projects", "folder selected");
});

test("single click selects a file without replacing rows", () => {
  const next = clickRow(folder, 2);
  assert(next.rows === folder.rows, "row list kept");
  assert(next.rows[1] === folder.rows[1], "file row kept");
  assert(next.selectedPath === "notes.txt", "file selected");
});

test("double-click folder navigates through history once", () => {
  const selected = clickRow(folder, 1);
  const request = canonicalOpenRequest(
    "double-click",
    "drive",
    selected.selectedPath ?? "",
  );
  assert(!("error" in request), "request accepted");
  if ("error" in request) return;
  assert(request.command === "open_item", "canonical command");
  assert(interpretOpenResult("navigate") === "navigate", "folder result");

  const applied = applyOpenOutcome(initialHistory(), "drive", "navigate", "Projects");
  assert(applied.navigations === 1, "one navigation");
  assert(applied.history.current.location === "drive", "still drive");
  assert(applied.history.current.relativePath === "Projects", "opened folder");
  assert(applied.history.back.length === 1, "previous place recorded once");
});

test("double-click file opens without navigation history", () => {
  const selected = clickRow(folder, 2);
  const request = canonicalOpenRequest(
    "double-click",
    "drive",
    selected.selectedPath ?? "",
  );
  assert(!("error" in request), "request accepted");
  assert(interpretOpenResult("open") === "open", "file result");

  const history = initialHistory();
  const applied = applyOpenOutcome(history, "drive", "open", "notes.txt");
  assert(applied.navigations === 0, "no navigation");
  assert(applied.history === history, "history unchanged");
});

test("context menu and inspector use the same open request", () => {
  const entries: OpenEntry[] = ["double-click", "context-menu", "inspector"];
  const requests = entries.map((entry) =>
    canonicalOpenRequest(entry, "documents", "School/notes.txt"),
  );

  assert(requests.every((request) => !("error" in request)), "all accepted");
  const encoded = requests.map((request) => JSON.stringify(request));
  assert(new Set(encoded).size === 1, "one request shape");
});

test("failed open preserves the grid and history", () => {
  const history: HistoryStacks = initialHistory();
  const selected = clickRow(folder, 1);
  const preserved = failedOpen(selected, history);
  assert(preserved.view === selected, "grid preserved");
  assert(preserved.history === history, "history preserved");
  assert(preserved.view.rows.length === 2, "rows remain");
  assert(preserved.view.selectedPath === "Projects", "selection remains");
});

test("frontend open logic rejects host paths", () => {
  const absolute = canonicalOpenRequest(
    "double-click",
    "drive",
    "/Users/mallard/ARXSHIP-Vault/documents/notes.txt",
  );
  const traversal = canonicalOpenRequest("inspector", "documents", "../secrets.txt");
  const rootedLocation = canonicalOpenRequest("context-menu", "/Users", "notes.txt");

  assert("error" in absolute, "absolute file path rejected");
  assert("error" in traversal, "traversal rejected");
  assert("error" in rootedLocation, "absolute location rejected");
  assert(folderNavigationTarget("drive", "/tmp/notes.txt") === null, "navigate target rejected");
});

console.log(`${passed} passed`);
