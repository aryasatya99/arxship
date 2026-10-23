/**
 * Drive files changed in other apps (Rust's "drive-items-changed" event):
 * which listing they touch, and what the status line says. Rust sends Drive
 * paths and version ids only, once each change has settled.
 */

export type DriveChange = { relative_path: string; version_id: string };

export type ShownView = { location: string; relativePath: string; searching: boolean };

function parentOf(path: string): string {
  return path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
}

/** Whether the listing on screen shows one of the changed items. */
export function changesTouchView(changes: readonly DriveChange[], view: ShownView): boolean {
  if (view.searching) return false;
  if (view.location === "recents") return changes.length > 0;
  if (view.location !== "drive") return false;
  return changes.some((change) => parentOf(change.relative_path) === view.relativePath);
}

export function changeStatusText(changes: readonly DriveChange[]): string | null {
  const versioned = changes.filter((change) => change.version_id);
  if (versioned.length === 0) return null;
  if (versioned.length === 1) {
    const name = versioned[0].relative_path.split("/").pop() ?? versioned[0].relative_path;
    return `Saved ${versioned[0].version_id} of “${name}” after it changed in another app.`;
  }
  return `Saved new versions of ${versioned.length} files that changed in another app.`;
}
