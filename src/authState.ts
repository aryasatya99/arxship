// Partial Finder Lock (V0.6.1.2): the window's sign-in state.
//
// Rust is the boundary: every read below (listings, metadata, search, tags,
// Trash, opening, Ask sources, version history) refuses a missing or invalid
// session (phases 3–4). These rules make sure the window never asks for, keeps, or paints private file
// information while signed out. The Drive is shared by every account on this
// Mac: signing in does not give each account its own files.

export type AuthPhase = "loading" | "locked" | "authenticated" | "expired";

export type AuthState = {
  phase: AuthPhase;
  /** Bumped on every change of who is signed in. A result started under an
   *  older epoch is dropped, never painted. */
  epoch: number;
  username: string;
  expiresUnix: number;
};

/** What `login` and `resume_session` return (phase 6): who is signed in
 *  and until when. The session token stays in Rust and never reaches the
 *  window; Rust takes it from its own state for every command. */
export type SessionInfo = {
  username: string;
  expires_unix: number;
};

export const SIGN_IN_TO_VIEW = "Sign in to view files.";
export const SESSION_ENDED = "Your session ended. Sign in to view files.";
export const OPENING = "Opening ARXSHIP…";
/** Rust's message for a missing, expired, or revoked session. */
export const SESSION_INVALID = "Session is not valid";
/** Restoring the session asks the keychain, which has a 5 s deadline per
 *  call in Rust. Past this, the window shows the locked state. */
export const RESUME_TIMEOUT_MS = 12_000;

/**
 * Reads of private file information. The window never calls them while
 * signed out; Rust requires its own native session for each one (phases 3–4,
 * phase 6).
 */
export const PRIVATE_READ_COMMANDS = [
  "list_directory",
  "get_item_metadata",
  "search_drive",
  "tagged_drive_items",
  "drive_tag_map",
  "item_tags",
  "list_trash",
  "list_file_versions",
  "read_file_version",
  "file_version_status",
  "collect_rag_sources",
  "unextracted_documents",
  "open_item",
  "view_group_by",
  "version_retention",
  "open_with_apps",
  "list_launch_sets",
] as const;

/** Reads that already need a session in Rust; their results are tied to an
 *  account and dropped when it changes. */
export const SESSION_READ_COMMANDS = [
  "drive_workspace_activity",
  "drive_workspace_context",
  "drive_automation_state",
  "read_workspace_item",
  "workspace_merge_preflight",
  "workspace_change_diff",
  "read_fork_item",
  "chain_view",
  "verify_chain",
] as const;

export type GuardedReadCommand =
  | (typeof PRIVATE_READ_COMMANDS)[number]
  | (typeof SESSION_READ_COMMANDS)[number];

const GUARDED = new Set<string>([...PRIVATE_READ_COMMANDS, ...SESSION_READ_COMMANDS]);

export function isGuardedRead(command: string): command is GuardedReadCommand {
  return GUARDED.has(command);
}

export function initialAuthState(): AuthState {
  return { phase: "loading", epoch: 0, username: "", expiresUnix: 0 };
}

/** Signed in (or switched account). Always a new epoch, so anything that
 *  belonged to the previous state is dropped. A malformed answer locks. Only
 *  the name and expiry are kept, whatever else the answer might carry. */
export function authenticate(state: AuthState, session: SessionInfo | null): AuthState {
  if (
    !session ||
    typeof session.username !== "string" ||
    !session.username ||
    !Number.isSafeInteger(session.expires_unix) ||
    session.expires_unix <= 0
  ) {
    return lock(state, "locked");
  }

  return {
    phase: "authenticated",
    epoch: state.epoch + 1,
    username: session.username,
    expiresUnix: session.expires_unix,
  };
}

/** Signed out, timed out, or the session ended. Always a new epoch. */
export function lock(state: AuthState, phase: "locked" | "expired"): AuthState {
  return { phase, epoch: state.epoch + 1, username: "", expiresUnix: 0 };
}

export function canReadPrivate(state: AuthState): boolean {
  return state.phase === "authenticated";
}

export function isCurrentEpoch(state: AuthState, epoch: number): boolean {
  return state.epoch === epoch;
}

export function lockedError(): { code: "unauthorized"; message: string } {
  return { code: "unauthorized", message: SIGN_IN_TO_VIEW };
}

/** Rust refused the session itself (not a foreign workspace or fork, which
 *  is "Access denied"): the window must lock. */
export function isSessionRejection(error: unknown): boolean {
  if (typeof error === "string") return error === SESSION_INVALID;
  if (!error || typeof error !== "object") return false;
  const { code, message } = error as { code?: unknown; message?: unknown };
  return code === "unauthorized" && message === SESSION_INVALID;
}

/**
 * Whether a refusal ends the current sign-in: only Rust's session refusal,
 * only while signed in, and only for a call made under the current epoch.
 * A refusal that arrives for an earlier session (after sign-out or an
 * account switch) never locks the account that is signed in now.
 */
export function refusalEndsSession(state: AuthState, epochAtCall: number, error: unknown): boolean {
  return state.phase === "authenticated" && state.epoch === epochAtCall && isSessionRejection(error);
}

/**
 * Run a native call; if Rust refuses the current session, `expire` (once)
 * before the error reaches the caller. Results are passed through as they
 * are: callers that paint private data also use `guardEpoch`.
 */
export function sessionCall<T>(
  current: () => AuthState,
  expire: () => void,
  call: () => Promise<T>,
): Promise<T> {
  const epoch = current().epoch;
  return call().catch((error: unknown) => {
    if (refusalEndsSession(current(), epoch, error)) expire();
    throw error;
  });
}

/** Milliseconds until the session ends, or null without one. */
export function expiryDelayMs(state: AuthState, nowMs: number): number | null {
  if (state.phase !== "authenticated" || state.expiresUnix <= 0) return null;
  return Math.max(0, state.expiresUnix * 1000 - nowMs);
}

/** A recovery or rescue of the signed-in account ends its sessions. */
export function recoveryEndsSession(state: AuthState, recoveredUsername: string): boolean {
  return (
    state.phase === "authenticated" &&
    state.username.trim().toLowerCase() === recoveredUsername.trim().toLowerCase()
  );
}

/**
 * Settle with `work` only while the epoch is unchanged. A result (or error)
 * that arrives after a sign-out or account switch never settles, so no
 * `then`, `catch`, or code after `await` can paint it.
 */
export function guardEpoch<T>(
  currentEpoch: () => number,
  startEpoch: number,
  work: Promise<T>,
): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    work.then(
      (value) => {
        if (currentEpoch() === startEpoch) resolve(value);
      },
      (error: unknown) => {
        if (currentEpoch() === startEpoch) reject(error);
      },
    );
  });
}

/** `work`, or null once `ms` pass first. */
export function withTimeout<T>(
  work: Promise<T>,
  ms: number,
  setTimer: (callback: () => void, ms: number) => unknown = setTimeout,
): Promise<T | null> {
  return new Promise<T | null>((resolve) => {
    let done = false;
    setTimer(() => {
      if (!done) {
        done = true;
        resolve(null);
      }
    }, ms);
    work.then(
      (value) => {
        if (!done) {
          done = true;
          resolve(value);
        }
      },
      () => {
        if (!done) {
          done = true;
          resolve(null);
        }
      },
    );
  });
}

export type StartupSteps = {
  /** Prepare the vault. Reads nothing private. */
  initialize: () => Promise<unknown>;
  /** Restore the keychain session. */
  resume: () => Promise<SessionInfo>;
  /** Called once with the settled state, before any private read. */
  settle: (next: AuthState) => void;
  /** Load the current place. Only called when signed in. */
  reload: () => Promise<unknown>;
  timeoutMs?: number;
  setTimer?: (callback: () => void, ms: number) => unknown;
};

/**
 * Startup order: prepare the vault, restore the session (bounded), settle the
 * state, and only then list anything. A failure or timeout settles locked,
 * never a blank window. `current` is read when the session settles, so a
 * sign-in that finished first is not overwritten.
 */
export async function startSession(
  current: () => AuthState,
  steps: StartupSteps,
): Promise<AuthState> {
  try {
    await steps.initialize();
  } catch {
    // The vault error is reported by the caller; the window still settles.
  }

  const started = current();
  const session = await withTimeout(
    steps.resume(),
    steps.timeoutMs ?? RESUME_TIMEOUT_MS,
    steps.setTimer,
  );

  // A manual sign-in (or lock) during startup wins over a late resume.
  if (current().epoch !== started.epoch) return current();

  const next = session ? authenticate(started, session) : lock(started, "locked");
  steps.settle(next);

  if (canReadPrivate(next)) {
    try {
      await steps.reload();
    } catch {
      // Listing errors are shown by the reload itself.
    }
  }

  return next;
}

/** Everything private the window may hold. A sign-out, expiry, or account
 *  switch replaces the window's copy with this. */
export type PrivateState<Item, TrashItem, Tag, Extraction = unknown> = {
  items: Item[];
  selectedItem: Item | null;
  trashItems: TrashItem[];
  selectedTrashItem: TrashItem | null;
  searchResults: Item[] | null;
  driveTags: Map<string, Tag[]>;
  openTagPickerFor: string | null;
  workspaceConflicts: Map<string, string[]>;
  versionStatusView: null;
  pendingAgentAction: null;
  /** Extracted document text shown in the Inspector (V0.6.2 M0). */
  extractionViews: Map<string, Extraction>;
};

export function emptyPrivateState<Item, TrashItem, Tag, Extraction = unknown>(): PrivateState<
  Item,
  TrashItem,
  Tag,
  Extraction
> {
  return {
    items: [],
    selectedItem: null,
    trashItems: [],
    selectedTrashItem: null,
    searchResults: null,
    driveTags: new Map(),
    openTagPickerFor: null,
    workspaceConflicts: new Map(),
    versionStatusView: null,
    pendingAgentAction: null,
    extractionViews: new Map(),
  };
}

/** The window regions that show private information. Each is emptied when
 *  the window locks. */
export const PRIVATE_REGIONS = [
  "#document-list",
  "#inspector-content",
  "#version-history-body",
  "#ai-question",
  "#ai-result",
  "#breadcrumb-bar",
] as const;
