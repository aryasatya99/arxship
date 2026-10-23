import {
  isLogicalRelativePath,
  type HistoryStacks,
  type LocationId,
} from "./navigation.ts";
import {
  canonicalOpenRequest,
  interpretOpenResult,
} from "./open.ts";

const LOCATIONS = new Set<string>([
  "drive",
  "documents",
  "downloads",
  "this-mac",
  "recents",
  "trash",
]);

export const EXTRACTION_PREVIEW_LIMIT = 600;

export type InspectorRequest = {
  command: "get_item_metadata";
  location: string;
  relativePath: string;
};

export type ExtractionRequest = {
  /** Rust extracts and stores the text itself; the text never comes from the page. */
  command: "extract_document_text";
  location: string;
  relativePath: string;
};

export type ExtractionPreview = {
  sourceName: string;
  status: string;
  preview: string;
  truncated: boolean;
  savedPath: string;
};

function isLocation(value: string): value is LocationId {
  return LOCATIONS.has(value);
}

function logicalIdentity(
  location: string,
  relativePath: string,
): { location: LocationId; relativePath: string } | { error: string } {
  if (!isLocation(location) || !isLogicalRelativePath(relativePath)) {
    return { error: "A logical location and relative path are required" };
  }

  return { location, relativePath };
}

export function inspectorRequest(
  location: string,
  relativePath: string,
): InspectorRequest | { error: string } {
  const identity = logicalIdentity(location, relativePath);

  if ("error" in identity) return identity;

  return {
    command: "get_item_metadata",
    location: identity.location,
    relativePath: identity.relativePath,
  };
}

export function folderCountRequest(
  location: string,
  relativePath: string,
): { command: "list_directory"; location: string; relativePath: string } | { error: string } {
  const identity = logicalIdentity(location, relativePath);

  if ("error" in identity) return identity;

  return {
    command: "list_directory",
    location: identity.location,
    relativePath: identity.relativePath,
  };
}

export function extractionRequest(
  location: string,
  relativePath: string,
): ExtractionRequest | { error: string } {
  const identity = logicalIdentity(location, relativePath);

  if ("error" in identity) return identity;

  if (!isExtractable(identity.relativePath)) {
    return { error: "Only PDF and DOCX files can be extracted" };
  }

  return {
    command: "extract_document_text",
    location: identity.location,
    relativePath: identity.relativePath,
  };
}

/** PDF and DOCX get an extracted-text sidecar; plain text is read directly. */
export function isExtractable(name: string): boolean {
  const lower = name.toLowerCase();
  return lower.endsWith(".pdf") || lower.endsWith(".docx");
}

/** Plain words for an extraction failure code from Rust. */
export function extractionErrorText(code: string, message: string): string {
  if (code === "no_text") return "No text found: this document may be scanned or empty.";
  if (code === "too_large") return "This document is too large to extract.";
  if (code === "encrypted") return "This document is password-protected.";
  if (code === "extraction_failed") return message || "This document could not be read.";
  return message;
}

/** The status line after Extract: the file's name, never an internal path. */
export function extractionStatus(name: string, truncated: boolean, failedUnits: number): string {
  const notes = [
    truncated ? "text was cut at the size limit" : "",
    failedUnits > 0 ? `${failedUnits} page(s) could not be read` : "",
  ].filter(Boolean);
  return `Text extracted from ${name}${notes.length ? ` (${notes.join("; ")})` : ""}. Ask ARXSHIP can now read it.`;
}

export function extractionPreview(
  sourceName: string,
  text: string,
  savedPath: string,
): ExtractionPreview {
  const trimmed = text.trim();
  const truncated = trimmed.length > EXTRACTION_PREVIEW_LIMIT;

  return {
    sourceName,
    status: "Saved",
    preview: truncated
      ? `${trimmed.slice(0, EXTRACTION_PREVIEW_LIMIT)}…`
      : trimmed,
    truncated,
    savedPath,
  };
}

/** Same source file always maps to one extraction identity. */
export function extractionIdentity(location: string, relativePath: string): string {
  return `${location}\n${relativePath}`;
}

export function openInspector<T>(
  view: T,
  history: HistoryStacks,
): { view: T; history: HistoryStacks; visible: true; navigations: 0 } {
  return { view, history, visible: true, navigations: 0 };
}

export function closeInspector<T>(
  view: T,
  history: HistoryStacks,
): { view: T; history: HistoryStacks; visible: false; navigations: 0 } {
  return { view, history, visible: false, navigations: 0 };
}

export function failInspector<T>(
  view: T,
  history: HistoryStacks,
): { view: T; history: HistoryStacks; navigations: 0 } {
  return { view, history, navigations: 0 };
}

export function pdfOpenPlan(
  location: string,
  relativePath: string,
  history: HistoryStacks,
): { history: HistoryStacks; action: string; navigations: 0 } | { error: string } {
  const request = canonicalOpenRequest("double-click", location, relativePath);

  if ("error" in request) return request;

  return {
    history,
    action: interpretOpenResult("open"),
    navigations: 0,
  };
}

/** Text for HTML. File names are untrusted: macOS allows <, >, ", ', &, and =. */
export function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#039;");
}

/** "PDF document" or "Folder", as plain text derived from the item name. */
export function fileKindLabel(name: string, kind: "file" | "folder"): string {
  if (kind === "folder") return "Folder";
  const parts = name.split(".");
  const extension = parts.length > 1 ? (parts.pop() ?? "").toUpperCase() : "";
  return `${extension || "FILE"} document`;
}

/** The Inspector Kind value, safe to place inside HTML. */
export function fileKindHtml(name: string, kind: "file" | "folder"): string {
  return escapeHtml(fileKindLabel(name, kind));
}
