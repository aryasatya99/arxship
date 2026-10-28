import {
  commandCarriesPrincipal,
  loginRequest,
  logoutRequest,
  registerRequest,
  RECOVERY_KEY,
  rescueConfirmation,
  rescueArgs,
  rescueRequest,
  sessionErrorText,
  SIGN_IN_TO_CHANGE,
} from "./auth.ts";
// Node built-in without @types/node: only readFileSync is used.
const { readFileSync } = (
  globalThis as unknown as {
    process: { getBuiltinModule(id: "node:fs"): { readFileSync(path: URL, encoding: "utf8"): string } };
  }
).process.getBuiltinModule("node:fs");
import { createForkRequest, deleteForkRequest, readForkRequest, requestStoresHostPath } from "./forks.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

test("the window holds no session token (phase 6)", () => {
  const source = readFileSync(new URL("./main.ts", import.meta.url), "utf8");
  for (const leak of ["accountSessionToken", "sessionToken", "session_id", "Authorization", "Bearer", "ses_["]) {
    assert(!source.includes(leak), `main.ts mentions ${leak}`);
  }
  const auth = readFileSync(new URL("./auth.ts", import.meta.url), "utf8");
  assert(!auth.includes("ses_") && !auth.includes("sessionToken"), "auth.ts has no session token helpers");
});

test("login and register commands do not send a principal", () => {
  const login = loginRequest("Mallard", "correct-horse");
  const created = registerRequest("Mallard", "Tq7#mvRw2pLx", "Tq7#mvRw2pLx");
  assert("command" in login && login.command === "login", "login command");
  assert("command" in created && created.command === "register_account", "register command");
  if ("command" in login) {
    assert(login.username === "mallard", "username is normalized");
    assert(commandCarriesPrincipal(login) === false, "login has no principal");
    assert(!JSON.stringify(login).includes("pr_"), "login has no principal id");
  }
  assert("error" in loginRequest("no", "correct-horse"), "short name");
  assert("error" in loginRequest("mallard", "short"), "short password");
  // Sign-in still takes an older account's 8+ character password, and long ones.
  assert("command" in loginRequest("mallard", "eight-ch"), "legacy length");
  assert("command" in loginRequest("mallard", "x".repeat(1024)), "long password");
  assert("error" in loginRequest("mallard", "x".repeat(1025)), "bounded");
  assert("error" in logoutRequest(false), "nothing to sign out");
  const logout = logoutRequest(true);
  assert("command" in logout && logout.command === "logout", "logout command");
  assert(Object.keys(logout).join() === "command", "logout names no session");
});

test("fork commands carry neither a session nor a principal", () => {
  const target = {
    viewLocation: "drive",
    itemLocation: "drive",
    kind: "file",
    relativePath: "Documents/notes.txt",
  };
  const request = createForkRequest(target, true);
  assert("command" in request, "signed-in create");
  if ("command" in request) {
    assert(!("sessionToken" in request), "no session token");
    assert(commandCarriesPrincipal(request) === false, "no principal field");
    assert(requestStoresHostPath(request) === false, "no host path");
  }
  assert("error" in createForkRequest(target, false), "signed out: no fork");
  const read = readForkRequest("fk_0123456789abcdef", "report.txt", true);
  const discard = deleteForkRequest("fk_0123456789abcdef", true);
  assert("command" in read && !("sessionToken" in read), "read has no session");
  assert("command" in discard && !("sessionToken" in discard), "discard has no session");
  assert("error" in readForkRequest("fk_0123456789abcdef", "report.txt", false), "signed out: no read");
});

test("no Drive mutation command carries a session (Rust uses its own)", () => {
  const source = readFileSync(new URL("./main.ts", import.meta.url), "utf8");
  const mutations = [
    "create_folder",
    "rename_item",
    "move_item",
    "delete_item",
    "restore_item",
    "import_document_to_folder",
    "import_native_drop",
    "extract_document_text",
    "set_item_tag",
  ];
  for (const command of mutations) {
    const calls = [...source.matchAll(new RegExp(`invoke(?:<[^>]+>)?\\("${command}", \\{([^}]*)\\}`, "g"))];
    assert(calls.length > 0, `${command} is invoked`);
    for (const call of calls) {
      assert(!/session/i.test(call[1]), `${command} passes no session`);
    }
  }
  const restore = source.match(/invoke<RestoreOutcome>\(request\.command, \{([^}]*)\}/);
  assert(!!restore && !/session/i.test(restore[1]), "version restore passes no session");
});

test("a refused Drive change asks the user to sign in", () => {
  assert(sessionErrorText("Session is not valid") === SIGN_IN_TO_CHANGE, "sign-in message");
  assert(sessionErrorText("Name already exists") === "Name already exists", "other errors unchanged");
});

const NEW_PW = "Kq4!Tidal-Fern-Orbit";

test("rescue names the account and a new password, never an id", () => {
  const ok = rescueRequest("  Alpha-Tester ", NEW_PW, NEW_PW);
  assert("command" in ok && ok.command === "rescue_account", "rescue command");
  if ("command" in ok) {
    assert(ok.username === "alpha-tester", "name normalized like sign-in");
    assert(Object.keys(ok).sort().join() === "command,newPassword,username", "no user id, principal, or session");
    assert(Object.keys(rescueArgs(ok)).sort().join() === "newPassword,username", "only name and password cross");
    assert(commandCarriesPrincipal(ok) === false, "no principal field");
  }
  assert("error" in rescueRequest("", NEW_PW, NEW_PW), "name required");
  assert("error" in rescueRequest("../x", NEW_PW, NEW_PW), "no paths");
  assert("error" in rescueRequest("usr_0000000000000001!", NEW_PW, NEW_PW), "no ids");
  assert("error" in rescueRequest("alpha-tester", "short", "short"), "length");
  assert("error" in rescueRequest("alpha-tester", "new-password-1", "new-password-1"), "the policy applies to resets");
  assert("error" in rescueRequest("alpha-tester", NEW_PW, `${NEW_PW}x`), "confirmation must match");
});

test("a recovery-key reset sends the name, the key, and the new password only", () => {
  const key = "ARXK-0123A-BCDEF-GHJKM-NPQRS-TVWXY-Z0";
  const ok = rescueRequest("QA_Smoke", NEW_PW, NEW_PW, "key", `  ${key} `);
  assert("command" in ok && ok.command === "recover_with_key", "recovery command");
  if ("command" in ok && ok.command === "recover_with_key") {
    assert(ok.username === "qa_smoke" && ok.recoveryKey === key, "trimmed key, normalized name");
    assert(Object.keys(rescueArgs(ok)).sort().join() === "newPassword,recoveryKey,username", "no id, principal, or session");
    assert(commandCarriesPrincipal(ok) === false, "no principal field");
    assert(ok.recoveryKey !== ok.newPassword, "the key is separate from the password");
  }
  assert("error" in rescueRequest("qa_smoke", NEW_PW, NEW_PW, "key", ""), "key required");
  assert("error" in rescueRequest("qa_smoke", NEW_PW, NEW_PW, "key", "x".repeat(65)), "key bounded");
  assert("error" in rescueRequest("qa_smoke", "Password123!", "Password123!", "key", key), "common password refused");
  // The Mac method never sends a key, even if one was typed.
  const mac = rescueRequest("qa_smoke", NEW_PW, NEW_PW, "mac", key);
  assert("command" in mac && mac.command === "rescue_account" && !JSON.stringify(mac).includes("ARXK"), "no key for Mac");
});

test("account creation requires the policy and a confirmation", () => {
  assert("command" in registerRequest("mallard", NEW_PW, NEW_PW), "strong and confirmed");
  const mismatch = registerRequest("mallard", NEW_PW, `${NEW_PW}!`);
  assert("error" in mismatch && mismatch.error === "The passwords do not match.", "confirmation mismatch");
  for (const weak of ["correct-horse", "Tq7#mvRw2pL", "tq7#mvrw2plxz", "Password123!", "Mallard-Pond-77!"]) {
    const refused = registerRequest("mallard", weak, weak);
    assert("error" in refused, `refused: ${weak}`);
    if ("error" in refused) assert(!refused.error.includes(weak), "the message never repeats the password");
  }
});

test("recovery keys are recognized only in the shown form", () => {
  assert(RECOVERY_KEY.test("ARXK-0123A-BCDEF-GHJKM-NPQRS-TVWXY-Z0"), "shown form");
  for (const bad of ["", "ARXK-0123A-BCDEF-GHJKM-NPQRS-TVWXY", "arxk-0123a-bcdef-ghjkm-npqrs-tvwxy-z0", "ARXK-0123U-BCDEF-GHJKM-NPQRS-TVWXY-Z0", "ses_" + "ab".repeat(32)]) {
    assert(!RECOVERY_KEY.test(bad), `rejected: ${bad}`);
  }
});

const source = readFileSync(new URL("./main.ts", import.meta.url), "utf8");
function between(from: string, to: string): string {
  const start = source.indexOf(from);
  const end = source.indexOf(to, start + 1);
  assert(start >= 0 && end > start, `section ${from}`);
  return source.slice(start, end);
}
// The account code region (it began at the session token variable before phase 6).
const accountCode = between("type AccountSession", "async function signOutAccount");

test("the recovery key and new passwords never persist in the page or storage", () => {
  const rescue = between("async function submitRescue", "async function resumeAccount");
  assert(!/localStorage|sessionStorage|indexedDB|console\./.test(accountCode), "no storage or logging in the account flows");
  for (const file of ["./auth.ts", "./passwordPolicy.ts"]) {
    const text = readFileSync(new URL(file, import.meta.url), "utf8");
    assert(!/localStorage|sessionStorage|indexedDB|console\.|fetch\(|XMLHttpRequest|sendBeacon/.test(text), `${file} keeps passwords local`);
  }
  // Only the account panel's own fields hold them; no URL, history, or dataset.
  assert(!/location\.|history\.(push|replace)State|\.dataset\.(password|key)/.test(accountCode), "no URL or dataset copies");
  const close = between("function closeAccountPanel", "type AccountView");
  assert(close.includes("recoveryKeyPending()") && close.includes("clearAccountSecrets()"), "closing clears secrets, but not before the key is acknowledged");
  const fields = between("const PASSWORD_FIELDS", "];");
  for (const field of ["#account-password", "#create-password", "#create-confirm", "#rescue-key", "#rescue-password", "#rescue-confirm"]) {
    assert(fields.includes(field), `listed: ${field}`);
  }
  const clear = between("function clearAccountSecrets", "function clearPasswordFields");
  assert(clear.includes("PASSWORD_FIELDS") && clear.includes("#recovery-key-value") && clear.includes("#rescue-name"), "everything cleared");
  assert(/invoke<AccountRescued>\(request\.command, rescueArgs\(request\)\)/.test(rescue), "only rescueArgs cross to Rust");
});

test("password fields are cleared after failure, cancel, success, idle, and leaving", () => {
  // Failure.
  const rescue = between("async function submitRescue", "async function resumeAccount");
  assert(/catch \(error\) \{[^}]*clearPasswordFields\(\)/.test(rescue), "failed reset clears");
  const create = between("async function submitCreateAccount", "\n}\n");
  assert(/catch \(error\) \{\s*clearPasswordFields\(\)/.test(create), "failed creation clears");
  const signIn = between("async function submitAccount", "async function submitCreateAccount");
  assert(signIn.indexOf('password.value = ""') < signIn.indexOf("invoke<"), "sign-in clears before the request settles");
  // Success.
  assert(create.indexOf("clearAccountSecrets()") > create.indexOf("await invoke<AccountCreated>") , "created: cleared");
  assert(create.indexOf("clearAccountSecrets()") < create.indexOf("showRecoveryKey("), "cleared before the key is shown");
  assert(rescue.indexOf("clearAccountSecrets()") < rescue.indexOf("showRecoveryKey("), "reset: cleared before the key is shown");
  // Cancel and leaving.
  for (const cancel of ['querySelector("#create-cancel")', 'querySelector("#rescue-cancel")']) {
    const handler = source.slice(source.indexOf(cancel), source.indexOf("});", source.indexOf(cancel)));
    assert(handler.includes("clearAccountSecrets()"), `${cancel} clears`);
  }
  assert(source.includes('window.addEventListener("pagehide", clearAccountSecrets)'), "leaving the page clears");
  // Idle timeout: typed secrets go, a shown recovery key stays until acknowledged.
  const idle = between("function armSecretTimeout", "function inputValue");
  assert(idle.includes("clearPasswordFields()") && idle.includes('view === "key"'), "idle clears typed secrets only");
  assert(source.includes('querySelector("#account-panel")?.addEventListener("input", armSecretTimeout)'), "idle timer armed on input");
  // Switching to the Mac method drops a typed key.
  const method = between("function showRecoveryMethod", "function renderPasswordHelp");
  assert(method.includes('querySelector("#rescue-key")') && method.includes('value = ""'), "key dropped");
});

test("the strength UI never copies the password into the page", () => {
  const render = between("function renderPasswordHelp", "type AccountRescued");
  assert(!/(textContent|value|title|label) = (password|confirm|name)\s*[;,)]|setAttribute\(|innerHTML/.test(render), "only labels and classes");
  const html = readFileSync(new URL("../index.html", import.meta.url), "utf8");
  for (const id of ["create-password", "create-confirm", "rescue-password", "rescue-confirm", "rescue-key", "account-password"]) {
    const tag = html.match(new RegExp(`<input id="${id}"[^>]*>`));
    assert(!!tag && /type="password"/.test(tag[0]), `${id} is a password field`);
    assert(!!tag && !/maxlength="(8|128)"/.test(tag[0]), `${id} has no low length cap`);
  }
  assert(/id="rescue-name"[^>]*autocomplete="off"/.test(html), "the target never autofills");
  assert(!/<input id="rescue-name"[^>]*value=/.test(html), "the target starts empty");
});

test("the rescue target is only what was typed, never the signed-in account", () => {
  const forQa = rescueRequest("qa_smoke", NEW_PW, NEW_PW);
  const forAlpha = rescueRequest("alpha-tester", NEW_PW, NEW_PW);
  assert("command" in forQa && "command" in forAlpha, "requests");
  if (!("command" in forQa) || !("command" in forAlpha)) return;
  // Signed in as alpha-tester, typing qa_smoke targets qa_smoke.
  const qa = rescueConfirmation(forQa, "alpha-tester");
  assert(qa.target === "qa_smoke", "typed target");
  assert(qa.note.includes("signed in as alpha-tester") && qa.note.includes("not changed"), "names the untouched signed-in account");
  // Typing alpha-tester targets alpha-tester, and says it is the signed-in one.
  const alpha = rescueConfirmation(forAlpha, "alpha-tester");
  assert(alpha.target === "alpha-tester" && alpha.note.includes("signed in now"), "self-rescue is explicit");
  // Signed out: still only the typed name.
  assert(rescueConfirmation(forQa, "").target === "qa_smoke", "signed out");
  // The signed-in name never becomes the target, even when nothing is typed.
  assert("error" in rescueRequest("", NEW_PW, NEW_PW), "empty target refused");
  assert("error" in rescueRequest("   ", NEW_PW, NEW_PW), "blank target refused");
});

test("the rescue form never inherits the sign-in name and confirms before macOS", () => {
  const forgot = source.slice(source.indexOf('querySelector("#account-forgot")'), source.indexOf('querySelector("#rescue-cancel")'));
  // Creating an account does not carry the sign-in fields over either.
  const create = source.slice(source.indexOf('querySelector("#account-create")'), source.indexOf('querySelector("#account-create-form")'));
  assert(!create.includes("#account-name") && !/accountUsername/.test(create), "new account starts empty");
  assert(create.indexOf("clearAccountSecrets()") < create.indexOf('showAccountView("create")'), "cleared before the form shows");
  assert(!forgot.includes("#account-name") && !/accountUsername/.test(forgot), "no copy from the sign-in form or session");
  assert(forgot.indexOf("clearAccountSecrets()") < forgot.indexOf('showAccountView("rescue")'), "target cleared before the form shows");
  const clear = source.slice(source.indexOf("function clearAccountSecrets"), source.indexOf("function rescueMessage"));
  assert(clear.includes('"#rescue-name"') && clear.includes("pendingRescue = null"), "target cleared with the secrets");
  const review = source.slice(source.indexOf("function reviewRescue"), source.indexOf("async function submitRescue"));
  assert(/rescueRequest\(name\.value, password\.value, confirm\.value, selectedRecoveryMethod\(\), key\.value, phrase, passphrase\)/.test(review), "target comes from the typed field");
  assert(review.includes('querySelector("#rescue-name")'), "the rescue field, not the sign-in field");
  assert(!review.includes("invoke("), "reviewing does not reset anything");
  assert(review.includes('showAccountView("confirm")') && review.includes("textContent = shown.target"), "confirmation names the exact target");
  const submit = source.slice(source.indexOf("async function submitRescue"), source.indexOf("async function resumeAccount"));
  assert(/const request = pendingRescue;/.test(submit) && !/accountUsername/.test(submit), "only the confirmed, typed target is sent");
  const handlers = source.slice(source.indexOf('querySelector("#account-rescue-form")'), source.indexOf('querySelector("#recovery-saved")'));
  assert(handlers.includes("reviewRescue()") && handlers.indexOf("reviewRescue()") < handlers.indexOf("submitRescue()"), "form submit only reviews; the confirm button resets");
  assert((source.match(/invoke<AccountRescued>/g) ?? []).length === 1, "one rescue call site");
});

test("L1-5: a reset with the recovery phrase sends the words, never a key", () => {
  const phrase = "abandon ".repeat(23) + "art";
  const missing = rescueRequest("alpha-tester", NEW_PW, NEW_PW, "phrase", "", "", "");
  assert("error" in missing && missing.error === "Enter your 24-word recovery phrase.", JSON.stringify(missing));
  const ok = rescueRequest("alpha-tester", NEW_PW, NEW_PW, "phrase", "", ` ${phrase} `, "a long passphrase here");
  assert(!("error" in ok) && ok.command === "recover_with_phrase", JSON.stringify(ok));
  if (!("error" in ok)) {
    assert(JSON.stringify(rescueArgs(ok)) === JSON.stringify({ username: "alpha-tester", phrase, passphrase: "a long passphrase here", newPassword: NEW_PW }), JSON.stringify(rescueArgs(ok)));
  }
});

console.log(`\n${passed} auth tests passed`);
