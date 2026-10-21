/** Remote Drive requests. The remote session is a credential held by Rust
 *  (phase 6.2): requests never carry it, only whether one exists. A drive id
 *  is a target, not an owner. */

const DRIVE = /^drv_[0-9a-f]{16}$/;
const OPERATION = /^op_[0-9a-f]{32}$/;
const GENERATION = /^gen_[0-9a-f]{16}$/;

export type RemoteCommand =
  | { command: "remote_login" | "remote_register"; username: string; password: string }
  | { command: "remote_logout" }
  | { command: "remote_create_drive"; operationId: string }
  | {
      command: "remote_write_file";
      driveId: string;
      relativePath: string;
      expectedGeneration: string;
      expectedVersionId: string;
      operationId: string;
    }
  | {
      command: "remote_list_changes";
      driveId: string;
      relativePath: string;
      cursor: string;
    };

function logicalPath(value: string): boolean {
  if (value.length > 1024 || value.includes("\\") || value.includes("%") || value.includes("\0")) {
    return false;
  }
  if (value.startsWith("/") || value.startsWith("~") || /^[A-Za-z]:/.test(value)) return false;
  return value.split("/").every((part) => part !== "" && part !== "." && part !== "..");
}

export function remoteLoginRequest(username: string, password: string): RemoteCommand | { error: string } {
  const name = username.trim().toLowerCase();
  if (!/^[a-z0-9][a-z0-9_-]{2,31}$/.test(name) || password.length < 8) {
    return { error: "Sign in failed" };
  }
  return { command: "remote_login", username: name, password };
}

export function remoteWriteRequest(input: {
  signedIn: boolean;
  driveId: string;
  relativePath: string;
  expectedGeneration: string;
  expectedVersionId: string;
  operationId: string;
}): RemoteCommand | { error: string } {
  if (!input.signedIn || !DRIVE.test(input.driveId)) {
    return { error: "Remote Drive is not available" };
  }
  if (!logicalPath(input.relativePath) || input.relativePath === "") {
    return { error: "Path is invalid" };
  }
  if (!GENERATION.test(input.expectedGeneration) || !OPERATION.test(input.operationId)) {
    return { error: "Remote Drive revision is required" };
  }
  return {
    command: "remote_write_file",
    driveId: input.driveId,
    relativePath: input.relativePath,
    expectedGeneration: input.expectedGeneration,
    expectedVersionId: input.expectedVersionId,
    operationId: input.operationId,
  };
}

export function remoteChangesRequest(input: {
  signedIn: boolean;
  driveId: string;
  relativePath?: string;
  cursor?: string;
  actor?: string;
}): RemoteCommand | { error: string } {
  if (input.actor === "agent") {
    return { error: "Agents cannot synchronize" };
  }
  if (!input.signedIn || !DRIVE.test(input.driveId)) {
    return { error: "Remote Drive is not available" };
  }
  if (input.relativePath !== undefined && input.relativePath !== "" && !logicalPath(input.relativePath)) {
    return { error: "Path is invalid" };
  }
  if (input.cursor !== undefined && input.cursor !== "" && !/^[A-Za-z0-9_-]{1,128}$/.test(input.cursor)) {
    return { error: "Page cursor is invalid" };
  }
  return {
    command: "remote_list_changes",
    driveId: input.driveId,
    relativePath: input.relativePath ?? "",
    cursor: input.cursor ?? "",
  };
}

export function commandClaimsOwnership(value: object): boolean {
  return Object.keys(value).some((key) => {
    const name = key.toLowerCase();
    return name.includes("userid") || name.includes("principal") || name.includes("owner");
  });
}
