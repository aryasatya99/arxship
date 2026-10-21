import {
  commitNavigation,
  isLogicalRelativePath,
  type HistoryStacks,
  type LocationId,
} from "./navigation.ts";

export type OpenEntry = "double-click" | "context-menu" | "inspector";

export type OpenRequest = {
  command: "open_item";
  location: string;
  relativePath: string;
};

export type OpenOutcome = "navigate" | "open";

export type GridRow = {
  id: number;
  name: string;
  relativePath: string;
  kind: "folder" | "file";
};

export type GridView = {
  rows: GridRow[];
  selectedPath: string | null;
};

const LOGICAL_LOCATIONS = new Set<string>([
  "drive",
  "documents",
  "downloads",
  "this-mac",
  "recents",
  "trash",
]);

/** Every Open control builds this request. It never contains a host path. */
export function canonicalOpenRequest(
  _entry: OpenEntry,
  location: string,
  relativePath: string,
): OpenRequest | { error: string } {
  if (!LOGICAL_LOCATIONS.has(location) || !isLogicalRelativePath(relativePath)) {
    return { error: "Open requires a logical location and relative path" };
  }

  return {
    command: "open_item",
    location,
    relativePath,
  };
}

export function interpretOpenResult(action: string): OpenOutcome | "unknown" {
  if (action === "navigate") return "navigate";
  if (action === "open" || action === "opened") return "open";
  return "unknown";
}

/** Select a row without replacing the row list, so a second click still hits it. */
export function clickRow(view: GridView, rowId: number): GridView {
  const row = view.rows.find((candidate) => candidate.id === rowId);
  if (!row) return view;

  return {
    rows: view.rows,
    selectedPath: row.relativePath,
  };
}

export function folderNavigationTarget(
  currentLocation: LocationId,
  relativePath: string,
): { location: LocationId; relativePath: string } | null {
  if (!isLogicalRelativePath(relativePath)) return null;

  return {
    location: currentLocation === "recents" ? "drive" : currentLocation,
    relativePath,
  };
}

/**
 * A folder open goes through the history layer once.
 * A file open leaves history untouched.
 */
export function applyOpenOutcome(
  history: HistoryStacks,
  currentLocation: LocationId,
  outcome: OpenOutcome,
  relativePath: string,
): { history: HistoryStacks; navigations: number } {
  if (outcome === "open") {
    return { history, navigations: 0 };
  }

  const target = folderNavigationTarget(currentLocation, relativePath);
  if (!target) return { history, navigations: 0 };

  const next = commitNavigation(history, target, true);
  if (!next || next === history) return { history, navigations: 0 };

  return { history: next, navigations: 1 };
}

export function failedOpen<T>(view: T, history: HistoryStacks): {
  view: T;
  history: HistoryStacks;
} {
  return { view, history };
}
