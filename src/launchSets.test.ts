import { addPrompt, deleteSetMessage, itemAppLabel, itemStatusLabel } from "./launchSets.ts";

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
console.log("launchSets tests passed (8 checks)");
