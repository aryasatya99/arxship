import {
  ANSWER_STOPPED,
  ASK_STOPPED,
  applyAskEvent,
  askStreamOver,
  askStreamProblem,
  createAskCoordinator,
  initialAskStream,
  phaseSteps,
  sourcePlace,
  stopAskStream,
  type AskEvent,
  type AskStreamState,
} from "./askStream.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;
function test(name: string, body: () => void): void {
  body();
  passed += 1;
  console.log(`ok ${name}`);
}

const fold = (events: AskEvent[], from: AskStreamState = initialAskStream()) =>
  events.reduce(applyAskEvent, from);
const steps = (state: AskStreamState) => phaseSteps(state).map((step) => step.state).join(",");

test("phases move forward and mark the steps", () => {
  let state = initialAskStream();
  assert(steps(state) === "pending,pending,pending,pending", steps(state));
  state = fold([{ type: "phase", phase: "indexing" }], state);
  assert(steps(state) === "current,pending,pending,pending", steps(state));
  state = fold([{ type: "heartbeat" }, { type: "phase", phase: "searching" }], state);
  assert(steps(state) === "done,current,pending,pending", steps(state));
  state = fold([{ type: "phase", phase: "indexing" }], state);
  assert(state.phase === "searching", "phases never move back");
  state = fold([{ type: "sources", sources: [{ relative_path: "a.txt" }] }, { type: "phase", phase: "thinking" }], state);
  assert(steps(state) === "done,done,current,pending", steps(state));
  state = fold([{ type: "phase", phase: "writing" }], state);
  assert(steps(state) === "done,done,done,current", steps(state));
  state = fold([{ type: "answer", text: "Hi", indexing: { complete: true } }, { type: "done" }], state);
  assert(steps(state) === "done,done,done,done" && state.answer === "Hi" && askStreamOver(state), JSON.stringify(state));
});

test("labels say Thinking, then Writing answer", () => {
  const labels = phaseSteps(initialAskStream()).map((step) => step.label);
  assert(JSON.stringify(labels) === JSON.stringify(["Indexing your documents…", "Finding sources…", "Thinking…", "Writing answer…"]), labels.join("|"));
});

test("an answer without thinking (nothing indexed) still finishes every reached step", () => {
  const state = fold([
    { type: "phase", phase: "indexing" },
    { type: "phase", phase: "searching" },
    { type: "sources", sources: [] },
    { type: "answer", text: "No text." },
    { type: "done" },
  ]);
  assert(steps(state) === "done,done,pending,pending", steps(state));
});

test("an error ends the stream and says the answer stopped", () => {
  const state = fold([
    { type: "phase", phase: "thinking" },
    { type: "error", code: "provider_unavailable", message: "Ollama Local is unavailable." },
    { type: "answer", text: "late" },
    { type: "done" },
  ]);
  assert(state.answer === null && !state.done, "nothing after the error counts");
  assert(askStreamProblem(state) === `${ANSWER_STOPPED} Ollama Local is unavailable.`, String(askStreamProblem(state)));
  assert(steps(state) === "done,done,current,pending", steps(state));
});

test("stop ends the stream; later events change nothing", () => {
  let state = stopAskStream(fold([{ type: "phase", phase: "indexing" }]));
  state = fold([{ type: "answer", text: "late" }, { type: "done" }], state);
  assert(state.stopped && state.answer === null && askStreamProblem(state) === ASK_STOPPED, JSON.stringify(state));
  const finished = fold([{ type: "answer", text: "x" }, { type: "done" }]);
  assert(stopAskStream(finished) === finished, "a finished answer is not stopped");
});

test("unknown or malformed events are ignored", () => {
  const start = initialAskStream();
  for (const event of [
    { type: "thinking", text: "rules" },
    { type: "phase", phase: "hacking" },
    { type: "sources", sources: "a.txt" },
    { type: "answer", text: 5 },
    null,
  ]) {
    assert(applyAskEvent(start, event as unknown as AskEvent) === start, JSON.stringify(event));
  }
});

test("sources show logical names only", () => {
  assert(sourcePlace({ location: "drive", relative_path: "Projects/a.txt" }) === "Projects/a.txt", "drive");
  assert(sourcePlace({ location: "documents", relative_path: "b.md" }) === "Documents / b.md", "documents");
  assert(sourcePlace({ filename: "c.txt" }) === "c.txt", "filename");
  assert(sourcePlace({}) === "Document", "fallback");
});

test("one question in flight: a newer one replaces it", () => {
  const asks = createAskCoordinator();
  const first = asks.start();
  assert(first.previous === null && asks.isActive(first.id), "first");
  const second = asks.start();
  assert(second.previous === first.id && !asks.isActive(first.id) && asks.isActive(second.id), "second replaces first");
  assert(!asks.end(first.id), "the replaced question cannot end the current one");
  assert(asks.end(second.id) && !asks.isActive(second.id), "stop");
  assert(asks.start().previous === null, "nothing to replace after the end");
});

console.log(`${passed} passed`);
