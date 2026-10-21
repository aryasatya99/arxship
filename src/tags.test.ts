import { TAG_DEFINITIONS, parseTagQuery, sortTags, tagDefinition, tagQuery } from "./tags.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;

function test(name: string, run: () => void): void {
  run();
  passed += 1;
  console.log(`ok ${name}`);
}

test("seven ordered tags with stable ids", () => {
  assert(TAG_DEFINITIONS.length === 7, "seven tags");
  assert(TAG_DEFINITIONS.map((tag) => tag.id).join() === "red,orange,yellow,green,blue,purple,gray", "ids and order");
  assert(TAG_DEFINITIONS.every((tag, index) => tag.order === index), "order field");
  assert(tagDefinition("blue")?.name === "Blue", "display name");
  assert(tagDefinition("crimson") === null, "unknown tag");
});

test("tag lists keep known ids in display order", () => {
  assert(sortTags(["blue", "green", "blue", "x", "red"]).join() === "red,green,blue", "sorted and deduped");
  assert(sortTags([]).length === 0, "empty");
});

test("only an exact tag: query becomes a tag search", () => {
  assert(parseTagQuery("tag:Red") === "red", "name");
  assert(parseTagQuery("TAG:blue") === "blue", "case-insensitive id");
  assert(parseTagQuery("  tag: Purple ") === "purple", "spaces");
  assert(tagQuery("blue") === "tag:Blue", "query text");
  for (const normal of ["red", "report tag:red", "tag:red notes", "tag:", "tag:crimson", "tags:red", "tag:../red", "tag:red;rm"]) {
    assert(parseTagQuery(normal) === null, `stays a normal search: ${normal}`);
  }
});

console.log(`${passed} passed`);
