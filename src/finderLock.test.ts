// The Partial Finder Lock wiring in main.ts, checked from its source (the
// window glue has no DOM in these tests; the rules themselves are tested in
// authState.test.ts).
// Node built-in without @types/node, as in auth.test.ts.
const { readFileSync } = (
  globalThis as unknown as {
    process: { getBuiltinModule(id: "node:fs"): { readFileSync(path: URL, encoding: "utf8"): string } };
  }
).process.getBuiltinModule("node:fs");
import { emptyPrivateState, PRIVATE_READ_COMMANDS, PRIVATE_REGIONS, SESSION_READ_COMMANDS } from "./authState.ts";

const source = readFileSync(new URL("./main.ts", import.meta.url), "utf8");

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

function body(signature: string): string {
  const start = source.indexOf(signature);
  assert(start >= 0, `missing ${signature}`);
  const next = source.slice(start + signature.length).search(/\n(?:async )?function |\nconst [A-Z_]+ =|\nwindow\.addEventListener/);
  return next < 0 ? source.slice(start) : source.slice(start, start + signature.length + next);
}

let checks = 0;
function check(name: string, run: () => void): void {
  try {
    run();
    checks += 1;
  } catch (error) {
    // The message names the check; the test's own failure is all it carries.
    // eslint-disable-next-line preserve-caught-error -- tsconfig's lib predates Error cause
    throw new Error(`${name}: ${error instanceof Error ? error.message : String(error)}`);
  }
}

check("every private read goes through the guarded call", () => {
  for (const command of [...PRIVATE_READ_COMMANDS, ...SESSION_READ_COMMANDS]) {
    const direct = new RegExp(`(?<!private)[Ii]nvoke(?:<[^>]*(?:<[^>]*>[^>]*)*>)?\\(\\s*"${command}"`);
    assert(!direct.test(source), `${command} is called without the guard`);
  }
  for (const command of PRIVATE_READ_COMMANDS) {
    if (command === "collect_rag_sources" || command === "open_item") continue;
    assert(source.includes(`"${command}"`), `${command} is still used`);
  }
  assert(/privateInvoke<RagSource\[\]>\("collect_rag_sources"/.test(source), "Ask sources are guarded");
  assert(/privateInvoke<OpenResult>\("open_item"/.test(source), "open is guarded");
  const guard = body("function privateInvoke<T>");
  assert(guard.includes("if (!canReadPrivate(auth)) return Promise.reject(lockedError())"), "never called while signed out");
  assert(guard.includes("invoke<T>(command, args)") && !/session/i.test(guard.split("\n").slice(1).join("\n").replace(/canReadPrivate|SESSION/g, "")), "no session crosses (phase 6: Rust uses its own)");
  assert(guard.includes("guardEpoch(() => auth.epoch, epoch"), "late results are dropped");
});

check("a refused session locks the window", () => {
  const wrapper = body("function invoke<T>(command: string");
  assert(wrapper.includes('sessionCall(() => auth, () => endSession("expired")'), "a refusal of the current session expires it (rules in authState.sessionCall)");
  assert(/end\.status === 401\) \{\s*\/\/[^\n]*\n\s*endSession\("expired"\)/.test(source), "Ask 401 expires the session");
});

check("startup restores the session before listing anything", () => {
  const startup = body("async function initializeVault");
  assert(!startup.includes("reloadCurrent();\n") || startup.indexOf("startSession(") < startup.indexOf("reloadCurrent"), "no listing before the session");
  const opening = startup.indexOf("renderLockedView(OPENING)");
  assert(opening >= 0 && opening < startup.indexOf("startSession("), "neutral loading view first");
  assert(startup.includes('invoke<string>("initialize_vault")') && startup.includes("resume: resumeAccount"), "vault, then session");
  assert(startup.includes("settle: (next) => applyAuth(next)") && startup.includes("reload: () => reloadCurrent()"), "reload only via startSession");
  const reload = body("async function reloadCurrent");
  assert(reload.indexOf("if (!canReadPrivate(auth))") < reload.indexOf("fetchDirectory("), "reload checks the lock first");
});

check("navigation, search, and shortcuts show the locked place instead of reading", () => {
  const navigate = body("async function navigateTo");
  assert(navigate.indexOf("showLockedPlace(destination.location)") < navigate.indexOf("fetchDirectory("), "navigate");
  assert(body("async function runSearch").includes("showLockedPlace(currentLocation)"), "search");
  assert(body("function restoreCurrentListing").includes("showLockedPlace(currentLocation)"), "listing restore");
  assert(body("async function openProjectsShortcut").includes('showLockedPlace("drive")'), "Projects");
  assert(body("async function goBack").includes("if (!canReadPrivate(auth)) return;"), "back");
  assert(body("async function goForward").includes("if (!canReadPrivate(auth)) return;"), "forward");
  assert(body("async function refreshDriveTags").includes("if (!canReadPrivate(auth)) return;"), "tags");
  const searchHandler = source.slice(source.indexOf('.querySelector("#search-input")'), source.indexOf('.querySelector("#search-scope")'));
  assert(searchHandler.indexOf("showLockedPlace") < searchHandler.indexOf("renderTrashItems"), "typing in a locked Trash");
});

check("the locked view shows no private information", () => {
  const view = body("function renderLockedView");
  assert(!/items|trashItems|searchResults|relative_path|currentPath/.test(view), "no listing or path in the locked view");
  assert(source.includes('const THIS_MAC_PLACES = ["Documents", "Downloads", "ARXSHIP Vault"]'), "only the three general names");
  assert(view.includes("openAccountPanel()"), "a sign-in prompt");
  assert(!view.includes("innerHTML = `"), "text only, no markup from data");
});

check("sign-out, expiry, switching, and reset clear everything private first", () => {
  const apply = body("function applyAuth");
  assert(apply.indexOf("auth = next") >= 0 && apply.indexOf("auth = next") < apply.indexOf("clearPrivateState()"), "new epoch, then clear");
  const clear = body("function clearPrivateState");
  for (const field of Object.keys(emptyPrivateState())) {
    const target = field === "workspaceConflicts" ? "workspaceConflicts.clear()" : `${field} = empty.${field}`;
    assert(clear.includes(target), `clears ${field}`);
  }
  for (const guard of [
    "beginNavigation(navigationSession)",
    "beginListingRefresh(navigationSession",
    "beginVersionRequest(versionSession)",
    "beginVersionRequest(versionPreviewSession)",
    "beginForkRequest(forkSession)",
  ]) {
    assert(clear.includes(guard), `advances ${guard}`);
  }
  assert(/back: \[\],\s*forward: \[\]/.test(clear), "history paths dropped");
  assert(clear.includes("renderEmptyInspector()"), "inspector (workspace review, activity, agent cards) emptied");
  for (const region of PRIVATE_REGIONS) {
    const handled =
      (region === "#document-list" && clear.includes('documentListEl.innerHTML = ""')) ||
      (region === "#inspector-content" && clear.includes("renderEmptyInspector()")) ||
      (region === "#version-history-body" && clear.includes("versionHistoryBody()?.replaceChildren()")) ||
      (region === "#breadcrumb-bar" && clear.includes("updateNavigationUI()")) ||
      clear.includes(`querySelector("${region}")?.remove()`);
    assert(handled, `clears ${region}`);
  }
  const signOut = body("async function signOutAccount");
  const locks = signOut.indexOf('endSession("locked")');
  assert(locks >= 0 && locks < signOut.indexOf("await invoke("), "locks before Rust signs out");
  assert(body("async function submitRescue").includes('if (recoveryEndsSession(auth, rescued.username)) endSession("locked")'), "reset of this account locks");
  const signIn = body("function signIn");
  const applied = signIn.indexOf("applyAuth(authenticate(auth, session))");
  assert(applied >= 0 && applied < signIn.indexOf("reloadCurrent()"), "sign-in clears, then reloads");
  assert(!source.includes("setAccountSession("), "no other path changes the session");
  assert(body("function scheduleExpiry").includes('endSession("expired")'), "expiry timer");
});

check("Ask checks sign-in before collecting sources", () => {
  const ask = body("async function askArxship");
  const gate = ask.indexOf("if (!canReadPrivate(auth)) {");
  assert(gate > 0 && gate < ask.indexOf('"collect_rag_sources"'), "gate before collection");
  assert(ask.slice(gate, gate + 120).includes("showAskMessage(loading, ASK_SIGN_IN)"), "sign-in message");
  assert(/whileSignedIn\(\s*invoke<StreamEnd>\(request\.command, \{ payload: request\.payload, id, onEvent: channel \}\),\s*askEpoch,\s*\)/.test(ask), "late answers dropped");
  // Streaming M2: an event of an ended session, or of a replaced question, is dropped.
  assert(ask.includes("if (!askCoordinator.isActive(id) || auth.epoch !== askEpoch) return;"), "late events dropped");
  assert(!ask.includes("fetch("), "Ask goes through Rust, not the window's fetch");
  // V0.6.2 M1: what the answer could not use is shown as text, and a
  // too-large question has its own message.
  const card = body("function renderAskStream");
  assert(card.includes("const notice = indexingNotice(state.indexing);") && card.includes('element("p", "ai-indexing-note", notice)'), "indexing notice as text");
  assert(card.includes("node.textContent = text;") && !card.includes("innerHTML"), "the card is text only");
  const tooLarge = ask.indexOf("if (end.status === 413) {");
  assert(tooLarge > 0 && tooLarge < ask.indexOf("if (end.status !== 200) {") && ask.slice(tooLarge, tooLarge + 120).includes("ASK_TOO_LARGE"), "413 message");
  const action = body("async function submitClassifiedAction");
  assert(action.includes("if (auth.epoch !== actionEpoch) return;"), "no proposal after sign-out");
  // Phase 6.3: a submit that returns after a sign-out or switch paints no card.
  const submitted = action.indexOf("await invoke<{ action_id: string; status: string; capability?: string }>(command.command");
  const afterSubmit = action.indexOf("if (auth.epoch !== actionEpoch) return;", submitted);
  assert(submitted > 0 && afterSubmit > submitted && afterSubmit < action.indexOf('if (submitted.status !== "proposed")'), "epoch checked after submit");
  const lastCheck = action.lastIndexOf("if (auth.epoch !== actionEpoch) return;");
  assert(lastCheck > afterSubmit && lastCheck < action.indexOf("pendingAgentAction = {") && lastCheck < action.indexOf("showAskActionCard("), "epoch checked before the card");
  const awaits = [...action.matchAll(/await /g)].map((match) => match.index ?? 0);
  const lastAwait = Math.max(...awaits);
  assert(lastCheck > lastAwait, "no await between the last epoch check and painting");
});

check("extracted text is private state and late extractions are dropped (V0.6.2 M0)", () => {
  assert(/\nlet extractionViews = new Map<string, ShownExtraction>\(\);/.test(source), "one map, replaceable");
  const assignments = [...source.matchAll(/(?<!let )\bextractionViews = /g)].length;
  assert(assignments === 1 && body("function clearPrivateState").includes("extractionViews = empty.extractionViews"), "replaced only by the private-state reset");
  const extract = body("async function extractPdf");
  const epoch = extract.indexOf("const epoch = auth.epoch;");
  const call = extract.indexOf('}>("extract_document_text"');
  assert(epoch >= 0 && epoch < call, "epoch taken before the request");
  assert(/await whileSignedIn\(\s*invoke<\{[^}]*\}>\("extract_document_text", \{[^}]*\}\),\s*epoch,\s*\)/.test(extract), "the result is guarded by that epoch");
  const stores = [...extract.matchAll(/extractionViews\.set\(/g)].map((match) => match.index ?? 0);
  assert(stores.length === 2 && stores.every((at) => at > call), "stored only after the guarded result settles");
  assert((source.match(/extractionViews\.set\(/g) ?? []).length === 2, "no other writer");
});

console.log(`finder lock wiring tests passed (${checks} checks)`);
