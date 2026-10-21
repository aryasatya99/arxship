import { isLogicalRelativePath, type HistoryStacks } from "./navigation.ts";

export type ForkTarget = {
  viewLocation: string;
  itemLocation: string;
  kind: string;
  relativePath: string;
};

export type ForkCommand = {
  command: "create_fork" | "get_fork" | "read_fork_item" | "delete_fork" | "list_forks";
  location?: "drive";
  relativePath?: string;
  versionId?: string;
  forkId?: string;
};

export type ForkSession = { token: number };

export function createForkSession(): ForkSession {
  return { token: 0 };
}

export function beginForkRequest(session: ForkSession): number {
  session.token += 1;
  return session.token;
}

export function isCurrentForkRequest(session: ForkSession, token: number): boolean {
  return session.token === token;
}

export function forkEligible(target: ForkTarget): boolean {
  if (target.viewLocation !== "drive" || target.itemLocation !== "drive") {
    return false;
  }

  if (target.kind !== "file" && target.kind !== "folder") return false;
  if (target.kind === "file" && !target.relativePath) return false;

  return isLogicalRelativePath(target.relativePath);
}

export function forkScopeLabel(kind: string): string {
  return kind === "file" ? "File snapshot" : "Folder snapshot";
}

export function createForkRequest(
  target: ForkTarget,
  signedIn = false,
): ForkCommand | { error: string } {
  if (!forkEligible(target)) {
    return { error: "Forks are available for ARXSHIP Drive" };
  }

  // The session itself stays in Rust (phase 6); only whether one exists.
  if (!signedIn) {
    return { error: "Sign in to use forks" };
  }

  return {
    command: "create_fork",
    location: "drive",
    relativePath: target.relativePath,
    versionId: "",
  };
}

export function readForkRequest(
  forkId: string,
  relativePath: string,
  signedIn = false,
): ForkCommand | { error: string } {
  if (!/^fk_[0-9a-f]{16}$/.test(forkId) || !isLogicalRelativePath(relativePath)) {
    return { error: "Fork id is invalid" };
  }

  // The session itself stays in Rust (phase 6); only whether one exists.
  if (!signedIn) {
    return { error: "Sign in to use forks" };
  }

  return {
    command: "read_fork_item",
    forkId,
    relativePath,
  };
}

export function deleteForkRequest(forkId: string, signedIn = false): ForkCommand | { error: string } {
  if (!/^fk_[0-9a-f]{16}$/.test(forkId)) {
    return { error: "Fork id is invalid" };
  }

  // The session itself stays in Rust (phase 6); only whether one exists.
  if (!signedIn) {
    return { error: "Sign in to use forks" };
  }

  return { command: "delete_fork", forkId };
}

export function requestStoresHostPath(request: ForkCommand): boolean {
  const text = `${request.location ?? ""}\n${request.relativePath ?? ""}\n${request.forkId ?? ""}\n${request.versionId ?? ""}`;

  return (
    text.includes("/Users") ||
    text.includes("/home") ||
    text.includes("/private") ||
    text.includes("/Volumes") ||
    text.includes("forks/blobs") ||
    text.includes("\\") ||
    (request.relativePath ?? "").startsWith("/")
  );
}

export function openForkPanel<T>(
  view: T,
  history: HistoryStacks,
): { view: T; history: HistoryStacks; navigations: 0 } {
  return { view, history, navigations: 0 };
}

export function failFork<T, S>(
  view: T,
  history: HistoryStacks,
  selected: S,
): { view: T; history: HistoryStacks; selected: S; navigations: 0 } {
  return { view, history, selected, navigations: 0 };
}
