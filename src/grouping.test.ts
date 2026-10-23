import {
  dateGroup,
  folderGroup,
  groupByAllowed,
  groupHeaderText,
  groupItems,
  kindGroup,
  parseGroupBy,
  type GroupableItem,
} from "./grouping.ts";
import type { TagId } from "./tags.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

function same(actual: unknown, expected: unknown, message: string): void {
  assert(JSON.stringify(actual) === JSON.stringify(expected), `${message}: ${JSON.stringify(actual)}`);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok - ${name}`);
}

// Thursday 23 October 2026, 15:00 local time.
const now = new Date(2026, 9, 23, 15, 0, 0);
const at = (year: number, month: number, day: number, hour = 12) => Math.floor(new Date(year, month - 1, day, hour).getTime() / 1000);
const file = (relative_path: string, modified_unix = at(2026, 10, 23)): GroupableItem => ({
  name: relative_path.split("/").pop() ?? relative_path,
  relative_path,
  kind: "file",
  modified_unix,
});
const folder = (relative_path: string): GroupableItem => ({ ...file(relative_path), kind: "folder" });
const noTags = () => [] as TagId[];
const context = { now, tagsOf: noTags, rootLabel: "ARXSHIP Drive" };
const shape = (groups: { label: string; items: GroupableItem[] }[]) =>
  groups.map((group) => [group.label, group.items.map((item) => item.relative_path)]);

test("no grouping is one group in the listing's order", () => {
  const items = [file("b.txt"), folder("A")];
  same(shape(groupItems(items, "none", context)), [["", ["b.txt", "A"]]], "one group");
});

test("kind: folders first, then documents, sheets, slides, images, …, other", () => {
  const items = [file("x.unknown"), file("deck.pptx"), folder("Plans"), file("Budget.XLSX"), file("notes.md"), file("photo.HEIC"), file("README")];
  same(
    shape(groupItems(items, "kind", context)),
    [
      ["Folders", ["Plans"]],
      ["Documents", ["notes.md"]],
      ["Spreadsheets", ["Budget.XLSX"]],
      ["Presentations", ["deck.pptx"]],
      ["Images", ["photo.HEIC"]],
      ["Other", ["x.unknown", "README"]],
    ],
    "kind groups",
  );
  same(kindGroup({ name: ".hidden", kind: "file" }).key, "other", "a dot name has no extension");
});

test("date modified: today, yesterday, 7 and 30 days, then months", () => {
  same(dateGroup(at(2026, 10, 23, 0), now).label, "Today", "midnight today");
  same(dateGroup(at(2026, 10, 22, 23), now).label, "Yesterday", "late yesterday");
  same(dateGroup(at(2026, 10, 16), now).label, "Previous 7 Days", "a week ago");
  same(dateGroup(at(2026, 9, 24), now).label, "Previous 30 Days", "29 days ago");
  same(dateGroup(at(2026, 9, 2), now).label, "September 2026", "earlier this… last month");
  same(dateGroup(at(2025, 12, 31), now).label, "December 2025", "last year");
  same(dateGroup(0, now).label, "Unknown Date", "no date");

  const items = [file("old.txt", at(2025, 12, 31)), file("now.txt"), file("sep.txt", at(2026, 9, 2)), file("y.txt", at(2026, 10, 22))];
  same(
    shape(groupItems(items, "date", context)),
    [["Today", ["now.txt"]], ["Yesterday", ["y.txt"]], ["September 2026", ["sep.txt"]], ["December 2025", ["old.txt"]]],
    "newest first",
  );
});

test("tags: an item is under each of its tags; untagged last", () => {
  const tags: Record<string, TagId[]> = { "a.txt": ["red", "blue"], "b.txt": ["blue"] };
  const items = [file("c.txt"), file("b.txt"), file("a.txt")];
  same(
    shape(groupItems(items, "tags", { ...context, tagsOf: (path) => tags[path] ?? [] })),
    [["Red", ["a.txt"]], ["Blue", ["b.txt", "a.txt"]], ["No Tags", ["c.txt"]]],
    "tag groups",
  );
});

test("folder: whole parent paths, the root by its name", () => {
  same(folderGroup("School/Math/a.pdf", "ARXSHIP Drive"), { key: "School/Math", label: "School/Math" }, "nested");
  same(folderGroup("a.pdf", "ARXSHIP Drive").label, "ARXSHIP Drive", "root");
  const items = [file("Work/Math/a.pdf"), file("top.txt"), file("School/Math/b.pdf")];
  same(
    shape(groupItems(items, "folder", context)),
    [["ARXSHIP Drive", ["top.txt"]], ["School/Math", ["School/Math/b.pdf"]], ["Work/Math", ["Work/Math/a.pdf"]]],
    "two Math folders stay apart",
  );
  assert(!groupByAllowed("folder", false) && groupByAllowed("folder", true) && groupByAllowed("kind", false), "folder only across folders");
});

test("parsing and headers", () => {
  assert(parseGroupBy("date") === "date" && parseGroupBy("size") === null && parseGroupBy(undefined) === null, "parse");
  same(groupHeaderText({ key: "k", label: "Images", items: [1, 2, 3] }), "Images · 3", "header");
});

test("5,000 items group in one quick pass", () => {
  const items = Array.from({ length: 5000 }, (_, index) => file(`F${index % 40}/item-${index}.${["pdf", "png", "xlsx", "zip"][index % 4]}`, at(2026, 1 + (index % 10), 1 + (index % 27))));
  const started = performance.now();
  for (const by of ["kind", "date", "tags", "folder"] as const) groupItems(items, by, context);
  const elapsed = performance.now() - started;
  console.log(`  grouping 5,000 items four ways: ${elapsed.toFixed(1)} ms`);
  // A coarse guard only: CI machines are slower and shared.
  assert(elapsed < 1000, `fast enough: ${elapsed.toFixed(1)} ms`);
});

console.log(`\n${passed} grouping tests passed`);
