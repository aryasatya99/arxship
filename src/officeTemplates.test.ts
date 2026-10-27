import { parseActionProposal } from "./agentAction.ts";
import { draftDoneText, officeProposalJson, reviewLines, templateFileName } from "./officeTemplates.ts";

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
console.log("officeTemplates tests passed (14 checks)");
