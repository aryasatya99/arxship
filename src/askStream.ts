/**
 * Ask ARXSHIP with progress (streaming M2). Rust hands the window one
 * checked event at a time (src-tauri/src/ask_stream.rs); this folds them
 * into what the answer card shows. The answer arrives whole, already
 * through the API's output firewall; it is shown as text, never as HTML.
 */

export type AskPhase = "indexing" | "searching" | "thinking" | "writing";

export const ASK_PHASES: AskPhase[] = ["indexing", "searching", "thinking", "writing"];

export const PHASE_LABELS: Record<AskPhase, string> = {
  indexing: "Indexing your documents…",
  searching: "Finding sources…",
  thinking: "Thinking…",
  writing: "Writing answer…",
};

export const ANSWER_STOPPED = "Answer stopped.";
export const ASK_STOPPED = "Stopped.";

export type AskSource = { filename?: string; location?: string; relative_path?: string };

export type AskEvent =
  | { type: "phase"; phase: AskPhase }
  | { type: "heartbeat" }
  | { type: "sources"; sources: AskSource[] }
  | { type: "answer"; text: string; indexing?: unknown }
  | { type: "error"; code: string; message: string }
  | { type: "done" };

/** How Rust's stream ended: a refusal before streaming, or cancelled. */
export type StreamEnd = { status: number; body: unknown; cancelled: boolean };

export type AskStreamState = {
  phase: AskPhase | null;
  sources: AskSource[];
  answer: string | null;
  indexing: unknown;
  error: { code: string; message: string } | null;
  done: boolean;
  stopped: boolean;
};

export function initialAskStream(): AskStreamState {
  return { phase: null, sources: [], answer: null, indexing: null, error: null, done: false, stopped: false };
}

/** True once nothing more can change the card. */
export function askStreamOver(state: AskStreamState): boolean {
  return state.done || state.error !== null || state.stopped;
}

/** One event. Anything after the end, or not understood, changes nothing. */
export function applyAskEvent(state: AskStreamState, event: AskEvent): AskStreamState {
  if (askStreamOver(state) || !event || typeof event !== "object") return state;
  switch (event.type) {
    case "phase":
      if (!ASK_PHASES.includes(event.phase)) return state;
      // Phases only move forward.
      if (state.phase && ASK_PHASES.indexOf(event.phase) < ASK_PHASES.indexOf(state.phase)) return state;
      return { ...state, phase: event.phase };
    case "sources":
      return Array.isArray(event.sources) ? { ...state, sources: event.sources } : state;
    case "answer":
      return typeof event.text === "string" ? { ...state, answer: event.text, indexing: event.indexing ?? null } : state;
    case "error":
      return { ...state, error: { code: String(event.code), message: String(event.message) } };
    case "done":
      return { ...state, done: true };
    case "heartbeat":
      return state;
    default:
      return state;
  }
}

/** The user pressed Stop. */
export function stopAskStream(state: AskStreamState): AskStreamState {
  return askStreamOver(state) ? state : { ...state, stopped: true };
}

export type PhaseStep = { phase: AskPhase; label: string; state: "done" | "current" | "pending" };

/** The three steps, each done, current, or still to come. */
export function phaseSteps(state: AskStreamState): PhaseStep[] {
  const reached = state.phase ? ASK_PHASES.indexOf(state.phase) : -1;
  const finished = state.done && state.answer !== null;
  return ASK_PHASES.map((phase, index) => ({
    phase,
    label: PHASE_LABELS[phase],
    state: index < reached || (finished && index <= reached) ? "done" : index === reached ? "current" : "pending",
  }));
}

/** The line under the steps when the answer did not come. */
export function askStreamProblem(state: AskStreamState): string | null {
  if (state.stopped) return ASK_STOPPED;
  if (state.error) return `${ANSWER_STOPPED} ${state.error.message}`;
  return null;
}

/** A logical name for a source: never a host path. */
export function sourcePlace(source: AskSource): string {
  const path = source.relative_path || source.filename || "Document";
  const places: Record<string, string> = { documents: "Documents", downloads: "Downloads", "this-mac": "This Mac" };
  const prefix = source.location ? places[source.location] : undefined;
  return prefix ? `${prefix} / ${path}` : path;
}

/** One question in flight per window: a newer one replaces it. */
export function createAskCoordinator() {
  let next = 0;
  let active: number | null = null;
  return {
    /** A new question; `previous` is the one it replaces, to cancel. */
    start(): { id: number; previous: number | null } {
      const previous = active;
      next += 1;
      active = next;
      return { id: next, previous };
    },
    isActive(id: number): boolean {
      return active === id;
    },
    /** Stop or finish: true if `id` was the question in flight. */
    end(id: number): boolean {
      if (active !== id) return false;
      active = null;
      return true;
    },
  };
}
