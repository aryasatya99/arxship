import {
  chooseProvider,
  parseProviders,
  providerFailureMessage,
  providerMenuDetail,
  providerName,
  withSavedKey,
} from "./providers.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

const BODY = {
  providers: [
    { id: "claude", name: "Claude", model: "claude-opus-5-5", available: false, status: "Not configured", capabilities: ["chat"] },
    { id: "chatgpt", name: "ChatGPT", model: "", available: false, status: "Not configured" },
    { id: "gemini", name: "Gemini", model: "", available: false, status: "Not installed" },
    { id: "ollama", name: "Ollama Local", model: "qwen3:4b", available: true, status: "Available" },
    { id: "evil", name: "Evil", model: "x", available: true, status: "Available" },
  ],
};

test("the registry is parsed to known providers only", () => {
  const statuses = parseProviders(BODY);
  assert(statuses.map((status) => status.id).join() === "claude,chatgpt,gemini,ollama", "four known providers");
  assert(parseProviders({ providers: "x" }).length === 0, "bad body");
  assert(parseProviders(null).length === 0, "null body");
  assert(!JSON.stringify(statuses).includes("capabilities"), "only display fields are kept");
});

test("selection keeps the user's choice and defaults to the local model", () => {
  assert(chooseProvider("claude") === "claude", "remembered choice kept even if unavailable");
  assert(chooseProvider(null) === "ollama", "default");
  assert(chooseProvider("gpt-9") === "ollama", "unknown id");
});

test("unavailable providers say why; available ones show the model", () => {
  const statuses = parseProviders(BODY);
  assert(providerMenuDetail(statuses[0]) === "Not configured", "not configured");
  assert(providerMenuDetail(statuses[2]) === "Not installed", "not installed");
  assert(providerMenuDetail(statuses[3]) === "qwen3:4b", "model");
  assert(providerName("ollama", statuses) === "Ollama Local", "name");
});

test("failure messages are plain and never echo raw errors", () => {
  const statuses = parseProviders(BODY);
  assert(
    providerFailureMessage("claude", statuses, "Claude is unavailable.") ===
      "Claude is unavailable. Choose another model from the menu above.",
    "server message kept",
  );
  for (const raw of ["401 Authorization: Bearer sk-ant-xyz", "/Users/me/ARXSHIP-Vault failed", "<img src=x>"]) {
    const message = providerFailureMessage("claude", statuses, raw);
    assert(message === "Claude is unavailable. Choose another model from the menu above.", `sanitized: ${raw}`);
  }
});

test("a local search failure does not suggest switching models", () => {
  const statuses = parseProviders(BODY);
  const message = providerFailureMessage(
    "claude",
    statuses,
    "ARXSHIP search is unavailable. Start Ollama Local for retrieval.",
  );
  assert(message === "ARXSHIP search is unavailable. Start Ollama Local for retrieval.", "no switch hint");
});

test("Claude is usable only with a saved key and the SDK installed", () => {
  const listed = parseProviders({
    providers: [
      { id: "claude", name: "Claude", model: "claude-sonnet-5-5", available: false, status: "Not configured", installed: false },
      { id: "ollama", name: "Ollama Local", model: "qwen3:4b", available: true, status: "Available" },
    ],
  });
  assert(listed[1].installed === true, "installed defaults to true");
  const none = withSavedKey(listed, false);
  assert(none[0].available === false && none[0].status === "Not configured", "no key");
  const noSdk = withSavedKey(listed, true);
  assert(noSdk[0].available === false && noSdk[0].status === "Key saved; SDK not installed", "key without SDK");
  const ready = withSavedKey([{ ...listed[0], installed: true }, listed[1]], true);
  assert(ready[0].available === true && ready[0].status === "Ready (not tested)", "ready");
  assert(withSavedKey(listed, true)[1] === listed[1], "others unchanged");
});

console.log(`${passed} passed`);
