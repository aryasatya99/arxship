/**
 * Office templates (F4) in the window. A model drafts a JSON spec; the API
 * checks it and builds the file; Rust checks the package and stages it; the
 * window proposes it for review like any agent change (Review → Accept →
 * Merge). Nothing reaches the Drive before Merge.
 */

export type TemplateKind = "spreadsheet" | "document" | "presentation";

export const TEMPLATE_KINDS: readonly { id: TemplateKind; label: string; extension: string }[] = [
  { id: "spreadsheet", label: "Spreadsheet (.xlsx)", extension: "xlsx" },
  { id: "document", label: "Document (.docx)", extension: "docx" },
  { id: "presentation", label: "Presentation (.pptx)", extension: "pptx" },
];

export type SheetReview = { name: string; columns: string[]; rows: number; formulas: string[] };
export type TemplateReview = {
  title?: string;
  sheets?: SheetReview[];
  headings?: string[];
  slides?: { title: string; bullets: number }[];
  targets?: string[];
};

export type OfficeDraft = {
  kind: TemplateKind;
  extension: string;
  file_base64: string;
  review: TemplateReview;
  attempts: number;
  model: string;
  seconds: number;
};

/** A file name for the template, or an error. The extension is added. */
export function templateFileName(name: string, extension: string): { name: string } | { error: string } {
  let base = name.trim();
  const suffix = `.${extension}`;
  if (base.toLowerCase().endsWith(suffix)) base = base.slice(0, -suffix.length).trim();
  if (!base) return { error: "Enter a file name." };
  if (base.startsWith(".")) return { error: "A name cannot start with a dot." };
  if (/[/\\\0:]/.test(base)) return { error: "A name cannot contain / \\ or :." };
  if (base.length > 120) return { error: "The name is too long." };
  return { name: `${base}${suffix}` };
}

/** The review the person reads before proposing: structure, never data. */
export function reviewLines(review: TemplateReview): string[] {
  const lines: string[] = [];
  if (review.title) lines.push(`Title: ${review.title}`);
  for (const sheet of review.sheets ?? []) {
    lines.push(`Sheet “${sheet.name}”: ${sheet.columns.join(", ")} (${sheet.rows} ${sheet.rows === 1 ? "row" : "rows"})`);
    for (const formula of sheet.formulas) lines.push(`  Formula ${formula}`);
  }
  for (const heading of review.headings ?? []) lines.push(`Section: ${heading}`);
  for (const [index, slide] of (review.slides ?? []).entries()) {
    lines.push(`Slide ${index + 1}: ${slide.title} (${slide.bullets} ${slide.bullets === 1 ? "point" : "points"})`);
  }
  for (const target of review.targets ?? []) lines.push(`Fills: ${target}`);
  return lines;
}

export function draftDoneText(draft: Pick<OfficeDraft, "model" | "seconds" | "attempts">): string {
  const tries = draft.attempts === 1 ? "" : ` after ${draft.attempts} tries`;
  return `Drafted by ${draft.model} in ${Math.round(draft.seconds)} s${tries}. Check it, then propose it for review.`;
}

/** The agent proposal for a new Office file, named by its staged hash. */
export function officeProposalJson(binding: {
  workspaceId: string;
  agentId: string;
  operationId: string;
  relativePath: string;
  sha256: string;
}): string {
  return JSON.stringify({
    action_type: "create_file",
    workspace_id: binding.workspaceId,
    agent_id: binding.agentId,
    relative_path: binding.relativePath,
    expected_version: "",
    operation_id: binding.operationId,
    parameters: { content_office_sha256: binding.sha256 },
  });
}
