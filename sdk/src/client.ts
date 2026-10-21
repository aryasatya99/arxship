import { ArxshipError, ValidationError, errorFor, type SyncConflict } from "./errors.ts";
import { apiPath, logicalPath, operationId } from "./paths.ts";
import type {
  Drive,
  DriveItem,
  FileContent,
  ChangePage,
  DriveChange,
  FileMutation,
  RangedContent,
  FileVersion,
  ItemPage,
  MutationOptions,
  Page,
  PageOptions,
  Session,
  UserAccount,
  VersionPage,
} from "./types.ts";

export type FetchLike = (url: string, init: {
  method: string;
  headers: Record<string, string>;
  body?: string | Uint8Array;
  signal?: AbortSignal;
}) => Promise<{
  status: number;
  headers: { get(name: string): string | null };
  text(): Promise<string>;
  arrayBuffer(): Promise<ArrayBuffer>;
}>;

const DEFAULT_TIMEOUT_MS = 30_000;
const MAX_RANGE_BYTES = 1024 * 1024;

type JsonRecord = Record<string, unknown>;

function asRecord(value: unknown): JsonRecord {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new ArxshipError("server_error", "The request could not be completed.", 500, null);
  }
  return value as JsonRecord;
}

function textOf(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function numberOf(value: unknown): number {
  return typeof value === "number" ? value : 0;
}

function driveFrom(value: unknown): Drive {
  const body = asRecord(value);
  return {
    driveId: textOf(body.drive_id),
    name: textOf(body.name),
    ownerId: textOf(body.owner_id),
    generation: textOf(body.generation),
    createdAt: numberOf(body.created_at),
    updatedAt: numberOf(body.updated_at),
  };
}

function itemFrom(value: unknown): DriveItem {
  const body = asRecord(value);
  const kind = body.kind === "folder" ? "folder" : "file";
  return {
    fileId: typeof body.file_id === "string" ? body.file_id : null,
    name: textOf(body.name),
    relativePath: textOf(body.relative_path),
    kind,
    sizeBytes: numberOf(body.size_bytes),
    versionId: typeof body.version_id === "string" ? body.version_id : null,
  };
}

function versionFrom(value: unknown): FileVersion {
  const body = asRecord(value);
  return {
    versionId: textOf(body.version_id),
    sizeBytes: numberOf(body.size_bytes),
    createdUnix: numberOf(body.created_unix),
    relativePath: textOf(body.relative_path),
  };
}

function mutationFrom(value: unknown): FileMutation {
  const body = asRecord(value);
  return {
    driveId: textOf(body.drive_id),
    fileId: textOf(body.file_id),
    generation: textOf(body.generation),
    relativePath: textOf(body.relative_path),
    versionId: typeof body.version_id === "string" ? body.version_id : null,
    sizeBytes: numberOf(body.size_bytes),
    created: body.created === true,
  };
}

function changeFrom(value: unknown): DriveChange {
  const body = asRecord(value);
  return {
    fileId: typeof body.file_id === "string" ? body.file_id : null,
    relativePath: textOf(body.relative_path),
    kind: body.kind === "folder" ? "folder" : "file",
    mutation: textOf(body.mutation),
    versionId: typeof body.version_id === "string" ? body.version_id : null,
    operationId: textOf(body.operation_id),
    actor: textOf(body.actor),
    actorKind: "user",
    generationBefore: textOf(body.generation_before),
    generationAfter: textOf(body.generation_after),
    createdUnix: numberOf(body.created_unix),
  };
}

function conflictFrom(value: unknown): SyncConflict | null {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    return null;
  }
  const body = value as JsonRecord;
  return {
    driveId: textOf(body.drive_id),
    fileId: typeof body.file_id === "string" ? body.file_id : null,
    currentVersion: typeof body.current_version === "string" ? body.current_version : null,
    requestedVersion: typeof body.requested_version === "string" ? body.requested_version : null,
    currentGeneration: textOf(body.current_generation),
    requestedGeneration: textOf(body.requested_generation),
    operationId: textOf(body.operation_id),
    actor: textOf(body.actor),
    reason: textOf(body.reason),
  };
}

function cursorOf(value: unknown): string | null {
  return typeof value === "string" && value !== "" ? value : null;
}

/**
 * Client for /api/v1.
 *
 * The session token stays in memory. This client does not write credentials
 * to disk and does not place them in URLs. The caller stores a token if a
 * process restart must keep the session.
 *
 * Mutations are not retried. A 409 Conflict means the Drive was not changed.
 */
export class ArxshipClient {
  readonly baseUrl: string;
  readonly timeoutMs: number;
  #sessionToken: string | null;
  readonly #fetch: FetchLike;

  constructor(options: { baseUrl: string; sessionToken?: string; timeoutMs?: number; fetch?: FetchLike }) {
    if (!options.baseUrl || options.baseUrl.includes(" ")) {
      throw new ArxshipError("invalid_request", "Request is invalid", 400, null);
    }
    this.baseUrl = options.baseUrl.replace(/\/+$/, "");
    this.timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS;
    this.#sessionToken = options.sessionToken ?? null;
    const fetchImpl = options.fetch ?? (globalThis as { fetch?: FetchLike }).fetch;
    if (!fetchImpl) {
      throw new ArxshipError("server_error", "The request could not be completed.", 500, null);
    }
    this.#fetch = fetchImpl;
  }

  sessionToken(): string | null {
    return this.#sessionToken;
  }

  setSessionToken(token: string | null): void {
    this.#sessionToken = token;
  }

  async register(username: string, password: string): Promise<UserAccount> {
    const body = asRecord(await this.#send("POST", "/api/v1/auth/register", { json: { username, password }, auth: false }));
    return { userId: textOf(body.user_id) };
  }

  async login(username: string, password: string): Promise<Session> {
    const body = asRecord(await this.#send("POST", "/api/v1/auth/login", { json: { username, password }, auth: false }));
    const session = {
      userId: textOf(body.user_id),
      sessionToken: textOf(body.session_id),
      expiresUnix: numberOf(body.expires_unix),
    };
    this.#sessionToken = session.sessionToken;
    return session;
  }

  async logout(): Promise<void> {
    await this.#send("POST", "/api/v1/auth/logout", { json: {} });
    this.#sessionToken = null;
  }

  async listDrives(options: PageOptions = {}): Promise<Page<Drive>> {
    const body = asRecord(await this.#send("GET", "/api/v1/drives", { query: pageQuery(options) }));
    const drives = Array.isArray(body.drives) ? body.drives.map(driveFrom) : [];
    return { items: drives, nextCursor: cursorOf(body.next_cursor) };
  }

  async createDrive(name = "ARXSHIP Drive", idempotencyKey?: string): Promise<Drive> {
    const body = await this.#send("POST", "/api/v1/drives", {
      json: { name },
      idempotencyKey,
    });
    return driveFrom(body);
  }

  async getDrive(driveId: string): Promise<Drive> {
    return driveFrom(await this.#send("GET", `/api/v1/drives/${encodeURIComponent(driveId)}`));
  }

  async listItems(driveId: string, path = "", options: PageOptions = {}): Promise<ItemPage> {
    const body = asRecord(await this.#send("GET", `/api/v1/drives/${encodeURIComponent(driveId)}/items`, {
      query: { path: logicalPath(path), ...pageQuery(options) },
    }));
    const items = Array.isArray(body.items) ? body.items.map(itemFrom) : [];
    return {
      driveId: textOf(body.drive_id),
      generation: textOf(body.generation),
      items,
      nextCursor: cursorOf(body.next_cursor),
    };
  }

  async stat(driveId: string, path = ""): Promise<DriveItem & { driveId: string; generation: string }> {
    const body = asRecord(await this.#send("GET", `/api/v1/drives/${encodeURIComponent(driveId)}/stat`, {
      query: { path: logicalPath(path) },
    }));
    return { ...itemFrom(body), driveId: textOf(body.drive_id), generation: textOf(body.generation) };
  }

  async listChanges(driveId: string, options: PageOptions & { path?: string } = {}): Promise<ChangePage> {
    const path = options.path === undefined ? undefined : logicalPath(options.path);
    const body = asRecord(await this.#send("GET", `/api/v1/drives/${encodeURIComponent(driveId)}/changes`, {
      query: { path, ...pageQuery(options) },
    }));
    const changes = Array.isArray(body.changes) ? body.changes.map(changeFrom) : [];
    return {
      driveId: textOf(body.drive_id),
      generation: textOf(body.generation),
      changes,
      nextCursor: cursorOf(body.next_cursor),
    };
  }

  async read(driveId: string, path: string): Promise<FileContent> {
    const response = await this.#request("GET", `/api/v1/drives/${encodeURIComponent(driveId)}/content`, {
      query: { path: logicalPath(path) },
    });
    const bytes = new Uint8Array(await response.arrayBuffer());
    return {
      bytes,
      generation: response.headers.get("x-arxship-generation") ?? "",
      versionId: response.headers.get("x-arxship-version") ?? "",
    };
  }

  async readRange(driveId: string, path: string, start: number, end: number): Promise<RangedContent> {
    if (!Number.isInteger(start) || !Number.isInteger(end) || start < 0 || end < start || end - start + 1 > MAX_RANGE_BYTES) {
      throw new ValidationError("invalid_request", "Range is invalid", 416, null);
    }
    const response = await this.#request("GET", `/api/v1/drives/${encodeURIComponent(driveId)}/content`, {
      query: { path: logicalPath(path) },
      headers: { Range: `bytes=${start}-${end}` },
    });
    if (response.status !== 206) {
      throw new ArxshipError("server_error", "The request could not be completed.", response.status, response.headers.get("x-request-id"));
    }
    const match = /^bytes (\d+)-(\d+)\/(\d+)$/.exec(response.headers.get("content-range") ?? "");
    if (!match) {
      throw new ArxshipError("server_error", "The request could not be completed.", response.status, response.headers.get("x-request-id"));
    }
    return {
      bytes: new Uint8Array(await response.arrayBuffer()),
      generation: response.headers.get("x-arxship-generation") ?? "",
      versionId: response.headers.get("x-arxship-version") ?? "",
      start: Number(match[1]),
      end: Number(match[2]),
      totalSize: Number(match[3]),
    };
  }

  async createFile(driveId: string, path: string, bytes: Uint8Array, options: MutationOptions): Promise<FileMutation> {
    return this.write(driveId, path, bytes, options);
  }

  async write(driveId: string, path: string, bytes: Uint8Array, options: MutationOptions): Promise<FileMutation> {
    const body = await this.#send("PUT", `/api/v1/drives/${encodeURIComponent(driveId)}/content`, {
      raw: bytes,
      idempotencyKey: options.idempotencyKey,
      headers: {
        "X-Arxship-Path": logicalPath(path),
        "X-Arxship-Expected-Generation": options.expectedGeneration,
        "X-Arxship-Expected-Version": options.expectedVersionId ?? "",
      },
    });
    return mutationFrom(body);
  }

  async createFolder(driveId: string, path: string, options: MutationOptions): Promise<DriveItem & { driveId: string; generation: string }> {
    const body = asRecord(await this.#send("POST", `/api/v1/drives/${encodeURIComponent(driveId)}/folders`, {
      json: { relative_path: logicalPath(path), expected_generation: options.expectedGeneration },
      idempotencyKey: options.idempotencyKey,
    }));
    return { ...itemFrom(body), driveId: textOf(body.drive_id), generation: textOf(body.generation) };
  }

  async rename(driveId: string, path: string, newName: string, options: MutationOptions): Promise<DriveItem & { driveId: string; generation: string }> {
    const body = asRecord(await this.#send("POST", `/api/v1/drives/${encodeURIComponent(driveId)}/rename`, {
      json: {
        relative_path: logicalPath(path),
        new_name: newName,
        expected_generation: options.expectedGeneration,
        expected_version_id: options.expectedVersionId ?? "",
      },
      idempotencyKey: options.idempotencyKey,
    }));
    return { ...itemFrom(body), driveId: textOf(body.drive_id), generation: textOf(body.generation) };
  }

  async move(driveId: string, path: string, destinationDirectory: string, options: MutationOptions): Promise<DriveItem & { driveId: string; generation: string }> {
    const body = asRecord(await this.#send("POST", `/api/v1/drives/${encodeURIComponent(driveId)}/move`, {
      json: {
        relative_path: logicalPath(path),
        destination_directory: logicalPath(destinationDirectory),
        expected_generation: options.expectedGeneration,
        expected_version_id: options.expectedVersionId ?? "",
      },
      idempotencyKey: options.idempotencyKey,
    }));
    return { ...itemFrom(body), driveId: textOf(body.drive_id), generation: textOf(body.generation) };
  }

  async delete(driveId: string, path: string, options: MutationOptions): Promise<{ driveId: string; generation: string; relativePath: string; deleted: boolean }> {
    const body = asRecord(await this.#send("POST", `/api/v1/drives/${encodeURIComponent(driveId)}/delete`, {
      json: {
        relative_path: logicalPath(path),
        expected_generation: options.expectedGeneration,
        expected_version_id: options.expectedVersionId ?? "",
      },
      idempotencyKey: options.idempotencyKey,
    }));
    return {
      driveId: textOf(body.drive_id),
      generation: textOf(body.generation),
      relativePath: textOf(body.relative_path),
      deleted: body.deleted === true,
    };
  }

  async listVersions(driveId: string, path: string, options: PageOptions = {}): Promise<VersionPage> {
    const body = asRecord(await this.#send("GET", `/api/v1/drives/${encodeURIComponent(driveId)}/versions`, {
      query: { path: logicalPath(path), ...pageQuery(options) },
    }));
    const versions = Array.isArray(body.versions) ? body.versions.map(versionFrom) : [];
    return {
      driveId: textOf(body.drive_id),
      generation: textOf(body.generation),
      relativePath: textOf(body.relative_path),
      items: versions,
      nextCursor: cursorOf(body.next_cursor),
    };
  }

  async getVersion(driveId: string, versionId: string): Promise<FileContent> {
    const response = await this.#request("GET", `/api/v1/drives/${encodeURIComponent(driveId)}/versions/${encodeURIComponent(versionId)}`);
    return {
      bytes: new Uint8Array(await response.arrayBuffer()),
      generation: response.headers.get("x-arxship-generation") ?? "",
      versionId: response.headers.get("x-arxship-version") ?? "",
    };
  }

  async restoreVersion(driveId: string, path: string, versionId: string, options: MutationOptions): Promise<FileMutation> {
    const body = await this.#send("POST", `/api/v1/drives/${encodeURIComponent(driveId)}/restore`, {
      json: {
        relative_path: logicalPath(path),
        version_id: versionId,
        expected_generation: options.expectedGeneration,
      },
      idempotencyKey: options.idempotencyKey,
    });
    return mutationFrom(body);
  }

  async #send(method: string, path: string, options: SendOptions = {}): Promise<unknown> {
    const response = await this.#request(method, path, options);
    const text = await response.text();
    if (!text) {
      return {};
    }
    return JSON.parse(text) as unknown;
  }

  async #request(method: string, path: string, options: SendOptions = {}): Promise<Awaited<ReturnType<FetchLike>>> {
    const headers: Record<string, string> = { ...(options.headers ?? {}) };
    if (options.auth !== false && this.#sessionToken) {
      headers.Authorization = `Bearer ${this.#sessionToken}`;
    }
    if (method !== "GET") {
      headers["Idempotency-Key"] = operationId(options.idempotencyKey);
    }
    let body: string | Uint8Array | undefined;
    if (options.raw) {
      body = options.raw;
    } else if (options.json !== undefined) {
      headers["Content-Type"] = "application/json";
      body = JSON.stringify(options.json);
    }
    const url = apiPath(this.baseUrl, path, options.query);
    if (this.#sessionToken && url.includes(this.#sessionToken)) {
      throw new ArxshipError("invalid_request", "Request is invalid", 400, null);
    }
    const attempt = () => this.#once(url, method, headers, body);
    try {
      return await attempt();
    } catch (error) {
      if (method === "GET" && error instanceof TypeError) {
        return await attempt();
      }
      throw error;
    }
  }

  async #once(url: string, method: string, headers: Record<string, string>, body: string | Uint8Array | undefined) {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), this.timeoutMs);
    try {
      const response = await this.#fetch(url, { method, headers, body, signal: controller.signal });
      if (response.status >= 400) {
        throw await errorFromResponse(response);
      }
      return response;
    } catch (error) {
      if (error instanceof ArxshipError) {
        throw error;
      }
      if (isAbort(error)) {
        throw new ArxshipError("timeout", "Request timed out", 0, null);
      }
      throw error;
    } finally {
      clearTimeout(timer);
    }
  }
}

type SendOptions = {
  json?: unknown;
  raw?: Uint8Array;
  query?: Record<string, string | number | undefined>;
  headers?: Record<string, string>;
  idempotencyKey?: string;
  auth?: boolean;
};

function pageQuery(options: PageOptions): Record<string, string | number | undefined> {
  return {
    cursor: options.cursor,
    limit: options.limit,
  };
}

async function errorFromResponse(response: Awaited<ReturnType<FetchLike>>): Promise<ArxshipError> {
  const requestId = response.headers.get("x-request-id");
  let code = "server_error";
  let message = "The request could not be completed.";
  try {
    const body = asRecord(JSON.parse(await response.text()));
    const error = asRecord(body.error);
    if (typeof error.code === "string") {
      code = error.code;
    }
    if (typeof error.message === "string") {
      message = error.message;
    }
    const parsedId = typeof error.request_id === "string" ? error.request_id : requestId;
    return errorFor(response.status, code, message, parsedId, conflictFrom(error.conflict));
  } catch (error) {
    if (error instanceof ArxshipError) {
      return error;
    }
    return errorFor(response.status, code, message, requestId);
  }
}

function isAbort(error: unknown): boolean {
  return error instanceof Error && error.name === "AbortError";
}
