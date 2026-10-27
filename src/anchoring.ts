/**
 * B3 stage 2: anchoring the audit chain in Bitcoin (OpenTimestamps), as the
 * window shows it. Rust does the work and keeps the record.
 */

export type AnchorSummary = {
  head: number;
  status: string;
  created: number;
  reason: string;
  calendars: number;
  last_error: string;
};

export type AnchorReport = {
  enabled: boolean;
  message: string;
  calendars: string[];
  explorers: string[];
  /** Newest first. */
  anchors: AnchorSummary[];
};

export function anchorStatusText(report: AnchorReport): string {
  if (!report.enabled) return "Off. Nothing is sent.";
  const newest = report.anchors[0];
  if (!newest) return "On. No anchor yet: use Anchor Now, or wait for the daily anchor.";
  const lead = report.message ? `${report.message} ` : "";
  const calendars = newest.status === "Pending Bitcoin" ? ` (${newest.calendars} calendar${newest.calendars === 1 ? "" : "s"})` : "";
  const problem = newest.last_error ? `. ${newest.last_error}` : "";
  return `${lead}Newest anchor: block #${newest.head} — ${newest.status}${calendars}${problem}.`;
}

const host = (url: string) => url.replace(/^https?:\/\//, "");

export function hostsText(report: AnchorReport): string {
  return `Calendars: ${report.calendars.map(host).join(", ")}. Explorers: ${report.explorers.map(host).join(", ")}.`;
}

export function exportedText(folder: string | null, includeEvents: boolean): string {
  if (!folder) return "";
  const details = includeEvents ? "with event details: it names files" : "without event details";
  return `Exported to “${folder}” (${details}). Its README explains how to check it with ots verify.`;
}
