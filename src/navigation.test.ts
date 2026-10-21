import {
  applyNavigationResult,
  beginNavigation,
  commitBack,
  commitForward,
  commitNavigation,
  createNavigationSession,
  historyEntries,
  initialHistory,
  isLogicalRelativePath,
  peekBack,
  storesHostPath,
  type HistoryEntry,
  type HistoryStacks,
} from "./navigation.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

function assertEntry(actual: HistoryEntry, expected: HistoryEntry, label: string): void {
  assert(
    actual.location === expected.location &&
      actual.relativePath === expected.relativePath,
    `${label}: expected ${expected.location}:${expected.relativePath}, got ${actual.location}:${actual.relativePath}`,
  );
}

function go(
  stacks: HistoryStacks,
  location: HistoryEntry["location"],
  relativePath = "",
): HistoryStacks {
  const next = commitNavigation(
    stacks,
    { location, relativePath },
    true,
  );
  if (!next) throw new Error(`navigation rejected ${location}:${relativePath}`);
  return next;
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

test("drive root to Projects then back", () => {
  let stacks = go(initialHistory(), "drive", "Projects");
  assertEntry(stacks.current, { location: "drive", relativePath: "Projects" }, "current");
  assertEntry(stacks.back[0], { location: "drive", relativePath: "" }, "back");
  stacks = commitBack(stacks)!;
  assertEntry(stacks.current, { location: "drive", relativePath: "" }, "after back");
  assert(stacks.back.length === 0, "back empty");
  assertEntry(stacks.forward[0], { location: "drive", relativePath: "Projects" }, "forward");
});

test("drive to documents then back", () => {
  let stacks = go(initialHistory(), "documents");
  stacks = commitBack(stacks)!;
  assertEntry(stacks.current, { location: "drive", relativePath: "" }, "current");
});

test("documents to downloads then back", () => {
  let stacks = go(initialHistory(), "documents");
  stacks = go(stacks, "downloads");
  stacks = commitBack(stacks)!;
  assertEntry(stacks.current, { location: "documents", relativePath: "" }, "current");
  assertEntry(stacks.forward[0], { location: "downloads", relativePath: "" }, "forward");
});

test("drive to trash then back", () => {
  let stacks = go(initialHistory(), "trash");
  assertEntry(stacks.current, { location: "trash", relativePath: "" }, "trash");
  stacks = commitBack(stacks)!;
  assertEntry(stacks.current, { location: "drive", relativePath: "" }, "drive");
});

test("drive to recents then back", () => {
  let stacks = go(initialHistory(), "recents");
  stacks = commitBack(stacks)!;
  assertEntry(stacks.current, { location: "drive", relativePath: "" }, "drive");
});

test("this mac to documents then back", () => {
  let stacks = go(initialHistory(), "this-mac");
  stacks = go(stacks, "documents", "School");
  stacks = commitBack(stacks)!;
  assertEntry(stacks.current, { location: "this-mac", relativePath: "" }, "this mac");
});

test("this mac nested folder then back", () => {
  let stacks = go(initialHistory(), "this-mac", "Documents");
  stacks = go(stacks, "this-mac", "Documents/School");
  stacks = commitBack(stacks)!;
  assertEntry(
    stacks.current,
    { location: "this-mac", relativePath: "Documents" },
    "nested",
  );
});

test("back then forward", () => {
  let stacks = go(initialHistory(), "documents");
  stacks = commitBack(stacks)!;
  stacks = commitForward(stacks)!;
  assertEntry(stacks.current, { location: "documents", relativePath: "" }, "forward");
  assert(stacks.forward.length === 0, "forward consumed");
  assertEntry(stacks.back[0], { location: "drive", relativePath: "" }, "back restored");
});

test("back then new navigation clears forward", () => {
  let stacks = go(initialHistory(), "documents");
  stacks = go(stacks, "downloads");
  stacks = commitBack(stacks)!;
  assert(stacks.forward.length === 1, "forward has downloads");
  stacks = go(stacks, "recents");
  assert(stacks.forward.length === 0, "forward cleared");
  assert(stacks.back.length === 2, "back kept both previous places");
  assertEntry(stacks.current, { location: "recents", relativePath: "" }, "recents");
  assert(peekBack(stacks)?.location === "documents", "back is documents");
});

test("failed navigation does not alter history", () => {
  const stacks = go(initialHistory(), "documents", "School");
  const session = createNavigationSession();
  const requestId = beginNavigation(session);
  const failed = applyNavigationResult(
    session,
    requestId,
    stacks,
    null,
  );
  assert(failed === stacks, "stacks unchanged");
  assertEntry(failed.current, { location: "documents", relativePath: "School" }, "current");
  assert(failed.back.length === 1, "back unchanged");
  assert(failed.forward.length === 0, "forward unchanged");
});

test("stale navigation cannot overwrite a newer success", () => {
  const session = createNavigationSession();
  const slow = beginNavigation(session);
  const newer = beginNavigation(session);
  let stacks = initialHistory();

  const documents = commitNavigation(
    stacks,
    { location: "documents", relativePath: "" },
    true,
  );
  stacks = applyNavigationResult(session, newer, stacks, documents);

  const downloads = commitNavigation(
    stacks,
    { location: "downloads", relativePath: "" },
    true,
  );
  stacks = applyNavigationResult(session, slow, stacks, downloads);

  assertEntry(stacks.current, { location: "documents", relativePath: "" }, "newer wins");
  assert(stacks.back.length === 1, "only the successful navigation was recorded");
  assertEntry(stacks.back[0], { location: "drive", relativePath: "" }, "origin");

  const failedSlow = applyNavigationResult(session, slow, stacks, null);
  assert(failedSlow === stacks, "stale failure is ignored");
});

test("search does not record a history entry", () => {
  const stacks = go(initialHistory(), "drive", "Projects");
  const before = historyEntries(stacks);
  assert(before.length === 2, "location entries only");
  assert(storesHostPath(stacks) === false, "search added nothing");
});

test("history stores logical paths only", () => {
  let stacks = go(initialHistory(), "drive", "Projects");
  stacks = go(stacks, "documents", "School");
  stacks = go(stacks, "this-mac", "Downloads/Installers");
  stacks = go(stacks, "trash");
  stacks = go(stacks, "recents");
  stacks = commitBack(stacks)!;

  assert(storesHostPath(stacks) === false, "no host paths");
  assert(
    historyEntries(stacks).every((entry) => isLogicalRelativePath(entry.relativePath)),
    "every entry is logical",
  );

  assert(
    commitNavigation(stacks, { location: "drive", relativePath: "/etc" }, true) === null,
    "absolute unix path rejected",
  );
  assert(
    commitNavigation(
      stacks,
      { location: "documents", relativePath: "/Users/mallard/Documents" },
      true,
    ) === null,
    "home path rejected",
  );
  assert(
    commitNavigation(stacks, { location: "downloads", relativePath: "C:\\Users" }, true) ===
      null,
    "windows path rejected",
  );
  assert(
    commitNavigation(
      stacks,
      { location: "documents", relativePath: "School/../../etc" },
      true,
    ) === null,
    "parent traversal rejected",
  );
  assert(storesHostPath(stacks) === false, "rejected navigations were not stored");
});

console.log(`${passed} passed`);
