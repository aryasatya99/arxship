import { driveIdentity, isLogicalRelativePath, type LocationId } from "./navigation.ts";

export type AskScope = "file" | "folder" | "current_folder" | "drive";

const LOCATIONS = new Set<string>([
  "drive",
  "documents",
  "downloads",
  "this-mac",
  "recents",
  "trash",
]);

export type AskSelection = {
  kind: "file" | "folder";
  location: LocationId;
  relativePath: string;
  name: string;
};

export type AskContext = {
  scope: AskScope;
  location: LocationId;
  relativePath: string;
};

export type RagSource = {
  location: string;
  relative_path: string;
  filename: string;
  file_type: string;
  source_type: string;
  text: string;
};

/** Identity is the ARXSHIP session, sent as a bearer header, never in the body. */
export type AskPayload = {
  prompt: string;
  use_rag: true;
  /** The model provider id. The API validates it against its registry. */
  provider: string;
  context: {
    scope: AskScope;
    location: string;
    relative_path: string;
  };
  sources: RagSource[];
};

export function parseAskScope(value: string): AskScope | null {
  if (
    value === "file" ||
    value === "folder" ||
    value === "current_folder" ||
    value === "drive"
  ) {
    return value;
  }

  return null;
}

function logical(location: string, relativePath: string): AskContext | { error: string } {
  if (!LOCATIONS.has(location) || !isLogicalRelativePath(relativePath)) {
    return { error: "Ask ARXSHIP requires a logical location and relative path" };
  }

  if (location === "trash" || location === "recents") {
    return { error: "Ask ARXSHIP cannot read this location" };
  }

  return {
    scope: "current_folder",
    location: location as LocationId,
    relativePath,
  };
}

/** Resolve the Ask scope to a logical identity. No host path is produced. */
export function resolveAskContext(options: {
  scope: string;
  currentLocation: LocationId;
  currentPath: string;
  selected: AskSelection | null;
}): AskContext | { error: string } {
  const scope = parseAskScope(options.scope);

  if (!scope) return { error: "Ask scope is invalid" };

  if (scope === "drive") {
    return { scope: "drive", location: "drive", relativePath: "" };
  }

  // ARXSHIP Vault under This Mac is ARXSHIP Drive: one identity per file.
  const current = driveIdentity({
    location: options.currentLocation,
    relativePath: options.currentPath,
  });

  if (scope === "current_folder") {
    const place = logical(current.location, current.relativePath);
    if ("error" in place) return place;
    return { ...place, scope: "current_folder" };
  }

  const selected = options.selected
    ? (() => {
        const place = driveIdentity({
          location: options.selected.location,
          relativePath: options.selected.relativePath,
        });
        return { ...options.selected, location: place.location, relativePath: place.relativePath };
      })()
    : null;

  if (selected && selected.kind === "folder" && selected.location === "drive" && !selected.relativePath) {
    return { scope: "drive", location: "drive", relativePath: "" };
  }

  if (!selected) {
    return {
      error: scope === "file" ? "Select a file" : "Select a folder",
    };
  }

  const place = logical(selected.location, selected.relativePath);
  if ("error" in place) return place;

  if (scope === "file" && selected.kind !== "file") {
    return { error: "Select a file" };
  }

  if (scope === "folder" && selected.kind !== "folder") {
    return { error: "Select a folder" };
  }

  return {
    scope,
    location: place.location,
    relativePath: place.relativePath,
  };
}

/**
 * The Ask scope after the Finder selection changes. The selection is the
 * source of truth: a selected file or folder binds to itself, and no
 * selection falls back to the current folder. An explicit Drive scope stays.
 */
export function selectionAskScope(
  scope: AskScope,
  selected: AskSelection | null,
): AskScope {
  if (scope === "drive") return "drive";
  if (!selected) return "current_folder";
  return selected.kind;
}

export function askPayload(
  context: AskContext,
  prompt: string,
  sources: RagSource[],
  provider = "ollama",
): AskPayload | { error: string } {
  const query = prompt.trim();

  if (!query) return { error: "Enter a question" };

  const clean: RagSource[] = [];

  for (const source of sources) {
    if (
      !LOCATIONS.has(source.location) ||
      !isLogicalRelativePath(source.relative_path) ||
      source.relative_path.startsWith("~") ||
      source.filename.startsWith("/") ||
      source.filename.includes("\\")
    ) {
      return { error: "A search result contained a host path" };
    }

    clean.push({
      location: source.location,
      relative_path: source.relative_path,
      filename: source.filename,
      file_type: source.file_type,
      source_type: source.source_type,
      text: source.text,
    });
  }

  return {
    prompt: query,
    use_rag: true,
    provider,
    context: {
      scope: context.scope,
      location: context.location,
      relative_path: context.relativePath,
    },
    sources: clean,
  };
}

export function askContextLabel(context: AskContext): string {
  const place =
    context.scope === "drive"
      ? "ARXSHIP Drive"
      : context.scope === "file"
        ? "Selected file"
        : context.scope === "folder"
          ? "Selected folder"
          : "This folder";

  const path = context.relativePath ? ` / ${context.relativePath}` : "";
  return `${place}${context.scope === "drive" ? "" : ` — ${context.location}${path}`}`;
}

const PLACE_LABELS: Record<string, string> = {
  drive: "ARXSHIP Drive",
  documents: "Documents",
  downloads: "Downloads",
  "this-mac": "This Mac",
};

/**
 * Chips that show what Ask will read: the item, its folder, then the place.
 * Logical names only, never a host path. ARXSHIP chooses the context.
 */
export function askContextChips(context: AskContext): string[] {
  const place = PLACE_LABELS[context.location] ?? context.location;

  if (context.scope === "drive") return ["ARXSHIP Drive"];

  const parts = context.relativePath.split("/").filter(Boolean);
  const chips: string[] = [];

  if (context.scope === "file") {
    const name = parts.pop();
    if (name) chips.push(name);
  }

  const folder = parts[parts.length - 1];
  if (folder) chips.push(folder);
  chips.push(place);
  return chips;
}

/** The ARXSHIP AI routes are called by Rust with its own session (phase 6):
 *  the window sends only the payload. Without a session there is no call. */
export type AskCommand = "ask_chat" | "ask_chat_stream" | "ask_action_draft";

export function askRequest<T>(
  command: AskCommand,
  signedIn: boolean,
  payload: T,
): { command: AskCommand; payload: T } | { error: string } {
  if (!signedIn) return { error: ASK_SIGN_IN };
  return { command, payload };
}

/** What Rust returns for an AI route: the API's status and JSON body. */
export type ApiReply = { status: number; body: unknown };

/** The API could not be reached (Rust's generic message, no address). */
export function apiUnreachable(error: unknown): boolean {
  return (
    !!error &&
    typeof error === "object" &&
    (error as { message?: unknown }).message === "ARXSHIP API is not reachable"
  );
}

export const ASK_SIGN_IN = "Sign in to ask ARXSHIP.";

/** The API refused the question as too large (HTTP 413, V0.6.2 M1). */
export const ASK_TOO_LARGE =
  "Too much text in this scope for one question. Ask about a smaller folder or a single file.";

const NOT_INDEXED_REASONS: Record<string, string> = {
  too_large: "too large to index",
  no_text: "no readable text",
  embedding_unsupported: "Ollama Local needs an update",
  embedding_model_missing: "the search model is not installed",
  path_too_long: "its path is too long to index",
};

/**
 * What an answer could not use (V0.6.2 M1): documents still being indexed,
 * or that failed. Null when every document was used, or when the reply has
 * no indexing report (an older API). Built from counts, logical file names,
 * and fixed reasons only: never document text or server error detail.
 */
export function indexingNotice(value: unknown): string | null {
  if (!value || typeof value !== "object") return null;
  const report = value as Record<string, unknown>;
  if (report.complete !== false) return null;
  const count = (key: string) => {
    const n = report[key];
    return typeof n === "number" && Number.isInteger(n) && n >= 0 ? n : 0;
  };
  const current = count("current");
  const pending = count("pending");
  const failed = count("failed");
  if (pending === 0 && failed === 0) return null;

  const documents = Array.isArray(report.documents) ? report.documents : [];
  const failures = documents.flatMap((entry) => {
    if (!entry || typeof entry !== "object") return [];
    const { state, relative_path: path, code, retryable } = entry as Record<string, unknown>;
    if (state !== "failed" || typeof path !== "string") return [];
    const name = path.split("/").pop() || "a document";
    const reason =
      retryable === true
        ? "will be retried when you ask again"
        : (typeof code === "string" && NOT_INDEXED_REASONS[code]) || "could not be indexed";
    return [`${name} (${reason})`];
  });

  const total = current + pending + failed;
  const parts = [`Answered from ${current} of ${total} document${total === 1 ? "" : "s"}.`];
  if (pending > 0) {
    parts.push(`${pending} still being indexed: ask again to continue.`);
  }
  if (failed > 0) {
    const shown = failures.slice(0, 3).join(", ");
    const more = failures.length > 3 ? ` and ${failures.length - 3} more` : "";
    parts.push(`${failed} not indexed${shown ? `: ${shown}${more}` : ""}.`);
  }
  return parts.join(" ");
}
