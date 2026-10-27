import { parseActionProposal } from "./agentAction.ts";
import { draftDoneText, fillableExtension, officeProposalJson, officeWriteProposalJson, reviewLines, templateFileName } from "./officeTemplates.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

const named = (name: string) => templateFileName(name, "xlsx");
assert(JSON.stringify(named("Budget")) === JSON.stringify({ name: "Budget.xlsx" }), "extension added");
assert(JSON.stringify(named(" Budget.XLSX ")) === JSON.stringify({ name: "Budget.xlsx" }), "not doubled");
for (const bad of ["", "   ", ".hidden", "a/b", "a\\b", "a:b", "x".repeat(121)]) {
  assert("error" in named(bad), `refused: ${bad}`);
}

const lines = reviewLines({
  title: "Budget",
  sheets: [{ name: "Month", columns: ["Item", "Cost"], rows: 1, formulas: ["=SUM(B2:B9)"] }],
});
assert(JSON.stringify(lines) === JSON.stringify(["Title: Budget", "Sheet “Month”: Item, Cost (1 row)", "  Formula =SUM(B2:B9)"]), "review");
const columnFormula = reviewLines({ title: "", sheets: [{ name: "S", columns: ["Qty", "Value"], rows: 2, formulas: ["Value: =A2*2 in every row"] }] });
assert(columnFormula[columnFormula.length - 1] === "  Value: =A2*2 in every row", JSON.stringify(columnFormula));
assert(
  draftDoneText({ model: "qwen3:4b", seconds: 41.6, attempts: 2 }) ===
    "Drafted by qwen3:4b in 42 s after 2 tries. Check it, then propose it for review.",
  "done",
);

const sha = "a".repeat(64);
const json = officeProposalJson({
  workspaceId: "ws_0123456789abcdef",
  agentId: "ag_0123456789abcdef",
  operationId: `op_${"1".repeat(32)}`,
  relativePath: "Plans/Budget.xlsx",
  sha256: sha,
});
const parsed = parseActionProposal(json);
assert(!("error" in parsed) && parsed.parameters.content_office_sha256 === sha, "a valid proposal");
const bad = parseActionProposal(json.replace(sha, "nothex"));
assert("error" in bad, "a malformed hash is refused");
const filled = reviewLines({ targets: ["{{nama}} → Budi"], skipped: ["nomor"] });
assert(filled[0] === "Fills: {{nama}} → Budi" && filled[1].startsWith("Not filled: {{nomor}} is split by formatting"), "fill review");
assert(fillableExtension("Surat.DOCX") === "docx" && fillableExtension("a.pdf") === null && fillableExtension("docx") === null, "fillable");
const write = parseActionProposal(
  officeWriteProposalJson({
    workspaceId: "ws_0123456789abcdef",
    agentId: "ag_0123456789abcdef",
    operationId: `op_${"2".repeat(32)}`,
    relativePath: "Plans/Surat.docx",
    expectedVersion: "v3",
    sha256: sha,
  }),
);
assert(!("error" in write) && write.action_type === "write" && write.expected_version === "v3", "write proposal");
console.log("officeTemplates tests passed (18 checks)");
