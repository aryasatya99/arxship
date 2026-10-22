/**
 * Errors in the window go to the app's log file (src-tauri/src/app_log.rs),
 * for bug reports. Only an error's name, message, place, and stack frames
 * are sent, never the data around it; Rust scrubs those again (quoted text,
 * paths, file names, tokens) before anything is written.
 */

export type WindowErrorKind = "error" | "unhandledrejection" | "console";

export type WindowErrorReport = {
  kind: WindowErrorKind;
  name: string;
  message: string;
  location: string;
  stack: string[];
};

const MAX_FRAMES = 8;
const MAX_TEXT = 500;

const clip = (text: string) => (text.length > MAX_TEXT ? `${text.slice(0, MAX_TEXT)}…` : text);

function frames(stack: unknown, message: string): string[] {
  if (typeof stack !== "string") return [];
  return stack
    .split("\n")
    .map((line) => line.trim().replace(/^at\s+/, ""))
    .filter((line) => line && !line.endsWith(message) && !/^\w*Error\b/.test(line))
    .slice(0, MAX_FRAMES)
    .map(clip);
}

/** What is sent about one thrown or rejected value. */
export function describeError(kind: WindowErrorKind, value: unknown, location = ""): WindowErrorReport {
  if (value instanceof Error) {
    return { kind, name: value.name, message: clip(value.message), location, stack: frames(value.stack, value.message) };
  }
  if (value && typeof value === "object") {
    // A Rust StorageError: { code, message }.
    const { code, message } = value as { code?: unknown; message?: unknown };
    return {
      kind,
      name: typeof code === "string" ? `StorageError_${code}` : "Object",
      message: typeof message === "string" ? clip(message) : "",
      location,
      stack: [],
    };
  }
  return { kind, name: typeof value, message: typeof value === "string" ? clip(value) : "", location, stack: [] };
}

/** console.error(...): its text and any error in it; other values are left out. */
export function describeConsole(args: unknown[]): WindowErrorReport {
  const text = args.filter((arg): arg is string => typeof arg === "string").join(" ");
  const error = args.find((arg) => arg instanceof Error || (arg && typeof arg === "object" && "message" in (arg as object)));
  const described = error ? describeError("console", error) : null;
  return {
    kind: "console",
    name: described?.name ?? "console",
    message: clip([text, described?.message].filter(Boolean).join(" ")),
    location: "",
    stack: described?.stack ?? [],
  };
}

/** Listen for uncaught errors, rejected promises, and console.error. */
export function installWindowErrorLog(
  send: (report: WindowErrorReport) => void,
  target: Pick<Window, "addEventListener"> = window,
  log: Pick<Console, "error"> = console,
): void {
  let sending = false;
  const safely = (report: WindowErrorReport) => {
    if (sending) return; // An error while reporting is not reported again.
    sending = true;
    try {
      send(report);
    } catch {
      // Logging never breaks the window.
    } finally {
      sending = false;
    }
  };
  target.addEventListener("error", (event) => {
    const error = event as ErrorEvent;
    const place = error.filename ? `${error.filename}:${error.lineno}:${error.colno}` : "";
    safely(describeError("error", error.error ?? error.message, place));
  });
  target.addEventListener("unhandledrejection", (event) => {
    safely(describeError("unhandledrejection", (event as PromiseRejectionEvent).reason));
  });
  const original = log.error.bind(log);
  log.error = (...args: unknown[]) => {
    original(...args);
    safely(describeConsole(args));
  };
}
