import {
  EMPTY_SELECTION,
  clickSelection,
  contextSelection,
  isMultiple,
  pruneSelection,
  selectAll,
  selectionSummary,
  bulkTagMessage,
  bulkTagState,
  rowAccessibleName,
  singleSelection,
} from "./selection.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

function same(actual: readonly unknown[], expected: readonly unknown[], message: string): void {
  assert(JSON.stringify(actual) === JSON.stringify(expected), `${message}: ${JSON.stringify(actual)}`);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok - ${name}`);
}

const order = ["a", "b", "c", "d", "e"];
const plain = { toggle: false, range: false };
const toggle = { toggle: true, range: false };
const range = { toggle: false, range: true };

test("a plain click selects one item and makes it the anchor", () => {
  const selection = clickSelection(selectAll(order), order, "c", plain);
  same(selection.paths, ["c"], "only c");
  assert(selection.primary === "c" && selection.anchor === "c", "primary and anchor");
  assert(!isMultiple(selection), "single");
});

test("⌘-click adds and removes, keeping the shown order", () => {
  let selection = clickSelection(singleSelection("d"), order, "b", toggle);
  same(selection.paths, ["b", "d"], "added in order");
  assert(selection.primary === "b", "last clicked is primary");
  selection = clickSelection(selection, order, "b", toggle);
  same(selection.paths, ["d"], "removed");
  assert(selection.primary === "d", "primary falls back to what is left");
  selection = clickSelection(selection, order, "d", toggle);
  same(selection.paths, [], "empty");
  assert(selection.primary === null && selection.anchor === null, "nothing primary");
});

test("⇧-click selects the range from the anchor, in either direction", () => {
  const fromB = singleSelection("b");
  same(clickSelection(fromB, order, "d", range).paths, ["b", "c", "d"], "down");
  same(clickSelection(singleSelection("d"), order, "a", range).paths, ["a", "b", "c", "d"], "up");
  // The anchor stays, so a second ⇧-click re-sizes the range.
  const first = clickSelection(fromB, order, "e", range);
  same(clickSelection(first, order, "c", range).paths, ["b", "c"], "re-sized");
  // ⌘⇧ adds a range to what is selected.
  const both = clickSelection(clickSelection(singleSelection("a"), order, "d", toggle), order, "e", { toggle: true, range: true });
  same(both.paths, ["a", "d", "e"], "added range");
  // Without an anchor, ⇧-click is a plain click.
  same(clickSelection(EMPTY_SELECTION, order, "c", range).paths, ["c"], "no anchor");
});

test("a right-click keeps a selection that holds the item", () => {
  const selection = selectAll(order);
  const kept = contextSelection(selection, "c");
  same(kept.paths, order, "kept");
  assert(kept.primary === "c", "primary moves to the clicked item");
  same(contextSelection(singleSelection("a"), "c").paths, ["c"], "outside: only it");
});

test("items no longer shown leave the selection", () => {
  const selection = clickSelection(clickSelection(singleSelection("a"), order, "c", toggle), order, "e", toggle);
  const pruned = pruneSelection(selection, ["a", "b", "d"]);
  same(pruned.paths, ["a"], "only a remains");
  assert(pruned.primary === "a" && pruned.anchor === "a", "primary and anchor follow");
  assert(pruneSelection(selection, order) === selection, "unchanged listing keeps the object");
  same(clickSelection(selection, order, "zzz", plain).paths, selection.paths, "an unknown path changes nothing");
});

test("select all and the summary", () => {
  same(selectAll(order).paths, order, "all");
  same(selectAll([]).paths, [], "none");
  assert(selectionSummary(1) === "1 item selected" && selectionSummary(4) === "4 items selected", "summary");
});

test("bulk tags: all, some, or none of the selection carry a tag", () => {
  const tags: Record<string, string[]> = { a: ["red", "blue"], b: ["blue"] };
  const tagsOf = (path: string) => tags[path] ?? [];
  assert(bulkTagState(["a", "b"], "blue", tagsOf) === "all", "all");
  assert(bulkTagState(["a", "b"], "red", tagsOf) === "some", "some");
  assert(bulkTagState(["a", "b", "c"], "green", tagsOf) === "none", "none");
  assert(bulkTagMessage("Red", 3, true) === "Added tag “Red” to 3 items.", "added");
  assert(bulkTagMessage("Blue", 1, false) === "Removed tag “Blue” from 1 item.", "removed");
});

test("a row's accessible name: name, then what the row shows under it", () => {
  assert(rowAccessibleName("readme.txt", "120 B") === "readme.txt, 120 B", "file");
  assert(rowAccessibleName(".env", "Projects", ["hidden name"]) === ".env, Projects, hidden name", "notes");
  assert(rowAccessibleName("Plans", "") === "Plans", "no meta");
});

console.log(`\n${passed} selection tests passed`);
