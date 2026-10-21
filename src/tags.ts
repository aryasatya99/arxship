/**
 * Finder-style tags for ARXSHIP Drive items. Definitions live here; tag
 * assignments live in the Rust vault (tags follow the Drive item through
 * rename, move, and Trash). Rust accepts only these ids.
 */

export type TagId = "red" | "orange" | "yellow" | "green" | "blue" | "purple" | "gray";

export type TagDefinition = {
  id: TagId;
  name: string;
  order: number;
};

export const TAG_DEFINITIONS: readonly TagDefinition[] = [
  { id: "red", name: "Red", order: 0 },
  { id: "orange", name: "Orange", order: 1 },
  { id: "yellow", name: "Yellow", order: 2 },
  { id: "green", name: "Green", order: 3 },
  { id: "blue", name: "Blue", order: 4 },
  { id: "purple", name: "Purple", order: 5 },
  { id: "gray", name: "Gray", order: 6 },
];

export function tagDefinition(id: string): TagDefinition | null {
  return TAG_DEFINITIONS.find((tag) => tag.id === id) ?? null;
}

/** Known tag ids only, in display order, without duplicates. */
export function sortTags(ids: readonly string[]): TagId[] {
  const known = new Set(
    ids.map((id) => tagDefinition(id)?.id).filter((id): id is TagId => !!id),
  );
  return TAG_DEFINITIONS.filter((tag) => known.has(tag.id)).map((tag) => tag.id);
}

/**
 * `tag:Blue` (any case, by id or name) asks for the Blue tag. Only a query
 * that is exactly one tag filter becomes a tag search; anything else stays a
 * normal file-name search.
 */
export function parseTagQuery(query: string): TagId | null {
  const match = query.trim().match(/^tag:\s*([A-Za-z]+)$/i);
  if (!match) return null;
  const wanted = match[1].toLowerCase();
  return TAG_DEFINITIONS.find((tag) => tag.id === wanted || tag.name.toLowerCase() === wanted)?.id ?? null;
}

export function tagQuery(id: TagId): string {
  return `tag:${tagDefinition(id)?.name ?? id}`;
}
