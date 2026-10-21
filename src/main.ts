import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  applyNavigationResult,
  beginNavigation,
  commitBack,
  commitForward,
  commitNavigation,
  createNavigationSession,
  entriesEqual,
  initialHistory,
  isCurrentNavigation,
  isLogicalRelativePath,
  peekBack,
  peekForward,
  type HistoryEntry,
  type HistoryStacks,
  type LocationId,
} from "./navigation.ts";
import {
  canonicalOpenRequest,
  folderNavigationTarget,
  interpretOpenResult,
  type OpenEntry,
} from "./open.ts";

type FileSystemItem = {
  name: string;
  relative_path: string;
  kind: "folder" | "file";
  size_bytes: number;
  extension: string;
  modified_unix: number;
  created_unix: number | null;
};

type TrashItem = {
  name: string;
  location: string;
  original_path: string;
  kind: "folder" | "file";
  size_bytes: number;
  modified_unix: number;
};

type OpenResult = {
  action: string;
  relative_path: string;
};

function errorText(error: unknown): string {
  if (typeof error === "string") return error;

  if (error && typeof error === "object" && "message" in error) {
    const message = (error as { message?: unknown }).message;

    if (typeof message === "string" && message.length > 0) {
      return message;
    }
  }

  return String(error);
}

let documentListEl: HTMLElement | null;
let statusEl: HTMLElement | null;
let documentCountEl: HTMLElement | null;
let footerCountEl: HTMLElement | null;
let searchInput: HTMLInputElement | null;

let items: FileSystemItem[] = [];
let selectedItem: FileSystemItem | null = null;

let viewMode: "drive" | "trash" = "drive";
let trashItems: TrashItem[] = [];
let selectedTrashItem: TrashItem | null = null;

// Non-null while the search box has a query: the grid shows these
// drive-wide results instead of the current directory listing.
let searchResults: FileSystemItem[] | null = null;

let history: HistoryStacks = initialHistory();
const navigationSession = createNavigationSession();
let currentLocation: LocationId = history.current.location;
let currentPath = history.current.relativePath;

function rememberHistory(next: HistoryStacks) {
  history = next;
  currentLocation = next.current.location;
  currentPath = next.current.relativePath;
}

function isLocationId(value: string | null): value is LocationId {
  return (
    value === "drive" ||
    value === "documents" ||
    value === "downloads" ||
    value === "this-mac" ||
    value === "recents" ||
    value === "trash"
  );
}

function locationLabel(location: LocationId): string {
  switch (location) {
    case "drive":
      return "ARXSHIP Drive";
    case "documents":
      return "Documents";
    case "downloads":
      return "Downloads";
    case "this-mac":
      return "This Mac";
    case "recents":
      return "Recents";
    case "trash":
      return "Trash";
  }
}

function itemOperationLocation(): LocationId {
  return currentLocation === "recents" ? "drive" : currentLocation;
}

function canWriteHere(): boolean {
  if (currentLocation === "trash" || currentLocation === "recents") {
    return false;
  }

  if (currentLocation === "this-mac" && currentPath === "") {
    return false;
  }

  return true;
}

// Single source of truth for the location-relative path a future
// scoped-RAG payload should read from when sending folder context
// to the backend. Today the /chat contract is unchanged.
function getCurrentContextPath(): string {
  return currentPath;
}

function updateAiContext() {
  const el = document.querySelector("#ai-context");

  if (!el) return;

  const parts = getCurrentContextPath().split("/").filter(Boolean);

  const root = locationLabel(
    currentLocation === "recents" ? "drive" : currentLocation,
  );

  el.textContent =
    `Context: ${root}` +
    (parts.length > 0 ? ` › ${parts.join(" › ")}` : "");
}

async function openItem(item: FileSystemItem, entry: OpenEntry) {
  const request = canonicalOpenRequest(
    entry,
    itemOperationLocation(),
    item.relative_path,
  );

  if ("error" in request) {
    if (statusEl) {
      statusEl.textContent = `Open error: ${request.error}`;
    }
    return;
  }

  try {
    const result = await invoke<OpenResult>("open_item", {
      location: request.location,
      relativePath: request.relativePath,
    });

    const outcome = interpretOpenResult(result.action);

    if (outcome === "navigate") {
      const target = folderNavigationTarget(
        currentLocation,
        result.relative_path,
      );

      if (!target) {
        if (statusEl) {
          statusEl.textContent = "Open error: Folder path is not logical.";
        }
        return;
      }

      await navigateTo(target.location, target.relativePath, true);
      return;
    }

    if (outcome === "open") {
      if (statusEl) {
        statusEl.textContent = `Opened ${item.name}.`;
      }
      return;
    }

    if (statusEl) {
      statusEl.textContent = "Open error: Unexpected open result.";
    }
  } catch (error) {
    console.error("[ARXSHIP] Open failed:", error);

    if (statusEl) {
      statusEl.textContent = `Open error: ${errorText(error)}`;
    }
  }
}

function renderEmptyInspector() {
  const inspector = document.querySelector("#inspector-content");

  if (!inspector) return;

  inspector.innerHTML = `
    <div class="inspector-empty">
      <h3>Select a file</h3>

      <p>
        Choose a document to preview its details and let
        ARXSHIP understand it.
      </p>
    </div>
  `;
}

function updateSidebarActive() {
  document
    .querySelectorAll<HTMLButtonElement>(".sidebar-item")
    .forEach((button) => {
      button.classList.toggle(
        "active",
        button.getAttribute("data-location") === currentLocation,
      );
    });
}

function getFileExtension(fileName: string): string {
  const parts = fileName.split(".");
  return parts.length > 1
    ? parts.pop()?.toUpperCase() ?? "FILE"
    : "FILE";
}

const MEDIA_EXTENSIONS = new Set([
  "PNG",
  "JPG",
  "JPEG",
  "GIF",
  "WEBP",
  "SVG",
  "MP4",
  "MOV",
  "M4V",
  "AVI",
  "MKV",
]);

function getFileBadgeClass(extension: string): string {
  if (extension === "PDF") return "pdf";
  if (extension === "DOC" || extension === "DOCX") return "doc";
  if (extension === "TXT") return "txt";
  if (extension === "MD") return "md";
  if (MEDIA_EXTENSIONS.has(extension)) return "media";

  return "";
}

function getFolderIconSvg(): string {
  return `
    <svg viewBox="0 0 56 44" width="56" height="44" aria-hidden="true">
      <path d="M2 9 C2 6.8 3.8 5 6 5 H18 L23 10 H50 C52.2 10 54 11.8 54 14 V37 C54 39.2 52.2 41 50 41 H6 C3.8 41 2 39.2 2 37 Z" fill="#63a8f2"/>
      <path d="M2 15 C2 12.8 3.8 11 6 11 H50 C52.2 11 54 12.8 54 15 V37 C54 39.2 52.2 41 50 41 H6 C3.8 41 2 39.2 2 37 Z" fill="#8ec4f7"/>
    </svg>
  `;
}

function getFileIconMarkup(fileName: string): string {
  const extension = getFileExtension(fileName);
  const badgeClass = getFileBadgeClass(extension);

  return `
    <div class="file-badge ${badgeClass}">
      <span class="file-badge-label">${escapeHtml(extension)}</span>
    </div>
  `;
}

function getBreadcrumbIconSvg(): string {
  return `
    <svg class="breadcrumb-icon" viewBox="0 0 16 13" width="14" height="12" aria-hidden="true">
      <path d="M1.5 3 C1.5 2.2 2.2 1.5 3 1.5 H6 L7.5 3 H13 C13.8 3 14.5 3.7 14.5 4.5 V10 C14.5 10.8 13.8 11.5 13 11.5 H3 C2.2 11.5 1.5 10.8 1.5 10 Z" fill="currentColor"/>
    </svg>
  `;
}

function createBreadcrumbButton(
  label: string,
  targetPath: string,
  isCurrent: boolean,
): HTMLButtonElement {
  const button = document.createElement("button");

  button.className = "breadcrumb-button";
  button.innerHTML = `${getBreadcrumbIconSvg()}<span>${escapeHtml(label)}</span>`;

  if (isCurrent) {
    button.classList.add("current");
    button.disabled = true;
  } else {
    const location = currentLocation;
    button.addEventListener("click", () => {
      void navigateTo(location, targetPath, true);
    });
  }

  return button;
}

function updateCounts(count: number) {
  const label = `${count} ${count === 1 ? "item" : "items"}`;

  if (documentCountEl) documentCountEl.textContent = label;
  if (footerCountEl) footerCountEl.textContent = label;
}

function updateNavigationUI() {
  const backButton = document.querySelector<HTMLButtonElement>(
    "#nav-back",
  );
  const forwardButton =
    document.querySelector<HTMLButtonElement>("#nav-forward");
  const titleEl = document.querySelector("#toolbar-title");
  const breadcrumbBar = document.querySelector("#breadcrumb-bar");

  if (backButton) {
    backButton.disabled = history.back.length === 0;
  }

  if (forwardButton) {
    forwardButton.disabled = history.forward.length === 0;
  }

  const parts = currentPath.split("/").filter(Boolean);

  if (viewMode === "trash") {
    if (titleEl) {
      titleEl.textContent = "Trash";
    }

    if (breadcrumbBar) {
      breadcrumbBar.innerHTML = "";

      breadcrumbBar.appendChild(
        createBreadcrumbButton("Trash", "", true),
      );
    }

    updateSidebarActive();
    return;
  }

  const rootLabel = locationLabel(currentLocation);

  if (titleEl) {
    titleEl.textContent =
      parts.length === 0
        ? rootLabel
        : (parts[parts.length - 1] ?? rootLabel);
  }

  if (!breadcrumbBar) return;

  breadcrumbBar.innerHTML = "";

  breadcrumbBar.appendChild(
    createBreadcrumbButton(
      rootLabel,
      "",
      parts.length === 0,
    ),
  );

  let accumulated = "";

  parts.forEach((part, index) => {
    accumulated = accumulated
      ? `${accumulated}/${part}`
      : part;

    const separator = document.createElement("span");
    separator.className = "breadcrumb-separator";
    separator.textContent = "›";

    breadcrumbBar.appendChild(separator);
    breadcrumbBar.appendChild(
      createBreadcrumbButton(
        part,
        accumulated,
        index === parts.length - 1,
      ),
    );
  });

  updateSidebarActive();
}

function createFinderToolbar() {
  const actions = document.querySelector("#toolbar-actions");

  if (!actions) return;

  let finderToolbar = actions.querySelector(".finder-actions");

  if (!finderToolbar) {
    finderToolbar = document.createElement("div");
    finderToolbar.className = "finder-actions";
    actions.prepend(finderToolbar);
  }

  finderToolbar.innerHTML = "";

  const newFolderButton = document.createElement("button");
  newFolderButton.className =
    "secondary-button finder-action";
  newFolderButton.textContent = "New Folder";
  newFolderButton.title = "New Folder";

  newFolderButton.addEventListener("click", createFolder);

  finderToolbar.appendChild(newFolderButton);
}

function applyDirectory(nextItems: FileSystemItem[]) {
  viewMode = "drive";
  items = nextItems;
  selectedItem = null;
  selectedTrashItem = null;
  searchResults = null;

  if (searchInput) {
    searchInput.value = "";
  }

  renderDocuments("");
  renderEmptyInspector();
  updateNavigationUI();
  updateAiContext();
  createFinderToolbar();

  if (statusEl) {
    statusEl.textContent = "Ready";
  }
}

function applyTrash(nextTrash: TrashItem[]) {
  viewMode = "trash";
  trashItems = nextTrash;
  selectedItem = null;
  selectedTrashItem = null;
  searchResults = null;

  if (searchInput) {
    searchInput.value = "";
  }

  renderTrashItems("");
  renderEmptyInspector();
  updateNavigationUI();
  updateAiContext();

  if (statusEl) {
    statusEl.textContent = "Trash";
  }
}

function noteNavigationFailure(entry: HistoryEntry, error: unknown) {
  console.error("[ARXSHIP] Navigation failed:", error);

  if (!statusEl) return;

  statusEl.textContent =
    entry.location === "trash"
      ? `Unable to read Trash: ${errorText(error)}`
      : `Unable to read folder: ${errorText(error)}`;
}

async function fetchDirectory(entry: HistoryEntry): Promise<FileSystemItem[]> {
  return invoke<FileSystemItem[]>("list_directory", {
    location: entry.location,
    relativePath: entry.relativePath,
  });
}

async function fetchTrashItems(): Promise<TrashItem[]> {
  return invoke<TrashItem[]>("list_trash");
}

function commitIfCurrent(
  requestId: number,
  next: HistoryStacks | null,
): HistoryStacks | null {
  const applied = applyNavigationResult(
    navigationSession,
    requestId,
    history,
    next,
  );

  if (!isCurrentNavigation(navigationSession, requestId)) return null;

  if (applied === history) {
    if (statusEl) {
      statusEl.textContent = "That location cannot be opened.";
    }
    return null;
  }

  rememberHistory(applied);
  return applied;
}

async function navigateTo(
  location: LocationId,
  path: string,
  recordHistory = false,
) {
  const destination: HistoryEntry = { location, relativePath: path };

  if (entriesEqual(history.current, destination)) return;

  if (!isLogicalRelativePath(path)) {
    if (statusEl) {
      statusEl.textContent = "That location cannot be opened.";
    }
    return;
  }

  const requestId = beginNavigation(navigationSession);

  if (statusEl) {
    statusEl.textContent = "Loading...";
  }

  try {
    if (destination.location === "trash") {
      const nextTrash = await fetchTrashItems();
      const applied = commitIfCurrent(
        requestId,
        commitNavigation(history, destination, recordHistory),
      );
      if (!applied) return;
      applyTrash(nextTrash);
      return;
    }

    const nextItems = await fetchDirectory(destination);
    const applied = commitIfCurrent(
      requestId,
      commitNavigation(history, destination, recordHistory),
    );
    if (!applied) return;
    applyDirectory(nextItems);
  } catch (error) {
    if (!isCurrentNavigation(navigationSession, requestId)) return;
    noteNavigationFailure(destination, error);
  }
}

async function reloadCurrent(): Promise<boolean> {
  const entry: HistoryEntry = {
    location: currentLocation,
    relativePath: currentPath,
  };
  const requestId = beginNavigation(navigationSession);

  if (statusEl) {
    statusEl.textContent = "Loading...";
  }

  try {
    if (entry.location === "trash") {
      const nextTrash = await fetchTrashItems();
      if (!isCurrentNavigation(navigationSession, requestId)) return false;
      applyTrash(nextTrash);
      return true;
    }

    const nextItems = await fetchDirectory(entry);
    if (!isCurrentNavigation(navigationSession, requestId)) return false;
    applyDirectory(nextItems);
    return true;
  } catch (error) {
    if (!isCurrentNavigation(navigationSession, requestId)) return false;
    noteNavigationFailure(entry, error);
    return false;
  }
}

async function restoreSelectedTrashItem() {
  const item = selectedTrashItem;

  if (!item) return;

  try {
    const restoredPath = await invoke<string>("restore_item", {
      trashName: item.name,
    });

    const refreshed = await reloadCurrent();

    if (refreshed && statusEl) {
      statusEl.textContent =
        `Restored to "${restoredPath}".`;
    }
  } catch (error) {
    console.error("[ARXSHIP] Restore failed:", error);

    if (statusEl) {
      statusEl.textContent = `Restore error: ${errorText(error)}`;
    }
  }
}

function trashParentLabel(item: TrashItem): string {
  if (!item.original_path) return "Unknown location";

  const parent = item.original_path.split("/").slice(0, -1).join("/");
  const root = isLocationId(item.location)
    ? locationLabel(item.location)
    : "ARXSHIP Drive";

  return parent ? `From ${root} / ${parent}` : `From ${root}`;
}

function renderTrashItems(filter = "") {
  if (!documentListEl) return;

  const normalizedFilter = filter.trim().toLowerCase();

  const filtered = trashItems.filter((item) =>
    item.name.toLowerCase().includes(normalizedFilter),
  );

  documentListEl.innerHTML = "";
  updateCounts(filtered.length);

  if (filtered.length === 0) {
    const empty = document.createElement("div");
    empty.className = "empty-state";

    empty.innerHTML = `
      <div class="empty-folder">⌂</div>
      <h2>${trashItems.length === 0 ? "Trash is empty" : "No matching items"}</h2>
      <p>${trashItems.length === 0 ? "Items you move to Trash appear here." : "Try another search."}</p>
    `;

    documentListEl.appendChild(empty);
    return;
  }

  for (const itemData of filtered) {
    const item = document.createElement("article");

    item.className =
      itemData.kind === "folder"
        ? "document-item folder-item"
        : "document-item";

    if (
      selectedTrashItem &&
      selectedTrashItem.name === itemData.name
    ) {
      item.classList.add("selected");
    }

    const icon = document.createElement("div");
    icon.className =
      itemData.kind === "folder"
        ? "document-icon folder-icon"
        : "document-icon";

    icon.innerHTML =
      itemData.kind === "folder"
        ? getFolderIconSvg()
        : getFileIconMarkup(itemData.name);

    const name = document.createElement("div");
    name.className = "document-name";
    name.textContent = itemData.name;

    const meta = document.createElement("div");
    meta.className = "document-meta";
    meta.textContent = trashParentLabel(itemData);

    item.appendChild(icon);
    item.appendChild(name);
    item.appendChild(meta);

    item.addEventListener("click", () => {
      selectTrashItem(itemData);
    });

    item.addEventListener("dblclick", () => {
      if (statusEl) {
        statusEl.textContent =
          "Restore this item to use it.";
      }
    });

    item.addEventListener("contextmenu", (event) => {
      event.preventDefault();

      selectTrashItem(itemData);

      showContextMenu(event.clientX, event.clientY);
    });

    documentListEl.appendChild(item);
  }
}

function selectTrashItem(item: TrashItem) {
  selectedTrashItem = item;

  renderTrashItems(searchInput?.value ?? "");
  renderTrashInspector(item);
}

function renderTrashInspector(item: TrashItem) {
  const inspector = document.querySelector("#inspector-content");

  if (!inspector) return;

  inspector.innerHTML = `
    <div class="selected-preview">
      <div class="document-icon ${
        item.kind === "folder" ? "folder-icon" : ""
      }">${
        item.kind === "folder"
          ? getFolderIconSvg()
          : getFileIconMarkup(item.name)
      }</div>

      <h3>${escapeHtml(item.name)}</h3>

      <div class="inspector-row">
        <span>Kind</span>
        <strong>${
          item.kind === "folder"
            ? "Folder"
            : `${getFileExtension(item.name)} document`
        }</strong>
      </div>

      <div class="inspector-row">
        <span>Original location</span>
        <strong>${escapeHtml(
          item.original_path
            ? trashParentLabel(item).replace(/^From /, "")
            : "Unknown",
        )}</strong>
      </div>

      <div class="inspector-row">
        <span>Size</span>
        <strong>${
          item.kind === "folder" ? "—" : formatBytes(item.size_bytes)
        }</strong>
      </div>

      <div class="inspector-actions">
        <button class="secondary-button" id="inspector-restore">
          Restore
        </button>
      </div>
    </div>
  `;

  document
    .querySelector("#inspector-restore")
    ?.addEventListener("click", () => {
      void restoreSelectedTrashItem();
    });
}


async function showHistoryEntry(
  requestId: number,
  destination: HistoryEntry,
  next: HistoryStacks | null,
) {
  if (destination.location === "trash") {
    const nextTrash = await fetchTrashItems();
    const applied = commitIfCurrent(requestId, next);
    if (!applied) return;
    applyTrash(nextTrash);
    return;
  }

  const nextItems = await fetchDirectory(destination);
  const applied = commitIfCurrent(requestId, next);
  if (!applied) return;
  applyDirectory(nextItems);
}

async function goBack() {
  const destination = peekBack(history);
  if (!destination) return;

  const requestId = beginNavigation(navigationSession);

  if (statusEl) {
    statusEl.textContent = "Loading...";
  }

  try {
    await showHistoryEntry(requestId, destination, commitBack(history));
  } catch (error) {
    if (!isCurrentNavigation(navigationSession, requestId)) return;
    noteNavigationFailure(destination, error);
  }
}

async function goForward() {
  const destination = peekForward(history);
  if (!destination) return;

  const requestId = beginNavigation(navigationSession);

  if (statusEl) {
    statusEl.textContent = "Loading...";
  }

  try {
    await showHistoryEntry(requestId, destination, commitForward(history));
  } catch (error) {
    if (!isCurrentNavigation(navigationSession, requestId)) return;
    noteNavigationFailure(destination, error);
  }
}

function buildDriveGridItem(
  itemData: FileSystemItem,
  metaText: string,
): HTMLElement {
  const item = document.createElement("article");

  item.className =
    itemData.kind === "folder"
      ? "document-item folder-item"
      : "document-item";

  item.dataset.relativePath = itemData.relative_path;

  if (
    selectedItem &&
    selectedItem.relative_path === itemData.relative_path
  ) {
    item.classList.add("selected");
  }

  const icon = document.createElement("div");
  icon.className =
    itemData.kind === "folder"
      ? "document-icon folder-icon"
      : "document-icon";

  icon.innerHTML =
    itemData.kind === "folder"
      ? getFolderIconSvg()
      : getFileIconMarkup(itemData.name);

  const name = document.createElement("div");
  name.className = "document-name";
  name.textContent = itemData.name;

  const meta = document.createElement("div");
  meta.className = "document-meta";
  meta.textContent = metaText;

  item.appendChild(icon);
  item.appendChild(name);
  item.appendChild(meta);

  item.addEventListener("click", () => {
    selectItem(itemData);
  });

  item.addEventListener("dblclick", () => {
    void openItem(itemData, "double-click");
  });

  item.addEventListener("contextmenu", (event) => {
    event.preventDefault();

    selectItem(itemData);

    showContextMenu(event.clientX, event.clientY);
  });

  item.draggable = true;

  item.addEventListener("dragstart", (event) => {
    event.dataTransfer?.setData(
      "text/plain",
      itemData.relative_path,
    );

    if (event.dataTransfer) {
      event.dataTransfer.effectAllowed = "move";
    }
  });

  if (itemData.kind === "folder") {
    item.addEventListener("dragover", (event) => {
      event.preventDefault();

      if (event.dataTransfer) {
        event.dataTransfer.dropEffect = "move";
      }

      item.classList.add("drag-over");
    });

    item.addEventListener("dragleave", () => {
      item.classList.remove("drag-over");
    });

    item.addEventListener("drop", (event) => {
      event.preventDefault();
      item.classList.remove("drag-over");

      const sourcePath =
        event.dataTransfer?.getData("text/plain");

      if (!sourcePath || sourcePath === itemData.relative_path) {
        return;
      }

      void moveItemToFolder(sourcePath, itemData.relative_path);
    });
  }

  if (
    itemData.kind === "file" &&
    itemData.name.toLowerCase().endsWith(".pdf")
  ) {
    const extractButton = document.createElement("button");

    extractButton.className = "extract-button";
    extractButton.textContent = "Extract";

    extractButton.addEventListener("click", async (event) => {
      event.stopPropagation();

      await extractPdf(itemData.relative_path);
    });

    item.appendChild(extractButton);
  }

  return item;
}

function searchResultLocationLabel(relativePath: string): string {
  const parent = relativePath.split("/").slice(0, -1).join("/");

  return parent || locationLabel(currentLocation);
}

async function runSearch(query: string) {
  const place: HistoryEntry = {
    location: currentLocation,
    relativePath: currentPath,
  };

  try {
    const results = await invoke<FileSystemItem[]>(
      "search_drive",
      { location: place.location, query },
    );

    // Search is a view over the current location. A newer navigation
    // owns the grid, and a changed query owns the search.
    if (!entriesEqual(place, history.current)) return;
    if (searchInput?.value.trim() !== query) return;

    searchResults = results;
    renderSearchResults();

    if (statusEl) {
      statusEl.textContent =
        `${results.length} ${
          results.length === 1 ? "result" : "results"
        } for "${query}"`;
    }
  } catch (error) {
    console.error("[ARXSHIP] Search failed:", error);

    if (!entriesEqual(place, history.current)) return;
    if (searchInput?.value.trim() !== query) return;

    if (statusEl) {
      statusEl.textContent = `Search error: ${errorText(error)}`;
    }
  }
}

function renderSearchResults() {
  if (!documentListEl) return;

  const results = searchResults ?? [];

  documentListEl.innerHTML = "";
  updateCounts(results.length);

  if (results.length === 0) {
    const empty = document.createElement("div");
    empty.className = "empty-state";

    empty.innerHTML = `
      <div class="empty-folder">⌂</div>
      <h2>No results</h2>
      <p>No files or folders match your search.</p>
    `;

    documentListEl.appendChild(empty);
    return;
  }

  for (const itemData of results) {
    documentListEl.appendChild(
      buildDriveGridItem(
        itemData,
        searchResultLocationLabel(itemData.relative_path),
      ),
    );
  }
}

function renderDocuments(filter = "") {
  if (!documentListEl) return;

  const normalizedFilter = filter.trim().toLowerCase();

  const filtered = items.filter((item) =>
    item.name.toLowerCase().includes(normalizedFilter),
  );

  documentListEl.innerHTML = "";
  updateCounts(filtered.length);

  if (filtered.length === 0) {
    const empty = document.createElement("div");
    empty.className = "empty-state";

    empty.innerHTML = `
      <div class="empty-folder">⌂</div>
      <h2>${items.length === 0 ? "This folder is empty" : "No matching items"}</h2>
      <p>
        ${
          items.length === 0
            ? currentLocation === "recents"
              ? "Files you open in ARXSHIP Drive will appear here."
              : currentLocation === "this-mac" && currentPath === ""
                ? "Documents, Downloads, and ARXSHIP Vault."
                : "Add files or create a new folder."
            : "Try another search."
        }
      </p>

      ${
        items.length === 0
          ? `
            <div class="empty-actions">
              <button class="primary-button empty-add-button">
                Add Files
              </button>

              <button class="secondary-button empty-folder-button">
                New Folder
              </button>
            </div>
          `
          : ""
      }
    `;

    documentListEl.appendChild(empty);

    empty
      .querySelector(".empty-add-button")
      ?.addEventListener("click", () => void addFiles());

    empty
      .querySelector(".empty-folder-button")
      ?.addEventListener("click", () => void createFolder());

    return;
  }

  for (const itemData of filtered) {
    documentListEl.appendChild(
      buildDriveGridItem(
        itemData,
        itemData.kind === "folder"
          ? "Folder"
          : formatBytes(itemData.size_bytes),
      ),
    );
  }
}

function syncSelectionHighlight() {
  if (!documentListEl || viewMode === "trash") return;

  documentListEl
    .querySelectorAll<HTMLElement>(".document-item")
    .forEach((row) => {
      row.classList.toggle(
        "selected",
        !!selectedItem &&
          row.dataset.relativePath === selectedItem.relative_path,
      );
    });
}

function selectItem(item: FileSystemItem) {
  selectedItem = item;
  syncSelectionHighlight();

  if (item.kind === "file") {
    renderInspector(item);
  } else {
    renderFolderInspector(item);
  }
}

function formatDateTime(unixSeconds: number | null): string {
  if (!unixSeconds) return "—";

  return new Date(unixSeconds * 1000).toLocaleString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

function itemLocationLabel(relativePath: string): string {
  const parent = relativePath.split("/").slice(0, -1).join("/");

  const root = locationLabel(
    currentLocation === "recents" ? "drive" : currentLocation,
  );

  return parent ? `${root} / ${parent}` : root;
}

function renderFolderInspector(item: FileSystemItem) {
  const inspector = document.querySelector("#inspector-content");

  if (!inspector) return;

  inspector.innerHTML = `
    <div class="selected-preview">
      <div class="document-icon folder-icon">${getFolderIconSvg()}</div>

      <h3>${escapeHtml(item.name)}</h3>

      <div class="inspector-row">
        <span>Kind</span>
        <strong>Folder</strong>
      </div>

      <div class="inspector-row">
        <span>Location</span>
        <strong>${escapeHtml(itemLocationLabel(item.relative_path))}</strong>
      </div>

      <div class="inspector-row">
        <span>Modified</span>
        <strong>${formatDateTime(item.modified_unix)}</strong>
      </div>

      <div class="inspector-row">
        <span>Created</span>
        <strong>${formatDateTime(item.created_unix)}</strong>
      </div>

      <div class="inspector-actions">
        <button class="secondary-button" id="inspector-open-folder">
          Open Folder
        </button>
      </div>
    </div>
  `;

  document
    .querySelector("#inspector-open-folder")
    ?.addEventListener("click", () => {
      void openItem(item, "inspector");
    });
}

function renderInspector(item: FileSystemItem) {
  const inspector = document.querySelector("#inspector-content");

  if (!inspector) return;

  const extension = getFileExtension(item.name);

  inspector.innerHTML = `
    <div class="selected-preview">
      <div class="document-icon">${getFileIconMarkup(item.name)}</div>

      <h3>${escapeHtml(item.name)}</h3>

      <div class="inspector-row">
        <span>Kind</span>
        <strong>${extension} document</strong>
      </div>

      <div class="inspector-row">
        <span>Location</span>
        <strong>${escapeHtml(itemLocationLabel(item.relative_path))}</strong>
      </div>

      <div class="inspector-row">
        <span>Size</span>
        <strong>${formatBytes(item.size_bytes)}</strong>
      </div>

      <div class="inspector-row">
        <span>Modified</span>
        <strong>${formatDateTime(item.modified_unix)}</strong>
      </div>

      <div class="inspector-row">
        <span>Created</span>
        <strong>${formatDateTime(item.created_unix)}</strong>
      </div>

      <div class="inspector-actions">
        <button class="secondary-button" id="inspector-open">
          Open
        </button>

        <button class="secondary-button" id="inspector-ask">
          Ask ARXSHIP
        </button>

        ${
          extension === "PDF"
            ? `
              <button
                class="secondary-button"
                id="inspector-extract"
              >
                Extract Text
              </button>
            `
            : ""
        }
      </div>
    </div>
  `;

  document
    .querySelector("#inspector-open")
    ?.addEventListener("click", () => {
      void openItem(item, "inspector");
    });

  document
    .querySelector("#inspector-ask")
    ?.addEventListener("click", openAiPanel);

  document
    .querySelector("#inspector-extract")
    ?.addEventListener("click", () => {
      void extractPdf(item.relative_path);
    });
}

function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";

  const units = ["B", "KB", "MB", "GB", "TB"];
  const index = Math.floor(Math.log(bytes) / Math.log(1024));

  return `${(bytes / Math.pow(1024, index)).toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

function buildDialog(options: {
  title: string;
  inputValue?: string;
  placeholder?: string;
  confirmLabel: string;
  showInput: boolean;
}): Promise<string | null> {
  return new Promise((resolve) => {
    const overlay = document.createElement("div");
    overlay.className = "modal-overlay";

    const modal = document.createElement("div");
    modal.className = "modal";

    const title = document.createElement("div");
    title.className = "modal-title";
    title.textContent = options.title;
    modal.appendChild(title);

    let input: HTMLInputElement | null = null;

    if (options.showInput) {
      input = document.createElement("input");
      input.className = "modal-input";
      input.type = "text";
      input.value = options.inputValue ?? "";
      input.placeholder = options.placeholder ?? "";
      modal.appendChild(input);
    }

    const actions = document.createElement("div");
    actions.className = "modal-actions";

    const cancelButton = document.createElement("button");
    cancelButton.className = "secondary-button";
    cancelButton.textContent = "Cancel";

    const confirmButton = document.createElement("button");
    confirmButton.className = "primary-button";
    confirmButton.textContent = options.confirmLabel;

    actions.appendChild(cancelButton);
    actions.appendChild(confirmButton);
    modal.appendChild(actions);
    overlay.appendChild(modal);
    document.body.appendChild(overlay);

    const close = (result: string | null) => {
      overlay.remove();
      document.removeEventListener("keydown", onKeyDown, true);
      resolve(result);
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        close(null);
      } else if (event.key === "Enter") {
        event.stopPropagation();

        if (options.showInput) {
          const value = input?.value.trim() ?? "";
          close(value ? value : null);
        } else {
          close("");
        }
      }
    };

    document.addEventListener("keydown", onKeyDown, true);

    cancelButton.addEventListener("click", () => close(null));

    confirmButton.addEventListener("click", () => {
      if (!options.showInput) {
        close("");
        return;
      }

      const value = input?.value.trim() ?? "";
      close(value ? value : null);
    });

    overlay.addEventListener("click", (event) => {
      if (event.target === overlay) close(null);
    });

    if (input) {
      input.focus();
      input.select();
    } else {
      confirmButton.focus();
    }
  });
}

function promptDialog(
  title: string,
  initialValue = "",
  placeholder = "",
): Promise<string | null> {
  return buildDialog({
    title,
    inputValue: initialValue,
    placeholder,
    confirmLabel: "OK",
    showInput: true,
  });
}

async function confirmDialog(message: string): Promise<boolean> {
  const result = await buildDialog({
    title: message,
    confirmLabel: "Move to Trash",
    showInput: false,
  });

  return result !== null;
}

async function createFolder() {
  if (!canWriteHere()) {
    if (statusEl) {
      statusEl.textContent =
        "Create folders inside ARXSHIP Drive, Documents, or Downloads.";
    }
    return;
  }

  const name = await promptDialog(
    "New Folder",
    "",
    "Folder name",
  );

  if (!name?.trim()) return;

  try {
    await invoke<string>("create_folder", {
      location: currentLocation,
      relativePath: currentPath,
      name: name.trim(),
    });

    const refreshed = await reloadCurrent();

    if (refreshed && statusEl) {
      statusEl.textContent = `Created folder "${name.trim()}".`;
    }
  } catch (error) {
    console.error("[ARXSHIP] Create folder failed:", error);

    if (statusEl) {
      statusEl.textContent = `Folder error: ${errorText(error)}`;
    }
  }
}

async function renameSelectedItem() {
  const item = selectedItem;

  if (!item) return;

  const newName = await promptDialog(
    "Rename",
    item.name,
  );

  if (!newName?.trim() || newName.trim() === item.name) {
    return;
  }

  try {
    await invoke<string>("rename_item", {
      location: itemOperationLocation(),
      relativePath: item.relative_path,
      newName: newName.trim(),
    });

    selectedItem = null;

    const refreshed = await reloadCurrent();

    if (refreshed && statusEl) {
      statusEl.textContent = "Item renamed.";
    }
  } catch (error) {
    console.error("[ARXSHIP] Rename failed:", error);

    if (statusEl) {
      statusEl.textContent = `Rename error: ${errorText(error)}`;
    }
  }
}

async function deleteSelectedItem() {
  const item = selectedItem;

  if (!item) return;

  const confirmed = await confirmDialog(
    `Move "${item.name}" to Trash?`,
  );

  if (!confirmed) return;

  try {
    await invoke<string>("delete_item", {
      location: itemOperationLocation(),
      relativePath: item.relative_path,
    });

    selectedItem = null;

    const refreshed = await reloadCurrent();

    if (refreshed && statusEl) {
      statusEl.textContent = "Moved to Trash.";
    }
  } catch (error) {
    console.error("[ARXSHIP] Delete failed:", error);

    if (statusEl) {
      statusEl.textContent = `Delete error: ${errorText(error)}`;
    }
  }
}

async function moveItemToFolder(
  sourceRelativePath: string,
  destinationRelativePath: string,
) {
  try {
    await invoke<string>("move_item", {
      location: itemOperationLocation(),
      sourceRelativePath,
      destinationRelativePath,
    });

    selectedItem = null;

    const refreshed = await reloadCurrent();

    if (refreshed && statusEl) {
      statusEl.textContent =
        `Moved to "${destinationRelativePath || locationLabel(itemOperationLocation())}".`;
    }
  } catch (error) {
    console.error("[ARXSHIP] Move failed:", error);

    if (statusEl) {
      statusEl.textContent = `Move error: ${errorText(error)}`;
    }
  }
}

async function moveSelectedItem() {
  const item = selectedItem;

  if (!item) return;

  const destination = await promptDialog(
    `Move "${item.name}" to folder`,
    "",
    "Path inside this location, e.g. School",
  );

  if (destination === null) return;

  await moveItemToFolder(
    item.relative_path,
    destination.trim(),
  );
}

async function addFiles() {
  if (!canWriteHere()) {
    if (statusEl) {
      statusEl.textContent =
        "Import into ARXSHIP Drive, Documents, or Downloads.";
    }
    return;
  }

  try {
    if (statusEl) {
      statusEl.textContent = "Opening file picker...";
    }

    const imported = await invoke<string[]>("import_document_to_folder", {
      location: currentLocation,
      destinationRelativePath: currentPath,
    });

    if (imported.length === 0) {
      if (statusEl) statusEl.textContent = "No file selected.";
      return;
    }

    const refreshed = await reloadCurrent();

    if (refreshed && statusEl) {
      statusEl.textContent =
        `${imported.length} file(s) imported successfully.`;
    }
  } catch (error) {
    console.error("[ARXSHIP] Import failed:", error);

    if (statusEl) {
      statusEl.textContent =
        `IMPORT ERROR: ${errorText(error)}`;
    }
  }
}

async function extractPdf(filePath: string) {
  try {
    const result = await invoke<string>("extract_pdf_text", {
      location: itemOperationLocation(),
      fileName: filePath,
    });

    const savedPath = await invoke<string>("save_extracted_text", {
      location: itemOperationLocation(),
      fileName: filePath,
      text: result,
    });

    if (statusEl) {
      statusEl.textContent =
        `Extracted text saved to ${savedPath}`;
    }
  } catch (error) {
    console.error("[ARXSHIP] PDF extraction failed:", error);

    if (statusEl) {
      statusEl.textContent =
        `Extraction failed: ${errorText(error)}`;
    }
  }
}

function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#039;");
}

function addMenuItem(
  menu: Element,
  label: string,
  onClick: () => void,
  kbd?: string,
) {
  const button = document.createElement("button");

  const labelSpan = document.createElement("span");
  labelSpan.textContent = label;
  button.appendChild(labelSpan);

  if (kbd) {
    const kbdEl = document.createElement("kbd");
    kbdEl.textContent = kbd;
    button.appendChild(kbdEl);
  }

  button.addEventListener("click", () => {
    hideContextMenu();
    onClick();
  });

  menu.appendChild(button);
}

function addMenuSeparator(menu: Element) {
  const separator = document.createElement("div");
  separator.className = "menu-separator";
  menu.appendChild(separator);
}

function showContextMenu(x: number, y: number) {
  const menu = document.querySelector("#context-menu");

  if (!menu) return;

  if (viewMode === "trash") {
    if (!selectedTrashItem) return;

    const trashItem = selectedTrashItem;

    menu.innerHTML = "";

    addMenuItem(menu, "Restore", () => {
      void restoreSelectedTrashItem();
    });

    addMenuItem(menu, "Get Info", () => {
      renderTrashInspector(trashItem);
    });

    const trashMenu = menu as HTMLElement;

    trashMenu.style.left = `${x}px`;
    trashMenu.style.top = `${y}px`;

    trashMenu.classList.add("visible");
    return;
  }

  if (!selectedItem) return;

  const item = selectedItem;

  menu.innerHTML = "";

  addMenuItem(menu, "Open", () => {
    void openItem(item, "context-menu");
  });

  if (item.kind === "file") {
    addMenuItem(
      menu,
      "Quick Look",
      () => renderInspector(item),
      "Space",
    );

    if (item.name.toLowerCase().endsWith(".pdf")) {
      addMenuItem(menu, "Extract Text", () => {
        void extractPdf(item.relative_path);
      });
    }

    addMenuItem(menu, "Ask ARXSHIP", openAiPanel);
  }

  addMenuSeparator(menu);

  addMenuItem(menu, "Rename", () => {
    void renameSelectedItem();
  });

  addMenuItem(menu, "Move to Folder…", () => {
    void moveSelectedItem();
  });

  addMenuItem(menu, "Move to Trash", () => {
    void deleteSelectedItem();
  });

  addMenuSeparator(menu);

  addMenuItem(
    menu,
    "Get Info",
    () => {
      if (item.kind === "folder") {
        renderFolderInspector(item);
      } else {
        renderInspector(item);
      }
    },
    "⌘I",
  );

  const element = menu as HTMLElement;

  element.style.left = `${x}px`;
  element.style.top = `${y}px`;

  element.classList.add("visible");
}

function hideContextMenu() {
  document
    .querySelector("#context-menu")
    ?.classList.remove("visible");
}

async function askArxship(prompt: string) {
  const input = document.querySelector(
    "#ai-input",
  ) as HTMLInputElement | null;

  const sendButton = document.querySelector(
    "#ai-send",
  ) as HTMLButtonElement | null;

  const body = document.querySelector(".ai-body");

  if (!prompt.trim()) return;

  if (input) input.disabled = true;
  if (sendButton) sendButton.disabled = true;

  document.querySelector("#ai-result")?.remove();

  const loading = document.createElement("div");

  loading.id = "ai-result";
  loading.className = "ai-result";

  loading.innerHTML = `
    <div class="ai-result-label">ARXSHIP</div>
    <p>Thinking...</p>
  `;

  body?.appendChild(loading);

  try {
    const response = await fetch(
      "http://localhost:8000/chat",
      {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
        },
        body: JSON.stringify({
          email: "test@vfs.ai",
          prompt: prompt.trim(),
          use_rag: true,
        }),
      },
    );

    const data = await response.json();

    if (!response.ok) {
      throw new Error(
        data.detail || `HTTP ${response.status}`,
      );
    }

    const answer = String(
      data.response ?? "No response.",
    );

    loading.innerHTML = `
      <div class="ai-result-label">ARXSHIP</div>
      <p>${escapeHtml(answer).replace(/\n/g, "<br>")}</p>
    `;

    if (
      Array.isArray(data.sources) &&
      data.sources.length > 0
    ) {
      const sources = document.createElement("div");

      sources.className = "ai-sources";

      sources.innerHTML = `
        <div class="ai-result-label">Sources</div>
        <p>${data.sources.length} document chunks used</p>
      `;

      loading.appendChild(sources);
    }
  } catch (error) {
    console.error("[ARXSHIP] RAG error:", error);

    // A failed fetch() rejects with a TypeError: the FastAPI server
    // is almost certainly not running. HTTP errors that came back
    // with a response carry a real message already.
    const backendDown = error instanceof TypeError;

    loading.innerHTML = `
      <div class="ai-result-label">ARXSHIP</div>
      <p>${
        backendDown
          ? "Backend not reachable at localhost:8000 — start the FastAPI server (in backend/: uvicorn app.main:app --port 8000) and make sure Postgres and Ollama are running."
          : "ARXSHIP AI request failed."
      }</p>
      <small>${escapeHtml(errorText(error))}</small>
    `;
  } finally {
    if (input) input.disabled = false;
    if (sendButton) sendButton.disabled = false;
  }
}

function openAiPanel() {
  updateAiContext();

  document
    .querySelector("#ai-panel")
    ?.classList.add("visible");
}

function closeAiPanel() {
  document
    .querySelector("#ai-panel")
    ?.classList.remove("visible");
}

function setupWindowControls() {
  let appWindow;

  try {
    appWindow = getCurrentWindow();
  } catch (error) {
    console.error("[ARXSHIP] Window controls unavailable:", error);
    return;
  }

  document
    .querySelector("#window-close")
    ?.addEventListener("click", () => {
      void appWindow.close();
    });

  document
    .querySelector("#window-minimize")
    ?.addEventListener("click", () => {
      void appWindow.minimize();
    });

  document
    .querySelector("#window-maximize")
    ?.addEventListener("click", () => {
      void appWindow.toggleMaximize();
    });
}

function setupEvents() {
  document.addEventListener("click", (event) => {
    const target = event.target as HTMLElement;

    const addButton = target.closest(".empty-add-button");

    if (addButton) {
      event.preventDefault();
      event.stopPropagation();

      void addFiles();

      return;
    }
  });

  document
    .querySelector("#nav-back")
    ?.addEventListener("click", () => void goBack());

  document
    .querySelector("#nav-forward")
    ?.addEventListener("click", () => void goForward());

  document
    .querySelector("#add-files-button")
    ?.addEventListener("click", () => void addFiles());

  document
    .querySelector("#close-ai")
    ?.addEventListener("click", closeAiPanel);

  document
    .querySelector("#close-inspector")
    ?.addEventListener("click", () => {
      document
        .querySelector("#inspector")
        ?.classList.toggle("collapsed");
    });

  document
    .querySelector("#search-input")
    ?.addEventListener("input", (event) => {
      const target = event.target as HTMLInputElement;

      if (viewMode === "trash") {
        renderTrashItems(target.value);
        return;
      }

      const query = target.value.trim();

      if (!query) {
        searchResults = null;
        renderDocuments("");
        return;
      }

      void runSearch(query);
    });

  document.addEventListener("click", (event) => {
    const target = event.target as HTMLElement;

    if (!target.closest("#context-menu")) {
      hideContextMenu();
    }
  });

  document
    .querySelectorAll<HTMLButtonElement>(".sidebar-item")
    .forEach((button) => {
      button.addEventListener("click", () => {
        const location = button.getAttribute("data-location");

        if (!isLocationId(location)) return;

        void navigateTo(location, "", true);
      });
    });

  documentListEl?.addEventListener("click", (event) => {
    if (event.target !== documentListEl) return;

    selectedItem = null;
    selectedTrashItem = null;
    syncSelectionHighlight();
    renderEmptyInspector();
  });

  document
    .querySelector("#ai-send")
    ?.addEventListener("click", () => {
      const input = document.querySelector(
        "#ai-input",
      ) as HTMLInputElement;

      void askArxship(input.value);
    });

  document
    .querySelector("#ai-input")
    ?.addEventListener("keydown", (event) => {
      const keyboardEvent = event as KeyboardEvent;

      if (keyboardEvent.key === "Enter") {
        keyboardEvent.preventDefault();

        const input =
          keyboardEvent.target as HTMLInputElement;

        void askArxship(input.value);
      }
    });

  document
    .querySelectorAll(".ai-suggestions button")
    .forEach((button) => {
      button.addEventListener("click", () => {
        const prompt =
          button.textContent?.trim() ?? "";

        const input = document.querySelector(
          "#ai-input",
        ) as HTMLInputElement;

        input.value = prompt;
        input.focus();
      });
    });

  document.addEventListener("keydown", (event) => {
    const keyboardEvent = event as KeyboardEvent;

    const activeTag = (document.activeElement as HTMLElement)
      ?.tagName;

    const isTyping = ["INPUT", "TEXTAREA"].includes(activeTag);

    if (
      keyboardEvent.metaKey &&
      keyboardEvent.shiftKey &&
      keyboardEvent.key.toLowerCase() === "n" &&
      !isTyping
    ) {
      keyboardEvent.preventDefault();

      void createFolder();
    }

    if (
      keyboardEvent.metaKey &&
      keyboardEvent.key.toLowerCase() === "i" &&
      selectedItem &&
      !isTyping
    ) {
      keyboardEvent.preventDefault();

      if (selectedItem.kind === "folder") {
        renderFolderInspector(selectedItem);
      } else {
        renderInspector(selectedItem);
      }
    }

    if (
      keyboardEvent.metaKey &&
      keyboardEvent.key === "Backspace" &&
      selectedItem &&
      !isTyping
    ) {
      keyboardEvent.preventDefault();

      void deleteSelectedItem();
    }
  });
}

async function initializeVault() {
  updateNavigationUI();
  createFinderToolbar();

  try {
    await invoke<string>(
      "initialize_vault",
    );

    await reloadCurrent();
  } catch (error) {
    console.error("[ARXSHIP] Vault error:", error);

    if (statusEl) {
      statusEl.textContent = `Vault error: ${errorText(error)}`;
    }
  }
}

window.addEventListener("DOMContentLoaded", () => {
  documentListEl = document.querySelector("#document-list");
  statusEl = document.querySelector("#status");
  documentCountEl = document.querySelector("#document-count");
  footerCountEl = document.querySelector("#footer-count");
  searchInput = document.querySelector("#search-input");

  setupWindowControls();
  setupEvents();
  void initializeVault();
});
