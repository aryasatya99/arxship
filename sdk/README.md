# ARXSHIP TypeScript SDK

Local client for the ARXSHIP Public API, version 1. This package is a workspace client. It is not published to npm.

The SDK calls `/api/v1` only. It does not open PostgreSQL, the server filesystem, or a local vault.

## Versioning

SDK `0.1.0` tracks Public API v1. A breaking change to `/api/v1` requires a new SDK version. The package stays local until a release is cut on purpose.

## Credentials

`login` keeps the bearer session in memory. The SDK does not write passwords or tokens to disk and does not put them in URLs. The application decides how to store a session across restarts.

Authentication is the current bearer session. OAuth2, OIDC, and SAML are not part of this client.

## Usage

```ts
import { ArxshipClient } from "@arxship/sdk";

const client = new ArxshipClient({
  baseUrl: process.env.ARXSHIP_API_BASE ?? "",
  timeoutMs: 30_000,
});

await client.register("mallard", "correct-horse");
await client.login("mallard", "correct-horse");

const drive = await client.createDrive("Project");
const written = await client.createFile(drive.driveId, "notes.txt", new TextEncoder().encode("hello"), {
  expectedGeneration: drive.generation,
});

const page = await client.listItems(drive.driveId);
const next = page.nextCursor
  ? await client.listItems(drive.driveId, "", { cursor: page.nextCursor })
  : page;

await client.restoreVersion(drive.driveId, "notes.txt", written.versionId ?? "", {
  expectedGeneration: written.generation,
});
```

`read` downloads the current file. `readRange(driveId, path, start, end)` sends `Range: bytes=start-end` and expects HTTP 206. A range is at most 1 MiB. The mount view is read-only; writes stay on the existing mutation methods.

Pass `idempotencyKey` on a mutation to replay the same operation. If you omit it, the SDK generates `op_` plus 32 hex characters from cryptographic randomness.

A stale generation or file version throws `ConflictError`. `conflict` names the current and requested revisions. The SDK does not retry that write and does not choose a winner.

`listChanges(driveId, { cursor, path })` reads applied mutations. It does not download file bytes. Pass `path` only as a logical Drive path.

List methods return one page. They do not follow `nextCursor` on their own. Pass the cursor back exactly.

## Errors

`AuthenticationError`, `AuthorizationError`, `NotFoundError`, `ValidationError`, `ConflictError`, `RateLimitError`, and `ServerError` carry the API code, HTTP status, safe message, and request id.

## Storage

Bucket, endpoint, and object-key selection stay on the server. This client has no S3 configuration.
