// Phases 6 and 6.2: neither the desktop session nor the Remote Drive API
// session reaches the window. Static checks over every window source (tests
// excluded), including the remote client.
const fs = (
  globalThis as unknown as {
    process: {
      getBuiltinModule(id: "node:fs"): {
        readFileSync(path: URL, encoding: "utf8"): string;
        readdirSync(path: URL): string[];
      };
    };
  }
).process.getBuiltinModule("node:fs");

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

const here = new URL("./", import.meta.url);
const sources = fs
  .readdirSync(here)
  .filter((name) => name.endsWith(".ts") && !name.endsWith(".test.ts") && name !== "vite-env.d.ts");
// Phase 6.2: remote.ts is scanned too; the remote session also stays in Rust.
assert(sources.includes("remote.ts"), "remote.ts is scanned");
assert(sources.includes("main.ts") && sources.includes("authState.ts") && sources.length >= 15, `sources: ${sources.join()}`);

const LEAKS: Array<[RegExp, string]> = [
  [/sessionToken/, "a session token argument"],
  [/session_id/, "the session id field"],
  [/\bBearer\b/, "a bearer header"],
  [/Authorization/, "an Authorization header"],
  [/ses_\[|ses_\$|`ses_|"ses_|'ses_/, "the session token format"],
  [/accountSessionToken/, "the old token variable"],
];

let checks = 0;
for (const name of [...sources, "../index.html"]) {
  const text = fs.readFileSync(new URL(name, here), "utf8");
  for (const [pattern, what] of LEAKS) {
    assert(!pattern.test(text), `${name} contains ${what}`);
  }
  // Nothing about a session is persisted by the window.
  for (const line of text.split("\n").filter((line) => /localStorage|sessionStorage|indexedDB/.test(line))) {
    assert(!/session|token|auth/i.test(line), `${name} stores session data: ${line.trim()}`);
  }
  checks += 1;
}

// Provider status (audit D): public, fixed labels; the window sends nothing
// with it, not even headers.
assert(/await fetch\("http:\/\/localhost:8000\/ai\/providers"\);/.test(fs.readFileSync(new URL("main.ts", here), "utf8")), "providers fetch has no options");

// The window calls the AI routes through Rust only.
const main = fs.readFileSync(new URL("main.ts", here), "utf8");
const fetches = [...main.matchAll(/fetch\(\s*"([^"]+)"/g)].map((match) => match[1]);
assert(JSON.stringify(fetches) === JSON.stringify(["http://localhost:8000/ai/providers"]), `fetches: ${fetches.join()}`);
assert(main.includes('"ask_chat"') || /askRequest\("ask_chat"/.test(main), "questions go through ask_chat");
assert(/askRequest\("ask_action_draft"/.test(main), "drafts go through ask_action_draft");
assert(/await invoke\("logout"\);/.test(main), "sign-out names no session");

console.log(`native session window checks passed (${checks} files)`);
