import { initialHistory } from "./navigation.ts";
import {
  askContextChips,
  askContextLabel,
  askRequest,
  apiUnreachable,
  askPayload,
  ASK_SIGN_IN,
  ASK_TOO_LARGE,
  indexingNotice,
  resolveAskContext,
  selectionAskScope,
  type RagSource,
} from "./ask.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

const history = initialHistory();

test("no selection defaults to the current folder", () => {
  const context = resolveAskContext({
    scope: "current_folder",
    currentLocation: "drive",
    currentPath: "Documents/School",
    selected: null,
  });

  assert("scope" in context, "context is valid");
  if ("scope" in context) {
    assert(context.scope === "current_folder", "current folder scope");
    assert(context.location === "drive", "location");
    assert(context.relativePath === "Documents/School", "subtree");
    assert(!askContextLabel(context).startsWith("/"), "label is logical");
  }

  assert(history.current.relativePath === "", "asking does not navigate");
});

test("selected file and folder keep their own identity", () => {
  const file = resolveAskContext({
    scope: "file",
    currentLocation: "documents",
    currentPath: "",
    selected: {
      kind: "file",
      location: "drive",
      relativePath: "School/report.pdf",
      name: "report.pdf",
    },
  });

  assert("scope" in file && file.location === "drive", "file uses its location");
  if ("scope" in file) {
    assert(file.relativePath === "School/report.pdf", "file path");
  }

  const folder = resolveAskContext({
    scope: "folder",
    currentLocation: "drive",
    currentPath: "",
    selected: {
      kind: "folder",
      location: "drive",
      relativePath: "School",
      name: "School",
    },
  });

  assert("scope" in folder && folder.relativePath === "School", "folder path");
});

test("drive scope ignores the current place", () => {
  const context = resolveAskContext({
    scope: "drive",
    currentLocation: "downloads",
    currentPath: "Inbox",
    selected: null,
  });

  assert("scope" in context, "drive context");
  if ("scope" in context) {
    assert(context.location === "drive", "drive location");
    assert(context.relativePath === "", "drive root");
  }
});

test("trash, traversal, and a missing file are rejected", () => {
  const trash = resolveAskContext({
    scope: "current_folder",
    currentLocation: "trash",
    currentPath: "",
    selected: null,
  });
  assert("error" in trash, "trash is rejected");

  const traversal = resolveAskContext({
    scope: "current_folder",
    currentLocation: "drive",
    currentPath: "../secret",
    selected: null,
  });
  assert("error" in traversal, "traversal is rejected");

  const missing = resolveAskContext({
    scope: "file",
    currentLocation: "drive",
    currentPath: "School",
    selected: null,
  });
  assert("error" in missing, "file scope needs a selection");
});

test("payload carries logical sources and no host path", () => {
  const context = resolveAskContext({
    scope: "current_folder",
    currentLocation: "drive",
    currentPath: "School",
    selected: null,
  });
  assert("scope" in context, "context");
  if (!("scope" in context)) return;

  const sources: RagSource[] = [
    {
      location: "drive",
      relative_path: "School/scan.pdf",
      filename: "scan.pdf",
      file_type: "pdf",
      source_type: "extracted_text",
      text: "extracted lesson",
    },
  ];

  const payload = askPayload(context, "What is the lesson?", sources);
  assert("context" in payload, "payload");
  if ("context" in payload) {
    assert(payload.use_rag === true, "uses rag");
    assert(payload.context.relative_path === "School", "scope path");
    assert(payload.sources[0].source_type === "extracted_text", "pdf text");
    assert(!JSON.stringify(payload).includes("/Users/"), "no home path");
    assert(!JSON.stringify(payload).includes("extracted/"), "no sidecar path");
    assert(!("email" in payload), "no client identity in the body");
  }

  const hostile = askPayload(context, "read this", [
    {
      location: "drive",
      relative_path: "/etc/passwd",
      filename: "passwd",
      file_type: "txt",
      source_type: "plain_text",
      text: "nope",
    },
  ]);
  assert("error" in hostile, "absolute source is rejected");
});

test("the current selection is the Ask scope source of truth", () => {
  const file = {
    kind: "file" as const,
    location: "drive" as const,
    relativePath: "School/report.pdf",
    name: "report.pdf",
  };
  const folder = {
    kind: "folder" as const,
    location: "drive" as const,
    relativePath: "School",
    name: "School",
  };

  assert(selectionAskScope("current_folder", file) === "file", "toolbar Ask follows a file");
  assert(selectionAskScope("file", folder) === "folder", "file scope follows a folder");
  assert(selectionAskScope("folder", file) === "file", "folder scope follows a file");
  assert(selectionAskScope("file", null) === "current_folder", "deselect falls back");
  assert(selectionAskScope("drive", file) === "drive", "explicit Drive scope stays");

  const bound = resolveAskContext({
    scope: selectionAskScope("current_folder", file),
    currentLocation: "drive",
    currentPath: "School",
    selected: file,
  });
  assert(!("error" in bound), "a selected file never reports Select a file");
  if (!("error" in bound)) {
    assert(bound.scope === "file", "bound to the file");
    assert(bound.relativePath === "School/report.pdf", "bound to the new selection");
  }
});

test("Ask about ARXSHIP Vault through This Mac uses the Drive identity", () => {
  const file = resolveAskContext({
    scope: "file",
    currentLocation: "drive",
    currentPath: "",
    selected: {
      kind: "file",
      location: "this-mac",
      relativePath: "ARXSHIP-Vault/Notes/plan.txt",
      name: "plan.txt",
    },
  });
  assert(!("error" in file), "file resolves");
  if (!("error" in file)) {
    assert(file.location === "drive", "file is a Drive file");
    assert(file.relativePath === "Notes/plan.txt", "no This Mac prefix");
  }

  const alias = resolveAskContext({
    scope: "folder",
    currentLocation: "this-mac",
    currentPath: "",
    selected: { kind: "folder", location: "this-mac", relativePath: "ARXSHIP-Vault", name: "ARXSHIP Vault" },
  });
  assert(!("error" in alias) && alias.scope === "drive", "the alias entry asks the whole Drive");

  const docs = resolveAskContext({
    scope: "folder",
    currentLocation: "this-mac",
    currentPath: "",
    selected: { kind: "folder", location: "this-mac", relativePath: "Documents/School", name: "School" },
  });
  assert(!("error" in docs) && docs.location === "this-mac", "Documents stays on This Mac");
});

test("context chips show what ARXSHIP will read, in logical names", () => {
  const chips = (scope: "file" | "folder" | "current_folder" | "drive", location: "drive" | "documents", relativePath: string) =>
    askContextChips({ scope, location, relativePath }).join(" | ");
  assert(chips("file", "drive", "Projects/report.pdf") === "report.pdf | Projects | ARXSHIP Drive", "file");
  assert(chips("file", "drive", "report.pdf") === "report.pdf | ARXSHIP Drive", "root file");
  assert(chips("folder", "drive", "Projects/Alpha") === "Alpha | ARXSHIP Drive", "folder");
  assert(chips("current_folder", "drive", "") === "ARXSHIP Drive", "drive root");
  assert(chips("drive", "drive", "") === "ARXSHIP Drive", "whole drive");
  assert(chips("folder", "documents", "School") === "School | Documents", "documents");
});

test("the payload names the chosen provider and nothing else changes", () => {
  const context = { scope: "file" as const, location: "drive" as const, relativePath: "a.txt" };
  const local = askPayload(context, "q", []);
  const claude = askPayload(context, "q", [], "claude");
  assert(!("error" in local) && local.provider === "ollama", "default provider");
  assert(!("error" in claude) && claude.provider === "claude", "chosen provider");
  if (!("error" in local) && !("error" in claude)) {
    assert(JSON.stringify({ ...local, provider: "" }) === JSON.stringify({ ...claude, provider: "" }), "same context and sources");
    assert(!JSON.stringify(claude).toLowerCase().includes("key"), "no credentials in the payload");
  }
});

test("Ask sends no credential: Rust adds its own session (phase 6)", () => {
  const payload = { prompt: "x", sources: [] };
  const request = askRequest("ask_chat_stream", true, payload);
  assert(!("error" in request) && request.command === "ask_chat_stream" && request.payload === payload, "payload only");
  if (!("error" in request)) {
    assert(Object.keys(request).sort().join() === "command,payload", "nothing else crosses");
    assert(!/ses_|bearer|authorization|token/i.test(JSON.stringify(request)), "no credential");
  }
  const draft = askRequest("ask_action_draft", true, { prompt: "y" });
  assert(!("error" in draft) && draft.command === "ask_action_draft", "draft");
  const refused = askRequest("ask_chat_stream", false, payload);
  assert("error" in refused && refused.error === ASK_SIGN_IN, "signed out: no call");
  assert(apiUnreachable({ code: "io_error", message: "ARXSHIP API is not reachable" }), "unreachable");
  assert(!apiUnreachable({ code: "unauthorized", message: "Session is not valid" }), "other errors");
  assert(!apiUnreachable(null), "junk");
});

test("a complete or missing indexing report adds no notice (older APIs too)", () => {
  assert(indexingNotice(undefined) === null, "missing");
  assert(indexingNotice(null) === null && indexingNotice("x") === null, "malformed");
  assert(indexingNotice({ complete: true, current: 3, pending: 0, failed: 0, documents: [] }) === null, "complete");
  assert(indexingNotice({ complete: false, current: 2, pending: 0, failed: 0 }) === null, "nothing left");
});

test("pending and failed documents are named, never silently skipped", () => {
  const notice = indexingNotice({
    complete: false,
    current: 2,
    pending: 3,
    failed: 2,
    documents: [
      { location: "drive", relative_path: "Plans/a.pdf", state: "pending", code: "", retryable: false },
      { location: "drive", relative_path: "Plans/big.txt", state: "failed", code: "too_large", retryable: false },
      { location: "drive", relative_path: "Plans/c.md", state: "failed", code: "embedding_unavailable", retryable: true },
    ],
  });
  assert(
    notice ===
      "Answered from 2 of 7 documents. 3 still being indexed: ask again to continue. " +
        "2 not indexed: big.txt (too large to index), c.md (will be retried when you ask again).",
    String(notice),
  );
  const many = indexingNotice({
    complete: false,
    current: 0,
    pending: 0,
    failed: 5,
    documents: ["a", "b", "c", "d", "e"].map((n) => ({ relative_path: `x/${n}.txt`, state: "failed", code: "no_text" })),
  });
  assert(many === "Answered from 0 of 5 documents. 5 not indexed: a.txt (no readable text), b.txt (no readable text), c.txt (no readable text) and 2 more.", String(many));
});

test("the notice uses only counts, names, and fixed reasons", () => {
  const notice = indexingNotice({
    complete: false,
    current: -4,
    pending: 1.5,
    failed: 1,
    detail: "PRIVATE-TEXT",
    documents: [{ relative_path: "Notes/n.txt", state: "failed", code: "<script>PRIVATE</script>", text: "PRIVATE-TEXT" }],
  });
  assert(notice === "Answered from 0 of 1 document. 1 not indexed: n.txt (could not be indexed).", String(notice));
  assert(!String(notice).includes("PRIVATE") && !String(notice).includes("<"), "no text or markup");
});

test("an outdated embedder or a missing model is named, not retried", () => {
  const notice = indexingNotice({
    complete: false,
    current: 1,
    pending: 1,
    failed: 2,
    documents: [
      { relative_path: "a/x.txt", state: "failed", code: "embedding_unsupported", retryable: false },
      { relative_path: "a/y.txt", state: "failed", code: "embedding_model_missing", retryable: false },
      { relative_path: "a/z.txt", state: "pending", code: "", retryable: false },
    ],
  });
  assert(
    notice ===
      "Answered from 1 of 4 documents. 1 still being indexed: ask again to continue. " +
        "2 not indexed: x.txt (Ollama Local needs an update), y.txt (the search model is not installed).",
    String(notice),
  );
});

test("a path that is too long is named and not retried", () => {
  const notice = indexingNotice({
    complete: false,
    current: 1,
    pending: 0,
    failed: 1,
    documents: [{ relative_path: "Deep/very-long-name.txt", state: "failed", code: "path_too_long", retryable: false }],
  });
  assert(
    notice === "Answered from 1 of 2 documents. 1 not indexed: very-long-name.txt (its path is too long to index).",
    String(notice),
  );
  assert(!String(notice).includes("retried"), "terminal, not retried");
});

test("an oversized question has its own message", () => {
  assert(/smaller folder or a single file/.test(ASK_TOO_LARGE), ASK_TOO_LARGE);
});

console.log(`${passed} passed`);
