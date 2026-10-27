import {
  isLogicalRelativePath,
  type HistoryStacks,
  type LocationId,
} from "./navigation.ts";

export const INTERNAL_DRAG_TYPE = "application/x-arxship-item";

export type InternalDragItem = {
  type: "arxship-item";
  location: LocationId;
  relativePath: string;
};

export type DropDestination = {
  location: LocationId;
  relativePath: string;
};

export type MovePlan = {
  action: "move";
  command: "move_item";
  location: LocationId;
  sourceRelativePath: string;
  destinationRelativePath: string;
  resultingRelativePath: string;
  refreshes: true;
  historyEntries: 0;
};

export type ImportPlan = {
  action: "import";
  command: "import_native_drop";
  location: LocationId;
  destinationRelativePath: string;
  refreshes: true;
  historyEntries: 0;
};

export type RejectPlan = {
  action: "reject";
  message: string;
  refreshes: false;
  historyEntries: 0;
};

const LOCATIONS = new Set<string>([
  "drive",
  "documents",
  "downloads",
  "this-mac",
  "recents",
  "trash",
]);

function isLocation(value: string): value is LocationId {
  return LOCATIONS.has(value);
}

function reject(message: string): RejectPlan {
  return {
    action: "reject",
    message,
    refreshes: false,
    historyEntries: 0,
  };
}

function destinationError(
  location: string,
  relativePath: string,
): RejectPlan | null {
  if (!isLocation(location) || !isLogicalRelativePath(relativePath)) {
    return reject("Drop destination is not a logical folder");
  }

  if (location === "recents") {
    return reject("Recents cannot be a move destination");
  }

  if (location === "trash") {
    return reject("Trash cannot be a move destination");
  }

  if (location === "this-mac" && relativePath.trim() === "") {
    return reject("Open Documents, Downloads, or ARXSHIP Vault before dropping items");
  }

  return null;
}

/** Logical drag payload. Recents items are Drive paths. No host path is stored. */
export function createInternalDrag(
  location: string,
  relativePath: string,
): InternalDragItem | { error: string } {
  if (location === "recents") {
    return createInternalDrag("drive", relativePath);
  }

  if (
    !isLocation(location) ||
    location === "trash" ||
    !isLogicalRelativePath(relativePath) ||
    relativePath.trim() === ""
  ) {
    return { error: "Drag payload must be a logical location and relative path" };
  }

  return {
    type: "arxship-item",
    location,
    relativePath,
  };
}

export function serializeInternalDrag(item: InternalDragItem): string {
  return JSON.stringify({
    type: item.type,
    location: item.location,
    relativePath: item.relativePath,
  });
}

export function parseInternalDrag(raw: string | null): InternalDragItem | null {
  if (!raw) return null;

  let parsed: unknown;

  try {
    parsed = JSON.parse(raw);
  } catch {
    return null;
  }

  if (!parsed || typeof parsed !== "object") return null;

  const record = parsed as Record<string, unknown>;

  if (record.type !== "arxship-item") return null;
  if (typeof record.location !== "string") return null;
  if (typeof record.relativePath !== "string") return null;

  const item = createInternalDrag(record.location, record.relativePath);

  if ("error" in item) return null;

  return item;
}

export function resolveDropDestination(
  hit: { kind?: string; location?: string; relativePath?: string } | null,
  current: { location: LocationId; relativePath: string },
): DropDestination | { error: string } {
  if (!hit?.kind) {
    return { error: "Drop target is not a folder" };
  }

  if (hit.kind === "current") {
    return { location: current.location, relativePath: current.relativePath };
  }

  if (hit.kind === "folder" || hit.kind === "breadcrumb") {
    const location = hit.location ?? current.location;

    if (!isLocation(location) || !isLogicalRelativePath(hit.relativePath ?? "")) {
      return { error: "Drop destination is not a logical folder" };
    }

    return { location, relativePath: hit.relativePath ?? "" };
  }

  if (hit.kind === "sidebar") {
    if (!hit.location || !isLocation(hit.location)) {
      return { error: "Drop destination is not a logical folder" };
    }

    return { location: hit.location, relativePath: "" };
  }

  return { error: "Drop target is not a folder" };
}

function itemName(relativePath: string): string {
  const parts = relativePath.split("/").filter(Boolean);
  return parts[parts.length - 1] ?? relativePath;
}

export function planInternalMove(
  item: InternalDragItem,
  destination: DropDestination | { error: string },
): MovePlan | RejectPlan {
  if ("error" in destination) return reject(destination.error);

  const blocked = destinationError(
    destination.location,
    destination.relativePath,
  );

  if (blocked) return blocked;

  if (item.location !== destination.location) {
    return reject("Move across locations is not supported");
  }

  const name = itemName(item.relativePath);

  return {
    action: "move",
    command: "move_item",
    location: item.location,
    sourceRelativePath: item.relativePath,
    destinationRelativePath: destination.relativePath,
    resultingRelativePath: destination.relativePath
      ? `${destination.relativePath}/${name}`
      : name,
    refreshes: true,
    historyEntries: 0,
  };
}

/** Finder drops carry no source path. Rust already holds the native paths. */
export function planFinderImport(
  destination: DropDestination | { error: string },
): ImportPlan | RejectPlan {
  if ("error" in destination) return reject(destination.error);

  const blocked = destinationError(
    destination.location,
    destination.relativePath,
  );

  if (blocked) return blocked;

  return {
    action: "import",
    command: "import_native_drop",
    location: destination.location,
    destinationRelativePath: destination.relativePath,
    refreshes: true,
    historyEntries: 0,
  };
}

export function finishDrop<T>(
  view: T,
  history: HistoryStacks,
  failed: boolean,
): { view: T; history: HistoryStacks; refreshed: boolean; historyEntries: 0 } {
  return {
    view,
    history,
    refreshed: !failed,
    historyEntries: 0,
  };
}

export type NoopPlan = {
  action: "noop";
  message: string;
};

export type DriveDragItem = {
  relativePath: string;
  kind: "file" | "folder";
  name: string;
};

function parentPath(relativePath: string): string {
  return relativePath.split("/").filter(Boolean).slice(0, -1).join("/");
}

/**
 * Plan a drag inside ARXSHIP Drive. The UI uses it for highlighting and to
 * skip same-folder drops; Rust's move_item still validates every move.
 */
export function planDriveMove(
  item: DriveDragItem,
  destination: DropDestination | { error: string },
): MovePlan | RejectPlan | NoopPlan {
  if ("error" in destination) return reject(destination.error);

  if (destination.location !== "drive") {
    return reject("ARXSHIP Drive items move only within ARXSHIP Drive");
  }

  const target = destination.relativePath;

  if (!isLogicalRelativePath(item.relativePath) || !item.relativePath || !isLogicalRelativePath(target)) {
    return reject("Drop destination is not a logical folder");
  }

  if (item.kind === "folder" && (target === item.relativePath || target.startsWith(`${item.relativePath}/`))) {
    return reject("A folder cannot move into itself");
  }

  if (parentPath(item.relativePath) === target) {
    return { action: "noop", message: `${item.name} is already here` };
  }

  return planInternalMove(
    { type: "arxship-item", location: "drive", relativePath: item.relativePath },
    destination,
  );
}

/** B2: a drag in the window has left it (past any edge). */
export function leftWindow(x: number, y: number, width: number, height: number): boolean {
  return x < 0 || y < 0 || x >= width || y >= height;
}

/** B2: what the other app received from a drag out. */
export function dragOutText(kind: string, name: string): string {
  return kind === "version"
    ? `Dragged a read-only copy of a version of “${name}”.`
    : `Dragged “${name}” out as a copy. A version was saved first.`;
}
