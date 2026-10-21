/**
 * Agent Workspace Review & Diff (V0.5.2): pure view logic.
 *
 * Everything here only presents what Rust reported (`drive_workspace_activity`,
 * `workspace_merge_preflight`, `workspace_change_diff`). It decides nothing:
 * Merge, Accept, and Reject are still checked in Rust, and nothing here can
 * change a file. Paths are logical ARXSHIP paths; any value that looks like a
 * host path, or carries hidden characters, is dropped rather than shown.
 */

export type WorkspaceStatus =
  | "ACTIVE"
  | "CHANGES PENDING"
  | "CONFLICT"
  | "READY TO MERGE"
  | "MERGED"
  | "REJECTED"
  | "CLOSED";

export type ChangeKind = "Added" | "Modified" | "Renamed" | "Moved" | "Deleted";

/** One `WorkspaceChange` from Rust (review diff of fork snapshot vs workspace). */
export type WorkspaceChangeRef = {
  change_type: string;
  path: string;
  old_path: string;
  kind: string;
  old_kind: string;
  size_bytes: number;
  old_size_bytes: number;
  content_hash: string;
  old_content_hash: string;
};

export type PreflightConflict = {
  path: string;
  old_path: string;
  conflict_type: string;
  expected: string;
  current: string;
};

export type MergePreflight = {
  workspace_id: string;
  workspace_status: string;
  status: string;
  changes: WorkspaceChangeRef[];
  conflicts: PreflightConflict[];
};

export type ChangeDiff = {
  path: string;
  old_path: string;
  change_type: string;
  mode: string;
  base_size: number;
  workspace_size: number;
  base_hash: string;
  workspace_hash: string;
  base_text: string | null;
  workspace_text: string | null;
};

export type TimelineEntry = {
  action_type: string;
  relative_path: string;
  new_name: string;
  destination: string;
  status: string;
  phase: string;
  created_unix: number;
  completed_unix: number;
  expected_version: string;
  result_version: string;
};

// Controls and invisible format characters (bidi overrides, zero-width
// marks): the same set Rust refuses (agent_action::hidden_character).
const HIDDEN_RANGES: Array<[number, number]> = [
  [0x00ad, 0x00ad], [0x061c, 0x061c], [0x180e, 0x180e], [0x200b, 0x200f], [0x2028, 0x202e],
  [0x2060, 0x2064], [0x2066, 0x206f], [0xfeff, 0xfeff], [0xfff9, 0xfffb],
];
const HIDDEN = new RegExp(
  `[\\p{Cc}${HIDDEN_RANGES.map(([from, to]) =>
    from === to ? String.fromCodePoint(from) : `${String.fromCodePoint(from)}-${String.fromCodePoint(to)}`,
  ).join("")}]`,
  "u",
);

/** A logical path that is safe to show, or "" (host paths and hidden characters are never shown). */
export function safePath(value: string): string {
  const path = (value ?? "").trim();
  if (!path || HIDDEN.test(path)) return "";
  if (/^(\/|~|\\\\|[A-Za-z]:)/.test(path) || /(^|[/\\])\.\.([/\\]|$)/.test(path) || /^file:/i.test(path)) return "";
  return path;
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#039;");
}

function parent(path: string): string {
  const parts = path.replace(/\/+$/, "").split("/");
  parts.pop();
  return parts.join("/");
}

function shortHash(hash: string): string {
  return /^[0-9a-f]{64}$/.test(hash) ? `sha:${hash.slice(0, 12)}` : "";
}

function bytesLabel(size: number): string {
  if (!Number.isFinite(size) || size < 0) return "";
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${(size / (1024 * 1024)).toFixed(1)} MB`;
}

/**
 * The workspace state, mapped from the existing lifecycle without changing
 * it: workspace record status, whether a proposal awaits review, whether the
 * working tree differs (review_state), and the latest preflight.
 */
export function workspaceStatus(input: {
  workspaceStatus: string;
  reviewState: string;
  mergeState: string;
  pendingProposal: boolean;
  preflightStatus?: string;
  knownConflict?: boolean;
}): { status: WorkspaceStatus; explanation: string } {
  if (input.workspaceStatus === "closed") {
    return { status: "CLOSED", explanation: "This workspace is closed. Nothing more can change in it." };
  }
  if (input.workspaceStatus === "accepted" || input.mergeState === "completed") {
    return { status: "MERGED", explanation: "The accepted changes are in ARXSHIP Drive." };
  }
  if (input.workspaceStatus === "rejected") {
    return { status: "REJECTED", explanation: "The workspace changes were discarded. ARXSHIP Drive was not changed." };
  }
  if (input.preflightStatus === "conflicts" || input.knownConflict) {
    return {
      status: "CONFLICT",
      explanation: "ARXSHIP Drive changed after the agent's base revision. Merge is blocked; neither version is chosen for you.",
    };
  }
  if (input.pendingProposal) {
    return { status: "CHANGES PENDING", explanation: "A proposal is waiting for you to Accept or Reject it." };
  }
  if (input.reviewState === "pending" && input.preflightStatus === "ready") {
    return { status: "READY TO MERGE", explanation: "The workspace changes can be merged into ARXSHIP Drive." };
  }
  if (input.reviewState === "pending") {
    return { status: "CHANGES PENDING", explanation: "The workspace has changes that are not in ARXSHIP Drive." };
  }
  return { status: "ACTIVE", explanation: "No workspace changes yet." };
}

export type SummaryItem = {
  kind: ChangeKind;
  path: string;
  oldPath: string;
  detail: string;
};

/** Group the real review diff. Rust reports moves as `renamed`; a different parent folder is a move. */
export function changeSummary(changes: WorkspaceChangeRef[]): SummaryItem[] {
  const items: SummaryItem[] = [];

  for (const change of changes) {
    const path = safePath(change.path);
    if (!path) continue;
    const oldPath = safePath(change.old_path);
    let kind: ChangeKind | null = null;

    if (change.change_type === "added") kind = "Added";
    else if (change.change_type === "deleted") kind = "Deleted";
    else if (change.change_type === "modified") kind = "Modified";
    else if (change.change_type === "renamed") kind = oldPath && parent(oldPath) !== parent(path) ? "Moved" : "Renamed";
    if (!kind) continue;

    const folder = change.kind === "folder" || change.old_kind === "folder";
    let detail = folder ? "folder" : "";
    if (!folder && kind === "Modified") detail = `${bytesLabel(change.old_size_bytes)} → ${bytesLabel(change.size_bytes)}`;
    else if (!folder && kind === "Added") detail = bytesLabel(change.size_bytes);
    else if (!folder && kind === "Deleted") detail = bytesLabel(change.old_size_bytes);
    else if (!folder) detail = "same content";

    items.push({ kind, path, oldPath, detail });
  }

  return items;
}

export type DiffLine = { op: "same" | "add" | "del"; text: string };

/** Lines compared at most, per side. Larger texts get a summary instead of a misleading diff. */
export const MAX_DIFF_LINES = 400;

/** A line diff (longest common subsequence), bounded. */
export function lineDiff(base: string, next: string): { lines: DiffLine[]; truncated: boolean } {
  const a = base.split("\n");
  const b = next.split("\n");
  if (a.length > MAX_DIFF_LINES || b.length > MAX_DIFF_LINES) return { lines: [], truncated: true };

  const table: number[][] = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
  for (let i = a.length - 1; i >= 0; i -= 1) {
    for (let j = b.length - 1; j >= 0; j -= 1) {
      table[i][j] = a[i] === b[j] ? table[i + 1][j + 1] + 1 : Math.max(table[i + 1][j], table[i][j + 1]);
    }
  }

  const lines: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      lines.push({ op: "same", text: a[i] });
      i += 1;
      j += 1;
    } else if (table[i + 1][j] >= table[i][j + 1]) {
      lines.push({ op: "del", text: a[i] });
      i += 1;
    } else {
      lines.push({ op: "add", text: b[j] });
      j += 1;
    }
  }
  while (i < a.length) lines.push({ op: "del", text: a[i++] });
  while (j < b.length) lines.push({ op: "add", text: b[j++] });
  return { lines, truncated: false };
}

/** The before/after for one change. Never shows a diff the data cannot support. */
export function diffMarkup(diff: ChangeDiff): string {
  const sizes = `<p class="review-diff-meta">Before: ${escapeHtml(bytesLabel(diff.base_size) || "—")} ${escapeHtml(shortHash(diff.base_hash))} · After: ${escapeHtml(bytesLabel(diff.workspace_size) || "—")} ${escapeHtml(shortHash(diff.workspace_hash))}</p>`;

  if (diff.mode === "same_content") {
    return `<div class="review-diff">${sizes}<p>Content is unchanged; only the location changes.</p></div>`;
  }
  if (diff.mode === "binary") {
    return `<div class="review-diff">${sizes}<p>Binary file: compared by size and content hash. No text diff is shown.</p></div>`;
  }
  if (diff.mode === "too_large") {
    return `<div class="review-diff">${sizes}<p>Large file: compared by size and content hash only.</p></div>`;
  }
  if (diff.mode !== "text" || diff.base_text === null || diff.workspace_text === null) {
    return `<div class="review-diff">${sizes}<p>The original content is not available, so no diff is shown.</p></div>`;
  }

  const { lines, truncated } = lineDiff(diff.base_text, diff.workspace_text);
  if (truncated) {
    return `<div class="review-diff">${sizes}<p>Too many lines to compare here: compared by size and content hash only.</p></div>`;
  }
  const rows = lines
    .map((line) => {
      const sign = line.op === "add" ? "+" : line.op === "del" ? "−" : " ";
      return `<div class="diff-line diff-${line.op}"><span class="diff-sign">${sign}</span>${escapeHtml(line.text)}</div>`;
    })
    .join("");
  return `<div class="review-diff">${sizes}<pre class="diff-body">${rows}</pre></div>`;
}

/** The change summary with one "Show diff" button per file change. */
export function changeSummaryMarkup(items: SummaryItem[]): string {
  if (items.length === 0) return `<p class="review-empty">No workspace changes.</p>`;
  const order: ChangeKind[] = ["Added", "Modified", "Renamed", "Moved", "Deleted"];
  const groups = order
    .map((kind) => {
      const group = items.filter((item) => item.kind === kind);
      if (group.length === 0) return "";
      const rows = group
        .map((item) => {
          const from = item.oldPath ? `${escapeHtml(item.oldPath)} → ` : "";
          const button = item.detail === "folder"
            ? ""
            : `<button class="link-button review-diff-toggle" type="button" data-diff-path="${escapeHtml(item.path)}">Show diff</button>`;
          return `<li><span class="review-path">${from}${escapeHtml(item.path)}</span> <span class="review-detail-text">${escapeHtml(item.detail)}</span> ${button}<div class="review-diff-slot"></div></li>`;
        })
        .join("");
      return `<div class="review-group"><h5>${kind} (${group.length})</h5><ul>${rows}</ul></div>`;
    })
    .join("");
  return `<div class="review-summary">${groups}</div>`;
}

/** The pre-merge check as shown above the Merge button. */
export function preflightMarkup(preflight: MergePreflight): string {
  if (preflight.status === "conflicts") {
    const rows = preflight.conflicts
      .map((conflict) => {
        const path = safePath(conflict.path) || safePath(conflict.old_path);
        if (!path) return "";
        return `<li><strong>${escapeHtml(path)}</strong><br>Expected: ${escapeHtml(conflict.expected)}<br>Current: ${escapeHtml(conflict.current)}</li>`;
      })
      .join("");
    return `<div class="workspace-conflict" role="alert"><p><strong>CONFLICT — Merge is blocked.</strong></p><p>ARXSHIP Drive changed after the agent's base revision. Neither version is chosen for you; nothing was changed.</p><ul>${rows}</ul><p>Discard the workspace changes and ask again for a fresh proposal.</p></div>`;
  }
  if (preflight.status === "ready") {
    return `<p class="review-ready">Ready to merge: no conflicts with ARXSHIP Drive.</p>`;
  }
  if (preflight.status === "recovery_required") {
    return `<p class="review-ready">An earlier merge was interrupted. Reopen ARXSHIP to finish recovering it before merging.</p>`;
  }
  return "";
}

/** What exactly will enter Primary, for the Merge confirmation dialog. */
export function mergeConfirmation(preflight: MergePreflight): string {
  const items = changeSummary(preflight.changes);
  const lines = items.slice(0, 12).map((item) => {
    if (item.kind === "Renamed" || item.kind === "Moved") return `${item.kind}: ${item.oldPath} → ${item.path}`;
    return `${item.kind}: ${item.path}`;
  });
  if (items.length > 12) lines.push(`…and ${items.length - 12} more`);
  return [
    "These workspace changes will be applied to ARXSHIP Drive:",
    ...lines,
    "Deleted items go to Trash. Changed files keep their earlier versions in Version History. Nothing else in the Drive is changed.",
  ].join("\n");
}

export type TimelineEvent = { label: string; detail: string; at: number };

function actionPhrase(entry: TimelineEntry): string {
  const path = safePath(entry.relative_path);
  const name = path.split("/").pop() || path;
  if (entry.action_type === "rename") return `Rename ${name} → ${safePath(entry.new_name)}`;
  if (entry.action_type === "move") return `Move ${name} → ${safePath(entry.destination) || "Drive"}`;
  if (entry.action_type === "delete") return `Delete ${name}`;
  if (entry.action_type === "write") return `Change ${name}`;
  if (entry.action_type === "create_file" || entry.action_type === "create_folder") return `Create ${path}`;
  return `${entry.action_type} ${name}`;
}

/**
 * Chronological events from the existing action records and workspace
 * state. Nothing is recorded for the UI; times come from the records, and
 * events without a recorded time (Merge) are listed last without one.
 */
export function workspaceTimeline(
  entries: TimelineEntry[],
  workspace: { workspaceStatus: string; reviewState: string; mergeState: string },
): TimelineEvent[] {
  const events: TimelineEvent[] = [];
  for (const entry of entries) {
    if (!safePath(entry.relative_path)) continue;
    const what = actionPhrase(entry);
    events.push({ label: "Task proposed", detail: what, at: entry.created_unix });
    const done = entry.completed_unix || entry.created_unix;
    if (entry.phase === "executed" || entry.phase === "merged" || entry.phase === "recovered") {
      events.push({ label: "Accepted into workspace", detail: what, at: done });
    } else if (entry.phase === "rejected") {
      events.push({ label: "Rejected", detail: `${what} — ARXSHIP Drive unchanged`, at: done });
    } else if (entry.phase === "conflict") {
      events.push({ label: "Conflict detected", detail: `${what} — not applied`, at: done });
    } else if (entry.phase === "refused" || entry.phase === "failed") {
      events.push({ label: "Refused", detail: `${what} — not applied`, at: done });
    }
  }
  events.sort((left, right) => left.at - right.at);
  if (workspace.reviewState === "pending") events.push({ label: "Workspace changed", detail: "Waiting for review and merge", at: 0 });
  if (workspace.workspaceStatus === "accepted" || workspace.mergeState === "completed") {
    events.push({ label: "Merged into Primary", detail: "ARXSHIP Drive updated", at: 0 });
  }
  if (workspace.workspaceStatus === "rejected") events.push({ label: "Workspace discarded", detail: "ARXSHIP Drive unchanged", at: 0 });
  if (workspace.workspaceStatus === "closed") events.push({ label: "Workspace closed", detail: "", at: 0 });
  return events;
}

export function timelineMarkup(events: TimelineEvent[]): string {
  if (events.length === 0) return "";
  const rows = events
    .slice(-12)
    .map((event) => {
      const time = event.at
        ? new Date(event.at * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })
        : "";
      return `<li><span class="timeline-time">${escapeHtml(time)}</span> <strong>${escapeHtml(event.label)}</strong>${event.detail ? ` · ${escapeHtml(event.detail)}` : ""}</li>`;
    })
    .join("");
  return `<div class="workspace-timeline"><h5>Activity</h5><ol>${rows}</ol></div>`;
}

export function statusBadgeMarkup(status: WorkspaceStatus, explanation: string): string {
  const tone = status.toLowerCase().replace(/\s+/g, "-");
  return `<p class="workspace-status workspace-status-${tone}"><strong>${escapeHtml(status)}</strong></p><p class="workspace-status-note">${escapeHtml(explanation)}</p>`;
}

/**
 * Whether Primary moved since a proposal was made, from `file_version_status`.
 * `expected` is the proposal's version id ("" when the file had no history,
 * in which case the content fingerprint taken at proposal time is used).
 */
export function primarySinceProposal(
  expected: string,
  baseSha: string,
  status: { state: string; latest_id: string; current_sha256: string } | null,
): "unchanged" | "changed" | "unknown" {
  if (!status) return "unknown";
  if (expected) {
    return status.latest_id === expected && status.state === "current" ? "unchanged" : "changed";
  }
  if (!baseSha) return "unknown";
  return status.current_sha256 === baseSha ? "unchanged" : "changed";
}
