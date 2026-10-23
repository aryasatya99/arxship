import {
  canApplyListingRefresh,
  commitNavigation,
  createNavigationSession,
  initialHistory,
} from "./navigation.ts";
import {
  applyVersionRestore,
  beginVersionRequest,
  createVersionSession,
  failVersionHistory,
  formatVersionSize,
  formatVersionTime,
  isCurrentVersionRequest,
  openVersionHistory,
  requestStoresHostPath,
  versionHistoryEligible,
  versionListRequest,
  versionPreview,
  versionReadRequest,
  versionRestoreRequest,
  versionRows,
  versionsAfterRestore,
  currentFileNotice,
  restoreDialog,
  versionStatusRequest,
  versionRetentionText,
  versionStorageText,
  autoCleanupText,
  canCleanUp,
  cleanupConfirmText,
  cleanupDoneText,
  retentionPreviewText,
  type VersionRetention,
  RESTORE_STALE_MESSAGE,
  type FileVersion,
  type VersionTarget,
} from "./versions.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

const driveFile: VersionTarget = {
  viewLocation: "drive",
  itemLocation: "drive",
  kind: "file",
  relativePath: "Documents/notes.txt",
};

function version(id: string, text: string, unix: number): FileVersion {
  return {
    id,
    sha256: text,
    size_bytes: text.length,
    created_unix: unix,
  };
}

test("version history opens for a drive file and leaves history alone", () => {
  const history = commitNavigation(
    initialHistory(),
    { location: "drive", relativePath: "Documents" },
    true,
  );
  if (!history) throw new Error("navigation failed");
  const opened = openVersionHistory(["notes.txt"], history);
  const request = versionListRequest(driveFile);

  assert(versionHistoryEligible(driveFile), "drive file is eligible");
  assert("command" in request, "list request is valid");
  if ("command" in request) {
    assert(request.command === "list_file_versions", "lists versions");
    assert(request.location === "drive", "drive location");
    assert(request.relativePath === "Documents/notes.txt", "selected file");
    assert(requestStoresHostPath(request) === false, "no host path");
  }
  assert(opened.history === history, "opening does not replace history");
  assert(opened.history.back.length === 1, "back stack stays");
  assert(opened.navigations === 0, "opening does not navigate");
  assert(opened.view.join() === "notes.txt", "grid stays");
});

test("version history stays hidden for other locations and folders", () => {
  const blocked: VersionTarget[] = [
    { ...driveFile, viewLocation: "documents", itemLocation: "documents" },
    { ...driveFile, viewLocation: "downloads", itemLocation: "downloads" },
    { ...driveFile, viewLocation: "trash", itemLocation: "trash" },
    { ...driveFile, viewLocation: "recents", itemLocation: "drive" },
    { ...driveFile, viewLocation: "this-mac", itemLocation: "this-mac" },
    { ...driveFile, kind: "folder", relativePath: "Documents" },
    { ...driveFile, relativePath: "../secret.txt" },
    { ...driveFile, relativePath: "/etc/passwd" },
  ];

  for (const target of blocked) {
    assert(versionHistoryEligible(target) === false, target.viewLocation);
    assert("error" in versionListRequest(target), "request is refused");
  }
});

test("a stale version response does not replace the newer file", () => {
  const session = createVersionSession();
  const first = beginVersionRequest(session);
  const second = beginVersionRequest(session);
  const current = ["b.txt"];
  const incoming = ["a.txt"];
  const shown = isCurrentVersionRequest(session, first) ? incoming : current;

  assert(isCurrentVersionRequest(session, first) === false, "file A is stale");
  assert(isCurrentVersionRequest(session, second), "file B is current");
  assert(shown.join() === "b.txt", "stale list is ignored");
});

test("version list marks the newest version as current", () => {
  const rows = versionRows([
    version("v1", "one", 1_700_000_000),
    version("v2", "two", 1_700_000_100),
    version("v3", "three", 1_700_000_200),
  ]);

  assert(rows.map((row) => row.id).join() === "v3,v2,v1", "newest first");
  assert(rows[0]?.current === true, "v3 is current");
  assert(rows[1]?.current === false, "v2 is not current");
  assert(rows[2]?.current === false, "v1 is not current");
  assert(formatVersionSize(4) === "4 B", "size uses the stored byte count");
  const when = new Date(1_700_000_000 * 1000);
  const expectedTime = `${when.getFullYear()}-${String(when.getMonth() + 1).padStart(2, "0")}-${String(when.getDate()).padStart(2, "0")} ${String(when.getHours()).padStart(2, "0")}:${String(when.getMinutes()).padStart(2, "0")}`;
  assert(
    formatVersionTime(1_700_000_000) === expectedTime,
    "timestamp comes from created_unix",
  );
});

test("text versions preview a bounded excerpt and binaries do not", () => {
  const text = versionPreview(
    "notes.txt",
    new TextEncoder().encode("ARXSHIP_VERSION_PREVIEW"),
  );
  const long = versionPreview(
    "notes.txt",
    new TextEncoder().encode("x".repeat(2_000)),
  );
  const binary = versionPreview("photo.png", Uint8Array.from([0, 1, 2, 255]));

  assert(text.kind === "text" && text.text === "ARXSHIP_VERSION_PREVIEW", "text preview");
  assert(long.kind === "text" && long.truncated, "long text is truncated");
  if (long.kind === "text") {
    assert(long.text.length <= 601, "preview stays bounded");
  }
  assert(binary.kind === "binary", "binary bytes stay out of the preview");
});

test("restore requests the selected version and refreshes without navigating", () => {
  const history = commitNavigation(
    initialHistory(),
    { location: "drive", relativePath: "Documents" },
    true,
  );
  if (!history) throw new Error("navigation failed");
  const session = createNavigationSession();
  const request = versionRestoreRequest(driveFile, "v1", "a".repeat(64), false);
  const planned = applyVersionRestore(history, session);

  assert("command" in request, "restore request is valid");
  if ("command" in request) {
    assert(request.command === "restore_file_version", "restore command");
    assert(request.versionId === "v1", "selected version");
    assert(requestStoresHostPath(request) === false, "restore has no blob path");
  }
  assert(planned.history === history, "restore keeps the history object");
  assert(planned.navigations === 0, "restore does not navigate");
  assert(
    canApplyListingRefresh(session, planned.refresh, history),
    "refresh matches the current folder",
  );
  assert(history.current.relativePath === "Documents", "folder stays");

  const previous = [
    version("v1", "one", 1),
    version("v2", "two", 2),
    version("v3", "three", 3),
  ];
  const next = versionsAfterRestore(previous, version("v4", "one", 4));
  const rows = versionRows(next);

  assert(next.length === 4, "restore appends v4");
  assert(next[0]?.id === "v1" && next[0].sha256 === "one", "v1 stays");
  assert(next[2]?.id === "v3", "v3 stays");
  assert(rows[0]?.id === "v4" && rows[0].current, "v4 is current");
});

test("a failed version request preserves the grid, history, and selection", () => {
  const history = initialHistory();
  const failed = failVersionHistory(["notes.txt"], history, "notes.txt");
  const read = versionReadRequest(driveFile, "../v1");

  assert(failed.view.join() === "notes.txt", "grid stays");
  assert(failed.history === history, "history stays");
  assert(failed.selected === "notes.txt", "selection stays");
  assert(failed.navigations === 0, "failure does not navigate");
  assert("error" in read, "bad version id is refused");
});

test("a file modified outside ARXSHIP is not labeled with the newest version", () => {
  const versions = [version("v1", "a", 1), version("v2", "b", 2), version("v3", "c", 3)];
  const outside = versionRows(versions, "modified_outside");
  const matching = versionRows(versions, "current");

  assert(outside.every((row) => !row.current), "no version is Current when bytes differ");
  assert(outside[0]?.id === "v3", "newest recorded version is still listed");
  assert(matching[0]?.id === "v3" && matching[0].current, "matching file keeps Current");
  assert(
    currentFileNotice("modified_outside").join(" | ") ===
      "Current file — modified outside ARXSHIP | Not recorded in Version History",
    "modified-outside notice",
  );
  assert(currentFileNotice("current").length === 0, "no notice when the file matches");

  const latest = restoreDialog("modified_outside", "v3");
  assert(latest.kind === "confirm", "the newest recorded version stays restorable");
});

test("every restore is confirmed and capture is explicit", () => {
  const normal = restoreDialog("current", "v1");
  const outside = restoreDialog("modified_outside", "v2");
  const large = restoreDialog("too_large", "v2");

  assert(normal.kind === "confirm", "normal restore asks");
  if (normal.kind === "confirm") {
    assert(normal.message === "The current file will be replaced with this version.", "normal text");
    assert(normal.confirmLabel === "Restore", "normal label");
    assert(normal.captureCurrent === false, "normal restore does not capture");
  }

  assert(outside.kind === "confirm", "external change asks");
  if (outside.kind === "confirm") {
    assert(outside.title === "This file was changed outside ARXSHIP.", "outside title");
    assert(outside.message.includes("save the current file as a new version first"), "outside text");
    assert(outside.confirmLabel === "Save Current & Restore", "outside label");
    assert(outside.captureCurrent === true, "outside restore captures");
  }

  assert(large.kind === "blocked", "a file too large to save cannot be restored over");
  assert(restoreDialog("unrecorded", "v1").kind === "blocked", "no history, no restore");

  const everything = JSON.stringify([
    normal,
    outside,
    large,
    restoreDialog("unrecorded", "v1"),
  ]).toLowerCase();
  assert(!everything.includes("anyway"), "there is no Restore Anyway");
});

test("restore sends the live-file hash and an explicit capture flag", () => {
  const sha = "0123456789abcdef".repeat(4);
  const capture = versionRestoreRequest(driveFile, "v2", sha, true);
  const plain = versionRestoreRequest(driveFile, "v2", sha, false);

  assert("command" in capture, "capture request is valid");
  if ("command" in capture) {
    assert(capture.command === "restore_file_version", "restore command");
    assert(capture.expectedCurrentSha256 === sha, "hash token is sent");
    assert(capture.captureCurrent === true, "capture is explicit");
    assert(requestStoresHostPath(capture) === false, "no host path");
  }
  assert("command" in plain && plain.captureCurrent === false, "no capture unless asked");

  for (const stale of ["", "abc", "Z".repeat(64), sha.toUpperCase()]) {
    const refused = versionRestoreRequest(driveFile, "v2", stale, true);
    assert("error" in refused && refused.error === RESTORE_STALE_MESSAGE, "missing or bad token is refused");
  }

  const status = versionStatusRequest(driveFile);
  assert("command" in status && status.command === "file_version_status", "status command");
});

test("version storage reads as space, versions and files", () => {
  assert(versionStorageText({ files: 0, versions: 0, bytes: 0 }) === "No versions are stored yet.", "empty");
  assert(versionStorageText({ files: 1, versions: 1, bytes: 512 }) === "Versions use 512 bytes: 1 version of 1 file.", "singular");
  assert(
    versionStorageText({ files: 31, versions: 240, bytes: 12_345_678 }) === "Versions use 12.3 MB: 240 versions of 31 files.",
    "plural",
  );
});

test("the clean-up preview and confirmation say what would go, and that it is permanent", () => {
  const base: VersionRetention = {
    files: 2, versions: 59, bytes: 3_000_000, removable_versions: 54, removable_blobs: 52, removable_bytes: 2_100_000,
    blocked: "", auto_cleanup: false, auto_since_unix: 0, max_versions: 50, max_age_days: 30,
  };
  assert(
    retentionPreviewText(base) ===
      "54 old versions (2.1 MB) would be removed by the 50 versions / 30 days rule. Nothing is removed until you choose Clean Up.",
    "preview",
  );
  assert(canCleanUp(base), "can clean up");
  const confirm = cleanupConfirmText(base);
  assert(confirm.startsWith("Permanently remove 54 old versions (2.1 MB)?") && confirm.includes("cannot be undone"), "permanent");
  assert(confirm.includes("Back Up"), "suggests a backup");
  const none = { ...base, removable_versions: 0, removable_blobs: 0, removable_bytes: 0 };
  assert(retentionPreviewText(none) === "No versions would be removed by the 50 versions / 30 days rule.", "nothing");
  assert(!canCleanUp(none), "nothing to clean");
  const blocked = { ...base, blocked: "A merge is still being finished." };
  assert(retentionPreviewText(blocked) === "A merge is still being finished." && !canCleanUp(blocked), "blocked");
  assert(cleanupDoneText(1, 2) === "Removed 1 old version (2 bytes).", "done");
  assert(
    versionRetentionText(base) ===
      "Clean Up keeps up to 50 versions per file, none older than 30 days. The newest version and restored or merged versions are always kept.",
    "rule",
  );
  assert(autoCleanupText(base) === "Off: versions are never removed automatically.", "auto off");
  const on = autoCleanupText({ ...base, auto_cleanup: true, auto_since_unix: Date.UTC(2026, 9, 23, 12) / 1000 });
  assert(on.startsWith("On: versions made since Oct 23, 2026") && on.includes("Older versions are removed only by Clean Up."), "auto on");
});

console.log(`\n${passed} version tests passed`);
