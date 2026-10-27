/**
 * Finder-style multi-selection over the visible listing. Items are named by
 * their relative path. `primary` is the item last clicked: the Inspector,
 * Ask, rename and drag keep working on it alone, as before multi-select.
 * `anchor` is where a ⇧-click range starts.
 */

export type Selection = {
  paths: readonly string[];
  primary: string | null;
  anchor: string | null;
};

export type ClickModifiers = { toggle: boolean; range: boolean };

export const EMPTY_SELECTION: Selection = { paths: [], primary: null, anchor: null };

export function singleSelection(path: string): Selection {
  return { paths: [path], primary: path, anchor: path };
}

/** Keep `paths` in the order they are shown. */
function inOrder(order: readonly string[], paths: Iterable<string>): string[] {
  const wanted = new Set(paths);
  return order.filter((path) => wanted.has(path));
}

/**
 * A click on `path`: plain selects only it; ⌘ adds or removes it; ⇧ selects
 * the range from the anchor (added to the selection when ⌘ is held too).
 * `order` is the visible order of the listing.
 */
export function clickSelection(
  current: Selection,
  order: readonly string[],
  path: string,
  modifiers: ClickModifiers,
): Selection {
  if (!order.includes(path)) return current;

  if (modifiers.range && current.anchor && order.includes(current.anchor)) {
    const from = order.indexOf(current.anchor);
    const to = order.indexOf(path);
    const range = order.slice(Math.min(from, to), Math.max(from, to) + 1);
    const base = modifiers.toggle ? current.paths : [];
    return { paths: inOrder(order, [...base, ...range]), primary: path, anchor: current.anchor };
  }

  if (modifiers.toggle) {
    if (current.paths.includes(path)) {
      const paths = current.paths.filter((selected) => selected !== path);
      const primary = current.primary === path ? (paths[paths.length - 1] ?? null) : current.primary;
      return { paths, primary, anchor: paths.length ? path : null };
    }
    return { paths: inOrder(order, [...current.paths, path]), primary: path, anchor: path };
  }

  return singleSelection(path);
}

/** A right-click keeps a selection that holds the item; otherwise selects only it. */
export function contextSelection(current: Selection, path: string): Selection {
  if (current.paths.includes(path)) return { ...current, primary: path };
  return singleSelection(path);
}

export function selectAll(order: readonly string[]): Selection {
  if (order.length === 0) return EMPTY_SELECTION;
  return { paths: [...order], primary: order[0], anchor: order[0] };
}

/** After a listing change: drop what is no longer shown. */
export function pruneSelection(current: Selection, order: readonly string[]): Selection {
  const paths = inOrder(order, current.paths);
  if (paths.length === current.paths.length) return current;
  const primary = current.primary && paths.includes(current.primary) ? current.primary : (paths[0] ?? null);
  const anchor = current.anchor && paths.includes(current.anchor) ? current.anchor : primary;
  return { paths, primary, anchor };
}

export function isMultiple(current: Selection): boolean {
  return current.paths.length > 1;
}

/** Most items one bulk tag change touches (Rust enforces the same limit). */
export const MAX_BULK_TAG_ITEMS = 1000;

/** Whether all, some, or none of `paths` carry `tag`: "all" offers Remove. */
export function bulkTagState(
  paths: readonly string[],
  tag: string,
  tagsOf: (path: string) => readonly string[],
): "all" | "some" | "none" {
  const tagged = paths.filter((path) => tagsOf(path).includes(tag)).length;
  if (tagged === 0) return "none";
  return tagged === paths.length ? "all" : "some";
}

export function bulkTagMessage(tagName: string, count: number, enabled: boolean): string {
  const items = count === 1 ? "1 item" : `${count} items`;
  return enabled ? `Added tag “${tagName}” to ${items}.` : `Removed tag “${tagName}” from ${items}.`;
}

/**
 * A row's accessible name. Rows use content-visibility: auto, so a row
 * outside the view is not rendered and its text is missing from the
 * accessibility tree (VoiceOver would find an unnamed row); the label is not.
 */
export function rowAccessibleName(name: string, meta: string, notes: readonly string[] = []): string {
  return [name, meta, ...notes].filter(Boolean).join(", ");
}

export function selectionSummary(count: number): string {
  return count === 1 ? "1 item selected" : `${count} items selected`;
}
