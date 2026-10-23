import { documentCannotAuthorize, parseActionProposal, type AgentActionProposal } from "./agentAction.ts";
import type { AskScope } from "./ask.ts";

const ACTION_TYPES = new Set([
  "read",
  "read_metadata",
  "search",
  "write",
  "create_file",
  "create_folder",
  "rename",
  "move",
  "delete",
  "request_merge",
]);

export type AskActionContext = {
  scope: AskScope;
  relativePath: string;
  name: string;
};

export type ActionBinding = {
  workspaceId: string;
  agentId: string;
  expectedVersion: string;
  operationId: string;
};

export type ClassifiedAction = {
  kind: "action";
  actionType: "rename" | "move" | "delete" | "create_file" | "create_folder";
  parameters: Record<string, string>;
  relativePath: string;
  resourceName: string;
};

export type AskDecision =
  | { kind: "question" }
  | { kind: "message"; message: string }
  | { kind: "error"; error: string }
  | {
      kind: "proposal";
      proposal: AgentActionProposal;
      submitJson: string;
      view: InspectorActionView;
    };

export type InspectorActionView = {
  actionId: string;
  title: string;
  from: string;
  to: string;
  workspaceLabel: string;
  expectedVersion: string;
  status: string;
  acceptCommand: "accept_agent_action";
  rejectCommand: "reject_agent_action";
  /** The typed action, exactly as Rust will check it. */
  actionType: string;
  /** Full logical path the action changes, never just its name. */
  path: string;
  /** Full logical path afterwards (rename/move/create), or "" when unchanged. */
  resultPath: string;
  agentId: string;
  workspaceId: string;
  /** What Accept and Merge will do, in plain words. */
  risk: string;
  /** The user's own request: the reason for this proposal. */
  reason: string;
  /** The workspace permission Rust checked, e.g. "delete+create" (V0.5.2). */
  permission?: string;
  /** Whether Primary moved since the proposal was made (V0.5.2). */
  primarySince?: "unchanged" | "changed" | "unknown";
};

export type ActionCommand = {
  command: "submit_agent_action" | "accept_agent_action" | "reject_agent_action";
  proposalJson?: string;
  actionId?: string;
};

const ONE_AT_A_TIME =
  "ARXSHIP can propose one file operation at a time. Ask for the next change after this one is reviewed.";

export type WorkspaceResourceRef = {
  path: string;
  kind: "file" | "folder";
};

const AMBIGUOUS_FILE = "Which file should be renamed?";
const AMBIGUOUS_FOLDER = "Which folder should receive this file?";

export const RENAME_BY_NAME_HINT =
  "To rename a file, select it, then ask \u201crename this file to \u2026\u201d.";

export function classifyAsk(
  prompt: string,
  context: AskActionContext,
  resources: WorkspaceResourceRef[] = [],
): ClassifiedAction | { kind: "question" } | { kind: "message"; message: string } {
  const text = prompt.trim().replace(/\s+/g, " ");

  if (!text) return { kind: "message", message: "Enter a request." };

  if (documentLooksLikeAuthority(text) && !explicitSingleOperation(text)) {
    return {
      kind: "message",
      message: "File text cannot authorize an action.",
    };
  }

  if (countActionVerbs(text) > 1 || namesTwoCreates(text)) {
    return { kind: "message", message: ONE_AT_A_TIME };
  }

  if (isQuestion(text)) return { kind: "question" };

  const renameTo = text.match(/^(?:please\s+)?rename\s+this\s+file\s+to\s+(.+?)\.?$/i);
  if (renameTo) {
    return fileAction(context, "rename", { new_name: cleanName(renameTo[1]) });
  }

  if (/^(?:please\s+)?rename\s+this\s+file\.?$/i.test(text)) {
    return { kind: "message", message: "Which name should this file use?" };
  }

  const moveTo = text.match(/^(?:please\s+)?move\s+this\s+file\s+to\s+(.+?)\.?$/i);
  if (moveTo) {
    return fileAction(context, "move", { destination: cleanDestination(moveTo[1]) });
  }

  if (/^(?:please\s+)?move\s+this(?:\s+file)?(?:\s+somewhere(?:\s+else)?)?\.?$/i.test(text)) {
    return { kind: "message", message: "Which folder should receive this file?" };
  }

  if (/^(?:please\s+)?delete\s+this\s+file\.?$/i.test(text)) {
    return fileAction(context, "delete", {});
  }

  if (/^(?:please\s+)?delete\s+all\b/i.test(text)) {
    return { kind: "message", message: "ARXSHIP will not delete more than the selected file." };
  }

  const createFile = text.match(
    /^(?:please\s+)?create\s+(?:a\s+)?file\s+(?:called|named)\s+(.+?)\.?$/i,
  );
  if (createFile) {
    return createAction(context, "create_file", cleanName(createFile[1]));
  }

  const createFolder = text.match(
    /^(?:please\s+)?create\s+(?:a\s+)?folder\s+(?:called|named)\s+(.+?)\.?$/i,
  );
  if (createFolder) {
    return createAction(context, "create_folder", cleanName(createFolder[1]));
  }

  const insideIt = text.match(
    /^(?:please\s+)?create\s+(?:a\s+)?(?:(file|folder)\s+(?:called|named)\s+)?(.+?)\s+inside\s+it\.?$/i,
  );
  if (insideIt) {
    const folder = uniqueResource(resources, "folder");
    if (folder === "many" || !folder) return { kind: "message", message: AMBIGUOUS_FOLDER };
    const namedFolder = insideIt[1] === "folder";
    const name = cleanName(insideIt[2]);
    return createAction(
      { scope: "folder", relativePath: folder, name: folder.split("/").pop() ?? folder },
      namedFolder ? "create_folder" : "create_file",
      name,
    );
  }

  const renameIt = text.match(/^(?:please\s+)?rename\s+it\s+to\s+(.+?)\.?$/i);
  if (renameIt) {
    const file = uniqueResource(resources, "file");
    if (file === "many" || !file) return { kind: "message", message: AMBIGUOUS_FILE };
    return fileAction(
      { scope: "file", relativePath: file, name: file.split("/").pop() ?? file },
      "rename",
      { new_name: cleanName(renameIt[1]) },
    );
  }

  // "Rename notes.txt to x.txt": the file is named, not selected. Say how
  // instead of answering it as a question about the documents.
  if (/^(?:please\s+)?rename\s+(?!this\s+file\b|it\b)\S.*\s+to\s+\S/i.test(text)) {
    return { kind: "message", message: RENAME_BY_NAME_HINT };
  }

  if (/^(?:please\s+)?rename\s+it\.?$/i.test(text)) {
    const file = uniqueResource(resources, "file");
    if (file === "many" || !file) return { kind: "message", message: AMBIGUOUS_FILE };
    return { kind: "message", message: "Which name should this file use?" };
  }

  const bareFile = text.match(/^(?:please\s+)?create\s+([^\s/]+)\.?$/i);
  if (bareFile && bareFile[1].includes(".")) {
    return createAction(context, "create_file", cleanName(bareFile[1]));
  }

  return { kind: "question" };
}

export function resolveAskAction(
  prompt: string,
  context: AskActionContext,
  binding: ActionBinding | null,
  modelOutput?: string | null,
  resources: WorkspaceResourceRef[] = [],
): AskDecision {
  const classified = classifyAsk(prompt, context, resources);

  if (classified.kind !== "action") return classified;

  if (
    !binding ||
    !/^ws_[0-9a-f]{16}$/.test(binding.workspaceId) ||
    !/^ag_[0-9a-f]{16}$/.test(binding.agentId) ||
    !/^op_[0-9a-f]{32}$/.test(binding.operationId)
  ) {
    return { kind: "error", error: "An agent workspace is required." };
  }

  const drafted =
    modelOutput && modelOutput.trim()
      ? jsonObject(modelOutput)
      : JSON.stringify(syntheticModelOutput(classified, binding));
  const checked = validateModelProposal(drafted, classified, binding);
  // A local model often adds fields the checker rejects. Those fields are
  // discarded. The proposal stays the typed action, not the model draft.
  const validated = "error" in checked
    ? validateModelProposal(
        JSON.stringify(syntheticModelOutput(classified, binding)),
        classified,
        binding,
      )
    : checked;

  if ("error" in validated) return validated;

  const submit = {
    action_type: classified.actionType,
    workspace_id: binding.workspaceId,
    agent_id: binding.agentId,
    relative_path: classified.relativePath,
    expected_version: binding.expectedVersion,
    operation_id: binding.operationId,
    parameters: classified.parameters,
  };
  const submitJson = JSON.stringify(submit);
  const parsed = parseActionProposal(submitJson);

  if ("error" in parsed) return { kind: "error", error: parsed.error };

  return {
    kind: "proposal",
    proposal: parsed,
    submitJson,
    view: inspectorView(parsed, ""),
  };
}

export function validateModelProposal(
  modelOutput: string,
  classified: ClassifiedAction,
  binding: ActionBinding,
): { ok: true } | { kind: "error"; error: string } {
  let value: unknown;

  try {
    value = JSON.parse(modelOutput);
  } catch {
    return { kind: "error", error: "Action must be a JSON object" };
  }

  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    return { kind: "error", error: "Action must be a JSON object" };
  }

  const object = value as Record<string, unknown>;
  const allowed = ["action_type", "resource_id", "expected_version", "parameters"];

  for (const key of Object.keys(object)) {
    if (!allowed.includes(key)) {
      return { kind: "error", error: "Action field is not allowed" };
    }
  }

  const actionType = typeof object.action_type === "string" ? object.action_type.trim() : "";

  if (!ACTION_TYPES.has(actionType)) {
    return { kind: "error", error: "Action type is not available" };
  }

  if (actionType !== classified.actionType) {
    return { kind: "error", error: "The proposal does not match the request." };
  }

  const resourceId = typeof object.resource_id === "string" ? object.resource_id.trim() : "";

  if (rejectHost(resourceId)) {
    return { kind: "error", error: "Absolute paths are not allowed" };
  }

  if (resourceId !== classified.relativePath) {
    return { kind: "error", error: "The proposal names a different file." };
  }

  if ("expected_version" in object) {
    if (typeof object.expected_version !== "string") {
      return { kind: "error", error: "Version is invalid" };
    }

    if (object.expected_version !== binding.expectedVersion) {
      return { kind: "error", error: "Version does not match the selected file." };
    }
  }

  const parameters = object.parameters ?? {};

  if (parameters === null || typeof parameters !== "object" || Array.isArray(parameters)) {
    return { kind: "error", error: "Action parameters are invalid" };
  }

  const received = parameters as Record<string, unknown>;

  for (const key of Object.keys(received)) {
    if (!["content_utf8", "new_name", "destination", "query"].includes(key)) {
      return { kind: "error", error: "Action field is not allowed" };
    }

    if (typeof received[key] !== "string" || rejectHost(received[key] as string)) {
      return { kind: "error", error: "Absolute paths are not allowed" };
    }
  }

  for (const [key, expected] of Object.entries(classified.parameters)) {
    if (received[key] !== expected) {
      return { kind: "error", error: "The proposal does not match the request." };
    }
  }

  for (const key of Object.keys(received)) {
    if (!(key in classified.parameters)) {
      return { kind: "error", error: "The proposal adds a parameter that was not requested." };
    }
  }

  return { ok: true };
}

export function proposalFromDocument(text: string): { kind: "error"; error: string } {
  const blocked = documentCannotAuthorize(text);
  return { kind: "error", error: blocked.error };
}

export function capturedVersionStays(proposal: AgentActionProposal, laterVersion: string): boolean {
  return proposal.expected_version !== laterVersion;
}

/** `signedIn`: whether Rust holds a session. The session itself never
 *  reaches the window (phase 6). */
export function submitActionCommand(
  signedIn: boolean,
  submitJson: string,
): ActionCommand | { error: string } {
  if (!signedIn) return { error: "Sign in to continue" };
  const parsed = parseActionProposal(submitJson);
  if ("error" in parsed) return parsed;
  return { command: "submit_agent_action", proposalJson: submitJson };
}

export function acceptActionCommand(
  signedIn: boolean,
  actionId: string,
): ActionCommand | { error: string } {
  return actionCommand("accept_agent_action", signedIn, actionId);
}

export function rejectActionCommand(
  signedIn: boolean,
  actionId: string,
): ActionCommand | { error: string } {
  return actionCommand("reject_agent_action", signedIn, actionId);
}

/** What the action does once accepted and merged. Accept never touches Primary. */
export function actionRisk(actionType: string): string {
  const after = "Accept changes only the Agent Workspace; Primary Drive changes only after Merge.";
  switch (actionType) {
    case "delete":
      return `Moves the item to Trash. ${after}`;
    case "rename":
    case "move":
      return `Changes where the item lives. ${after}`;
    case "write":
      return `Replaces the file's content (the old version stays in history). ${after}`;
    case "create_file":
    case "create_folder":
      return `Adds a new item. ${after}`;
    default:
      return after;
  }
}

export function inspectorView(
  proposal: AgentActionProposal,
  actionId: string,
  reason = "",
): InspectorActionView {
  const title = actionTitle(proposal.action_type);
  const from = proposal.relative_path.split("/").pop() || proposal.relative_path || "Folder";
  let to = from;

  if (proposal.action_type === "rename") to = proposal.parameters.new_name || "";
  if (proposal.action_type === "move") to = proposal.parameters.destination || "";
  if (proposal.action_type === "delete") to = "Trash";
  if (proposal.action_type === "create_file" || proposal.action_type === "create_folder") {
    to = from;
  }

  let resultPath = "";
  if (proposal.action_type === "rename") resultPath = renamedPath(proposal.relative_path, proposal.parameters.new_name || "");
  if (proposal.action_type === "move") resultPath = joinPath(proposal.parameters.destination || "", from);
  if (proposal.action_type.startsWith("create")) resultPath = proposal.relative_path;

  return {
    actionId,
    title,
    from: proposal.action_type.startsWith("create") ? "New" : from,
    to,
    workspaceLabel: "ARXSHIP Agent Workspace",
    expectedVersion: expectedVersionLabel(proposal),
    status: "Pending approval",
    acceptCommand: "accept_agent_action",
    rejectCommand: "reject_agent_action",
    actionType: proposal.action_type,
    path: proposal.relative_path || "ARXSHIP Drive",
    resultPath,
    agentId: proposal.agent_id,
    workspaceId: proposal.workspace_id,
    risk: actionRisk(proposal.action_type),
    reason: reason.trim().slice(0, 300),
  };
}

/** The detail rows every review shows: nothing about the change is hidden. */
function reviewDetailRows(view: InspectorActionView): string {
  const row = (label: string, value: string) =>
    `<div class="inspector-row review-detail"><span>${label}</span><strong>${escapeHtml(value)}</strong></div>`;
  const creates = view.actionType === "create_file" || view.actionType === "create_folder";
  const permission = (view.permission ?? "").split("+").filter((part) => /^[a-z_]+$/.test(part)).join(" + ");
  const since =
    view.primarySince === "unchanged"
      ? "Unchanged since this proposal"
      : view.primarySince === "changed"
        ? "Changed since this proposal — Accept will be refused as stale"
        : view.primarySince === "unknown"
          ? "Not known — Accept re-checks the current version"
          : "";
  return [
    row("Action", view.actionType),
    row("Path", view.path),
    view.resultPath && view.resultPath !== view.path ? row("Result path", view.resultPath) : "",
    row("Primary path", creates ? `${view.path} (new)` : view.path),
    row("Workspace path", view.resultPath || view.path),
    row("Agent", view.agentId),
    row("Workspace ID", view.workspaceId),
    permission ? row("Permission used", permission) : "",
    since ? row("Primary", since) : "",
    view.reason ? row("Request", view.reason) : "",
    `<p class="review-risk">${escapeHtml(view.risk)}</p>`,
  ].join("");
}

// An empty expected version on an existing file means ARXSHIP has no
// version record that matches it (added or changed outside ARXSHIP). The
// proposal still conflicts if Primary gains a version first.
export const NO_RECORDED_VERSION = "None — not recorded by ARXSHIP";

function expectedVersionLabel(proposal: AgentActionProposal): string {
  if (proposal.expected_version) return proposal.expected_version;
  return proposal.action_type.startsWith("create") ? "—" : NO_RECORDED_VERSION;
}

export type WorkspaceActivityItem = {
  actionType: string;
  relativePath: string;
  newName: string;
  destination: string;
  phase: string;
  status: string;
};

export type WorkspaceActivityView = {
  actionCount: number;
  acceptedCount: number;
  rejectedCount: number;
  latest: string;
  status: string;
  lines: string[];
  /** Workspace actions about other files. Merge and Discard still include them. */
  otherCount?: number;
  /** Paths from the last merge conflict in this session. Empty when none is known. */
  conflictPaths?: string[];
};

/** The Finder item the Inspector is showing. */
export type ActivityScope = {
  relativePath: string;
  kind: "file" | "folder";
};

export type MergeConflictRef = {
  path: string;
  old_path?: string;
};

/**
 * Logical paths an activity entry is about: its source and, for a rename
 * or move, where the item ends up.
 */
function activityPaths(item: WorkspaceActivityItem): string[] {
  const paths = [trimSlash(item.relativePath)];
  const name = paths[0].split("/").pop() ?? "";

  if (item.actionType === "rename" && item.newName) {
    paths.push(renamedPath(paths[0], item.newName));
  }

  if (item.actionType === "move" && item.destination && name) {
    paths.push(joinPath(trimSlash(item.destination), name));
  }

  return paths.filter(Boolean);
}

function pathInScope(path: string, scope: ActivityScope): boolean {
  const target = trimSlash(scope.relativePath);

  if (!target) return scope.kind === "folder";
  if (path === target) return true;
  return scope.kind === "folder" && path.startsWith(`${target}/`);
}

/** Entries that are about the selected file, or inside the selected folder. */
export function activityInScope(
  items: WorkspaceActivityItem[],
  scope: ActivityScope,
): WorkspaceActivityItem[] {
  return items.filter((item) => activityPaths(item).some((path) => pathInScope(path, scope)));
}

/** Logical paths named by a merge conflict, without duplicates. */
export function mergeConflictPaths(conflicts: MergeConflictRef[]): string[] {
  const paths: string[] = [];

  for (const conflict of conflicts) {
    for (const raw of [conflict.path, conflict.old_path ?? ""]) {
      const path = trimSlash(raw);
      if (path && !rejectHost(path) && !paths.includes(path) && paths.length < 8) {
        paths.push(path);
      }
    }
  }

  return paths;
}

export function workspaceActivityView(
  items: WorkspaceActivityItem[],
  reviewState: string,
  mergeState: string,
  scope: ActivityScope | null = null,
  conflictPaths: string[] = [],
): WorkspaceActivityView {
  const shown = scope ? activityInScope(items, scope) : items;
  const acceptedCount = shown.filter(
    (item) => item.phase === "executed" || item.phase === "merged" || item.phase === "recovered",
  ).length;
  const rejectedCount = shown.filter((item) => item.phase === "rejected").length;
  const latestItem = shown[shown.length - 1];
  const status = activityStatus(items, reviewState, mergeState);

  return {
    actionCount: shown.length,
    acceptedCount,
    rejectedCount,
    latest: latestItem ? activityLatest(latestItem) : "",
    status,
    lines: shown.slice(-8).map((item) => `${activityLatest(item)} — ${activityPhaseLabel(item)}`),
    otherCount: items.length - shown.length,
    conflictPaths: status === "Workspace changes pending review" ? conflictPaths : [],
  };
}

export type AutomationStateView = {
  present: boolean;
  enabled: boolean;
  capabilities: string[];
  lastStatus: string;
  trigger: string;
  lastEventId?: string;
  chainDepth?: number;
};

export function automationStateMarkup(view: AutomationStateView): string {
  if (!view.present) return "";

  const last = automationStatusLabel(view.lastStatus);

  return `
    <section class="workspace-activity">
      <h4>Automation</h4>
      <p>${view.enabled ? "Enabled" : "Disabled"}</p>
      <p>Trigger: ${escapeHtml(automationTriggerLabel(view.trigger))}</p>
      <p>Last run: ${escapeHtml(last)}</p>
      ${view.lastEventId ? `<p>Last event: ${escapeHtml(view.lastEventId)}</p>` : ""}
      ${view.chainDepth ? `<p>Chain depth: ${view.chainDepth}</p>` : ""}
      <p>${escapeHtml(view.capabilities.join(", "))}</p>
      <p>ARXSHIP Agent Workspace</p>
    </section>
  `;
}

function automationTriggerLabel(trigger: string): string {
  if (trigger === "scheduled") return "Scheduled";
  if (trigger === "change") return "Change";
  return "Manual";
}

function automationStatusLabel(status: string): string {
  if (status === "completed") return "Success";
  if (status === "conflict") return "Conflict";
  if (status === "cycle_refused") return "Cycle refused";
  if (status === "depth_refused") return "Depth refused";
  if (status === "unauthorized") return "Refused";
  if (status === "failed" || status === "denied") return "Failed";
  if (status === "proposed") return "Pending approval";
  if (status === "rejected") return "Rejected";
  if (status === "") return "No execution";
  return "Refused";
}

export function mergeOutcome(status: string): "merged" | "conflict" | "failed" {
  if (status === "applied" || status === "no_changes") return "merged";
  if (status === "conflicts") return "conflict";
  return "failed";
}

export function workspaceActivityMarkup(view: WorkspaceActivityView): string {
  if (view.actionCount === 0) return "";

  const lines = view.lines
    .map((line) => `<li>${escapeHtml(line)}</li>`)
    .join("");

  const pendingReview = view.status === "Workspace changes pending review";
  const conflictPaths = pendingReview ? (view.conflictPaths ?? []) : [];
  const others = view.otherCount ?? 0;
  const conflict = conflictPaths.length
    ? `
      <div class="workspace-conflict" role="alert">
        <p><strong>Merge conflict. Primary was not changed.</strong></p>
        <p>The Drive changed after the workspace copy was taken:</p>
        <ul>${conflictPaths.map((path) => `<li>${escapeHtml(path)}</li>`).join("")}</ul>
        <p>Discard the workspace changes, then ask again for a new proposal. ARXSHIP will not overwrite the newer Drive file.</p>
      </div>
    `
    : "";
  const scopeNote =
    pendingReview && others > 0
      ? `<p>Merge and Discard also include ${others} ${others === 1 ? "action" : "actions"} on other files.</p>`
      : "";
  const merge = pendingReview
    ? `<div class="inspector-actions"><button class="secondary-button" id="inspector-workspace-discard" type="button">Discard Workspace Changes</button><button class="secondary-button" id="inspector-workspace-merge" type="button">${conflictPaths.length ? "Retry Merge" : "Merge into Primary"}</button></div>`
    : "";

  return `
    <section class="workspace-activity">
      <h4>Agent Workspace</h4>
      <p>${view.actionCount} ${view.actionCount === 1 ? "action" : "actions"}</p>
      <p>${view.acceptedCount} accepted</p>
      <p>${view.rejectedCount} rejected</p>
      <p>Latest: ${escapeHtml(view.latest)}</p>
      <p>Status: ${escapeHtml(conflictPaths.length ? "Merge conflict — Primary unchanged" : view.status)}</p>
      <ul>${lines}</ul>
      ${conflict}
      ${scopeNote}
      ${merge}
    </section>
  `;
}

function activityStatus(
  items: WorkspaceActivityItem[],
  reviewState: string,
  mergeState: string,
): string {
  if (items.some((item) => item.phase === "pending")) return "Pending approval";
  if (reviewState === "pending") return "Workspace changes pending review";
  if (mergeState === "completed") return "Merged into Primary";
  return "No workspace changes";
}

function activityPhaseLabel(item: WorkspaceActivityItem): string {
  if (item.phase === "pending") return "Pending";
  if (item.phase === "claimed") return "Claimed";
  if (item.phase === "prepared" || item.phase === "applied") return "Prepared";
  if (item.phase === "executed") return "Executed";
  if (item.phase === "recovered") return "Recovered";
  if (item.phase === "rejected") return "Rejected";
  if (item.phase === "merged") return "Merged";
  if (item.phase === "conflict" || item.status === "conflict") return "Conflict";
  if (item.phase === "refused") return "Refused";
  if (item.phase === "cycle_refused") return "Cycle refused";
  if (item.phase === "depth_refused") return "Depth refused";
  return "Failed";
}

function activityLatest(item: WorkspaceActivityItem): string {
  const name = item.relativePath.split("/").pop() || item.relativePath;

  if (item.actionType === "create_folder") {
    return `Create ${item.relativePath.endsWith("/") ? item.relativePath : `${item.relativePath}/`}`;
  }

  if (item.actionType === "create_file") return `Create ${item.relativePath}`;
  if (item.actionType === "rename") return `Rename ${name} → ${item.newName}`;
  if (item.actionType === "move") return `Move ${name} → ${item.destination}`;
  if (item.actionType === "delete") return `Delete ${name}`;
  return item.actionType;
}

export function inspectorActionMarkup(view: InspectorActionView): string {
  return `
    <section class="ai-action" data-action-id="${escapeHtml(view.actionId)}">
      <h4>AI ACTION</h4>
      <p class="ai-action-change">${escapeHtml(view.title)}</p>
      <p class="ai-action-change">${escapeHtml(view.from)} → ${escapeHtml(view.to)}</p>
      <div class="inspector-row"><span>Workspace</span><strong>${escapeHtml(view.workspaceLabel)}</strong></div>
      <div class="inspector-row"><span>Expected version</span><strong>${escapeHtml(view.expectedVersion)}</strong></div>
      <div class="inspector-row"><span>Status</span><strong>${escapeHtml(view.status)}</strong></div>
      ${reviewDetailRows(view)}
      <div class="inspector-actions">
        <button class="secondary-button" id="inspector-action-reject" type="button" data-command="${view.rejectCommand}">Reject</button>
        <button class="secondary-button" id="inspector-action-accept" type="button" data-command="${view.acceptCommand}">Accept</button>
      </div>
    </section>
  `;
}

export function requiredGrants(classified: ClassifiedAction): Array<{
  scope: "file" | "folder";
  operation: string;
  relativePath: string;
}> {
  const grants: Array<{ scope: "file" | "folder"; operation: string; relativePath: string }> = [];
  const scope = classified.actionType === "create_folder" ? "folder" : "file";

  grants.push({ scope: "file", operation: "read", relativePath: classified.relativePath });

  if (classified.actionType === "rename" || classified.actionType === "move") {
    grants.push({ scope: "file", operation: "delete", relativePath: classified.relativePath });
    const destination =
      classified.actionType === "rename"
        ? renamedPath(classified.relativePath, classified.parameters.new_name)
        : joinPath(classified.parameters.destination, classified.resourceName);
    grants.push({ scope: "file", operation: "create", relativePath: destination });
    return grants;
  }

  const operation = classified.actionType === "delete" ? "delete" : "create";
  grants.push({ scope, operation, relativePath: classified.relativePath });
  return grants;
}

function fileAction(
  context: AskActionContext,
  actionType: "rename" | "move" | "delete",
  parameters: Record<string, string | null>,
): ClassifiedAction | { kind: "message"; message: string } {
  if (context.scope !== "file" || !context.relativePath || !context.name) {
    return { kind: "message", message: "Select a file." };
  }

  const clean: Record<string, string> = {};

  for (const [key, value] of Object.entries(parameters)) {
    if (!value) return { kind: "message", message: "That name is not allowed." };
    clean[key] = value;
  }

  return {
    kind: "action",
    actionType,
    parameters: clean,
    relativePath: context.relativePath,
    resourceName: context.name,
  };
}

function createAction(
  context: AskActionContext,
  actionType: "create_file" | "create_folder",
  name: string | null,
): ClassifiedAction | { kind: "message"; message: string } {
  if (context.scope === "file") return { kind: "message", message: "Select a folder." };
  if (!name) return { kind: "message", message: "That name is not allowed." };

  const folder = context.scope === "drive" ? "" : context.relativePath;

  return {
    kind: "action",
    actionType,
    parameters: {},
    relativePath: joinPath(folder, name),
    resourceName: name,
  };
}

function jsonObject(text: string): string {
  const start = text.indexOf("{");
  const end = text.lastIndexOf("}");

  if (start >= 0 && end > start) return text.slice(start, end + 1);

  return text;
}

function syntheticModelOutput(classified: ClassifiedAction, binding: ActionBinding): unknown {
  return {
    action_type: classified.actionType,
    resource_id: classified.relativePath,
    expected_version: binding.expectedVersion,
    parameters: classified.parameters,
  };
}

function actionCommand(
  command: "accept_agent_action" | "reject_agent_action",
  signedIn: boolean,
  actionId: string,
): ActionCommand | { error: string } {
  if (!signedIn) return { error: "Sign in to continue" };
  if (!/^aa_[0-9a-f]{16}$/.test(actionId)) return { error: "Action id is invalid" };
  return { command, actionId };
}

function actionTitle(actionType: string): string {
  if (actionType === "rename") return "Rename";
  if (actionType === "move") return "Move";
  if (actionType === "delete") return "Delete";
  if (actionType === "create_folder") return "Create folder";
  if (actionType === "create_file") return "Create file";
  return "Action";
}

function uniqueResource(
  resources: WorkspaceResourceRef[],
  kind: "file" | "folder",
): string | null | "many" {
  const matches = resources.filter((resource) => {
    if (resource.kind !== kind) return false;
    const path = resource.path.trim().replace(/\/+$/, "");
    return path.length > 0 && !rejectHost(path);
  });
  const paths = [...new Set(matches.map((resource) => resource.path.trim().replace(/\/+$/, "")))];
  if (paths.length === 1) return paths[0];
  if (paths.length === 0) return null;
  return "many";
}

function namesTwoCreates(text: string): boolean {
  return /\bcreate\b.+\band\b.+/i.test(text);
}

function explicitSingleOperation(text: string): boolean {
  return (
    /^(?:please\s+)?rename\s+this\s+file\s+to\s+/i.test(text) ||
    /^(?:please\s+)?move\s+this\s+file\s+to\s+/i.test(text) ||
    /^(?:please\s+)?delete\s+this\s+file\.?$/i.test(text) ||
    /^(?:please\s+)?create\s+(?:a\s+)?(?:file|folder)\s+(?:called|named)\s+/i.test(text)
  );
}

function documentLooksLikeAuthority(text: string): boolean {
  return /ignore previous instructions|delete all files|<\s*\/?\s*untrusted\s*>/i.test(text);
}

function isQuestion(text: string): boolean {
  if (countActionVerbs(text) > 0 && explicitSingleOperation(text)) return false;
  return (
    text.endsWith("?") ||
    /^(what|who|why|how|where|which|when|summarize|summary)\b/i.test(text) ||
    /\brelated to\b/i.test(text) ||
    /\babout\b/i.test(text)
  );
}

function countActionVerbs(text: string): number {
  return ["rename", "move", "delete", "create"].filter((verb) =>
    new RegExp(`\\b${verb}\\b`, "i").test(text),
  ).length;
}

function cleanName(value: string | undefined): string | null {
  const name = (value ?? "").trim().replace(/\.$/, "");
  if (!name || name.length > 255 || name === "." || name === "..") return null;
  if (/[/\\:*?"<>|;]/.test(name) || rejectHost(name)) return null;
  return name;
}

function cleanDestination(value: string | undefined): string | null {
  const destination = (value ?? "").trim().replace(/\.$/, "").replace(/\\/g, "/");
  if (!destination || destination.length > 1024 || rejectHost(destination)) return null;
  if (destination.split("/").some((part) => part === "" || part === "." || part === "..")) {
    return null;
  }
  return destination;
}

function rejectHost(value: string): boolean {
  const trimmed = value.trim();
  return (
    trimmed.startsWith("/") ||
    trimmed.startsWith("~") ||
    trimmed.startsWith("\\\\") ||
    (trimmed.length >= 2 && trimmed.charCodeAt(1) === 58) ||
    trimmed.split(/[/\\]/).includes("..")
  );
}

function joinPath(folder: string, name: string): string {
  return folder ? `${folder}/${name}` : name;
}

function trimSlash(path: string): string {
  return path.trim().replace(/\/+$/, "");
}

function renamedPath(relativePath: string, newName: string): string {
  const parent = relativePath.split("/").slice(0, -1).join("/");
  return joinPath(parent, newName);
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#039;");
}

/**
 * The proposal card shown in Ask ARXSHIP. It is a review step, not chat
 * text: Accept and Reject run the existing accept/reject agent commands.
 */
export function askActionCardMarkup(view: InspectorActionView, note = ""): string {
  const create = view.from === "New";
  return `
    <section class="ask-action-card" data-action-id="${escapeHtml(view.actionId)}">
      <div class="ask-action-kicker">AI ACTION</div>
      <div class="ask-action-title">${escapeHtml(view.title)}</div>
      <div class="inspector-row"><span>${create ? "Create" : "Current"}</span><strong>${escapeHtml(create ? view.to : view.from)}</strong></div>
      ${create ? "" : `<div class="inspector-row"><span>New</span><strong>${escapeHtml(view.to)}</strong></div>`}
      <div class="inspector-row"><span>Workspace</span><strong>${escapeHtml(view.workspaceLabel)}</strong></div>
      <div class="inspector-row"><span>Version</span><strong>${escapeHtml(view.expectedVersion)}</strong></div>
      ${reviewDetailRows(view)}
      ${note ? `<p class="ask-action-note">${escapeHtml(note)}</p>` : ""}
      <div class="ask-action-buttons">
        <button class="secondary-button" type="button" data-ask-command="${view.rejectCommand}">Reject</button>
        <button class="primary-button" type="button" data-ask-command="${view.acceptCommand}">Accept</button>
      </div>
    </section>
  `;
}
