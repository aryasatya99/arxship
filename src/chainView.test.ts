import { chainRows, mutationLabel, verifyText, type ChainEntry, type ChainReport } from "./chainView.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

const entries: ChainEntry[] = [
  { n: 3, time: "2026-10-27T10:05:00Z", hash: "a1b2c3d4e5f6", mutation: "external_change", result: "success", anchor: "Local only" },
  { n: 2, time: "2026-10-27T10:04:00Z", hash: "0f0f0f0f0f0f", mutation: "rename", result: "failed", anchor: "Local only" },
  { n: 1, time: "2026-10-27T10:03:00Z", hash: "123456789abc", mutation: "view_group_by", result: "denied", anchor: "Local only" },
  { n: 0, time: "2026-10-27T10:00:00Z", hash: "ffffffffffff", mutation: "chain_genesis", result: "", anchor: "Local only" },
];

const rows = chainRows(entries, (iso) => iso.slice(11, 16));
assert(rows.length === 4, "one row per block");
assert(JSON.stringify(rows[0]) === JSON.stringify({ block: "#3", time: "10:05", event: "Changed in another app", hash: "a1b2c3d4e5f6", status: "Local only" }), JSON.stringify(rows[0]));
assert(rows[1].event === "Rename (failed)", rows[1].event);
assert(rows[2].event === "View group by (refused)", rows[2].event);
assert(rows[3].event === "Chain started", rows[3].event);
assert(mutationLabel("trash") === "Move to Trash" && mutationLabel("device_key") === "New device key", "labels");

const ok: ChainReport = { ok: true, blocks: 4, head: "ab".repeat(32), problem: null, key_changes: [], cross_signed: [], message: "Chain verified: 4 blocks, every signature and link checked, the audit log matches." };
// Anchoring is shown per block (Local only, Pending, Anchored…), never assumed here.
assert(verifyText(ok) === "✓ Chain verified: 4 blocks, every signature and link checked, the audit log matches. Head abababababab.", verifyText(ok));
const rotated: ChainReport = { ...ok, key_changes: [4, 9] };
assert(verifyText(rotated).includes("The device key changed at block #4 and #9."), verifyText(rotated));
const switched: ChainReport = { ...ok, key_changes: [4, 9], cross_signed: [9] };
assert(verifyText(switched).includes("The device key changed at block #4 and #9 (#9 signed by the previous key)."), verifyText(switched));
const broken: ChainReport = { ok: false, blocks: 4, head: "", problem: { block: 2, reason: "block #2 was changed" }, key_changes: [], cross_signed: [], message: "Chain check failed at block #2: block #2 was changed" };
assert(verifyText(broken) === "✗ Chain check failed at block #2: block #2 was changed", verifyText(broken));
const empty: ChainReport = { ok: true, blocks: 0, head: "", problem: null, key_changes: [], cross_signed: [], message: "No blocks yet: the chain starts with the first Drive change." };
assert(verifyText(empty) === "No blocks yet: the chain starts with the first Drive change.", verifyText(empty));

console.log("chainView tests passed");
