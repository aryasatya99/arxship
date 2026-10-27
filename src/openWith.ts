/**
 * "Open With…" in the window: what the status line says after an item
 * opened in the app the person chose. Rust lists the apps and opens.
 */

export type AppChoice = {
  name: string;
  bundle_id: string;
  is_default: boolean;
  icon_png_base64: string;
  /** A known AI or cloud app (Rust decides by bundle id). */
  uploads_online: boolean;
};

export const ONLINE_APP_WARNING = "This app may upload the file to an online service.";

export function onlineAppConfirmText(itemName: string, appName: string): string {
  return `${ONLINE_APP_WARNING} Open “${itemName}” in ${appName} anyway? A copy may then be stored outside this Mac.`;
}

export const PROJECT_NOTE = "Files in a project are not versioned automatically; use Git for their history.";

export function openedWithText(itemName: string, appName: string, action: string): string {
  if (action === "open_project") return `Opened “${itemName}” in ${appName} as a project. ${PROJECT_NOTE}`;
  return `Opened “${itemName}” in ${appName}.`;
}

export function appIconSrc(app: AppChoice): string {
  return app.icon_png_base64 ? `data:image/png;base64,${app.icon_png_base64}` : "";
}

export function shareConfirmText(itemName: string): string {
  return (
    `A copy of “${itemName}” will leave the vault through the service you pick next (AirDrop, Mail, Messages, …). ` +
    "ARXSHIP cannot take it back. Nothing is sent until you choose a service and confirm it there."
  );
}
