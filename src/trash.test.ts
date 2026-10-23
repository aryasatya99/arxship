import {
  HIDDEN_NAME_BADGE,
  deletePermanentlyMessage,
  keepBothMessage,
  nameIsTaken,
  restoreAsSuggestion,
  trashMenuActions,
} from "./trash.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;
function test(name: string, body: () => void): void {
  body();
  passed += 1;
  console.log(`ok ${name}`);
}

test("a hidden name is restored only under a new name, or deleted", () => {
  assert(JSON.stringify(trashMenuActions({ hidden_name: true })) === JSON.stringify(["Restore As…", "Delete Permanently…", "Get Info"]), "hidden");
  assert(JSON.stringify(trashMenuActions({ hidden_name: false })) === JSON.stringify(["Restore", "Get Info"]), "visible");
  assert(JSON.stringify(trashMenuActions({})) === JSON.stringify(["Restore", "Get Info"]), "older Rust without the flag");
  assert(HIDDEN_NAME_BADGE === "hidden name", HIDDEN_NAME_BADGE);
});

test("Restore As suggests the name without its leading dots", () => {
  assert(restoreAsSuggestion(".venv") === "venv", ".venv");
  assert(restoreAsSuggestion("..notes.txt") === "notes.txt", "..notes.txt");
  assert(restoreAsSuggestion("...") === "restored item", "only dots");
});

test("only a taken name offers Keep Both", () => {
  assert(nameIsTaken({ code: "already_exists", message: "An item with this name already exists in the original location" }), "taken");
  assert(!nameIsTaken({ code: "not_found", message: "x" }), "other code");
  assert(!nameIsTaken("already_exists"), "a string is not a Rust error");
  assert(keepBothMessage("notes.txt").includes("notes.txt") && keepBothMessage("notes.txt").includes("already exists"), "message");
});

test("delete permanently says it cannot be undone", () => {
  const message = deletePermanentlyMessage(".venv");
  assert(message.includes("“.venv”") && message.includes("cannot be undone"), message);
});

console.log(`${passed} passed`);
