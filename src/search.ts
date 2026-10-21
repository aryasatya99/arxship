import {
  isLogicalRelativePath,
  storesHostPath,
  type HistoryStacks,
  type LocationId,
} from "./navigation.ts";
import { folderNavigationTarget, canonicalOpenRequest } from "./open.ts";
import { inspectorRequest } from "./inspector.ts";

export type SearchScope = "folder" | "drive";

const LOCATIONS = new Set<string>([
  "drive",
  "documents",
  "downloads",
  "this-mac",
  "recents",
  "trash",
]);

export type SearchRequest = {
  command: "search_drive";
  location: string;
  relativePath: string;
  query: string;
  scope: SearchScope;
};

export function normalizeSearchQuery(value: string): string {
  return value.trim();
}

export function parseSearchScope(value: string): SearchScope | null {
  if (value === "folder" || value === "drive") return value;
  return null;
}

/**
 * The only search payload the frontend sends.
 * Drive scope always targets the ARXSHIP Drive root.
 * An empty query restores the current listing instead of searching.
 */
export function searchRequest(
  location: string,
  relativePath: string,
  query: string,
  scope: string,
): SearchRequest | { restore: true } | { error: string } {
  const normalized = normalizeSearchQuery(query);

  if (!normalized) return { restore: true };

  const parsed = parseSearchScope(scope);

  if (!parsed) return { error: "Search scope is invalid" };

  if (!LOCATIONS.has(location) || !isLogicalRelativePath(relativePath)) {
    return { error: "Search requires a logical location and relative path" };
  }

  if (parsed === "drive") {
    return {
      command: "search_drive",
      location: "drive",
      relativePath: "",
      query: normalized,
      scope: "drive",
    };
  }

  return {
    command: "search_drive",
    location,
    relativePath,
    query: normalized,
    scope: "folder",
  };
}

export function formatSearchCount(scope: SearchScope, count: number): string {
  const place = scope === "drive" ? "Drive" : "This Folder";
  const noun = count === 1 ? "result" : "results";
  return `Search — ${place} — ${count} ${noun}`;
}

export type SearchView<T> = {
  history: HistoryStacks;
  visible: T[];
  mode: "listing" | "results";
};

/** Search is an overlay. It never records navigation history. */
export function applySearchView<T>(options: {
  history: HistoryStacks;
  listing: T[];
  query: string;
  failed: boolean;
  results: T[];
}): SearchView<T> {
  const query = normalizeSearchQuery(options.query);

  if (!query || options.failed) {
    return {
      history: options.history,
      visible: options.listing,
      mode: "listing",
    };
  }

  return {
    history: options.history,
    visible: options.results,
    mode: "results",
  };
}

export function searchResultLocation(
  scope: SearchScope,
  folderLocation: LocationId,
): LocationId {
  if (scope === "drive") return "drive";
  return folderLocation === "recents" ? "drive" : folderLocation;
}

export function searchResultOpen(location: string, relativePath: string) {
  return canonicalOpenRequest("double-click", location, relativePath);
}

export function searchResultInspect(location: string, relativePath: string) {
  return inspectorRequest(location, relativePath);
}

export function searchResultFolderTarget(
  location: LocationId,
  relativePath: string,
) {
  return folderNavigationTarget(location, relativePath);
}

export function requestStoresHostPath(request: SearchRequest): boolean {
  return (
    request.location.startsWith("/") ||
    request.relativePath.startsWith("/") ||
    request.query.startsWith("/") ||
    storesHostPath({
      current: {
        location: request.location as LocationId,
        relativePath: request.relativePath,
      },
      back: [],
      forward: [],
    })
  );
}
