/**
 * Ask reads PDF and DOCX files only after their text is extracted. When a
 * question's scope holds some that are not, the window says how many (never
 * which) and offers to extract them with the existing sandboxed extractor.
 */

export type UnextractedDocument = { location: string; relative_path: string; name: string };

const documents = (n: number) => `${n} document${n === 1 ? "" : "s"}`;

export function extractNoticeText(count: number): string | null {
  if (count <= 0) return null;
  return `${documents(count)} ${count === 1 ? "needs" : "need"} text extraction`;
}

export function extractProgressText(done: number, total: number): string {
  return `Extracting ${done} of ${total}…`;
}

export function extractDoneText(extracted: number, failed: number): string {
  if (extracted === 0) return `${documents(failed)} could not be extracted.`;
  const failures = failed > 0 ? `; ${failed} could not be extracted` : "";
  return `Text extracted from ${documents(extracted)}${failures}. Ask again to include ${extracted === 1 ? "it" : "them"}.`;
}
