/**
 * Trash choices the window offers. A Trash item whose name starts with a
 * dot is shown (marked "hidden name") but never restored under that name:
 * it would vanish from every listing again. A restore onto a taken name can
 * keep both ("name 2.ext"); Rust chooses the number.
 */

export const HIDDEN_NAME_BADGE = "hidden name";

export type TrashMenuAction = "Restore" | "Restore As…" | "Delete Permanently…" | "Get Info";

export function trashMenuActions(item: { hidden_name?: boolean }): TrashMenuAction[] {
  return item.hidden_name ? ["Restore As…", "Delete Permanently…", "Get Info"] : ["Restore", "Get Info"];
}

export function restoreAsSuggestion(name: string): string {
  return name.replace(/^\.+/, "") || "restored item";
}

/** A Rust refusal because the original place already has that name. */
export function nameIsTaken(error: unknown): boolean {
  return !!error && typeof error === "object" && (error as { code?: unknown }).code === "already_exists";
}

export function keepBothMessage(name: string): string {
  return `“${name}” can’t go back as it was: an item with this name already exists in its original location.`;
}

export function deletePermanentlyMessage(name: string): string {
  return `Delete “${name}” permanently? This cannot be undone.`;
}
