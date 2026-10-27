/**
 * Launch Sets (F3) in the window: labels and messages. Rust keeps the sets
 * (metadata/launch-sets.json), follows renames and moves, and says whether
 * each item is available, in Trash, or missing, and whether its app is
 * installed.
 */

export type LaunchItem = {
  relative_path: string;
  name: string;
  kind: string;
  status: string;
  bundle_id: string;
  app_name: string;
  app_installed: boolean;
  app_uploads_online: boolean;
};

/** What "Open All" did, item by item ("name (reason)" / "name: error"). */
export type OpenAllResult = { opened: number; skipped: string[]; failed: string[] };

export function openAllSummary(result: OpenAllResult): string {
  const total = result.opened + result.skipped.length + result.failed.length;
  const parts = [`Opened ${result.opened} of ${total} ${total === 1 ? "item" : "items"}.`];
  if (result.skipped.length) parts.push(`Skipped ${result.skipped.length}: ${result.skipped.join(", ")}.`);
  if (result.failed.length) parts.push(`Could not open ${result.failed.length}: ${result.failed.join("; ")}.`);
  return parts.join(" ");
}

export function notInstalledMessage(itemName: string): string {
  return `The app chosen for “${itemName}” is not installed on this Mac. Open it with the default app instead, or skip it?`;
}

export type LaunchSet = { id: string; name: string; items: LaunchItem[] };

export function itemStatusLabel(item: Pick<LaunchItem, "status">): string {
  if (item.status === "in_trash") return "In Trash";
  if (item.status === "missing") return "Missing";
  return "";
}

export function itemAppLabel(item: Pick<LaunchItem, "bundle_id" | "app_name" | "app_installed">): string {
  if (!item.bundle_id) return "Default App";
  if (!item.app_installed) return "Not installed";
  return item.app_name || item.bundle_id;
}

export function addPrompt(count: number): string {
  return count === 1 ? "Add 1 item to a Launch Set:" : `Add ${count} items to a Launch Set:`;
}

export function deleteSetMessage(name: string): string {
  return `Delete the Launch Set “${name}”? Its files are not touched.`;
}
