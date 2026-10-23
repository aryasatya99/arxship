/**
 * Finder-style "Group By" for a listing: by kind, date modified, tags, or
 * (for search and tag results, which span folders) the enclosing folder.
 * Grouping runs on the listing the window already holds; one pass, no
 * extra reads. Within a group the listing's own order is kept.
 */

import { TAG_DEFINITIONS, type TagId } from "./tags.ts";

export type GroupBy = "none" | "kind" | "date" | "tags" | "folder";

export const GROUP_BY_OPTIONS: readonly { id: GroupBy; label: string }[] = [
  { id: "none", label: "None" },
  { id: "kind", label: "Kind" },
  { id: "date", label: "Date Modified" },
  { id: "tags", label: "Tags" },
  { id: "folder", label: "Folder" },
];

export type GroupableItem = {
  name: string;
  relative_path: string;
  kind: "folder" | "file";
  modified_unix: number;
};

export type ItemGroup<T> = { key: string; label: string; items: T[] };

export function parseGroupBy(value: string | null | undefined): GroupBy | null {
  return GROUP_BY_OPTIONS.some((option) => option.id === value) ? (value as GroupBy) : null;
}

/** "Folder" only means something where results come from many folders. */
export function groupByAllowed(groupBy: GroupBy, spansFolders: boolean): boolean {
  return groupBy !== "folder" || spansFolders;
}

const KINDS: readonly { key: string; label: string; extensions: readonly string[] }[] = [
  { key: "document", label: "Documents", extensions: ["pdf", "doc", "docx", "txt", "text", "md", "markdown", "rtf", "pages", "odt", "log"] },
  { key: "spreadsheet", label: "Spreadsheets", extensions: ["xlsx", "xls", "xlsm", "csv", "tsv", "numbers", "ods"] },
  { key: "presentation", label: "Presentations", extensions: ["pptx", "ppt", "key", "odp"] },
  { key: "image", label: "Images", extensions: ["png", "jpg", "jpeg", "gif", "heic", "heif", "webp", "tif", "tiff", "bmp", "svg", "psd", "ai"] },
  { key: "movie", label: "Movies", extensions: ["mp4", "mov", "m4v", "avi", "mkv", "prproj"] },
  { key: "music", label: "Music", extensions: ["mp3", "m4a", "wav", "aac", "flac", "aiff"] },
  { key: "archive", label: "Archives", extensions: ["zip", "tar", "gz", "tgz", "7z", "rar", "dmg"] },
  { key: "code", label: "Code", extensions: ["js", "ts", "tsx", "jsx", "py", "rs", "swift", "go", "java", "c", "h", "cpp", "html", "css", "json", "yaml", "yml", "toml", "sh"] },
];
const KIND_ORDER = ["folder", ...KINDS.map((kind) => kind.key), "other"];

function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

export function kindGroup(item: Pick<GroupableItem, "name" | "kind">): { key: string; label: string } {
  if (item.kind === "folder") return { key: "folder", label: "Folders" };
  const extension = extensionOf(item.name);
  const kind = KINDS.find((candidate) => candidate.extensions.includes(extension));
  return kind ? { key: kind.key, label: kind.label } : { key: "other", label: "Other" };
}

const DAY = 24 * 60 * 60 * 1000;

function startOfDay(date: Date): number {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
}

const MONTH_LABELS = new Map<string, string>();

/** "September 2026". Formatting a date is slow; each month is formatted once. */
function monthLabel(date: Date): string {
  const key = `${date.getFullYear()}-${date.getMonth()}`;
  let label = MONTH_LABELS.get(key);
  if (label === undefined) {
    label = date.toLocaleString("en-US", { month: "long", year: "numeric" });
    MONTH_LABELS.set(key, label);
  }
  return label;
}

/** Today, Yesterday, Previous 7 Days, Previous 30 Days, then by month (local time). */
export function dateGroup(modifiedUnix: number, now: Date): { key: string; label: string; rank: number } {
  if (!modifiedUnix) return { key: "unknown", label: "Unknown Date", rank: Number.MAX_SAFE_INTEGER };
  const modified = new Date(modifiedUnix * 1000);
  const today = startOfDay(now);
  const day = startOfDay(modified);
  if (day >= today) return { key: "today", label: "Today", rank: 0 };
  if (day >= today - DAY) return { key: "yesterday", label: "Yesterday", rank: 1 };
  if (day >= today - 7 * DAY) return { key: "week", label: "Previous 7 Days", rank: 2 };
  if (day >= today - 30 * DAY) return { key: "month", label: "Previous 30 Days", rank: 3 };
  const label = monthLabel(modified);
  const months = (now.getFullYear() - modified.getFullYear()) * 12 + (now.getMonth() - modified.getMonth());
  return { key: `${modified.getFullYear()}-${modified.getMonth() + 1}`, label, rank: 4 + Math.max(0, months) };
}

export function folderGroup(relativePath: string, rootLabel: string): { key: string; label: string } {
  const parent = relativePath.split("/").slice(0, -1).join("/");
  // The whole path: two folders can share a name.
  return { key: parent, label: parent || rootLabel };
}

/**
 * Split `items` into groups. An item with several tags appears under each
 * of them, as in Finder; untagged items come last under "No Tags".
 */
export function groupItems<T extends GroupableItem>(
  items: readonly T[],
  groupBy: GroupBy,
  context: { now: Date; tagsOf: (path: string) => readonly TagId[]; rootLabel: string },
): ItemGroup<T>[] {
  if (groupBy === "none") return [{ key: "all", label: "", items: [...items] }];

  const groups = new Map<string, ItemGroup<T> & { rank: number }>();
  const add = (key: string, label: string, rank: number, item: T) => {
    let group = groups.get(key);
    if (!group) {
      group = { key, label, items: [], rank };
      groups.set(key, group);
    }
    group.items.push(item);
  };

  for (const item of items) {
    if (groupBy === "kind") {
      const kind = kindGroup(item);
      add(kind.key, kind.label, KIND_ORDER.indexOf(kind.key), item);
    } else if (groupBy === "date") {
      const date = dateGroup(item.modified_unix, context.now);
      add(date.key, date.label, date.rank, item);
    } else if (groupBy === "tags") {
      const tags = context.tagsOf(item.relative_path);
      if (tags.length === 0) add("untagged", "No Tags", TAG_DEFINITIONS.length, item);
      for (const tag of tags) {
        const definition = TAG_DEFINITIONS.find((candidate) => candidate.id === tag);
        if (definition) add(definition.id, definition.name, definition.order, item);
      }
    } else {
      const folder = folderGroup(item.relative_path, context.rootLabel);
      add(`folder:${folder.key}`, folder.label, 0, item);
    }
  }

  const sorted = [...groups.values()];
  sorted.sort((left, right) =>
    groupBy === "folder" ? left.key.localeCompare(right.key) : left.rank - right.rank,
  );
  return sorted.map(({ key, label, items }) => ({ key, label, items }));
}

/** Group header text: the name and how many items it holds. */
export function groupHeaderText(group: ItemGroup<unknown>): string {
  return `${group.label} · ${group.items.length}`;
}
