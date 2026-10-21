import {
  changeSummary,
  changeSummaryMarkup,
  diffMarkup,
  lineDiff,
  MAX_DIFF_LINES,
  mergeConfirmation,
  preflightMarkup,
  primarySinceProposal,
  safePath,
  statusBadgeMarkup,
  timelineMarkup,
  workspaceStatus,
  workspaceTimeline,
  type ChangeDiff,
  type MergePreflight,
  type WorkspaceChangeRef,
} from "./workspaceReview.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

const HASH_A = "a".repeat(64);
const HASH_B = "b".repeat(64);

function change(overrides: Partial<WorkspaceChangeRef>): WorkspaceChangeRef {
  return {
    change_type: "modified",
    path: "Projects/plan.md",
    old_path: "",
    kind: "file",
    old_kind: "file",
    size_bytes: 20,
    old_size_bytes: 10,
    content_hash: HASH_B,
    old_content_hash: HASH_A,
    ...overrides,
  };
}

test("status maps the existing lifecycle without inventing states", () => {
  const base = { workspaceStatus: "active", reviewState: "none", mergeState: "none", pendingProposal: false };
  assert(workspaceStatus(base).status === "ACTIVE", "active");
  assert(workspaceStatus({ ...base, pendingProposal: true }).status === "CHANGES PENDING", "proposal pending");
  assert(workspaceStatus({ ...base, reviewState: "pending" }).status === "CHANGES PENDING", "changes, no preflight yet");
  assert(workspaceStatus({ ...base, reviewState: "pending", preflightStatus: "ready" }).status === "READY TO MERGE", "ready");
  assert(workspaceStatus({ ...base, reviewState: "pending", preflightStatus: "conflicts" }).status === "CONFLICT", "conflict");
  assert(workspaceStatus({ ...base, reviewState: "pending", knownConflict: true }).status === "CONFLICT", "known conflict");
  assert(workspaceStatus({ ...base, workspaceStatus: "accepted", mergeState: "completed" }).status === "MERGED", "merged");
  assert(workspaceStatus({ ...base, workspaceStatus: "rejected" }).status === "REJECTED", "rejected");
  assert(workspaceStatus({ ...base, workspaceStatus: "closed" }).status === "CLOSED", "closed");
  // A conflict never reads as ready.
  const conflict = workspaceStatus({ ...base, reviewState: "pending", preflightStatus: "conflicts", pendingProposal: true });
  assert(conflict.status === "CONFLICT" && conflict.explanation.includes("blocked"), "conflict wins and says blocked");
});

test("change summary shows only real changes, and tells moves from renames", () => {
  const items = changeSummary([
    change({ change_type: "added", path: "Projects/new.md", old_content_hash: "", old_size_bytes: 0 }),
    change({}),
    change({ change_type: "renamed", path: "Projects/plan-v2.md", old_path: "Projects/plan.md", content_hash: HASH_A }),
    change({ change_type: "renamed", path: "Archive/plan.md", old_path: "Projects/plan.md", content_hash: HASH_A }),
    change({ change_type: "deleted", path: "Projects/old.md", content_hash: "", size_bytes: 0 }),
    change({ change_type: "unknown_kind" }),
    change({ path: "/Users/someone/x.txt" }),
    change({ path: `Projects/${String.fromCodePoint(0x202e)}evil.txt` }),
  ]);
  assert(items.map((item) => item.kind).join() === "Added,Modified,Renamed,Moved,Deleted", items.map((i) => i.kind).join());
  assert(items[1].detail === "10 B → 20 B", items[1].detail);
  assert(items[2].oldPath === "Projects/plan.md" && items[2].detail === "same content", "rename detail");
  const markup = changeSummaryMarkup(items);
  for (const heading of ["Added (1)", "Modified (1)", "Renamed (1)", "Moved (1)", "Deleted (1)"]) {
    assert(markup.includes(heading), heading);
  }
  assert(!markup.includes("/Users/someone") && !markup.includes("evil"), "host paths and hidden characters are never shown");
  assert(changeSummaryMarkup([]).includes("No workspace changes"), "empty");
});

test("safe paths drop host, traversal, and URL forms", () => {
  for (const bad of ["/etc/passwd", "~/x", "C:\\x", "\\\\srv\\share", "a/../b", "file:///x", ""]) {
    assert(safePath(bad) === "", `refused: ${bad}`);
  }
  assert(safePath("Projects/plan.md") === "Projects/plan.md", "logical path kept");
});

test("line diff is correct and bounded", () => {
  const { lines, truncated } = lineDiff("one\ntwo\nthree", "one\n2\nthree\nfour");
  assert(!truncated, "small");
  const rendered = lines.map((line) => `${line.op}:${line.text}`).join("|");
  assert(rendered === "same:one|del:two|add:2|same:three|add:four", rendered);
  const big = Array.from({ length: MAX_DIFF_LINES + 1 }, (_, i) => `line ${i}`).join("\n");
  assert(lineDiff(big, "x").truncated, "too many lines is a summary, not a diff");
});

function diff(overrides: Partial<ChangeDiff>): ChangeDiff {
  return {
    path: "Projects/plan.md",
    old_path: "",
    change_type: "modified",
    mode: "text",
    base_size: 10,
    workspace_size: 12,
    base_hash: HASH_A,
    workspace_hash: HASH_B,
    base_text: "a\nb",
    workspace_text: "a\nc",
    ...overrides,
  };
}

test("diff markup never pretends: text, binary, large, unavailable, same content", () => {
  const text = diffMarkup(diff({ base_text: "safe\n<script>x</script>", workspace_text: "safe\nnew" }));
  assert(text.includes("diff-del") && text.includes("diff-add"), "text diff");
  assert(!text.includes("<script>") && text.includes("&lt;script&gt;"), "escaped");
  assert(text.includes("sha:aaaaaaaaaaaa") && text.includes("sha:bbbbbbbbbbbb"), "hashes shown");
  const binary = diffMarkup(diff({ mode: "binary", base_text: null, workspace_text: null }));
  assert(binary.includes("Binary file") && !binary.includes("diff-line"), "binary is metadata only");
  const large = diffMarkup(diff({ mode: "too_large", base_text: null, workspace_text: null }));
  assert(large.includes("Large file") && !large.includes("diff-line"), "large is metadata only");
  const missing = diffMarkup(diff({ mode: "unavailable", base_text: null, workspace_text: null }));
  assert(missing.includes("not available") && !missing.includes("diff-line"), "no base, no diff");
  const forged = diffMarkup(diff({ mode: "text", base_text: null }));
  assert(forged.includes("not available"), "missing text is never treated as empty");
  const moved = diffMarkup(diff({ mode: "same_content", change_type: "renamed" }));
  assert(moved.includes("unchanged"), "rename keeps content");
});

const ready: MergePreflight = {
  workspace_id: "ws_0123456789abcdef",
  workspace_status: "review",
  status: "ready",
  changes: [
    change({ change_type: "renamed", path: "Projects/brief-final.txt", old_path: "Projects/brief.txt", content_hash: HASH_A }),
    change({ change_type: "deleted", path: "Projects/old.md" }),
  ],
  conflicts: [],
};

test("merge confirmation says exactly what enters Primary", () => {
  const text = mergeConfirmation(ready);
  assert(text.includes("Renamed: Projects/brief.txt → Projects/brief-final.txt"), text);
  assert(text.includes("Deleted: Projects/old.md"), text);
  assert(text.includes("Trash") && text.includes("Nothing else"), "consequences stated");
  assert(preflightMarkup(ready).includes("Ready to merge"), "ready note");
});

test("a conflict shows expected and current and blocks Merge", () => {
  const conflicted: MergePreflight = {
    ...ready,
    status: "conflicts",
    conflicts: [
      { path: "Projects/plan.md", old_path: "", conflict_type: "modified_in_both", expected: "v3", current: "v4" },
      { path: "/Users/x/evil", old_path: "", conflict_type: "x", expected: "v1", current: "v2" },
    ],
  };
  const markup = preflightMarkup(conflicted);
  assert(markup.includes("CONFLICT") && markup.includes("blocked"), "blocked");
  assert(markup.includes("Expected: v3") && markup.includes("Current: v4"), "revisions");
  assert(!markup.includes("/Users/x"), "host path dropped");
  assert(markup.includes("Neither version is chosen"), "no silent choice");
});

test("timeline uses recorded times and never invents a merge time", () => {
  const entries = [
    { action_type: "rename", relative_path: "Projects/brief.txt", new_name: "brief-final.txt", destination: "", status: "completed", phase: "executed", created_unix: 100, completed_unix: 110, expected_version: "", result_version: "" },
    { action_type: "delete", relative_path: "Projects/plan.md", new_name: "", destination: "", status: "rejected", phase: "rejected", created_unix: 120, completed_unix: 125, expected_version: "", result_version: "" },
    { action_type: "delete", relative_path: "/etc/passwd", new_name: "", destination: "", status: "proposed", phase: "pending", created_unix: 130, completed_unix: 0, expected_version: "", result_version: "" },
  ];
  const events = workspaceTimeline(entries, { workspaceStatus: "accepted", reviewState: "completed", mergeState: "completed" });
  const labels = events.map((event) => event.label);
  assert(labels.join("|") === "Task proposed|Accepted into workspace|Task proposed|Rejected|Merged into Primary", labels.join("|"));
  assert(events[events.length - 1].at === 0, "merge has no invented time");
  const markup = timelineMarkup(events);
  assert(markup.includes("Rename brief.txt → brief-final.txt") && !markup.includes("/etc/passwd"), "safe");
  const conflict = workspaceTimeline([{ ...entries[0], phase: "conflict", status: "conflict" }], { workspaceStatus: "active", reviewState: "none", mergeState: "none" });
  assert(conflict.some((event) => event.label === "Conflict detected"), "conflict event");
});

test("status badge and Primary-since-proposal", () => {
  assert(statusBadgeMarkup("READY TO MERGE", "x").includes("workspace-status-ready-to-merge"), "badge class");
  assert(primarySinceProposal("v3", "", { state: "current", latest_id: "v3", current_sha256: HASH_A }) === "unchanged", "same version");
  assert(primarySinceProposal("v3", "", { state: "current", latest_id: "v4", current_sha256: HASH_A }) === "changed", "newer version");
  assert(primarySinceProposal("v3", "", { state: "modified_outside", latest_id: "v3", current_sha256: HASH_B }) === "changed", "edited outside");
  assert(primarySinceProposal("", HASH_A, { state: "unrecorded", latest_id: "", current_sha256: HASH_A }) === "unchanged", "no history, same bytes");
  assert(primarySinceProposal("", HASH_A, { state: "unrecorded", latest_id: "", current_sha256: HASH_B }) === "changed", "no history, edited");
  assert(primarySinceProposal("", "", null) === "unknown", "unknown");
});

// Node built-in without @types/node: only readFileSync is used.
const { readFileSync } = (
  globalThis as unknown as {
    process: { getBuiltinModule(id: "node:fs"): { readFileSync(path: URL, encoding: "utf8"): string } };
  }
).process.getBuiltinModule("node:fs");

test("Merge in the app runs the preflight first and stops on a conflict", () => {
  const source = readFileSync(new URL("./main.ts", import.meta.url), "utf8");
  const merge = source.slice(source.indexOf("async function mergeAgentWorkspace"), source.indexOf("// Discard is the existing workspace reject"));
  const preflightAt = merge.indexOf('"workspace_merge_preflight"');
  const mergeAt = merge.indexOf('"merge_workspace"');
  assert(preflightAt > 0 && mergeAt > preflightAt, "preflight before merge");
  const conflictBranch = merge.slice(merge.indexOf('preflight.status === "conflicts"'), merge.indexOf('preflight.status !== "ready"'));
  assert(conflictBranch.includes("return;") && !conflictBranch.includes('"merge_workspace"'), "a conflict never calls merge");
  assert(merge.includes("mergeConfirmation(preflight)") && merge.includes("safeDefault: true"), "explicit confirmation");
  const activity = source.slice(source.indexOf("function appendWorkspaceActivity"), source.indexOf("function appendPendingAction"));
  assert(/preflight\?\.status === "conflicts"\) \{[^}]*merge\.disabled = true/.test(activity), "button disabled on conflict");
  // Rendering is idempotent: an existing block is replaced, and buttons are
  // bound inside the new block (never a stale copy with the same id).
  assert(activity.includes('querySelectorAll(".workspace-block").forEach((old) => old.remove())'), "old block removed");
  assert(activity.includes('block.querySelector("#inspector-workspace-merge")') && activity.includes('block.querySelector("#inspector-workspace-discard")'), "bound in the new block");
  for (const command of ["workspace_merge_preflight", "workspace_change_diff"]) {
    assert(!/localStorage|sessionStorage/.test(activity), "no storage");
    assert(source.includes(`"${command}"`), command);
  }
});

console.log(`\n${passed} workspace review tests passed`);
