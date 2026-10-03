import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { homeDir } from "@tauri-apps/api/path";
import { open } from "@tauri-apps/plugin-dialog";
import { openPath } from "@tauri-apps/plugin-opener";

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
  original_path: string;
  kind: "folder" | "file";
  size_bytes: number;
  modified_unix: number;
};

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

let currentPath = "";
const backHistory: string[] = [];
const forwardHistory: string[] = [];

let cachedHomeDir: string | null = null;

// Single source of truth for the vault-relative path a future
// scoped-RAG payload should read from when sending folder context
// to the backend. Today the /chat contract is unchanged.
function getCurrentContextPath(): string {
  return currentPath;
}

function updateAiContext() {
  const el = document.querySelector("#ai-context");

  if (!el) return;

  const parts = getCurrentContextPath().split("/").filter(Boolean);

  el.textContent =
    "Context: ARXSHIP Vault" +
    (parts.length > 0 ? ` › ${parts.join(" › ")}` : "");
}

async function openFileWithSystem(item: FileSystemItem) {
  if (item.kind === "folder") {
    void navigateTo(item.relative_path, true);
    return;
  }

  try {
    // Verify the item still exists (and really is a file) on the
    // drive before handing a path to the OS opener.
    const meta = await invoke<FileSystemItem>("get_item_metadata", {
      relativePath: item.relative_path,
    });

    if (meta.kind !== "file") {
      if (statusEl) {
        statusEl.textContent = `"${item.name}" is not a file.`;
      }
      return;
    }

    if (!cachedHomeDir) {
      cachedHomeDir = await homeDir();
    }

    const base = cachedHomeDir.endsWith("/")
      ? cachedHomeDir
      : `${cachedHomeDir}/`;

    await openPath(
      `${base}ARXSHIP-Vault/documents/${meta.relative_path}`,
    );

    if (statusEl) {
      statusEl.textContent = `Opened ${item.name}.`;
    }
  } catch (error) {
    console.error("[ARXSHIP] Open failed:", error);

    if (statusEl) {
      statusEl.textContent = `Open error: ${String(error)}`;
    }
  }
}

function openItem(item: FileSystemItem) {
  if (item.kind === "folder") {
    void navigateTo(item.relative_path, true);
  } else {
    void openFileWithSystem(item);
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
      const location = button.getAttribute("data-location");
      const isRoot = currentPath === "";

      const active =
        (viewMode === "trash" && location === "trash") ||
        (viewMode === "drive" &&
          isRoot &&
          (location === "vault" || location === "documents"));

      button.classList.toggle("active", active);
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
    button.addEventListener("click", () => {
      void navigateTo(targetPath, true);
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
    backButton.disabled = backHistory.length === 0;
  }

  if (forwardButton) {
    forwardButton.disabled = forwardHistory.length === 0;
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

  if (titleEl) {
    titleEl.textContent =
      parts.length === 0
        ? "ARXSHIP Vault"
        : (parts[parts.length - 1] ?? "ARXSHIP Vault");
  }

  if (!breadcrumbBar) return;

  breadcrumbBar.innerHTML = "";

  breadcrumbBar.appendChild(
    createBreadcrumbButton(
      "ARXSHIP Vault",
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

async function loadDirectory(path = currentPath) {
  try {
    if (statusEl) {
      statusEl.textContent = "Loading...";
    }

    items = await invoke<FileSystemItem[]>("list_directory", {
      relativePath: path,
    });

    viewMode = "drive";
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
  } catch (error) {
    console.error("[ARXSHIP] Directory error:", error);

    viewMode = "drive";
    items = [];
    selectedItem = null;
    searchResults = null;

    renderDocuments("");
    renderEmptyInspector();

    if (statusEl) {
      statusEl.textContent = `Unable to read folder: ${String(error)}`;
    }
  }
}

async function navigateTo(
  path: string,
  recordHistory = false,
) {
  if (path === currentPath && viewMode === "drive") return;

  if (recordHistory && viewMode === "drive") {
    backHistory.push(currentPath);
    forwardHistory.length = 0;
  }

  currentPath = path;
  await loadDirectory(currentPath);
}

async function loadTrash() {
  try {
    trashItems = await invoke<TrashItem[]>("list_trash");

    viewMode = "trash";
    selectedItem = null;
    selectedTrashItem = null;
    searchResults = null;

    if (searchInput) {
      searchInput.value = "";
    }

    renderTrashItems("");
    renderEmptyInspector();
    updateNavigationUI();

    if (statusEl) {
      statusEl.textContent = "Trash";
    }
  } catch (error) {
    console.error("[ARXSHIP] Trash error:", error);

    if (statusEl) {
      statusEl.textContent = `Unable to read Trash: ${String(error)}`;
    }
  }
}

async function restoreSelectedTrashItem() {
  const item = selectedTrashItem;

  if (!item) return;

  try {
    const restoredPath = await invoke<string>("restore_item", {
      trashName: item.name,
    });

    await loadTrash();

    if (statusEl) {
      statusEl.textContent =
        `Restored to "${restoredPath}".`;
    }
  } catch (error) {
    console.error("[ARXSHIP] Restore failed:", error);

    if (statusEl) {
      statusEl.textContent = `Restore error: ${String(error)}`;
    }
  }
}

function trashParentLabel(originalPath: string): string {
  if (!originalPath) return "Unknown location";

  const parent = originalPath.split("/").slice(0, -1).join("/");

  return parent
    ? `From ${parent}`
    : "From ARXSHIP Drive";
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
    meta.textContent = trashParentLabel(itemData.original_path);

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
            ? trashParentLabel(item.original_path).replace(/^From /, "")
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


async function goBack() {
  if (backHistory.length === 0) return;

  const previous = backHistory.pop();

  if (previous === undefined) return;

  forwardHistory.push(currentPath);
  currentPath = previous;

  await loadDirectory(currentPath);
}

async function goForward() {
  if (forwardHistory.length === 0) return;

  const next = forwardHistory.pop();

  if (next === undefined) return;

  backHistory.push(currentPath);
  currentPath = next;

  await loadDirectory(currentPath);
}

function rerenderGrid() {
  if (viewMode === "trash") {
    renderTrashItems(searchInput?.value ?? "");
    return;
  }

  if (searchResults) {
    renderSearchResults();
    return;
  }

  renderDocuments(searchInput?.value ?? "");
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
    openItem(itemData);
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

  return parent || "ARXSHIP Drive";
}

async function runSearch(query: string) {
  try {
    const results = await invoke<FileSystemItem[]>(
      "search_drive",
      { query },
    );

    // Discard the response if the query changed while searching.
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

    if (statusEl) {
      statusEl.textContent = `Search error: ${String(error)}`;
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
            ? "Add files or create a new folder."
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

function selectItem(item: FileSystemItem) {
  selectedItem = item;

  rerenderGrid();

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

  return parent
    ? `ARXSHIP Vault / ${parent}`
    : "ARXSHIP Vault";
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
      void navigateTo(item.relative_path, true);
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
  const name = await promptDialog(
    "New Folder",
    "",
    "Folder name",
  );

  if (!name?.trim()) return;

  try {
    await invoke<string>("create_folder", {
      relativePath: currentPath,
      name: name.trim(),
    });

    await loadDirectory(currentPath);

    if (statusEl) {
      statusEl.textContent = `Created folder "${name.trim()}".`;
    }
  } catch (error) {
    console.error("[ARXSHIP] Create folder failed:", error);

    if (statusEl) {
      statusEl.textContent = `Folder error: ${String(error)}`;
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
      relativePath: item.relative_path,
      newName: newName.trim(),
    });

    selectedItem = null;

    await loadDirectory(currentPath);

    if (statusEl) {
      statusEl.textContent = "Item renamed.";
    }
  } catch (error) {
    console.error("[ARXSHIP] Rename failed:", error);

    if (statusEl) {
      statusEl.textContent = `Rename error: ${String(error)}`;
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
      relativePath: item.relative_path,
    });

    selectedItem = null;

    await loadDirectory(currentPath);

    if (statusEl) {
      statusEl.textContent = "Moved to Trash.";
    }
  } catch (error) {
    console.error("[ARXSHIP] Delete failed:", error);

    if (statusEl) {
      statusEl.textContent = `Delete error: ${String(error)}`;
    }
  }
}

async function moveItemToFolder(
  sourceRelativePath: string,
  destinationRelativePath: string,
) {
  try {
    await invoke<string>("move_item", {
      sourceRelativePath,
      destinationRelativePath,
    });

    selectedItem = null;

    await loadDirectory(currentPath);

    if (statusEl) {
      statusEl.textContent =
        `Moved to "${destinationRelativePath || "ARXSHIP Vault"}".`;
    }
  } catch (error) {
    console.error("[ARXSHIP] Move failed:", error);

    if (statusEl) {
      statusEl.textContent = `Move error: ${String(error)}`;
    }
  }
}

async function moveSelectedItem() {
  const item = selectedItem;

  if (!item) return;

  const destination = await promptDialog(
    `Move "${item.name}" to folder`,
    "",
    "Path relative to vault root, e.g. University",
  );

  if (destination === null) return;

  await moveItemToFolder(
    item.relative_path,
    destination.trim(),
  );
}

async function addFiles() {
  try {
    if (statusEl) {
      statusEl.textContent = "Opening file picker...";
    }

    const selected = await open({
      multiple: true,
      directory: false,
      filters: [
        {
          name: "Documents",
          extensions: ["pdf", "txt", "docx", "md"],
        },
      ],
    });

    if (!selected) {
      if (statusEl) statusEl.textContent = "No file selected.";
      return;
    }

    const files = Array.isArray(selected)
      ? selected
      : [selected];

    for (const filePath of files) {
      const fileName =
        filePath.split("/").pop() ?? filePath;

      if (statusEl) {
        statusEl.textContent = `Importing ${fileName}...`;
      }

      await invoke<string>("import_document_to_folder", {
        sourcePath: filePath,
        destinationRelativePath: currentPath,
      });
    }

    await loadDirectory(currentPath);

    if (statusEl) {
      statusEl.textContent =
        `${files.length} file(s) imported successfully.`;
    }
  } catch (error) {
    console.error("[ARXSHIP] Import failed:", error);

    if (statusEl) {
      statusEl.textContent =
        `IMPORT ERROR: ${String(error)}`;
    }
  }
}

async function extractPdf(filePath: string) {
  try {
    const result = await invoke<string>("extract_pdf_text", {
      fileName: filePath,
    });

    const savedPath = await invoke<string>("save_extracted_text", {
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
        `Extraction failed: ${String(error)}`;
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

  addMenuItem(menu, "Open", () => openItem(item));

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
      <small>${escapeHtml(String(error))}</small>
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
  const appWindow = getCurrentWindow();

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

        if (location === "vault" || location === "documents") {
          void navigateTo("", true);
          return;
        }

        if (location === "trash") {
          void loadTrash();
          return;
        }

        // These locations live in the LOCAL filesystem domain
        // (~/…), a different storage domain from the ARXSHIP Drive.
        // Browsing them here would conflate the two domains, so for
        // now they are informative rather than fake.
        if (location === "this-mac") {
          if (statusEl) {
            statusEl.textContent =
              "This Mac is not browsable here — ARXSHIP Drive is the local root.";
          }
          return;
        }

        if (location === "recents") {
          if (statusEl) {
            statusEl.textContent =
              "Recents is not available yet — it will track recently opened Drive files.";
          }
          return;
        }

        if (location === "downloads") {
          if (statusEl) {
            statusEl.textContent =
              "Downloads is a local folder outside the ARXSHIP Drive and is not browsable here.";
          }
          return;
        }
      });
    });

  documentListEl?.addEventListener("click", (event) => {
    if (event.target !== documentListEl) return;

    selectedItem = null;
    selectedTrashItem = null;
    rerenderGrid();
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
  try {
    await invoke<string>(
      "initialize_vault",
    );

    updateNavigationUI();
    createFinderToolbar();

    await loadDirectory("");

    if (statusEl) {
      statusEl.textContent = "Ready";
    }
  } catch (error) {
    console.error("[ARXSHIP] Vault error:", error);

    if (statusEl) {
      statusEl.textContent = `Vault error: ${String(error)}`;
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
