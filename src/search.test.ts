import { commitNavigation, initialHistory } from "./navigation.ts";
import {
  applySearchView,
  formatSearchCount,
  normalizeSearchQuery,
  requestStoresHostPath,
  searchRequest,
  searchResultFolderTarget,
  searchResultInspect,
  searchResultLocation,
  searchResultOpen,
} from "./search.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

const listing = ["report.pdf", "Notes", "Archive"];

test("empty query restores the current listing", () => {
  const history = commitNavigation(
    initialHistory(),
    { location: "drive", relativePath: "School" },
    true,
  );
  if (!history) throw new Error("navigation failed");
  const view = applySearchView({
    history,
    listing,
    query: "",
    failed: false,
    results: ["other.pdf"],
  });

  assert(view.mode === "listing", "empty query stays on the listing");
  assert(view.visible.join() === listing.join(), "listing is unchanged");
  assert(view.history === history, "empty query does not replace history");
  assert(view.history.back.length === 1, "existing history stays");
});

test("whitespace query behaves like an empty query", () => {
  assert(normalizeSearchQuery("   ") === "", "whitespace is empty");
  const request = searchRequest("drive", "School", "   ", "folder");
  assert("restore" in request, "whitespace restores the listing");
});

test("folder scope searches the current logical subtree", () => {
  const request = searchRequest("drive", "Documents/School", "report", "folder");
  assert(!("restore" in request) && !("error" in request), "folder request is valid");
  if ("command" in request) {
    assert(request.command === "search_drive", "uses the search command");
    assert(request.location === "drive", "keeps the current location");
    assert(request.relativePath === "Documents/School", "keeps the subtree");
    assert(request.query === "report", "keeps the query");
    assert(request.scope === "folder", "folder scope");
    assert(!requestStoresHostPath(request), "no host path");
  }
});

test("drive scope searches ARXSHIP Drive from any location", () => {
  const request = searchRequest("documents", "School", "report", "drive");
  assert("command" in request, "drive request is valid");
  if ("command" in request) {
    assert(request.location === "drive", "drive scope ignores the current location");
    assert(request.relativePath === "", "drive scope starts at the drive root");
    assert(request.scope === "drive", "drive scope");
    assert(!requestStoresHostPath(request), "drive request has no host path");
  }
});

test("search does not create navigation history", () => {
  const history = commitNavigation(
    initialHistory(),
    { location: "drive", relativePath: "School" },
    true,
  );
  if (!history) throw new Error("navigation failed");
  const before = history.back.length;
  const view = applySearchView({
    history,
    listing,
    query: "report",
    failed: false,
    results: ["School/Notes/report.pdf"],
  });

  assert(view.mode === "results", "query shows results");
  assert(view.visible[0] === "School/Notes/report.pdf", "results are shown");
  assert(view.history.current.relativePath === "School", "location stays");
  assert(view.history.back.length === before, "search adds no history entry");
});

test("clearing search restores the current listing", () => {
  const history = initialHistory();
  const view = applySearchView({
    history,
    listing,
    query: " \n ",
    failed: false,
    results: ["School/Notes/report.pdf"],
  });

  assert(view.mode === "listing", "clear returns to the listing");
  assert(view.visible.join() === listing.join(), "original names return");
});

test("search failure preserves the current listing", () => {
  const history = initialHistory();
  const view = applySearchView({
    history,
    listing,
    query: "report",
    failed: true,
    results: [],
  });

  assert(view.mode === "listing", "failure stays on the listing");
  assert(view.visible.join() === listing.join(), "listing is preserved");
  assert(view.history.back.length === 0, "failure adds no history");
});

test("invalid scope and location do not build a search", () => {
  const scope = searchRequest("drive", "", "report", "everywhere");
  assert("error" in scope, "invalid scope errors");
  const location = searchRequest("/etc", "", "report", "folder");
  assert("error" in location, "absolute location errors");
  const path = searchRequest("drive", "../..", "report", "folder");
  assert("error" in path, "traversal path errors");
});

test("file result open and inspect use the existing flows", () => {
  const location = searchResultLocation("drive", "documents");
  assert(location === "drive", "drive result opens in the drive");

  const open = searchResultOpen(location, "School/Notes/report.pdf");
  assert("command" in open && open.command === "open_item", "open uses open_item");
  if ("command" in open) {
    assert(open.location === "drive", "open location");
    assert(open.relativePath === "School/Notes/report.pdf", "open path");
  }

  const inspect = searchResultInspect(location, "School/Notes/report.pdf");
  assert(
    "command" in inspect && inspect.command === "get_item_metadata",
    "inspect uses metadata",
  );
});

test("folder result uses the existing navigation target", () => {
  const location = searchResultLocation("folder", "documents");
  assert(location === "documents", "folder scope keeps the location");

  const target = searchResultFolderTarget("drive", "School/Notes");
  assert(target !== null, "folder target exists");
  assert(target?.location === "drive", "folder opens through navigation");
  assert(target?.relativePath === "School/Notes", "folder keeps its relative path");
});

test("search count names the active scope", () => {
  assert(
    formatSearchCount("folder", 7) === "Search — This Folder — 7 results",
    "folder count",
  );
  assert(formatSearchCount("drive", 1) === "Search — Drive — 1 result", "drive count");
});

console.log(`${passed} passed`);
