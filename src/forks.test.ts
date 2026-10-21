import { commitNavigation, initialHistory } from "./navigation.ts";
import {
  beginForkRequest,
  createForkRequest,
  createForkSession,
  deleteForkRequest,
  failFork,
  forkEligible,
  forkScopeLabel,
  isCurrentForkRequest,
  openForkPanel,
  readForkRequest,
  requestStoresHostPath,
  type ForkTarget,
} from "./forks.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

// Phase 6: builders learn only whether Rust holds a session, never the token.
const signedIn = true;
let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

const driveFile: ForkTarget = {
  viewLocation: "drive",
  itemLocation: "drive",
  kind: "file",
  relativePath: "Documents/notes.txt",
};

test("create fork uses the selected drive file and does not navigate", () => {
  const history = commitNavigation(
    initialHistory(),
    { location: "drive", relativePath: "Documents" },
    true,
  );
  if (!history) throw new Error("navigation failed");
  const opened = openForkPanel(["notes.txt"], history);
  const request = createForkRequest(driveFile, signedIn);

  assert(forkEligible(driveFile), "drive file can be forked");
  assert("command" in request, "create request is valid");
  if ("command" in request) {
    assert(request.command === "create_fork", "create command");
    assert(!("sessionToken" in request), "no session token");
    assert(request.location === "drive", "drive location");
    assert(request.relativePath === "Documents/notes.txt", "selected file");
    assert(request.versionId === "", "current snapshot");
    assert(requestStoresHostPath(request) === false, "no host path");
  }
  assert(opened.history === history, "opening does not replace history");
  assert(opened.navigations === 0, "opening does not navigate");
  assert(opened.view.join() === "notes.txt", "grid stays");
  assert(forkScopeLabel("file") === "File snapshot", "file fork label");
  assert(forkScopeLabel("folder") === "Folder snapshot", "folder fork label");
});

test("fork stays hidden outside ARXSHIP Drive", () => {
  const blocked: ForkTarget[] = [
    { ...driveFile, viewLocation: "documents", itemLocation: "documents" },
    { ...driveFile, viewLocation: "downloads", itemLocation: "downloads" },
    { ...driveFile, viewLocation: "trash", itemLocation: "trash" },
    { ...driveFile, viewLocation: "recents", itemLocation: "drive" },
    { ...driveFile, viewLocation: "this-mac", itemLocation: "this-mac" },
    { ...driveFile, relativePath: "../secret.txt" },
    { ...driveFile, relativePath: "/etc/passwd" },
  ];

  for (const target of blocked) {
    assert(forkEligible(target) === false, target.viewLocation);
    assert("error" in createForkRequest(target), "request is refused");
  }

  assert(
    forkEligible({ ...driveFile, kind: "folder", relativePath: "Documents" }),
    "drive folder can be forked",
  );
});

test("a stale fork response does not replace the newer item", () => {
  const session = createForkSession();
  const first = beginForkRequest(session);
  const second = beginForkRequest(session);
  const shown = isCurrentForkRequest(session, first) ? "a.txt" : "b.txt";

  assert(isCurrentForkRequest(session, first) === false, "first fork is stale");
  assert(isCurrentForkRequest(session, second), "second fork is current");
  assert(shown === "b.txt", "stale fork is ignored");
});

test("fork read and discard stay on logical ids", () => {
  const history = initialHistory();
  const read = readForkRequest("fk_0123456789abcdef", "report.txt", signedIn);
  const discard = deleteForkRequest("fk_0123456789abcdef", signedIn);
  const failed = failFork(["notes.txt"], history, "notes.txt");

  assert("command" in read && read.command === "read_fork_item", "read command");
  if ("command" in read) {
    assert(read.forkId === "fk_0123456789abcdef", "fork id");
    assert(!("sessionToken" in read), "read has no session token");
    assert(read.relativePath === "report.txt", "fork-relative path");
    assert(requestStoresHostPath(read) === false, "read has no host path");
  }
  assert("command" in discard && discard.command === "delete_fork", "discard command");
  assert("error" in readForkRequest("../fk", "report.txt"), "bad fork id");
  assert("error" in readForkRequest("fk_0123456789abcdef", "../secret"), "bad fork path");
  assert(failed.view.join() === "notes.txt", "grid stays");
  assert(failed.history === history, "history stays");
  assert(failed.selected === "notes.txt", "selection stays");
  assert(failed.navigations === 0, "failure does not navigate");
});

console.log(`\n${passed} fork tests passed`);
