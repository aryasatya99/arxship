import { appIconSrc, openedWithText } from "./openWith.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

assert(openedWithText("plan.dwg", "AutoCAD", "open") === "Opened “plan.dwg” in AutoCAD.", "file");
assert(
  openedWithText("App", "Visual Studio Code", "open_project") ===
    "Opened “App” in Visual Studio Code as a project. Files in a project are not versioned automatically; use Git for their history.",
  "project",
);
const app = { name: "Preview", bundle_id: "com.apple.Preview", is_default: true, icon_png_base64: "iVBOR" };
assert(appIconSrc(app) === "data:image/png;base64,iVBOR", "icon");
assert(appIconSrc({ ...app, icon_png_base64: "" }) === "", "no icon");
console.log("openWith tests passed (4 checks)");
