import { initialHistory, type HistoryStacks } from "./navigation.ts";
import {
  dragOutText,
  leftWindow,
  createInternalDrag,
  finishDrop,
  parseInternalDrag,
  planFinderImport,
  planInternalMove,
  resolveDropDestination,
  serializeInternalDrag,
  type InternalDragItem,
  planDriveMove,
} from "./drag.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

const drive = { location: "drive" as const, relativePath: "" };
const history = initialHistory();

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

function drag(relativePath: string): InternalDragItem {
  const item = createInternalDrag("drive", relativePath);
  assert(!("error" in item), "drag payload accepted");
  if ("error" in item) throw new Error(item.error);
  return item;
}

test("internal file moves onto a folder", () => {
  const item = drag("report.pdf");
  const destination = resolveDropDestination(
    { kind: "folder", location: "drive", relativePath: "Finance" },
    drive,
  );
  const plan = planInternalMove(item, destination);

  assert(plan.action === "move", "move planned");
  if (plan.action !== "move") return;
  assert(plan.command === "move_item", "move command");
  assert(plan.location === "drive", "same location");
  assert(plan.sourceRelativePath === "report.pdf", "source");
  assert(plan.destinationRelativePath === "Finance", "folder destination");
  assert(plan.resultingRelativePath === "Finance/report.pdf", "resulting path");
  assert(plan.historyEntries === 0, "no history");
  assert(plan.refreshes, "refresh after move");
});

test("internal folder moves onto a folder", () => {
  const item = drag("Finance/2026");
  const plan = planInternalMove(
    item,
    resolveDropDestination(
      { kind: "folder", location: "drive", relativePath: "Archive" },
      drive,
    ),
  );

  assert(plan.action === "move", "folder move planned");
  if (plan.action !== "move") return;
  assert(plan.destinationRelativePath === "Archive", "destination folder");
  assert(plan.resultingRelativePath === "Archive/2026", "folder result");
});

test("internal move rejects another location", () => {
  const plan = planInternalMove(
    drag("report.pdf"),
    resolveDropDestination({ kind: "sidebar", location: "documents" }, drive),
  );

  assert(plan.action === "reject", "cross-location rejected");
  assert(plan.refreshes === false, "no refresh");
  assert(plan.historyEntries === 0, "no history");
});

test("internal move rejects an invalid destination", () => {
  const plan = planInternalMove(
    drag("report.pdf"),
    resolveDropDestination(
      { kind: "folder", location: "drive", relativePath: "../escape" },
      drive,
    ),
  );

  assert(plan.action === "reject", "traversal rejected");
});

test("finder import uses the native command without a source path", () => {
  const plan = planFinderImport(
    resolveDropDestination({ kind: "current" }, { location: "drive", relativePath: "Finance" }),
  );

  assert(plan.action === "import", "import planned");
  if (plan.action !== "import") return;
  assert(plan.command === "import_native_drop", "native import command");
  assert(plan.destinationRelativePath === "Finance", "current folder");
  assert(!("source" in plan), "no source field");
  assert(!("paths" in plan), "no path list");
  assert(JSON.stringify(plan).includes("/Users") === false, "no host path");
});

test("finder import can target several files through one request", () => {
  const background = planFinderImport(resolveDropDestination({ kind: "current" }, drive));
  const folder = planFinderImport(
    resolveDropDestination(
      { kind: "folder", location: "drive", relativePath: "Finance" },
      drive,
    ),
  );

  assert(background.action === "import", "grid accepts the drop");
  assert(folder.action === "import", "folder accepts the drop");
  assert(background.historyEntries === 0 && folder.historyEntries === 0, "no history");
});

test("finder import rejects recents and this mac root", () => {
  const recents = planFinderImport(
    resolveDropDestination({ kind: "sidebar", location: "recents" }, drive),
  );
  const mac = planFinderImport(
    resolveDropDestination({ kind: "sidebar", location: "this-mac" }, drive),
  );

  assert(recents.action === "reject", "recents rejected");
  assert(mac.action === "reject", "this mac root rejected");
  assert(recents.refreshes === false && mac.refreshes === false, "grid stays");
});

test("failed drop preserves the grid and history", () => {
  const view = { rows: ["report.pdf", "Finance"], location: "drive", path: "" };
  const preserved = finishDrop(view, history, true);

  assert(preserved.view === view, "same grid");
  assert(preserved.history === history, "same history");
  assert(preserved.refreshed === false, "no refresh");
  assert(preserved.historyEntries === 0, "no history entry");
});

test("successful drop refreshes without a navigation entry", () => {
  const stacks: HistoryStacks = initialHistory();
  const view = { location: "drive" as const, relativePath: "Finance" };
  const done = finishDrop(view, stacks, false);

  assert(done.refreshed, "listing refreshes");
  assert(done.history === stacks, "history object unchanged");
  assert(done.view.location === "drive", "location unchanged");
  assert(done.view.relativePath === "Finance", "path unchanged");
  assert(done.historyEntries === 0, "move is not navigation");
});

test("internal drag payload stores no absolute path", () => {
  const item = drag("Projects/report.pdf");
  const encoded = serializeInternalDrag(item);
  const parsed = parseInternalDrag(encoded);

  assert(parsed?.location === "drive", "location");
  assert(parsed?.relativePath === "Projects/report.pdf", "relative path");
  assert(!encoded.includes("/Users"), "no home path");
  assert(!encoded.includes("\\"), "no windows path");
  assert(parseInternalDrag("/Users/mallard/report.pdf") === null, "absolute text rejected");
  assert(
    parseInternalDrag(
      JSON.stringify({
        type: "arxship-item",
        location: "drive",
        relativePath: "/tmp/report.pdf",
      }),
    ) === null,
    "absolute relative path rejected",
  );
});

test("recents cannot be a move destination", () => {
  const plan = planInternalMove(
    drag("report.pdf"),
    resolveDropDestination({ kind: "sidebar", location: "recents" }, drive),
  );

  assert(plan.action === "reject", "recents rejected");
  assert(plan.refreshes === false, "grid stays");
});

test("trash cannot be a move destination", () => {
  const plan = planInternalMove(
    drag("report.pdf"),
    resolveDropDestination(
      { kind: "sidebar", location: "trash" },
      { location: "drive", relativePath: "Finance" },
    ),
  );
  const background = planInternalMove(
    drag("report.pdf"),
    resolveDropDestination(
      { kind: "current" },
      { location: "trash", relativePath: "" },
    ),
  );

  assert(plan.action === "reject", "sidebar trash rejected");
  assert(background.action === "reject", "trash grid rejected");
});

test("grid background and breadcrumb stay in the current location", () => {
  const current = { location: "documents" as const, relativePath: "School" };
  const background = resolveDropDestination({ kind: "current" }, current);
  const crumb = resolveDropDestination(
    { kind: "breadcrumb", relativePath: "" },
    current,
  );

  assert(!("error" in background) && background.relativePath === "School", "current folder");
  assert(!("error" in crumb) && crumb.location === "documents", "breadcrumb location");
  assert(!("error" in crumb) && crumb.relativePath === "", "breadcrumb root");
});

test("Drive drags plan real moves, no-ops, and refusals", () => {
  const file = { relativePath: "Projects/report.pdf", kind: "file" as const, name: "report.pdf" };
  const folder = { relativePath: "Projects", kind: "folder" as const, name: "Projects" };

  const move = planDriveMove(file, { location: "drive", relativePath: "Documents" });
  assert(move.action === "move", "file to folder moves");
  if (move.action === "move") {
    assert(move.command === "move_item", "existing move command");
    assert(move.resultingRelativePath === "Documents/report.pdf", "result path");
  }
  assert(planDriveMove(file, { location: "drive", relativePath: "" }).action === "move", "file to Drive root");
  assert(planDriveMove(folder, { location: "drive", relativePath: "Documents" }).action === "move", "folder to folder");

  assert(planDriveMove(file, { location: "drive", relativePath: "Projects" }).action === "noop", "same folder is a no-op");
  assert(planDriveMove(folder, { location: "drive", relativePath: "" }).action === "noop", "folder already at root");
  assert(planDriveMove(folder, { location: "drive", relativePath: "Projects" }).action === "reject", "into itself");
  assert(planDriveMove(folder, { location: "drive", relativePath: "Projects/Sub" }).action === "reject", "into a descendant");
  assert(planDriveMove(folder, { location: "drive", relativePath: "Projects2" }).action === "move", "prefix sibling is fine");

  for (const location of ["documents", "downloads", "trash", "this-mac", "recents"] as const) {
    assert(planDriveMove(file, { location, relativePath: "" }).action === "reject", `${location} refused`);
  }
  for (const bad of ["../x", "/etc", "a/../../b"]) {
    assert(planDriveMove(file, { location: "drive", relativePath: bad }).action === "reject", `path ${bad}`);
  }
  assert(planDriveMove(file, { error: "Drop target is not a folder" }).action === "reject", "file target refused");
});

test("a drag leaves the window past any edge", () => {
  assert(!leftWindow(10, 10, 800, 600), "inside");
  for (const [x, y] of [[-1, 10], [10, -1], [800, 10], [10, 600]]) {
    assert(leftWindow(x, y, 800, 600), `outside at ${x},${y}`);
  }
});

test("a drag out says what the other app received", () => {
  assert(dragOutText("file", "plan.txt") === "Dragged “plan.txt” out as a copy. A version was saved first.", dragOutText("file", "plan.txt"));
  assert(dragOutText("version", "plan.txt") === "Dragged a read-only copy of a version of “plan.txt”.", "version");
});

console.log(`${passed} passed`);
