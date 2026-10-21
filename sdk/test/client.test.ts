import assert from "node:assert/strict";

import { ArxshipClient } from "../src/client.ts";
import {
  AuthenticationError,
  AuthorizationError,
  ConflictError,
  NotFoundError,
  RateLimitError,
  ServerError,
  ValidationError,
} from "../src/errors.ts";
import type { FetchLike } from "../src/client.ts";

type Call = { url: string; method: string; headers: Record<string, string>; body?: string | Uint8Array };

let passed = 0;

function test(name: string, fn: () => Promise<void> | void) {
  return Promise.resolve(fn()).then(() => {
    passed += 1;
    console.log("ok", name);
  });
}

function jsonResponse(status: number, body: unknown, headers: Record<string, string> = {}) {
  const encoded = JSON.stringify(body);
  return {
    status,
    headers: { get: (name: string) => headers[name.toLowerCase()] ?? null },
    text: async () => encoded,
    arrayBuffer: async () => new TextEncoder().encode(encoded).buffer,
  };
}

function bytesResponse(status: number, bytes: Uint8Array, headers: Record<string, string>) {
  return {
    status,
    headers: { get: (name: string) => headers[name.toLowerCase()] ?? null },
    text: async () => "",
    arrayBuffer: async () => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength),
  };
}

function errorBody(status: number, code: string, message: string) {
  return jsonResponse(status, { error: { code, message, request_id: "req_0123456789abcdef" } });
}

const drive = {
  drive_id: "drv_0123456789abcdef",
  name: "Project",
  owner_id: "usr_0123456789abcdef",
  generation: "gen_0123456789abcdef",
  created_at: 10,
  updated_at: 11,
};

function route(calls: Call[]): FetchLike {
  return async (url, init) => {
    calls.push({ url, method: init.method, headers: init.headers, body: init.body });
    const path = new URL(url).pathname;
    if (path.endsWith("/auth/register")) {
      return jsonResponse(200, { user_id: "usr_0123456789abcdef" });
    }
    if (path.endsWith("/auth/login")) {
      const payload = JSON.parse(String(init.body));
      if (payload.password !== "correct-horse") {
        return errorBody(401, "authentication_failed", "Authentication failed");
      }
      return jsonResponse(200, {
        session_id: "ses_" + "ab".repeat(32),
        user_id: "usr_0123456789abcdef",
        expires_unix: 99,
      });
    }
    if (path.endsWith("/auth/logout")) {
      return jsonResponse(200, { status: "signed-out" });
    }
    if (!init.headers.Authorization) {
      return errorBody(401, "authentication_required", "Session is not valid");
    }
    if (path === `/api/v1/drives/${drive.drive_id}` && init.method === "GET") {
      return jsonResponse(200, drive);
    }
    if (path.endsWith("/drives") && init.method === "GET") {
      const cursor = new URL(url).searchParams.get("cursor");
      if (cursor === "%%%") {
        return errorBody(400, "invalid_request", "Page cursor is invalid");
      }
      if (cursor === "page-2") {
        return jsonResponse(200, { drives: [], next_cursor: null });
      }
      return jsonResponse(200, { drives: [drive], next_cursor: "page-2" });
    }
    if (path.endsWith("/drives") && init.method === "POST") {
      return jsonResponse(200, drive);
    }
    if (path.endsWith("/items")) {
      return jsonResponse(200, {
        drive_id: drive.drive_id,
        generation: drive.generation,
        items: [{ file_id: "fil_0123456789abcdef", name: "a.txt", relative_path: "a.txt", kind: "file", size_bytes: 5, version_id: "ver_0123456789abcdef" }],
        next_cursor: null,
      });
    }
    if (path.endsWith("/stat")) {
      return jsonResponse(200, {
        file_id: "fil_0123456789abcdef",
        name: "a.txt",
        relative_path: "a.txt",
        kind: "file",
        size_bytes: 5,
        version_id: "ver_0123456789abcdef",
        drive_id: drive.drive_id,
        generation: drive.generation,
      });
    }
    if (path.endsWith("/content") && init.method === "GET") {
      const requested = init.headers.Range;
      if (requested === "bytes=0-2") {
        return bytesResponse(206, new TextEncoder().encode("alp"), {
          "content-range": "bytes 0-2/5",
          "accept-ranges": "bytes",
          "content-length": "3",
          "x-arxship-generation": drive.generation,
          "x-arxship-version": "ver_0123456789abcdef",
        });
      }
      if (requested) {
        return errorBody(416, "invalid_request", "Range is invalid");
      }
      return bytesResponse(200, new TextEncoder().encode("alpha"), {
        "accept-ranges": "bytes",
        "x-arxship-generation": drive.generation,
        "x-arxship-version": "ver_0123456789abcdef",
      });
    }
    if (path.endsWith("/content") && init.method === "PUT") {
      if (init.headers["X-Arxship-Expected-Generation"] === "gen_stale") {
        return errorBody(409, "conflict", "Drive revision has changed");
      }
      if (init.headers["X-Arxship-Expected-Version"] === "ver_stale") {
        return errorBody(409, "conflict", "Drive revision has changed");
      }
      if (init.headers["Idempotency-Key"] === "op_" + "cd".repeat(16) && init.body instanceof Uint8Array && new TextDecoder().decode(init.body) === "other") {
        return errorBody(409, "conflict", "Operation id was already used");
      }
      return jsonResponse(200, {
        drive_id: drive.drive_id,
        file_id: "fil_0123456789abcdef",
        generation: "gen_1111111111111111",
        relative_path: "a.txt",
        version_id: "ver_0123456789abcdef",
        size_bytes: 5,
        created: true,
      });
    }
    if (path.endsWith("/folders") || path.endsWith("/rename") || path.endsWith("/move")) {
      return jsonResponse(200, {
        file_id: path.endsWith("/folders") ? "fld_0123456789abcdef" : "fil_0123456789abcdef",
        name: "b.txt",
        relative_path: "notes/b.txt",
        kind: path.endsWith("/folders") ? "folder" : "file",
        size_bytes: 0,
        version_id: null,
        drive_id: drive.drive_id,
        generation: "gen_2222222222222222",
      });
    }
    if (path.endsWith("/delete")) {
      return jsonResponse(200, { drive_id: drive.drive_id, generation: "gen_3333333333333333", relative_path: "a.txt", deleted: true });
    }
    if (path.endsWith("/versions") && init.method === "GET") {
      return jsonResponse(200, {
        drive_id: drive.drive_id,
        generation: drive.generation,
        relative_path: "a.txt",
        versions: [{ version_id: "ver_0123456789abcdef", size_bytes: 5, created_unix: 12, relative_path: "a.txt" }],
        next_cursor: null,
      });
    }
    if (path.includes("/versions/") && init.method === "GET") {
      return bytesResponse(200, new TextEncoder().encode("alpha"), {
        "x-arxship-generation": drive.generation,
        "x-arxship-version": "ver_0123456789abcdef",
      });
    }
    if (path.endsWith("/restore")) {
      return jsonResponse(200, {
        drive_id: drive.drive_id,
        file_id: "fil_0123456789abcdef",
        generation: "gen_4444444444444444",
        relative_path: "a.txt",
        version_id: "ver_5555555555555555",
        size_bytes: 5,
        created: true,
      });
    }
    return errorBody(500, "server_error", "The request could not be completed.");
  };
}

async function main() {
  await test("authentication register login logout and missing token", async () => {
    const calls: Call[] = [];
    const client = new ArxshipClient({ baseUrl: "https://api.example/base", fetch: route(calls) });
    const account = await client.register("mallard", "correct-horse");
    assert.equal(account.userId, "usr_0123456789abcdef");
    const session = await client.login("mallard", "correct-horse");
    assert.equal(session.sessionToken.startsWith("ses_"), true);
    assert.equal(client.sessionToken(), session.sessionToken);
    assert.equal(JSON.stringify(client).includes("correct-horse"), false);
    assert.equal(calls.some((call) => call.url.includes("correct-horse") || call.url.includes(session.sessionToken)), false);
    await client.logout();
    assert.equal(client.sessionToken(), null);
    const anonymous = new ArxshipClient({ baseUrl: "https://api.example", fetch: route(calls) });
    await assert.rejects(() => anonymous.listDrives(), AuthenticationError);
    await assert.rejects(() => client.login("mallard", "wrong-password-1"), AuthenticationError);
  });

  await test("drive file folder and version methods", async () => {
    const calls: Call[] = [];
    const client = new ArxshipClient({
      baseUrl: "https://api.example",
      sessionToken: "ses_" + "ab".repeat(32),
      fetch: route(calls),
    });
    const page = await client.listDrives();
    assert.equal(page.items[0]?.driveId, drive.drive_id);
    assert.equal(page.nextCursor, "page-2");
    const next = await client.listDrives({ cursor: page.nextCursor ?? "" });
    assert.deepEqual(next.items, []);
    assert.equal(calls.at(-1)?.url.includes("cursor=page-2"), true);
    const created = await client.createDrive("Project");
    assert.equal(created.name, "Project");
    assert.equal((await client.getDrive(created.driveId)).ownerId, drive.owner_id);
    const items = await client.listItems(created.driveId);
    assert.equal(items.items[0]?.fileId?.startsWith("fil_"), true);
    const stat = await client.stat(created.driveId, "a.txt");
    assert.equal(stat.kind, "file");
    const content = await client.read(created.driveId, "a.txt");
    assert.equal(new TextDecoder().decode(content.bytes), "alpha");
    const ranged = await client.readRange(created.driveId, "a.txt", 0, 2);
    assert.equal(new TextDecoder().decode(ranged.bytes), "alp");
    assert.equal(ranged.start, 0);
    assert.equal(ranged.end, 2);
    assert.equal(ranged.totalSize, 5);
    assert.equal(calls.some((call) => call.headers.Range === "bytes=0-2" && call.url.includes("Range=")), false);
    const written = await client.createFile(created.driveId, "a.txt", new TextEncoder().encode("alpha"), {
      expectedGeneration: created.generation,
    });
    assert.equal(written.versionId?.startsWith("ver_"), true);
    const folder = await client.createFolder(created.driveId, "notes", { expectedGeneration: written.generation });
    assert.equal(folder.fileId?.startsWith("fld_"), true);
    const renamed = await client.rename(created.driveId, "a.txt", "b.txt", { expectedGeneration: folder.generation, expectedVersionId: written.versionId ?? "" });
    assert.equal(renamed.relativePath, "notes/b.txt");
    await client.move(created.driveId, "notes/b.txt", "notes", { expectedGeneration: renamed.generation });
    const versions = await client.listVersions(created.driveId, "a.txt");
    assert.equal(versions.items[0]?.versionId, "ver_0123456789abcdef");
    const old = await client.getVersion(created.driveId, versions.items[0]?.versionId ?? "");
    assert.equal(new TextDecoder().decode(old.bytes), "alpha");
    const restored = await client.restoreVersion(created.driveId, "a.txt", old.versionId, { expectedGeneration: versions.generation });
    assert.equal(restored.versionId, "ver_5555555555555555");
    const removed = await client.delete(created.driveId, "a.txt", { expectedGeneration: restored.generation, expectedVersionId: restored.versionId ?? "" });
    assert.equal(removed.deleted, true);
    assert.equal(calls.some((call) => call.url.includes("/remote") || call.url.includes("postgres")), false);
  });

  await test("concurrency idempotency pagination and errors", async () => {
    const calls: Call[] = [];
    const client = new ArxshipClient({
      baseUrl: "https://api.example",
      sessionToken: "ses_" + "ab".repeat(32),
      fetch: route(calls),
    });
    await assert.rejects(
      () => client.write("drv_0123456789abcdef", "a.txt", new Uint8Array([1]), { expectedGeneration: "gen_stale" }),
      ConflictError,
    );
    await assert.rejects(
      () => client.write("drv_0123456789abcdef", "a.txt", new Uint8Array([1]), { expectedGeneration: drive.generation, expectedVersionId: "ver_stale" }),
      ConflictError,
    );
    const key = "op_" + "ab".repeat(16);
    await client.write("drv_0123456789abcdef", "a.txt", new TextEncoder().encode("alpha"), { expectedGeneration: drive.generation, idempotencyKey: key });
    const replay = calls.filter((call) => call.headers["Idempotency-Key"] === key);
    assert.equal(replay.length, 1);
    await client.write("drv_0123456789abcdef", "a.txt", new TextEncoder().encode("alpha"), { expectedGeneration: drive.generation, idempotencyKey: key });
    assert.equal(calls.filter((call) => call.headers["Idempotency-Key"] === key).length, 2);
    await assert.rejects(
      () => client.write("drv_0123456789abcdef", "a.txt", new TextEncoder().encode("other"), {
        expectedGeneration: drive.generation,
        idempotencyKey: "op_" + "cd".repeat(16),
      }),
      ConflictError,
    );
    const generated = await client.createDrive("Project");
    assert.equal(generated.driveId.startsWith("drv_"), true);
    const keys = calls.filter((call) => call.method === "POST" && call.url.endsWith("/drives")).map((call) => call.headers["Idempotency-Key"]);
    assert.match(keys.at(-1) ?? "", /^op_[0-9a-f]{32}$/);
    await assert.rejects(() => client.listDrives({ cursor: "%%%" }), ValidationError);
    const statusFetch: FetchLike = async (url) => {
      const code = new URL(url).searchParams.get("status");
      if (code === "403") return errorBody(403, "forbidden", "Drive is not available");
      if (code === "404") return errorBody(404, "not_found", "Item is not available");
      if (code === "429") return errorBody(429, "rate_limited", "Too many requests");
      return errorBody(500, "server_error", "The request could not be completed.");
    };
    const errors = new ArxshipClient({ baseUrl: "https://api.example", sessionToken: "ses_" + "ab".repeat(32), fetch: statusFetch });
    await assert.rejects(() => errors.listDrives(), (error: unknown) => {
      assert.ok(error instanceof ServerError || error instanceof AuthorizationError);
      return true;
    });
    const forbidden = new ArxshipClient({
      baseUrl: "https://api.example",
      sessionToken: "ses_" + "ab".repeat(32),
      fetch: async () => errorBody(403, "forbidden", "Drive is not available"),
    });
    await assert.rejects(() => forbidden.getDrive(drive.drive_id), (error: unknown) => {
      assert.ok(error instanceof AuthorizationError);
      assert.equal(error.requestId, "req_0123456789abcdef");
      assert.equal(String(error).includes("/var/"), false);
      return true;
    });
    const missing = new ArxshipClient({
      baseUrl: "https://api.example",
      sessionToken: "ses_" + "ab".repeat(32),
      fetch: async () => errorBody(404, "not_found", "Item is not available"),
    });
    await assert.rejects(() => missing.stat(drive.drive_id, "a.txt"), NotFoundError);
    const limited = new ArxshipClient({
      baseUrl: "https://api.example",
      sessionToken: "ses_" + "ab".repeat(32),
      fetch: async () => errorBody(429, "rate_limited", "Too many requests"),
    });
    await assert.rejects(() => limited.listDrives(), RateLimitError);
    const broken = new ArxshipClient({
      baseUrl: "https://api.example",
      sessionToken: "ses_" + "ab".repeat(32),
      fetch: async () => errorBody(500, "server_error", "The request could not be completed."),
    });
    await assert.rejects(() => broken.listDrives(), ServerError);
  });

  await test("unsafe paths do not send a request and mutations are not retried", async () => {
    let calls = 0;
    const client = new ArxshipClient({
      baseUrl: "https://api.example",
      sessionToken: "ses_" + "ab".repeat(32),
      fetch: async () => {
        calls += 1;
        throw new TypeError("network down");
      },
    });
    await assert.rejects(() => client.listItems(drive.drive_id, "../secret"), ValidationError);
    assert.equal(calls, 0);
    await assert.rejects(() => client.read(drive.drive_id, "/etc/passwd"), ValidationError);
    await assert.rejects(() => client.readRange(drive.drive_id, "a.txt", 4, 1), ValidationError);
    assert.equal(calls, 0);
    await assert.rejects(
      () => client.write(drive.drive_id, "a.txt", new Uint8Array([1]), { expectedGeneration: drive.generation }),
      TypeError,
    );
    assert.equal(calls, 1);
    calls = 0;
    const reader = new ArxshipClient({
      baseUrl: "https://api.example",
      sessionToken: "ses_" + "ab".repeat(32),
      fetch: async () => {
        calls += 1;
        if (calls === 1) {
          throw new TypeError("network down");
        }
        return jsonResponse(200, { drives: [], next_cursor: null });
      },
    });
    const page = await reader.listDrives();
    assert.deepEqual(page.items, []);
    assert.equal(calls, 2);
  });

  await test("timeout does not hang", async () => {
    const client = new ArxshipClient({
      baseUrl: "https://api.example",
      sessionToken: "ses_" + "ab".repeat(32),
      timeoutMs: 20,
      fetch: (_url, init) => new Promise((_resolve, reject) => {
        init.signal?.addEventListener("abort", () => {
          const error = new Error("aborted");
          error.name = "AbortError";
          reject(error);
        });
      }),
    });
    await assert.rejects(() => client.listDrives(), (error: unknown) => {
      assert.ok(error instanceof Error);
      assert.equal((error as { code?: string }).code, "timeout");
      return true;
    });
  });

  await test("changes stay logical and conflicts name both revisions", async () => {
    const calls: Call[] = [];
    const fetchImpl: FetchLike = async (url, init) => {
      calls.push({ url, method: init.method, headers: init.headers, body: init.body });
      if (url.includes("/changes")) {
        return jsonResponse(200, {
          drive_id: "drv_0123456789abcdef",
          generation: "gen_after",
          changes: [{
            file_id: "fil_0123456789abcdef",
            relative_path: "notes.txt",
            kind: "file",
            mutation: "file_modified",
            version_id: "ver_0123456789abcdef",
            operation_id: "op_" + "ab".repeat(16),
            actor: "usr_0123456789abcdef",
            actor_kind: "user",
            generation_before: "gen_before",
            generation_after: "gen_after",
            created_unix: 1,
          }],
          next_cursor: null,
        });
      }
      return jsonResponse(409, {
        error: {
          code: "conflict",
          message: "Drive revision has changed",
          request_id: "req_0123456789abcdef",
          conflict: {
            drive_id: "drv_0123456789abcdef",
            file_id: "fil_0123456789abcdef",
            current_version: "ver_new",
            requested_version: "ver_old",
            current_generation: "gen_after",
            requested_generation: "gen_before",
            operation_id: "op_" + "cd".repeat(16),
            actor: "usr_0123456789abcdef",
            reason: "stale_version",
          },
        },
      });
    };
    const client = new ArxshipClient({
      baseUrl: "https://api.example",
      sessionToken: "ses_" + "ab".repeat(32),
      fetch: fetchImpl,
    });
    const page = await client.listChanges("drv_0123456789abcdef", { path: "notes.txt" });
    assert.equal(page.changes[0].mutation, "file_modified");
    assert.equal(page.changes[0].actorKind, "user");
    assert.equal(calls[0].url.includes("path=notes.txt"), true);
    assert.equal(calls[0].url.includes("beta"), false);
    await assert.rejects(() => client.listChanges("drv_0123456789abcdef", { path: "/etc/passwd" }), ValidationError);
    await assert.rejects(() => client.write("drv_0123456789abcdef", "notes.txt", new Uint8Array([1]), {
      expectedGeneration: "gen_before",
      expectedVersionId: "ver_old",
      idempotencyKey: "op_" + "cd".repeat(16),
    }), (error: unknown) => {
      assert.ok(error instanceof ConflictError);
      assert.equal(error.conflict?.reason, "stale_version");
      assert.equal(error.conflict?.currentVersion, "ver_new");
      assert.equal(error.conflict?.requestedVersion, "ver_old");
      return true;
    });
  });

  console.log(`${passed} passed`);
}

main();
