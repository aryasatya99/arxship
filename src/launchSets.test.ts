import { addPrompt, deleteSetMessage, itemAppLabel, itemStatusLabel, openAllSummary } from "./launchSets.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

assert(itemStatusLabel({ status: "available" }) === "", "available");
assert(itemStatusLabel({ status: "in_trash" }) === "In Trash", "in trash");
assert(itemStatusLabel({ status: "missing" }) === "Missing", "missing");
assert(itemAppLabel({ bundle_id: "", app_name: "", app_installed: true }) === "Default App", "default");
assert(itemAppLabel({ bundle_id: "com.x.Y", app_name: "Y", app_installed: true }) === "Y", "named");
assert(itemAppLabel({ bundle_id: "com.x.Gone", app_name: "", app_installed: false }) === "Not installed", "not installed");
assert(addPrompt(1) === "Add 1 item to a Launch Set:" && addPrompt(3) === "Add 3 items to a Launch Set:", "prompt");
assert(deleteSetMessage("Work") === "Delete the Launch Set “Work”? Its files are not touched.", "delete");
assert(openAllSummary({ opened: 3, skipped: [], failed: [] }) === "Opened 3 of 3 items.", "all");
assert(
  openAllSummary({ opened: 2, skipped: ["a.txt (In Trash)", "b.docx (not installed)"], failed: ["c.pdf: Refused"] }) ===
    "Opened 2 of 5 items. Skipped 2: a.txt (In Trash), b.docx (not installed). Could not open 1: c.pdf: Refused.",
  "mixed",
);
console.log("launchSets tests passed (10 checks)");
