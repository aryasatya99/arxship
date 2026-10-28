/**
 * B3 stage 1: the audit chain as the window shows it. Rust keeps the chain
 * and checks it; this only turns its answers into rows and sentences.
 * Every block is "Local only" until anchoring in Bitcoin (the next stage).
 */

export type ChainEntry = {
  n: number;
  time: string;
  /** The first 12 hex digits of the block hash. */
  hash: string;
  mutation: string;
  result: string;
  anchor: string;
};

export type ChainReport = {
  ok: boolean;
  blocks: number;
  head: string;
  problem: { block: number; reason: string } | null;
  key_changes: number[];
  /** Key changes the previous key signed too (a deliberate switch). */
  cross_signed: number[];
  message: string;
};

export type ChainRow = { block: string; time: string; event: string; hash: string; status: string };

const LABELS: Record<string, string> = {
  chain_genesis: "Chain started",
  device_key: "New device key",
  create_folder: "New folder",
  import: "Add files",
  rename: "Rename",
  move: "Move",
  trash: "Move to Trash",
  share: "Share",
  version_record: "Save version",
  version_restore: "Restore version",
  external_change: "Changed in another app",
  merge_workspace: "Merge agent changes",
  accept_workspace: "Accept agent changes",
  office_stage: "Stage Office file",
  ai_provider_key: "AI provider key",
  ai_budget: "AI limits",
};

export function mutationLabel(mutation: string): string {
  if (LABELS[mutation]) return LABELS[mutation];
  const words = mutation.replace(/_/g, " ").trim();
  return words ? words[0].toUpperCase() + words.slice(1) : "Event";
}

const RESULT_NOTES: Record<string, string> = { failed: " (failed)", denied: " (refused)" };

export function chainRows(entries: ChainEntry[], formatTime: (iso: string) => string): ChainRow[] {
  return entries.map((entry) => ({
    block: `#${entry.n}`,
    time: formatTime(entry.time),
    event: `${mutationLabel(entry.mutation)}${RESULT_NOTES[entry.result] ?? ""}`,
    hash: entry.hash,
    status: entry.anchor,
  }));
}

export function verifyText(report: ChainReport): string {
  if (!report.ok) return `✗ ${report.message}`;
  if (report.blocks === 0) return report.message;
  const signed = report.key_changes.filter((n) => report.cross_signed.includes(n));
  const signedNote = signed.length ? ` (${signed.map((n) => `#${n}`).join(" and ")} signed by the previous key)` : "";
  const keys = report.key_changes.length
    ? ` The device key changed at block ${report.key_changes.map((n) => `#${n}`).join(" and ")}${signedNote}.`
    : "";
  return `✓ ${report.message} Head ${report.head.slice(0, 12)}.${keys} Not yet anchored in Bitcoin.`;
}
