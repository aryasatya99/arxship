/** Typed errors for the ARXSHIP Public API. Messages stay as the server sent them. */

export class ArxshipError extends Error {
  readonly code: string;
  readonly status: number;
  readonly requestId: string | null;

  constructor(code: string, message: string, status: number, requestId: string | null) {
    super(message);
    this.name = new.target.name;
    this.code = code;
    this.status = status;
    this.requestId = requestId;
  }
}

export class AuthenticationError extends ArxshipError {}
export class AuthorizationError extends ArxshipError {}
export class NotFoundError extends ArxshipError {}
export class ValidationError extends ArxshipError {}
export type SyncConflict = {
  driveId: string;
  fileId: string | null;
  currentVersion: string | null;
  requestedVersion: string | null;
  currentGeneration: string;
  requestedGeneration: string;
  operationId: string;
  actor: string;
  reason: string;
};

export class ConflictError extends ArxshipError {
  readonly conflict: SyncConflict | null;

  constructor(
    code: string,
    message: string,
    status: number,
    requestId: string | null,
    conflict: SyncConflict | null = null,
  ) {
    super(code, message, status, requestId);
    this.conflict = conflict;
  }
}
export class RateLimitError extends ArxshipError {}
export class ServerError extends ArxshipError {}

export function errorFor(
  status: number,
  code: string,
  message: string,
  requestId: string | null,
  conflict: SyncConflict | null = null,
): ArxshipError {
  const safeMessage = message || "The request could not be completed.";
  if (status === 401 || code === "authentication_required" || code === "authentication_failed") {
    return new AuthenticationError(code, safeMessage, status, requestId);
  }
  if (status === 403 || code === "forbidden") {
    return new AuthorizationError(code, safeMessage, status, requestId);
  }
  if (status === 404 || code === "not_found") {
    return new NotFoundError(code, safeMessage, status, requestId);
  }
  if (status === 409 || code === "conflict" || code === "already_exists") {
    return new ConflictError(code, safeMessage, status, requestId, conflict);
  }
  if (status === 429 || code === "rate_limited") {
    return new RateLimitError(code, safeMessage, status, requestId);
  }
  if (status === 400 || code === "invalid_request" || code === "invalid_path") {
    return new ValidationError(code, safeMessage, status, requestId);
  }
  return new ServerError(code || "server_error", safeMessage, status, requestId);
}
