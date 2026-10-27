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

const PARAMETER_KEYS = new Set(["content_utf8", "content_office_sha256", "new_name", "destination", "query"]);

export type AgentActionProposal = {
  action_type: string;
  workspace_id: string;
  agent_id: string;
  relative_path: string;
  expected_version: string;
  operation_id: string;
  parameters: Record<string, string>;
};

export type AgentActionError = { error: string };

export function documentCannotAuthorize(text: string): AgentActionError {
  void text;
  return { error: "File content cannot authorize an action" };
}

export function parseActionProposal(raw: string): AgentActionProposal | AgentActionError {
  let value: unknown;

  try {
    value = JSON.parse(raw);
  } catch {
    return { error: "Action must be a JSON object" };
  }

  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    return { error: "Action must be a JSON object" };
  }

  const object = value as Record<string, unknown>;
  const allowed = [
    "action_type",
    "workspace_id",
    "agent_id",
    "relative_path",
    "expected_version",
    "operation_id",
    "parameters",
  ];

  for (const key of Object.keys(object)) {
    if (!allowed.includes(key)) {
      return { error: "Action field is not allowed" };
    }
  }

  const actionType = stringField(object.action_type);
  const workspaceId = stringField(object.workspace_id);
  const agentId = stringField(object.agent_id);
  const relativePath = stringField(object.relative_path) ?? "";
  const expectedVersion = stringField(object.expected_version) ?? "";
  const operationId = stringField(object.operation_id);

  if (!actionType || !ACTION_TYPES.has(actionType) || !workspaceId || !agentId || !operationId) {
    return { error: "Action field is required" };
  }

  if (!/^op_[0-9a-f]{32}$/.test(operationId)) {
    return { error: "Operation id is invalid" };
  }

  const pathError =
    rejectHost(relativePath) ?? rejectHost(expectedVersion) ?? rejectHidden(relativePath) ?? rejectHidden(expectedVersion);

  if (pathError) {
    return { error: pathError };
  }

  const parameters = object.parameters ?? {};

  if (parameters === null || typeof parameters !== "object" || Array.isArray(parameters)) {
    return { error: "Action parameters are invalid" };
  }

  const parsed: Record<string, string> = {};

  for (const [key, field] of Object.entries(parameters as Record<string, unknown>)) {
    if (!PARAMETER_KEYS.has(key)) {
      return { error: "Action field is not allowed" };
    }

    const text = stringField(field);

    if (text === null) {
      return { error: "Action field is invalid" };
    }

    if (key === "content_office_sha256" && !/^[0-9a-f]{64}$/.test(text)) {
      return { error: "Office content id is invalid" };
    }

    const hostError = rejectHost(text) ?? (key === "content_utf8" ? null : rejectHidden(text));

    if (hostError) {
      return { error: hostError };
    }

    parsed[key] = text;
  }

  return {
    action_type: actionType,
    workspace_id: workspaceId,
    agent_id: agentId,
    relative_path: relativePath,
    expected_version: expectedVersion,
    operation_id: operationId,
    parameters: parsed,
  };
}

function stringField(value: unknown): string | null {
  if (typeof value !== "string" || value.includes("\0")) {
    return null;
  }

  return value.trim();
}

/**
 * Controls and invisible format characters (bidi overrides, zero-width
 * marks) would make the path shown in Review differ from the real one.
 * Rust refuses them too (agent_action::hidden_character); this is the UX copy.
 */
const HIDDEN = /[\p{Cc}\u00AD\u061C\u180E\u200B-\u200F\u2028-\u202E\u2060-\u2064\u2066-\u206F\uFEFF\uFFF9-\uFFFB]/u;

export function rejectHidden(value: string): string | null {
  return HIDDEN.test(value) ? "Action field has hidden characters" : null;
}

function rejectHost(value: string): string | null {
  const trimmed = value.trim();

  if (
    trimmed.startsWith("/") ||
    trimmed.startsWith("~") ||
    trimmed.startsWith("\\\\") ||
    (trimmed.length >= 2 && trimmed.charCodeAt(1) === 58)
  ) {
    return "Absolute paths are not allowed";
  }

  if (trimmed.split(/[/\\]/).includes("..")) {
    return "Path traversal is not allowed";
  }

  return null;
}
