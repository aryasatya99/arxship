import { extractDoneText, extractNoticeText, extractProgressText } from "./askExtract.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

let passed = 0;
function test(name: string, body: () => void): void {
  body();
  passed += 1;
  console.log(`ok ${name}`);
}

test("the notice counts documents, never names them", () => {
  assert(extractNoticeText(0) === null, "nothing to say");
  assert(extractNoticeText(1) === "1 document needs text extraction", "one");
  assert(extractNoticeText(3) === "3 documents need text extraction", "many");
});

test("progress and the result suggest asking again", () => {
  assert(extractProgressText(2, 5) === "Extracting 2 of 5…", "progress");
  assert(extractDoneText(3, 0) === "Text extracted from 3 documents. Ask again to include them.", "all done");
  assert(extractDoneText(1, 0) === "Text extracted from 1 document. Ask again to include it.", "one done");
  assert(extractDoneText(2, 1) === "Text extracted from 2 documents; 1 could not be extracted. Ask again to include them.", "partial");
  assert(extractDoneText(0, 2) === "2 documents could not be extracted.", "none");
});

console.log(`${passed} passed`);
