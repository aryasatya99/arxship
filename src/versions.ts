import {
  beginListingRefresh,
  isLogicalRelativePath,
  type HistoryStacks,
  type NavigationSession,
} from "./navigation.ts";

export const VERSION_PREVIEW_CHARS = 600;
export const VERSION_PREVIEW_BYTES = 8192;

const TEXT_EXTENSIONS = new Set([
  "txt",
  "md",
  "markdown",
  "csv",
  "json",
  "py",
  "rs",
  "ts",
  "tsx",
  "js",
  "jsx",
  "html",
  "css",
  "toml",
  "yml",
  "yaml",
  "log",
]);

export type FileVersion = {
  id: string;
  sha256: string;
  size_bytes: number;
  created_unix: number;
};

export type VersionTarget = {
  viewLocation: string;
  itemLocation: string;
  kind: string;
  relativePath: string;
};

export type VersionCommand = {
  command:
    | "list_file_versions"
    | "read_file_version"
    | "restore_file_version"
    | "file_version_status";
  location: "drive";
  relativePath: string;
  versionId?: string;
  expectedCurrentSha256?: string;
  captureCurrent?: boolean;
};

/**
 * The live file compared with its newest recorded version.
 * `current`: same bytes. `modified_outside`: changed outside ARXSHIP.
 * `unrecorded`: no history. `too_large`: cannot be saved as a version.
 */
export type VersionState = "current" | "modified_outside" | "unrecorded" | "too_large";

export type VersionStatus = {
  state: VersionState;
  latest_id: string;
  current_sha256: string;
  size_bytes: number;
};

export type RestoreOutcome = {
  status: "restored" | "unchanged";
  version: FileVersion;
  captured: FileVersion | null;
};

export type RestoreDialog =
  | {
      kind: "confirm";
      title: string;
      message: string;
      confirmLabel: "Restore" | "Save Current & Restore";
      captureCurrent: boolean;
    }
  | { kind: "blocked"; message: string };

export const RESTORE_STALE_MESSAGE =
  "The file changed after Version History was opened. Reload Version History before restoring.";

export type VersionRow = {
  id: string;
  sizeBytes: number;
  createdUnix: number;
  current: boolean;
};

export type VersionPreview =
  | { kind: "text"; text: string; truncated: boolean }
  | { kind: "binary" };

export type VersionSession = { token: number };

export function createVersionSession(): VersionSession {
  return { token: 0 };
}

export function beginVersionRequest(session: VersionSession): number {
  session.token += 1;
  return session.token;
}

export function isCurrentVersionRequest(
  session: VersionSession,
  token: number,
): boolean {
  return session.token === token;
}

export function versionHistoryEligible(target: VersionTarget): boolean {
  if (target.viewLocation !== "drive" || target.itemLocation !== "drive") {
    return false;
  }

  if (target.kind !== "file") return false;
  if (!target.relativePath) return false;

  return isLogicalRelativePath(target.relativePath);
}

function versionCommand(
  command: VersionCommand["command"],
  target: VersionTarget,
  versionId?: string,
): VersionCommand | { error: string } {
  if (!versionHistoryEligible(target)) {
    return { error: "Version history is available for ARXSHIP Drive files" };
  }

  if (versionId !== undefined && !/^v[1-9][0-9]*$/.test(versionId)) {
    return { error: "Version id is invalid" };
  }

  return {
    command,
    location: "drive",
    relativePath: target.relativePath,
    ...(versionId === undefined ? {} : { versionId }),
  };
}

export function versionListRequest(
  target: VersionTarget,
): VersionCommand | { error: string } {
  return versionCommand("list_file_versions", target);
}

export function versionReadRequest(
  target: VersionTarget,
  versionId: string,
): VersionCommand | { error: string } {
  return versionCommand("read_file_version", target, versionId);
}

export function versionStatusRequest(
  target: VersionTarget,
): VersionCommand | { error: string } {
  return versionCommand("file_version_status", target);
}

/**
 * A restore carries the live-file hash the panel showed, and says
 * explicitly whether externally modified bytes may be saved first.
 */
export function versionRestoreRequest(
  target: VersionTarget,
  versionId: string,
  expectedCurrentSha256: string,
  captureCurrent: boolean,
): VersionCommand | { error: string } {
  if (!/^[0-9a-f]{64}$/.test(expectedCurrentSha256)) {
    return { error: RESTORE_STALE_MESSAGE };
  }

  const request = versionCommand("restore_file_version", target, versionId);

  if ("error" in request) return request;

  return { ...request, expectedCurrentSha256, captureCurrent };
}

/** The confirmation every restore needs. There is no overwrite-anyway path. */
export function restoreDialog(state: VersionState, versionId: string): RestoreDialog {
  if (state === "current") {
    return {
      kind: "confirm",
      title: `Restore ${versionId}?`,
      message: "The current file will be replaced with this version.",
      confirmLabel: "Restore",
      captureCurrent: false,
    };
  }

  if (state === "modified_outside") {
    return {
      kind: "confirm",
      title: "This file was changed outside ARXSHIP.",
      message: `ARXSHIP will save the current file as a new version first, then restore ${versionId}.`,
      confirmLabel: "Save Current & Restore",
      captureCurrent: true,
    };
  }

  if (state === "too_large") {
    return {
      kind: "blocked",
      message:
        "This file was changed outside ARXSHIP and is too large to save as a version. Copy the current file somewhere safe before restoring.",
    };
  }

  return { kind: "blocked", message: "This file has no version to restore." };
}

/** Banner for a live file that is not the newest recorded version. */
export function currentFileNotice(state: VersionState): string[] {
  if (state === "modified_outside") {
    return ["Current file — modified outside ARXSHIP", "Not recorded in Version History"];
  }

  if (state === "too_large") {
    return [
      "Current file — modified outside ARXSHIP",
      "Too large to save in Version History",
    ];
  }

  return [];
}

export function requestStoresHostPath(request: VersionCommand): boolean {
  const text = `${request.location}\n${request.relativePath}\n${request.versionId ?? ""}`;

  return (
    text.includes("/Users") ||
    text.includes("/home") ||
    text.includes("/private") ||
    text.includes("/Volumes") ||
    text.includes("versions/blobs") ||
    text.includes("\\") ||
    request.relativePath.startsWith("/")
  );
}

/**
 * Newest version first. The newest version is labeled current only when
 * the live file still holds its bytes.
 */
export function versionRows(
  versions: FileVersion[],
  state: VersionState = "current",
): VersionRow[] {
  const latest = versions[versions.length - 1]?.id;

  return [...versions].reverse().map((version) => ({
    id: version.id,
    sizeBytes: version.size_bytes,
    createdUnix: version.created_unix,
    current: state === "current" && version.id === latest,
  }));
}

export function versionsAfterRestore(
  previous: FileVersion[],
  created: FileVersion,
): FileVersion[] {
  const latest = previous[previous.length - 1];

  if (latest && latest.id === created.id && latest.sha256 === created.sha256) {
    return previous;
  }

  return [...previous, created];
}

/** Space used by Version History after retention (`version_storage`). */
export interface VersionStorage {
  files: number;
  versions: number;
  bytes: number;
  max_versions: number;
  max_age_days: number;
}

function sizeText(bytes: number): string {
  if (bytes < 1000) return `${bytes} bytes`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1000;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit += 1;
  }
  return `${value >= 100 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

export function versionStorageText(usage: VersionStorage): string {
  if (usage.versions === 0) return "No versions are stored yet.";
  const versions = usage.versions === 1 ? "1 version" : `${usage.versions} versions`;
  const files = usage.files === 1 ? "1 file" : `${usage.files} files`;
  return `Versions use ${sizeText(usage.bytes)}: ${versions} of ${files}.`;
}

export function versionRetentionText(usage: Pick<VersionStorage, "max_versions" | "max_age_days">): string {
  return (
    `Each file keeps up to ${usage.max_versions} versions, none older than ${usage.max_age_days} days. ` +
    "The newest version and restored or merged versions are always kept."
  );
}

export function formatVersionSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;

  const kb = bytes / 1024;

  if (kb < 1024) return `${kb.toFixed(kb < 10 ? 1 : 0)} KB`;

  return `${(kb / 1024).toFixed(1)} MB`;
}

export function formatVersionTime(unix: number): string {
  const date = new Date(unix * 1000);
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  const hours = String(date.getHours()).padStart(2, "0");
  const minutes = String(date.getMinutes()).padStart(2, "0");

  return `${date.getFullYear()}-${month}-${day} ${hours}:${minutes}`;
}

function textExtension(filename: string): boolean {
  const extension = filename.split(".").pop()?.toLowerCase() ?? "";
  return TEXT_EXTENSIONS.has(extension);
}

export function versionPreview(filename: string, bytes: Uint8Array): VersionPreview {
  const sample = bytes.subarray(0, VERSION_PREVIEW_BYTES);

  if (!textExtension(filename) || sample.includes(0)) {
    return { kind: "binary" };
  }

  let text: string;

  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(sample);
  } catch {
    return { kind: "binary" };
  }

  const truncated =
    bytes.length > sample.length || text.length > VERSION_PREVIEW_CHARS;

  return {
    kind: "text",
    truncated,
    text:
      text.length > VERSION_PREVIEW_CHARS
        ? `${text.slice(0, VERSION_PREVIEW_CHARS)}…`
        : text,
  };
}

export function openVersionHistory<T>(
  view: T,
  history: HistoryStacks,
): { view: T; history: HistoryStacks; navigations: 0 } {
  return { view, history, navigations: 0 };
}

export function failVersionHistory<T, S>(
  view: T,
  history: HistoryStacks,
  selected: S,
): { view: T; history: HistoryStacks; selected: S; navigations: 0 } {
  return { view, history, selected, navigations: 0 };
}

export function applyVersionRestore(
  history: HistoryStacks,
  session: NavigationSession,
): {
  history: HistoryStacks;
  refresh: ReturnType<typeof beginListingRefresh>;
  navigations: 0;
} {
  return {
    history,
    refresh: beginListingRefresh(session, history.current),
    navigations: 0,
  };
}
