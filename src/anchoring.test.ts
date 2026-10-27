import { anchorStatusText, exportedText, hostsText, type AnchorReport } from "./anchoring.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

const base: AnchorReport = {
  enabled: false,
  message: "",
  calendars: ["https://alice.btc.calendar.opentimestamps.org", "https://bob.btc.calendar.opentimestamps.org"],
  explorers: ["https://mempool.space", "https://blockstream.info"],
  anchors: [],
};

assert(anchorStatusText(base) === "Off. Nothing is sent.", anchorStatusText(base));
assert(anchorStatusText({ ...base, enabled: true }) === "On. No anchor yet: use Anchor Now, or wait for the daily anchor.", "on, none yet");
const pending = {
  ...base,
  enabled: true,
  message: "Block #6 was sent to 2 calendar(s); Bitcoin confirmation takes a few hours.",
  anchors: [{ head: 6, status: "Pending Bitcoin", created: 1_800_000_000, reason: "manual", calendars: 2, last_error: "" }],
};
assert(
  anchorStatusText(pending) === "Block #6 was sent to 2 calendar(s); Bitcoin confirmation takes a few hours. Newest anchor: block #6 — Pending Bitcoin (2 calendars).",
  anchorStatusText(pending),
);
const stuck = { ...pending, message: "", anchors: [{ ...pending.anchors[0], status: "Pending verification", last_error: "Pending verification: the explorers disagree about block 860000" }] };
assert(anchorStatusText(stuck).endsWith("Pending verification. Pending verification: the explorers disagree about block 860000."), anchorStatusText(stuck));
assert(hostsText(base) === "Calendars: alice.btc.calendar.opentimestamps.org, bob.btc.calendar.opentimestamps.org. Explorers: mempool.space, blockstream.info.", hostsText(base));
assert(exportedText("ARXSHIP-chain-proof-20261027-120000", false) === "Exported to “ARXSHIP-chain-proof-20261027-120000” (without event details). Its README explains how to check it with ots verify.", "export text");
assert(exportedText(null, false) === "", "cancelled");

console.log("anchoring tests passed");
