import { initialHistory } from "./navigation.ts";
import {
  closeInspector,
  extractionIdentity,
  extractionPreview,
  extractionStatus,
  extractionRequest,
  failInspector,
  folderCountRequest,
  inspectorRequest,
  openInspector,
  pdfOpenPlan,
  EXTRACTION_PREVIEW_LIMIT,
  escapeHtml,
  fileKindHtml,
  fileKindLabel,
  extractionErrorText,
  isExtractable,
} from "./inspector.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

const history = initialHistory();
const grid = { rows: ["report.pdf", "Finance"], location: "drive", path: "" };

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

test("file metadata uses a logical inspector request", () => {
  const request = inspectorRequest("drive", "Finance/report.pdf");

  assert(!("error" in request), "accepted");
  if ("error" in request) return;
  assert(request.command === "get_item_metadata", "metadata command");
  assert(request.location === "drive", "location");
  assert(request.relativePath === "Finance/report.pdf", "relative path");
  assert(!JSON.stringify(request).includes("/Users"), "no host path");
});

test("folder metadata and item count stay logical", () => {
  const info = inspectorRequest("documents", "School");
  const count = folderCountRequest("documents", "School");

  assert(!("error" in info) && info.relativePath === "School", "folder metadata");
  assert(!("error" in count) && count.command === "list_directory", "item count");
  assert(!("error" in count) && count.relativePath === "School", "count path");
});

test("inspector rejects missing identity and traversal", () => {
  assert("error" in inspectorRequest("drive", "../secret.pdf"), "traversal");
  assert("error" in inspectorRequest("drive", "/tmp/secret.pdf"), "absolute");
  assert("error" in inspectorRequest("/Users", "report.pdf"), "absolute location");
});

test("failed inspector keeps the grid and history", () => {
  const failed = failInspector(grid, history);

  assert(failed.view === grid, "grid preserved");
  assert(failed.history === history, "history preserved");
  assert(failed.navigations === 0, "no navigation");
});

test("opening and closing inspector does not navigate", () => {
  const opened = openInspector(grid, history);
  const closed = closeInspector(opened.view, opened.history);

  assert(opened.visible, "inspector opens");
  assert(opened.navigations === 0, "open is not navigation");
  assert(opened.history === history, "history unchanged");
  assert(closed.visible === false, "inspector closes");
  assert(closed.view === grid, "grid unchanged");
  assert(closed.history === history, "close keeps history");
});

test("pdf open uses the safe open result and does not navigate", () => {
  const plan = pdfOpenPlan("drive", "Finance/report.pdf", history);

  assert(!("error" in plan), "pdf accepted");
  if ("error" in plan) return;
  assert(plan.action === "open", "opens as a file");
  assert(plan.navigations === 0, "no history");
  assert(plan.history === history, "same history");
  assert("error" in pdfOpenPlan("drive", "../report.pdf", history), "traversal rejected");
  assert("error" in pdfOpenPlan("drive", "/tmp/report.pdf", history), "absolute rejected");
});

test("extraction request is logical and limited to PDF and DOCX", () => {
  const request = extractionRequest("drive", "School/notes.pdf");

  assert(!("error" in request), "pdf accepted");
  if ("error" in request) return;
  assert(request.command === "extract_document_text", "extract command");
  assert(!("error" in extractionRequest("drive", "School/notes.DOCX")), "docx accepted");
  assert("error" in extractionRequest("drive", "School/notes.docm"), "macro-enabled refused");
  assert(!JSON.stringify(request).includes("/Users"), "no host path");
  assert("error" in extractionRequest("drive", "notes.txt"), "non-pdf rejected");
  assert("error" in extractionRequest("drive", "../notes.pdf"), "traversal rejected");
  assert("error" in extractionRequest("drive", "/tmp/notes.pdf"), "absolute rejected");
});

test("extraction errors are told apart (V0.6.1)", () => {
  assert(extractionErrorText("no_text", "x").startsWith("No text found"), "empty is not a failure");
  assert(extractionErrorText("too_large", "x").includes("too large"), "size");
  assert(extractionErrorText("encrypted", "x").includes("password"), "encrypted");
  assert(extractionErrorText("extraction_failed", "This document could not be read: damaged.") === "This document could not be read: damaged.", "failure message kept");
  assert(isExtractable("a.pdf") && isExtractable("b.docx") && !isExtractable("c.txt") && !isExtractable("d.docm"), "kinds");
});

test("extraction preview is visible and truncated", () => {
  const text = "Hello ARXSHIP ".repeat(80);
  const preview = extractionPreview("notes.pdf", text, "extracted/drive__notes.pdf.txt");

  assert(preview.sourceName === "notes.pdf", "source name");
  assert(preview.status === "Saved", "status");
  assert(preview.truncated, "long text truncated");
  assert(preview.preview.length <= EXTRACTION_PREVIEW_LIMIT + 1, "preview bounded");
  assert(preview.preview.startsWith("Hello ARXSHIP"), "preview text");
  assert(preview.savedPath.startsWith("extracted/"), "logical result path");
  assert(!preview.savedPath.startsWith("/"), "not a host path");
});

test("failed extraction preserves location and grid", () => {
  const failed = failInspector(grid, history);

  assert(failed.view.location === "drive", "location preserved");
  assert(failed.view.rows.length === 2, "grid preserved");
  assert(failed.history.current.relativePath === "", "history preserved");
});

test("repeated extraction keeps one identity", () => {
  const first = extractionIdentity("drive", "School/notes.pdf");
  const second = extractionIdentity("drive", "School/notes.pdf");
  const other = extractionIdentity("drive", "Finance/other.pdf");

  assert(first === second, "same file, same result");
  assert(first !== other, "different file, different result");
});

const HOSTILE_NAMES = [
  "probe.<MARK>INJECTED",
  "x.<IMG SRC=X ONERROR=ALERT(1)>",
  "x.<img src=x onerror=alert(1)>",
  "x.<script>alert(1)</script>",
  "x.<SCRIPT>&#X61;LERT(1)</SCRIPT>",
  'x." onmouseover="alert(1)',
  "x.' onfocus='alert(1)' autofocus='",
  "x.&#X3C;IMG SRC=X ONERROR=&#X61;LERT(1)&#X3E;",
  "x.<svg onload=alert(1)>",
  "x.\"><iframe srcdoc=x>",
  "<b>plain-no-extension",
];

/** What a browser shows for escaped text: the original characters. */
function decode(html: string): string {
  return html
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#039;/g, "'")
    .replace(/&amp;/g, "&");
}

test("a hostile file name renders as literal text in the Inspector Kind row", () => {
  for (const name of HOSTILE_NAMES) {
    for (const kind of ["file", "folder"] as const) {
      const html = fileKindHtml(name, kind);
      assert(!/[<>"']/.test(html), `no markup characters survive: ${name}`);
      assert(
        html.replace(/&(amp|lt|gt|quot|#039);/g, "").indexOf("&") === -1,
        `every & is an escape: ${name}`,
      );
      assert(decode(html) === fileKindLabel(name, kind), `shown literally: ${name}`);
    }
  }

  assert(fileKindLabel("report.pdf", "file") === "PDF document", "normal file kind");
  assert(fileKindLabel("README", "file") === "FILE document", "no extension");
  assert(fileKindLabel("x.<img>", "folder") === "Folder", "folders ignore the name");
  assert(
    fileKindLabel("probe.<MARK>INJECTED", "file") === "<MARK>INJECTED document",
    "the name is kept, not filtered",
  );
  assert(escapeHtml(`<a href="x" onclick='y'>&`) ===
    "&lt;a href=&quot;x&quot; onclick=&#039;y&#039;&gt;&amp;", "escapes all five characters");
});

test("the status after Extract names the file, never a vault path", () => {
  assert(extractionStatus("report.pdf", false, 0) === "Text extracted from report.pdf. Ask ARXSHIP can now read it.", "plain");
  assert(extractionStatus("report.pdf", true, 2) === "Text extracted from report.pdf (text was cut at the size limit; 2 page(s) could not be read). Ask ARXSHIP can now read it.", "notes");
  assert(!extractionStatus("a.pdf", false, 0).includes("extracted/"), "no internal path");
});

console.log(`${passed} passed`);
