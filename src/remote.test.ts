import { commandClaimsOwnership, remoteChangesRequest, remoteLoginRequest, remoteWriteRequest } from "./remote.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

// Phase 6.2: requests learn only whether Rust holds a remote session.
const signedIn = true;
const drive = "drv_0123456789abcdef";
const generation = "gen_0123456789abcdef";
const operation = `op_${"12".repeat(16)}`;

test("remote login does not send a principal or owner", () => {
  const login = remoteLoginRequest("Mallard", "correct-horse");
  assert("command" in login && login.command === "remote_login", "login");
  if ("command" in login && login.command === "remote_login") {
    assert(login.username === "mallard", "normalized");
    assert(commandClaimsOwnership(login) === false, "no owner");
  }
  assert("error" in remoteLoginRequest("no", "correct-horse"), "short name");
});

test("remote write carries a revision and not an owner", () => {
  const request = remoteWriteRequest({
    signedIn,
    driveId: drive,
    relativePath: "Notes/kept.txt",
    expectedGeneration: generation,
    expectedVersionId: "ver_0123456789abcdef",
    operationId: operation,
  });
  assert("command" in request, "write");
  if ("command" in request && request.command === "remote_write_file") {
    assert(request.expectedGeneration === generation, "revision");
    assert(commandClaimsOwnership(request) === false, "no owner field");
    assert(!JSON.stringify(request).includes("pr_"), "no principal id");
    assert(!/session|ses_/i.test(JSON.stringify(request)), "no remote session in the request");
  }
  assert(
    "error" in remoteWriteRequest({
      signedIn,
      driveId: drive,
      relativePath: "../secret",
      expectedGeneration: generation,
      expectedVersionId: "",
      operationId: operation,
    }),
    "traversal",
  );
  assert(
    "error" in remoteWriteRequest({
      signedIn: false,
      driveId: drive,
      relativePath: "notes.txt",
      expectedGeneration: generation,
      expectedVersionId: "",
      operationId: operation,
    }),
    "signed out: no request",
  );
});

test("remote changes reject an agent and an absolute path", () => {
  const request = remoteChangesRequest({
    signedIn,
    driveId: drive,
    relativePath: "Notes",
    cursor: "abc",
  });
  assert("command" in request && request.command === "remote_list_changes", "changes");
  assert(commandClaimsOwnership(request) === false, "no owner");
  assert(!/session|ses_/i.test(JSON.stringify(request)), "no remote session in the request");
  assert("error" in remoteChangesRequest({ signedIn: false, driveId: drive }), "signed out");
  assert("error" in remoteChangesRequest({ signedIn, driveId: drive, actor: "agent" }), "agent");
  assert(
    "error" in remoteChangesRequest({ signedIn, driveId: drive, relativePath: "/etc/passwd" }),
    "absolute path",
  );
});

console.log(`\n${passed} remote drive client tests passed`);
