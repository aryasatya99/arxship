export type LocationId =
  | "drive"
  | "documents"
  | "downloads"
  | "this-mac"
  | "recents"
  | "trash";

export type HistoryEntry = {
  location: LocationId;
  relativePath: string;
};

export type HistoryStacks = {
  current: HistoryEntry;
  back: HistoryEntry[];
  forward: HistoryEntry[];
};

export type NavigationSession = {
  generation: number;
  refresh: number;
};

export type ListingRefresh = {
  navigationId: number;
  refreshId: number;
  entry: HistoryEntry;
};

export function initialHistory(): HistoryStacks {
  return {
    current: { location: "drive", relativePath: "" },
    back: [],
    forward: [],
  };
}

export function createNavigationSession(): NavigationSession {
  return { generation: 0, refresh: 0 };
}

export function beginNavigation(session: NavigationSession): number {
  session.generation += 1;
  return session.generation;
}

export function isCurrentNavigation(
  session: NavigationSession,
  requestId: number,
): boolean {
  return session.generation === requestId;
}

/** Refresh the current listing without starting a navigation. */
export function beginListingRefresh(
  session: NavigationSession,
  entry: HistoryEntry,
): ListingRefresh {
  session.refresh += 1;

  return {
    navigationId: session.generation,
    refreshId: session.refresh,
    entry,
  };
}

/**
 * A listing refresh applies only when no newer navigation or refresh
 * has started and the user is still in the captured place.
 */
export function canApplyListingRefresh(
  session: NavigationSession,
  refresh: ListingRefresh,
  history: HistoryStacks,
): boolean {
  return (
    session.generation === refresh.navigationId &&
    session.refresh === refresh.refreshId &&
    entriesEqual(history.current, refresh.entry)
  );
}

/** A history path is a logical relative path. Host absolute paths never qualify. */
export function isLogicalRelativePath(path: string): boolean {
  if (path.includes("\0")) return false;
  if (path.startsWith("/") || path.startsWith("\\")) return false;
  if (/^[A-Za-z]:/.test(path)) return false;

  return path.split(/[/\\]/).every((part) => part !== "..");
}

/** This Mac shows ARXSHIP Vault as an alias of ARXSHIP Drive. */
export const VAULT_ALIAS = "ARXSHIP-Vault";

/**
 * The one identity of a place. This Mac → ARXSHIP Vault paths are Drive
 * paths, so they navigate, open, search, and Ask as ARXSHIP Drive.
 */
export function driveIdentity(entry: HistoryEntry): HistoryEntry {
  if (entry.location !== "this-mac") return entry;

  if (entry.relativePath === VAULT_ALIAS) {
    return { location: "drive", relativePath: "" };
  }

  if (entry.relativePath.startsWith(`${VAULT_ALIAS}/`)) {
    return {
      location: "drive",
      relativePath: entry.relativePath.slice(VAULT_ALIAS.length + 1),
    };
  }

  return entry;
}

/** The ARXSHIP Vault entry in the This Mac root listing. */
export function isVaultAliasEntry(location: LocationId, relativePath: string): boolean {
  return location === "this-mac" && relativePath === VAULT_ALIAS;
}

export function entriesEqual(a: HistoryEntry, b: HistoryEntry): boolean {
  return a.location === b.location && a.relativePath === b.relativePath;
}

export function historyEntries(stacks: HistoryStacks): HistoryEntry[] {
  return [stacks.current, ...stacks.back, ...stacks.forward];
}

export function storesHostPath(stacks: HistoryStacks): boolean {
  return historyEntries(stacks).some(
    (entry) => !isLogicalRelativePath(entry.relativePath),
  );
}

/**
 * Commit a successful navigation. Returns null when the destination is
 * not a logical path, so the caller keeps the previous stacks.
 * Recording history pushes the current entry and clears Forward.
 */
export function commitNavigation(
  stacks: HistoryStacks,
  destination: HistoryEntry,
  recordHistory: boolean,
): HistoryStacks | null {
  if (!isLogicalRelativePath(destination.relativePath)) return null;
  if (entriesEqual(stacks.current, destination)) return stacks;

  if (!recordHistory) {
    return {
      current: destination,
      back: stacks.back,
      forward: stacks.forward,
    };
  }

  return {
    current: destination,
    back: [...stacks.back, stacks.current],
    forward: [],
  };
}

export function peekBack(stacks: HistoryStacks): HistoryEntry | null {
  return stacks.back[stacks.back.length - 1] ?? null;
}

export function peekForward(stacks: HistoryStacks): HistoryEntry | null {
  return stacks.forward[stacks.forward.length - 1] ?? null;
}

/** Move to the previous entry and remember the current one for Forward. */
export function commitBack(stacks: HistoryStacks): HistoryStacks | null {
  const previous = peekBack(stacks);
  if (!previous || !isLogicalRelativePath(previous.relativePath)) return null;

  return {
    current: previous,
    back: stacks.back.slice(0, -1),
    forward: [...stacks.forward, stacks.current],
  };
}

/** Move to the next entry without clearing the rest of Back. */
export function commitForward(stacks: HistoryStacks): HistoryStacks | null {
  const next = peekForward(stacks);
  if (!next || !isLogicalRelativePath(next.relativePath)) return null;

  return {
    current: next,
    back: [...stacks.back, stacks.current],
    forward: stacks.forward.slice(0, -1),
  };
}

/**
 * Apply a navigation result only when it is still the latest request.
 * A failed result (`null`) leaves the stacks untouched.
 */
export function applyNavigationResult(
  session: NavigationSession,
  requestId: number,
  stacks: HistoryStacks,
  next: HistoryStacks | null,
): HistoryStacks {
  if (!isCurrentNavigation(session, requestId) || next === null) {
    return stacks;
  }

  return next;
}
