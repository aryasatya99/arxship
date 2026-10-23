import { menuPosition } from "./menuPosition.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;
function test(name: string, body: () => void): void {
  body();
  passed += 1;
  console.log(`ok ${name}`);
}

const viewport = { width: 800, height: 600 };
const size = { width: 220, height: 340 };

test("a menu that fits opens at the pointer", () => {
  const at = menuPosition({ x: 100, y: 80 }, size, viewport);
  assert(at.left === 100 && at.top === 80 && at.maxHeight === null, JSON.stringify(at));
});

test("near the bottom it opens upward, near the right edge leftward", () => {
  const at = menuPosition({ x: 700, y: 560 }, size, viewport);
  assert(at.top === 560 - 340 && at.left === 700 - 220, JSON.stringify(at));
  assert(at.top + size.height <= viewport.height && at.left + size.width <= viewport.width, "inside");
});

test("no room above or below: pinned inside the window", () => {
  const at = menuPosition({ x: 10, y: 300 }, { width: 220, height: 400 }, viewport);
  assert(at.top >= 8 && at.top + 400 <= viewport.height - 8, JSON.stringify(at));
});

test("taller than the window: from the top margin, scrolling", () => {
  const at = menuPosition({ x: 10, y: 300 }, { width: 220, height: 900 }, viewport);
  assert(at.top === 8 && at.maxHeight === viewport.height - 16, JSON.stringify(at));
});

test("never a negative position", () => {
  const at = menuPosition({ x: -50, y: -50 }, size, { width: 200, height: 200 });
  assert(at.left >= 0 && at.top >= 0, JSON.stringify(at));
});

console.log(`${passed} passed`);
