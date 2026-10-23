import { changeStatusText, changesTouchView } from "./driveChanges.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok - ${name}`);
}

const change = (relative_path: string, version_id = "v2") => ({ relative_path, version_id });

test("only the listing that shows a changed item refreshes", () => {
  const changes = [change("Plans/report.docx")];
  assert(changesTouchView(changes, { location: "drive", relativePath: "Plans", searching: false }), "its folder");
  assert(!changesTouchView(changes, { location: "drive", relativePath: "", searching: false }), "not the root");
  assert(!changesTouchView(changes, { location: "drive", relativePath: "Plans/Sub", searching: false }), "not a subfolder");
  assert(changesTouchView([change("top.txt")], { location: "drive", relativePath: "", searching: false }), "root file");
  assert(changesTouchView(changes, { location: "recents", relativePath: "", searching: false }), "Recents");
  assert(!changesTouchView(changes, { location: "documents", relativePath: "Plans", searching: false }), "another place");
  assert(!changesTouchView(changes, { location: "drive", relativePath: "Plans", searching: true }), "search results stay");
});

test("the status line names new versions only", () => {
  assert(changeStatusText([change("a.txt", "")]) === null, "same bytes: nothing to say");
  assert(changeStatusText([change("Plans/report.docx", "v3")]) === "Saved v3 of “report.docx” after it changed in another app.", "one");
  assert(changeStatusText([change("a.txt"), change("b.txt"), change("c.txt", "")]) === "Saved new versions of 2 files that changed in another app.", "many");
});

console.log(`\n${passed} drive change tests passed`);
