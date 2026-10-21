import { ValidationError } from "./errors.ts";

const OPERATION = /^op_[0-9a-f]{32}$/;

export function logicalPath(value: string): string {
  if (value === "") {
    return "";
  }
  if (
    value.length > 1024 ||
    value.includes("\0") ||
    value.includes("\\") ||
    value.startsWith("/") ||
    value.startsWith("~") ||
    value.includes("%") ||
    (value.length >= 2 && value[1] === ":") ||
    value.split("/").some((part) => part === "" || part === "." || part === "..")
  ) {
    throw new ValidationError("invalid_path", "Path is invalid", 400, null);
  }
  return value;
}

export function operationId(value?: string): string {
  if (value !== undefined) {
    if (!OPERATION.test(value)) {
      throw new ValidationError("invalid_request", "Operation is invalid", 400, null);
    }
    return value;
  }
  const cryptoApi = (globalThis as { crypto?: { getRandomValues: (bytes: Uint8Array) => Uint8Array } }).crypto;
  if (!cryptoApi) {
    throw new ValidationError("invalid_request", "Operation is invalid", 400, null);
  }
  const bytes = new Uint8Array(16);
  cryptoApi.getRandomValues(bytes);
  let hex = "";
  for (const byte of bytes) {
    hex += byte.toString(16).padStart(2, "0");
  }
  return `op_${hex}`;
}

export function apiPath(baseUrl: string, path: string, query?: Record<string, string | number | undefined>): string {
  const url = new URL(`${baseUrl}${path}`);
  if (query) {
    for (const [key, value] of Object.entries(query)) {
      if (value !== undefined && value !== "") {
        url.searchParams.set(key, String(value));
      }
    }
  }
  return url.toString();
}
