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
};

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
