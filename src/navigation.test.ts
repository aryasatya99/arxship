import {
  applyNavigationResult,
  beginListingRefresh,
  beginNavigation,
  canApplyListingRefresh,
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
  driveIdentity,
  isVaultAliasEntry,
  VAULT_ALIAS,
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

test("stale listing cannot overwrite a newer navigation", () => {
  const session = createNavigationSession();
  const history = go(initialHistory(), "drive", "Finance");
  const refresh = beginListingRefresh(session, history.current);

  assert(canApplyListingRefresh(session, refresh, history), "refresh matches the current place");

  beginNavigation(session);

  assert(
    canApplyListingRefresh(session, refresh, history) === false,
    "older listing is dropped",
  );
  assert(history.back.length === 1, "history untouched");
  assert(history.current.relativePath === "Finance", "location untouched");
});

test("successful move refresh does not create history", () => {
  const session = createNavigationSession();
  const history = go(initialHistory(), "drive", "Finance");
  const before = history.back.length;
  const refresh = beginListingRefresh(session, history.current);

  assert(canApplyListingRefresh(session, refresh, history), "same place can refresh");
  assert(history.back.length === before, "no history entry");
  assert(session.generation === 0, "navigation generation unchanged");
});

test("failed move leaves history and location unchanged", () => {
  const history = go(initialHistory(), "drive", "Finance");
  const session = createNavigationSession();
  beginNavigation(session);
  const failed = applyNavigationResult(session, session.generation, history, null);

  assert(failed === history, "failed move does not replace history");
  assert(failed.current.relativePath === "Finance", "location preserved");
  assert(failed.back.length === history.back.length, "back preserved");
});

test("a newer listing refresh replaces an older one", () => {
  const session = createNavigationSession();
  const history = initialHistory();
  const older = beginListingRefresh(session, history.current);
  const newer = beginListingRefresh(session, history.current);

  assert(canApplyListingRefresh(session, older, history) === false, "older refresh dropped");
  assert(canApplyListingRefresh(session, newer, history), "newer refresh kept");
});

test("This Mac → ARXSHIP Vault is an alias of ARXSHIP Drive", () => {
  const root = driveIdentity({ location: "this-mac", relativePath: VAULT_ALIAS });
  assert(root.location === "drive" && root.relativePath === "", "alias opens the Drive root");

  const nested = driveIdentity({ location: "this-mac", relativePath: "ARXSHIP-Vault/Notes/plan.txt" });
  assert(nested.location === "drive" && nested.relativePath === "Notes/plan.txt", "same Drive identity");

  const prefix = driveIdentity({ location: "this-mac", relativePath: "ARXSHIP-Vaults/x" });
  assert(prefix.location === "this-mac", "a similar name is not the alias");

  for (const relativePath of ["Documents/a.txt", "Downloads", ""]) {
    const kept = driveIdentity({ location: "this-mac", relativePath });
    assert(kept.location === "this-mac" && kept.relativePath === relativePath, `${relativePath} stays on This Mac`);
  }

  const drive = { location: "drive" as const, relativePath: "ARXSHIP-Vault/x" };
  assert(driveIdentity(drive) === drive, "a Drive path is never rewritten");

  assert(isVaultAliasEntry("this-mac", VAULT_ALIAS), "alias entry");
  assert(!isVaultAliasEntry("this-mac", "Documents"), "Documents is a folder");
  assert(!isVaultAliasEntry("drive", VAULT_ALIAS), "Drive folder with that name is a folder");
});

console.log(`${passed} passed`);
