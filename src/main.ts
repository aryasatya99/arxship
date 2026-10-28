import { Channel, invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  backupBanner,
  backupFormView,
  deleteOldVaultMessage,
  formatBytes as formatBackupBytes,
  hasOrphans,
  indexReplyError,
  isOrphanCounts,
  lastBackupText,
  orphanConfirmMessage,
  previewMarkup,
  previousVaultsMarkup,
  progressView,
  restoreConsequence,
  VERIFY_OK,
  VERIFY_RUNNING,
  verifyFailure,
  verifyRows,
  skippedLinksWarning,
  type BackupPreview,
  type BackupProgress,
  type BackupStatus,
  type ApiReply as IndexReply,
  type BackupTarget,
} from "./backup.ts";
import {
  authenticate,
  canReadPrivate,
  emptyPrivateState,
  expiryDelayMs,
  guardEpoch,
  initialAuthState,
  sessionCall,
  lock,
  lockedError,
  OPENING,
  recoveryEndsSession,
  SESSION_ENDED,
  SIGN_IN_TO_VIEW,
  startSession,
  withTimeout,
  type AuthState,
  type GuardedReadCommand,
  type SessionInfo,
} from "./authState.ts";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  dragOutText,
  leftWindow,
  planDriveMove,
  planFinderImport,
  resolveDropDestination,
  type DriveDragItem,
} from "./drag.ts";
import {
  applyNavigationResult,
  beginListingRefresh,
  beginNavigation,
  canApplyListingRefresh,
  commitBack,
  commitForward,
  commitNavigation,
  createNavigationSession,
  driveIdentity,
  entriesEqual,
  initialHistory,
  isCurrentNavigation,
  isLogicalRelativePath,
  isVaultAliasEntry,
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
import {
  extractionPreview,
  extractionStatus,
  extractionRequest,
  extractionErrorText,
  isExtractable,
  fileKindHtml,
  inspectorRequest,
  type ExtractionPreview,
} from "./inspector.ts";
import {
  TAG_DEFINITIONS,
  parseTagQuery,
  sortTags,
  tagDefinition,
  tagQuery,
  type TagId,
} from "./tags.ts";
import { changeStatusText, changesTouchView, type DriveChange } from "./driveChanges.ts";
import { parseActionProposal } from "./agentAction.ts";
import {
  FILL_LIMITS,
  TEMPLATE_KINDS,
  draftDoneText,
  fillableExtension,
  officeProposalJson,
  officeWriteProposalJson,
  reviewLines,
  templateFileName,
  type OfficeDraft,
  type TemplateKind,
} from "./officeTemplates.ts";
import { appIconSrc, onlineAppConfirmText, openedWithText, shareConfirmText, type AppChoice } from "./openWith.ts";
import {
  addPrompt,
  deleteSetMessage,
  itemAppLabel,
  itemStatusLabel,
  notInstalledMessage,
  openAllSummary,
  type LaunchItem,
  type LaunchSet,
  type OpenAllResult,
} from "./launchSets.ts";
import {
  EMPTY_SELECTION,
  MAX_BULK_TAG_ITEMS,
  bulkTagMessage,
  bulkTagState,
  clickSelection,
  contextSelection,
  pruneSelection,
  rowAccessibleName,
  selectAll,
  selectionSummary,
  singleSelection,
  type Selection,
} from "./selection.ts";
import {
  groupByAllowed,
  groupHeaderText,
  groupItems,
  parseGroupBy,
  type GroupBy,
  type ItemGroup,
} from "./grouping.ts";
import {
  applyVersionRestore,
  beginVersionRequest,
  createVersionSession,
  formatVersionSize,
  formatVersionTime,
  isCurrentVersionRequest,
  openVersionHistory,
  failVersionHistory,
  versionHistoryEligible,
  versionListRequest,
  versionPreview,
  versionReadRequest,
  versionRestoreRequest,
  versionRows,
  versionStatusRequest,
  restoreDialog,
  currentFileNotice,
  RESTORE_STALE_MESSAGE,
  type RestoreOutcome,
  type VersionStatus,
  type FileVersion,
  type VersionRetention,
  autoCleanupText,
  canCleanUp,
  cleanupConfirmText,
  cleanupDoneText,
  retentionPreviewText,
  versionRetentionText,
  versionStorageText,
  type VersionTarget,
} from "./versions.ts";
import {
  beginForkRequest,
  createForkRequest,
  createForkSession,
  deleteForkRequest,
  failFork,
  forkEligible,
  forkScopeLabel,
  isCurrentForkRequest,
  openForkPanel,
  readForkRequest,
  type ForkTarget,
} from "./forks.ts";
import {
  loginRequest,
  RECOVERY_KEY,
  registerRequest,
  rescueArgs,
  rescueConfirmation,
  rescueRequest,
  sessionErrorText,
  type RecoveryMethod,
  type RescueCommand,
} from "./auth.ts";
import { newPasswordError, passwordChecklist, passwordStrength } from "./passwordPolicy.ts";
import {
  changeSummary,
  changeSummaryMarkup,
  diffMarkup,
  mergeConfirmation,
  preflightMarkup,
  primarySinceProposal,
  statusBadgeMarkup,
  timelineMarkup,
  workspaceStatus,
  workspaceTimeline,
  type ChangeDiff,
  type MergePreflight,
  type TimelineEntry,
} from "./workspaceReview.ts";
import {
  applySearchView,
  formatSearchCount,
  parseSearchScope,
  searchRequest,
  searchResultLocation,
  type SearchScope,
} from "./search.ts";
import {
  askContextChips,
  askPayload,
  parseAskScope,
  resolveAskContext,
  selectionAskScope,
  askRequest,
  apiUnreachable,
  type ApiReply,
  ASK_SIGN_IN,
  ASK_TOO_LARGE,
  indexingNotice,
  type AskScope,
  type AskContext,
  type RagSource,
} from "./ask.ts";
import {
  applyAskEvent,
  askStreamOver,
  askStreamProblem,
  createAskCoordinator,
  initialAskStream,
  phaseSteps,
  sourcePlace,
  stopAskStream,
  type AskEvent,
  type AskStreamState,
  type StreamEnd,
} from "./askStream.ts";
import { installWindowErrorLog } from "./windowErrors.ts";
import { menuPosition } from "./menuPosition.ts";
import { extractDoneText, extractNoticeText, extractProgressText, type UnextractedDocument } from "./askExtract.ts";
import {
  HIDDEN_NAME_BADGE,
  deletePermanentlyMessage,
  keepBothMessage,
  nameIsTaken,
  restoreAsSuggestion,
  trashMenuActions,
  type TrashMenuAction,
} from "./trash.ts";

// Errors in the window go to the app's log file, scrubbed (docs/BUG_REPORT.md).
installWindowErrorLog((report) => void tauriInvoke("log_window_error", report).catch(() => {}));
import {
  chooseProvider,
  parseProviders,
  providerFailureMessage,
  providerMenuDetail,
  providerName,
  withSavedKey,
  type ProviderId,
  type ProviderStatus,
} from "./providers.ts";
import { chainRows, verifyText, type ChainEntry, type ChainReport } from "./chainView.ts";
import { anchorStatusText, exportedText, hostsText, type AnchorReport } from "./anchoring.ts";
import { PASSPHRASE_NOTE, RECOVERY_WARNINGS, checkPassphrase, quizLabel, recoveryStatusText, type RecoveryStatus } from "./recoveryPhrase.ts";
import {
  CLAUDE_MODELS,
  PRICES_CHECKED,
  budgetText,
  checkLimits,
  claudeModel,
  claudePreview,
  priceText,
  type AiBudget,
  type ClaudeTask,
} from "./claudeBudget.ts";
import {
  acceptActionCommand,
  classifyAsk,
  inspectorActionMarkup,
  askActionCardMarkup,
  inspectorView,
  rejectActionCommand,
  automationStateMarkup,
  mergeConflictPaths,
  mergeOutcome,
  workspaceActivityMarkup,
  workspaceActivityView,
  requiredGrants,
  resolveAskAction,
  submitActionCommand,
  type ActivityScope,
  type ClassifiedAction,
  type MergeConflictRef,
  type WorkspaceResourceRef,
} from "./askAction.ts";

type FileSystemItem = {
  name: string;
  relative_path: string;
  kind: "folder" | "file";
  size_bytes: number;
  extension: string;
  modified_unix: number;
  created_unix: number | null;
  location?: LocationId;
};

type TrashItem = {
  name: string;
  /** Starts with a dot: shown here only, restored only under a new name. */
  hidden_name?: boolean;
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
  if (typeof error === "string") return sessionErrorText(error);

  if (error && typeof error === "object" && "message" in error) {
    const message = (error as { message?: unknown }).message;

    if (typeof message === "string" && message.length > 0) {
      return sessionErrorText(message);
    }
  }

  return String(error);
}

// ---------- Sign-in state (Partial Finder Lock) ----------
// The window's side of the lock: it never asks for, keeps, or paints private
// file information while signed out. Rust enforces the session on every one
// of these reads (phases 3–4).
let auth: AuthState = initialAuthState();
let expiryTimer: ReturnType<typeof setTimeout> | null = null;

/** Every Tauri call. No call carries a session: Rust uses its own (phase
 *  6). A refusal of that session, for a call made while still signed in
 *  (same epoch), locks the window. */
function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  return sessionCall(() => auth, () => endSession("expired"), () => tauriInvoke<T>(command, args));
}

/**
 * A read of private file information. Never called while signed out; Rust
 * checks its own session; and a result that arrives after a sign-out or
 * account switch is dropped, so it cannot repaint the window.
 */
function privateInvoke<T>(command: GuardedReadCommand, args: Record<string, unknown> = {}): Promise<T> {
  if (!canReadPrivate(auth)) return Promise.reject(lockedError());
  const epoch = auth.epoch;
  return guardEpoch(() => auth.epoch, epoch, invoke<T>(command, args));
}

/** Any other work tied to the signed-in state (a backend fetch). */
function whileSignedIn<T>(work: Promise<T>, epoch = auth.epoch): Promise<T> {
  return guardEpoch(() => auth.epoch, epoch, work);
}

let documentListEl: HTMLElement | null;
let statusEl: HTMLElement | null;
let documentCountEl: HTMLElement | null;
let footerCountEl: HTMLElement | null;
let searchInput: HTMLInputElement | null;

let items: FileSystemItem[] = [];
let selectedItem: FileSystemItem | null = null;
/**
 * Every selected item. `selectedItem` stays the primary one (last clicked):
 * the Inspector, Ask, rename and drag use it alone, as before.
 */
let selection: Selection = EMPTY_SELECTION;
let groupBy: GroupBy = "none";
const collapsedGroups = new Set<string>();
/** The view whose Group By was last read from the vault ("location:path"). */
let groupByView = "";
let groupByRequest = 0;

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

function resultLocation(item: FileSystemItem): LocationId {
  return item.location ?? itemOperationLocation();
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

function updateAiContext() {
  const el = document.querySelector("#ai-context");

  if (!el) return;

  const context = resolveAskContext({
    scope: currentAskScope(),
    currentLocation,
    currentPath,
    selected: selectedAskItem(),
  });

  el.replaceChildren();

  if ("error" in context) {
    el.textContent = context.error;
    return;
  }

  for (const label of askContextChips(context)) {
    const chip = document.createElement("span");
    chip.className = "ai-chip";
    chip.textContent = label;
    chip.title = label;
    el.appendChild(chip);
  }
}

// ---------- Ask model providers ----------
// The API reports which providers exist and whether they can answer. Only
// the choice (an id) is remembered here; keys never reach the window.
let providerStatuses: ProviderStatus[] = [];
let selectedProvider: ProviderId = chooseProvider(readRememberedProvider());

function readRememberedProvider(): string | null {
  try {
    return window.localStorage.getItem("arxship.ask.provider");
  } catch {
    return null;
  }
}

function rememberProvider(id: ProviderId) {
  try {
    window.localStorage.setItem("arxship.ask.provider", id);
  } catch {
    // A preference only.
  }
}

function currentProviderName(): string {
  return providerName(selectedProvider, providerStatuses);
}

function renderProviderControls() {
  const label = document.querySelector("#ai-provider-label");
  const button = document.querySelector<HTMLButtonElement>("#ai-provider-button");
  const menu = document.querySelector<HTMLElement>("#ai-provider-menu");
  const status = providerStatuses.find((entry) => entry.id === selectedProvider);

  if (label) label.textContent = currentProviderName();
  button?.classList.toggle("unavailable", !!status && !status.available);
  if (button) button.title = status ? `${status.name} — ${providerMenuDetail(status)}` : "AI model";
  if (!menu) return;

  menu.replaceChildren();

  if (providerStatuses.length === 0) {
    const empty = document.createElement("button");
    empty.type = "button";
    empty.disabled = true;
    empty.textContent = "Models unavailable — start the ARXSHIP API";
    menu.appendChild(empty);
    return;
  }

  for (const entry of providerStatuses) {
    const item = document.createElement("button");
    item.type = "button";
    item.setAttribute("role", "menuitemradio");
    item.setAttribute("aria-checked", String(entry.id === selectedProvider));
    item.disabled = !entry.available;
    const name = document.createElement("span");
    name.className = "provider-name";
    name.textContent = entry.name;
    const detail = document.createElement("span");
    detail.className = "provider-detail";
    detail.textContent = providerMenuDetail(entry);
    item.append(name, detail);
    item.addEventListener("click", () => {
      selectedProvider = entry.id;
      rememberProvider(entry.id);
      closeProviderMenu();
      renderProviderControls();
    });
    menu.appendChild(item);
  }
}

function closeProviderMenu() {
  document.querySelector("#ai-provider-menu")?.classList.remove("visible");
  document.querySelector("#ai-provider-button")?.setAttribute("aria-expanded", "false");
}

async function refreshProviders() {
  try {
    const response = await fetch("http://localhost:8000/ai/providers");
    providerStatuses = response.ok ? parseProviders(await response.json()) : [];
  } catch {
    providerStatuses = [];
  }
  // Claude's key is in the keychain (Rust); the API's public status cannot know it.
  let claudeKeySaved = false;
  if (canReadPrivate(auth)) {
    try {
      claudeKeySaved = (await invoke<{ configured: boolean }>("provider_key_status", { provider: "claude" })).configured;
    } catch {
      claudeKeySaved = false;
    }
  }
  providerStatuses = withSavedKey(providerStatuses, claudeKeySaved);
  renderProviderControls();
}

function setupProviderMenu() {
  const button = document.querySelector<HTMLButtonElement>("#ai-provider-button");
  const menu = document.querySelector<HTMLElement>("#ai-provider-menu");

  button?.addEventListener("click", (event) => {
    event.stopPropagation();
    const open = !menu?.classList.contains("visible");
    menu?.classList.toggle("visible", open);
    button.setAttribute("aria-expanded", String(open));
    if (open) void refreshProviders();
  });

  document.addEventListener("click", (event) => {
    if (!(event.target as Element).closest(".ai-provider-wrap")) closeProviderMenu();
  });

  renderProviderControls();
}

function currentAskScope(): AskScope {
  const selected = document.querySelector<HTMLSelectElement>("#ask-scope");
  return parseAskScope(selected?.value ?? "") ?? "current_folder";
}

function selectedAskItem() {
  if (!selectedItem || viewMode === "trash") return null;

  return {
    kind: selectedItem.kind,
    location: resultLocation(selectedItem),
    relativePath: selectedItem.relative_path,
    name: selectedItem.name,
  };
}

function setAskScope(scope: AskScope) {
  const select = document.querySelector<HTMLSelectElement>("#ask-scope");

  if (select) select.value = scope;
}

// The Finder selection is the source of truth for Ask. Every selection
// change re-binds the scope and the context label, whether or not the
// panel is open.
function syncAskToSelection() {
  setAskScope(selectionAskScope(currentAskScope(), selectedAskItem()));
  updateAiContext();
}

async function openItem(item: FileSystemItem, entry: OpenEntry) {
  const location = resultLocation(item);
  const request = canonicalOpenRequest(
    entry,
    location,
    item.relative_path,
  );

  if ("error" in request) {
    if (statusEl) {
      statusEl.textContent = `Open error: ${request.error}`;
    }
    return;
  }

  try {
    const result = await privateInvoke<OpenResult>("open_item", {
      location: request.location,
      relativePath: request.relativePath,
    });

    const outcome = interpretOpenResult(result.action);

    if (outcome === "navigate") {
      const target = folderNavigationTarget(
        location,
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

  // Late Inspector requests for the previous selection must not land here.
  inspectorToken += 1;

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
  const activeTag =
    viewMode !== "trash" && searchResults !== null
      ? parseTagQuery(searchInput?.value ?? "")
      : null;
  const inProjects =
    !activeTag &&
    currentLocation === "drive" &&
    (currentPath === PROJECTS_FOLDER || currentPath.startsWith(`${PROJECTS_FOLDER}/`));

  document
    .querySelectorAll<HTMLButtonElement>(".sidebar-item")
    .forEach((button) => {
      const active = activeTag
        ? button.dataset.tag === activeTag
        : button.id === "sidebar-projects"
          ? inProjects
          : !inProjects && button.getAttribute("data-location") === currentLocation;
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

  button.type = "button";
  button.className = "breadcrumb-button";
  button.title = label;
  button.innerHTML = `${getBreadcrumbIconSvg()}<span>${escapeHtml(label)}</span>`;

  button.dataset.dropKind = "breadcrumb";
  button.dataset.dropLocation = currentLocation;
  button.dataset.dropPath = targetPath;

  if (isCurrent) {
    button.classList.add("current");
    button.setAttribute("aria-current", "page");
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
    const folder = parts[parts.length - 1];
    titleEl.textContent = folder ? `${rootLabel} / ${folder}` : rootLabel;
    titleEl.setAttribute("title", [rootLabel, ...parts].join(" / "));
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
  syncAskToSelection();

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
  syncAskToSelection();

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
  return privateInvoke<FileSystemItem[]>("list_directory", {
    location: entry.location,
    relativePath: entry.relativePath,
  });
}

async function fetchTrashItems(): Promise<TrashItem[]> {
  return privateInvoke<TrashItem[]>("list_trash");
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
  // This Mac → ARXSHIP Vault is a shortcut into ARXSHIP Drive.
  const destination = driveIdentity({ location, relativePath: path });
  path = destination.relativePath;

  if (!canReadPrivate(auth)) {
    showLockedPlace(destination.location);
    return;
  }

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
  if (!canReadPrivate(auth)) {
    renderLockedView(auth.phase === "expired" ? SESSION_ENDED : SIGN_IN_TO_VIEW);
    return false;
  }

  const entry: HistoryEntry = {
    location: currentLocation,
    relativePath: currentPath,
  };
  const refresh = beginListingRefresh(navigationSession, entry);

  if (statusEl) {
    statusEl.textContent = "Loading...";
  }

  try {
    if (entry.location === "trash") {
      const nextTrash = await fetchTrashItems();
      if (!canApplyListingRefresh(navigationSession, refresh, history)) {
        return false;
      }
      applyTrash(nextTrash);
      return true;
    }

    const nextItems = await fetchDirectory(entry);
    if (!canApplyListingRefresh(navigationSession, refresh, history)) {
      return false;
    }
    applyDirectory(nextItems);
    return true;
  } catch (error) {
    if (!canApplyListingRefresh(navigationSession, refresh, history)) {
      return false;
    }
    noteNavigationFailure(entry, error);
    return false;
  }
}

async function restoreSelectedTrashItem() {
  const item = selectedTrashItem;

  if (!item) return;

  try {
    await finishRestore(item, await invoke<string>("restore_item", { trashName: item.name }));
  } catch (error) {
    // The name is taken where it came from: offer to keep both.
    if (nameIsTaken(error)) {
      const choice = await buildDialog({
        title: keepBothMessage(item.name),
        confirmLabel: "Keep Both",
        showInput: false,
      });
      if (choice === null) {
        if (statusEl) statusEl.textContent = `Restore error: ${errorText(error)}`;
        return;
      }
      await restoreTrashItemWith(item, { choice: "keep_both" });
      return;
    }
    console.error("[ARXSHIP] Restore failed:", error);

    if (statusEl) {
      statusEl.textContent = `Restore error: ${errorText(error)}`;
    }
  }
}

/** Restore As…: a name that starts with a dot is refused (by Rust too). */
async function restoreSelectedTrashItemAs() {
  const item = selectedTrashItem;
  if (!item) return;
  const name = await promptDialog("Restore As", restoreAsSuggestion(item.name), "New name");
  if (!name?.trim()) return;
  await restoreTrashItemWith(item, { choice: "as", newName: name.trim() });
}

async function restoreTrashItemWith(item: TrashItem, args: { choice: "keep_both" | "as"; newName?: string }) {
  try {
    await finishRestore(item, await invoke<string>("restore_item", { trashName: item.name, ...args }));
  } catch (error) {
    console.error("[ARXSHIP] Restore failed:", error);
    if (statusEl) statusEl.textContent = `Restore error: ${errorText(error)}`;
  }
}

async function finishRestore(item: TrashItem, restoredPath: string) {
  const refreshed = await reloadCurrent();

  if (refreshed && statusEl) {
    const place = isLocationId(item.location)
      ? locationLabel(item.location)
      : "ARXSHIP Drive";
    statusEl.textContent = `Restored to ${place} / ${restoredPath}.`;
  }
}

async function deleteSelectedTrashItem() {
  const item = selectedTrashItem;
  if (!item) return;
  const confirmed = await buildDialog({
    title: deletePermanentlyMessage(item.name),
    confirmLabel: "Delete Permanently",
    showInput: false,
    safeDefault: true,
  });
  if (confirmed === null) return;
  try {
    await invoke("delete_trash_item", { trashName: item.name });
    selectedTrashItem = null;
    const refreshed = await reloadCurrent();
    if (refreshed && statusEl) statusEl.textContent = "Deleted permanently.";
  } catch (error) {
    console.error("[ARXSHIP] Delete permanently failed:", error);
    if (statusEl) statusEl.textContent = `Delete error: ${errorText(error)}`;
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
    if (itemData.hidden_name) {
      const badge = document.createElement("span");
      badge.className = "hidden-name-badge";
      badge.textContent = HIDDEN_NAME_BADGE;
      name.appendChild(document.createTextNode(" "));
      name.appendChild(badge);
    }

    const meta = document.createElement("div");
    meta.className = "document-meta";
    meta.textContent = trashParentLabel(itemData);
    item.setAttribute(
      "aria-label",
      rowAccessibleName(itemData.name, meta.textContent, itemData.hidden_name ? [HIDDEN_NAME_BADGE] : []),
    );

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
        <strong>${fileKindHtml(item.name, item.kind === "folder" ? "folder" : "file")}</strong>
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
  if (!canReadPrivate(auth)) return;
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
  if (!canReadPrivate(auth)) return;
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
  item.setAttribute("aria-label", rowAccessibleName(itemData.name, metaText));
  item.dataset.dragLocation = resultLocation(itemData);
  item.dataset.dragPath = itemData.relative_path;

  item.dataset.dragKind = itemData.kind;
  item.dataset.dragName = itemData.name;

  if (itemData.kind === "folder") {
    item.dataset.dropKind = "folder";
    item.dataset.dropLocation = resultLocation(itemData);
    item.dataset.dropPath = itemData.relative_path;
  } else {
    // A file is never a drop target.
    item.dataset.dropKind = "file";
  }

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
  name.title = itemData.name;

  const meta = document.createElement("div");
  meta.className = "document-meta";
  meta.textContent = metaText;

  item.appendChild(icon);
  item.appendChild(name);
  item.appendChild(meta);

  item.addEventListener("click", (event) => {
    clickItem(itemData, event);
  });

  item.addEventListener("dblclick", () => {
    void openItem(itemData, "double-click");
  });

  item.addEventListener("contextmenu", (event) => {
    event.preventDefault();

    const next = contextSelection(currentSelection(), itemData.relative_path);
    if (next.paths.length > 1) {
      selection = next;
      applySelection();
      showSelectionMenu(event.clientX, event.clientY);
      return;
    }

    selectItem(itemData);

    showContextMenu(event.clientX, event.clientY);
  });

  // Drags inside ARXSHIP use pointer events (see setupDragAndDrop). Native
  // HTML drag is off: Tauri owns native drags for Finder imports.
  item.draggable = false;

  if (
    itemData.kind === "file" &&
    isExtractable(itemData.name)
  ) {
    const extractButton = document.createElement("button");

    extractButton.className = "extract-button";
    extractButton.textContent = "Extract";

    extractButton.addEventListener("click", (event) => {
      event.stopPropagation();

      void extractPdf(itemData);
    });

    item.appendChild(extractButton);
  }

  return item;
}

function searchResultLocationLabel(item: FileSystemItem): string {
  const parent = item.relative_path.split("/").slice(0, -1).join("/");

  return parent || locationLabel(item.location ?? currentLocation);
}

function currentSearchScope(): SearchScope {
  const selected = document.querySelector<HTMLSelectElement>("#search-scope");
  return parseSearchScope(selected?.value ?? "") ?? "folder";
}

function restoreCurrentListing() {
  if (!canReadPrivate(auth)) {
    showLockedPlace(currentLocation);
    return;
  }

  searchResults = null;
  updateSidebarActive();

  if (viewMode === "trash") {
    renderTrashItems("");
  } else {
    renderDocuments("");
  }

  if (statusEl?.textContent?.startsWith("Search")) {
    statusEl.textContent = documentCountEl?.textContent ?? "";
  }
}

async function runSearch(query: string) {
  if (!canReadPrivate(auth)) {
    showLockedPlace(currentLocation);
    return;
  }

  const scope = currentSearchScope();
  const request = searchRequest(
    currentLocation,
    currentPath,
    query,
    scope,
  );

  if ("restore" in request) {
    restoreCurrentListing();
    return;
  }

  if ("error" in request) {
    if (statusEl) {
      statusEl.textContent = `Search error: ${request.error}`;
    }
    return;
  }

  const place: HistoryEntry = {
    location: currentLocation,
    relativePath: currentPath,
  };
  const listing = items.slice();

  // `tag:Blue` filters ARXSHIP Drive by tag; any other text is a name search.
  const tag = parseTagQuery(query);

  try {
    const results = tag
      ? await privateInvoke<FileSystemItem[]>("tagged_drive_items", { tag })
      : await privateInvoke<FileSystemItem[]>("search_drive", {
          location: request.location,
          relativePath: request.relativePath,
          query: request.query,
          scope: request.scope,
        });

    if (!entriesEqual(place, history.current)) return;
    if (searchInput?.value.trim() !== query) return;
    if (!tag && currentSearchScope() !== request.scope) return;

    const located = results.map((item) => {
      const place = driveIdentity({
        location: tag ? "drive" : searchResultLocation(request.scope, currentLocation),
        relativePath: item.relative_path,
      });
      return { ...item, location: place.location, relative_path: place.relativePath };
    });
    const view = applySearchView({
      history,
      listing,
      query,
      failed: false,
      results: located,
    });

    searchResults = view.visible;
    renderSearchResults(tag ? "drive" : request.scope);
  } catch (error) {
    console.error("[ARXSHIP] Search failed:", error);

    if (!entriesEqual(place, history.current)) return;
    if (searchInput?.value.trim() !== query) return;

    applySearchView({
      history,
      listing,
      query,
      failed: true,
      results: [],
    });

    if (statusEl) {
      statusEl.textContent = `Search error: ${errorText(error)}`;
    }
  }
}

function renderSearchResults(scope: SearchScope = currentSearchScope()) {
  if (!documentListEl) return;

  const results = searchResults ?? [];
  const label = formatSearchCount(scope, results.length);

  documentListEl.innerHTML = "";
  updateCounts(results.length);

  if (documentCountEl) documentCountEl.textContent = label;
  // The footer count already says it; the status line beside it does not repeat it.
  if (footerCountEl) footerCountEl.textContent = label;

  if (statusEl) {
    statusEl.textContent = "Ready";
  }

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

  appendGrouped(results, searchResultLocationLabel, true, "search:");

  syncSelectionHighlight();
  updateSidebarActive();
  if (!repaintingForTags) void refreshDriveTags();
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

  appendGrouped(
    filtered,
    (itemData) => (itemData.kind === "folder" ? "Folder" : formatBytes(itemData.size_bytes)),
    currentLocation === "recents",
    currentLocation === "recents" ? "recents:" : `${currentLocation}:${currentPath}`,
  );

  syncSelectionHighlight();
  if (!repaintingForTags) void refreshDriveTags();
}

/**
 * The listing, in groups when Group By is set. `view` names the folder
 * view ("location:path", "recents:" or "search:") whose setting applies.
 * Rendering is measured as "arxship-listing-render".
 */
function appendGrouped(
  list: FileSystemItem[],
  meta: (item: FileSystemItem) => string,
  spansFolders: boolean,
  view: string,
) {
  if (!documentListEl) return;
  const started = performance.now();
  loadGroupBy(view);
  syncGroupByControl(spansFolders);

  const by = groupByAllowed(groupBy, spansFolders) ? groupBy : "none";
  const groups = groupItems(list, by, {
    now: new Date(),
    tagsOf: (path) => driveTags.get(path) ?? [],
    rootLabel: locationLabel(currentLocation === "recents" ? "drive" : currentLocation),
  });
  const fragment = document.createDocumentFragment();

  for (const group of groups) {
    if (by !== "none") fragment.appendChild(groupHeader(group));
    if (by !== "none" && collapsedGroups.has(group.key)) continue;
    for (const itemData of group.items) fragment.appendChild(buildDriveGridItem(itemData, meta(itemData)));
  }

  documentListEl.appendChild(fragment);
  performance.measure("arxship-listing-render", { start: started, end: performance.now() });
}

function groupHeader(group: ItemGroup<FileSystemItem>): HTMLElement {
  const collapsed = collapsedGroups.has(group.key);
  const header = document.createElement("button");
  header.type = "button";
  header.className = "group-header";
  header.dataset.groupKey = group.key;
  header.setAttribute("aria-expanded", String(!collapsed));
  header.textContent = `${collapsed ? "▸" : "▾"} ${groupHeaderText(group)}`;
  header.addEventListener("click", () => {
    if (collapsedGroups.has(group.key)) collapsedGroups.delete(group.key);
    else collapsedGroups.add(group.key);
    rerenderListing();
  });
  return header;
}

/** Draw the current listing again from what the window holds (no reads). */
function rerenderListing() {
  if (viewMode === "trash") return;
  repaintingForTags = true;
  try {
    if (searchResults !== null) renderSearchResults();
    else renderDocuments("");
  } finally {
    repaintingForTags = false;
  }
}

let repaintingForTags = false;

function syncGroupByControl(spansFolders: boolean) {
  const control = document.querySelector<HTMLButtonElement>("#group-by");
  const menu = document.querySelector<HTMLElement>("#group-by-menu");
  if (!control || !menu) return;
  const shown = groupByAllowed(groupBy, spansFolders) ? groupBy : "none";
  menu.querySelectorAll<HTMLButtonElement>("[data-group-by]").forEach((option) => {
    const value = option.dataset.groupBy ?? "";
    if (value === "folder") option.disabled = !spansFolders;
    option.setAttribute("aria-checked", String(value === shown));
    if (value === shown) control.textContent = option.textContent;
  });
  control.dataset.groupBy = shown;
}

function closeGroupByMenu() {
  document.querySelector("#group-by-menu")?.classList.remove("visible");
  document.querySelector("#group-by")?.setAttribute("aria-expanded", "false");
}

function groupByPlace(view: string): { location: string; relativePath: string } {
  const at = view.indexOf(":");
  return { location: view.slice(0, at), relativePath: view.slice(at + 1) };
}

/** Read the view's Group By from the vault once per view. */
function loadGroupBy(view: string) {
  if (view === groupByView || !canReadPrivate(auth)) return;
  groupByView = view;
  groupBy = "none";
  collapsedGroups.clear();
  const request = ++groupByRequest;
  void privateInvoke<string>("view_group_by", groupByPlace(view))
    .then((value) => {
      if (request !== groupByRequest || groupByView !== view) return;
      const stored = parseGroupBy(value) ?? "none";
      if (stored === groupBy) return;
      groupBy = stored;
      rerenderListing();
    })
    .catch((error) => {
      console.error("[ARXSHIP] Group By unavailable:", error);
    });
}

async function changeGroupBy(value: string) {
  const next = parseGroupBy(value);
  if (!next || viewMode === "trash") return;
  groupBy = next;
  collapsedGroups.clear();
  groupByRequest += 1;
  rerenderListing();
  if (!groupByView) return;
  try {
    await invoke("set_view_group_by", { ...groupByPlace(groupByView), groupBy: next });
  } catch (error) {
    console.error("[ARXSHIP] Group By not saved:", error);
    if (statusEl) statusEl.textContent = `Group By error: ${errorText(error)}`;
  }
}

/** Paths of the rows on screen, in their order (an item under two tags once). */
function visibleOrder(): string[] {
  if (!documentListEl) return [];
  const seen = new Set<string>();
  documentListEl.querySelectorAll<HTMLElement>(".document-item[data-relative-path]").forEach((row) => {
    seen.add(row.dataset.relativePath ?? "");
  });
  seen.delete("");
  return [...seen];
}

function shownItem(path: string): FileSystemItem | null {
  return (searchResults ?? items).find((item) => item.relative_path === path) ?? null;
}

/**
 * The selection as it stands: other code may set `selectedItem` alone (or
 * clear it), which turns the selection into that one item (or none).
 */
function currentSelection(): Selection {
  if (!selectedItem) return EMPTY_SELECTION;
  if (selection.primary !== selectedItem.relative_path || !selection.paths.includes(selectedItem.relative_path)) {
    return singleSelection(selectedItem.relative_path);
  }
  return selection;
}

function selectedPaths(): string[] {
  return [...currentSelection().paths];
}

function syncSelectionHighlight() {
  if (!documentListEl || viewMode === "trash") return;

  selection = pruneSelection(currentSelection(), visibleOrder());
  const chosen = new Set(selection.paths);

  documentListEl
    .querySelectorAll<HTMLElement>(".document-item")
    .forEach((row) => {
      row.classList.toggle("selected", chosen.has(row.dataset.relativePath ?? ""));
    });
}

function selectItem(item: FileSystemItem) {
  selectedItem = item;
  selection = singleSelection(item.relative_path);
  openTagPickerFor = null;
  syncSelectionHighlight();
  syncAskToSelection();
  void showItemInfo(item);
}

/** ⌘-click toggles, ⇧-click selects a range; a plain click selects one. */
function clickItem(item: FileSystemItem, event: MouseEvent) {
  const toggle = event.metaKey;
  const range = event.shiftKey;
  if (!toggle && !range) {
    selectItem(item);
    return;
  }
  selection = clickSelection(currentSelection(), visibleOrder(), item.relative_path, { toggle, range });
  applySelection();
}

/** Show `selection`: the primary item drives the Inspector and Ask. */
function applySelection() {
  selectedItem = selection.primary ? shownItem(selection.primary) : null;
  if (!selectedItem) selection = EMPTY_SELECTION;
  openTagPickerFor = null;
  syncSelectionHighlight();
  syncAskToSelection();
  if (selection.paths.length > 1) renderSelectionInspector();
  else if (selectedItem) void showItemInfo(selectedItem);
  else renderEmptyInspector();
}

function selectAllShown() {
  if (viewMode === "trash") return;
  selection = selectAll(visibleOrder());
  applySelection();
}

/** Bulk tags apply to ARXSHIP Drive items only. */
function selectionIsDrive(): boolean {
  return selectedPaths().every((path) => {
    const item = shownItem(path);
    return item !== null && resultLocation(item) === "drive";
  });
}

function addBulkTagButtons(container: Element, paths: string[], asMenu: boolean) {
  for (const tag of TAG_DEFINITIONS) {
    const all = bulkTagState(paths, tag.id, (path) => driveTags.get(path) ?? []) === "all";
    const label = `${all ? "Remove" : "Add"} Tag “${tag.name}”`;
    const run = () => void changeTagForMany(paths, tag.id, !all);
    if (asMenu) {
      addMenuItem(container, label, run);
    } else {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "secondary-button bulk-tag-button";
      button.textContent = label;
      button.addEventListener("click", run);
      container.appendChild(button);
    }
  }
}

function showSelectionMenu(x: number, y: number) {
  const menu = document.querySelector("#context-menu");
  if (!menu) return;
  const paths = selectedPaths();
  menu.innerHTML = "";
  const summary = document.createElement("div");
  summary.className = "context-menu-summary";
  summary.textContent = selectionSummary(paths.length);
  menu.appendChild(summary);
  if (selectionIsDrive()) {
    addMenuSeparator(menu);
    addBulkTagButtons(menu, paths, true);
    addMenuSeparator(menu);
    addMenuItem(menu, "Add to Launch Set…", () => void openLaunchSetsPanel(paths));
  }
  placeContextMenu(menu as HTMLElement, x, y);
}

function renderSelectionInspector() {
  const inspector = document.querySelector("#inspector-content");
  if (!inspector) return;
  inspectorToken += 1;
  const paths = selectedPaths();
  inspector.innerHTML = `
    <div class="inspector-empty">
      <h3></h3>
      <p>Tags apply to every selected item. Open, rename and other actions work on one item.</p>
      <div class="bulk-tags"></div>
    </div>
  `;
  const heading = inspector.querySelector("h3");
  if (heading) heading.textContent = selectionSummary(paths.length);
  const tags = inspector.querySelector(".bulk-tags");
  if (tags && selectionIsDrive()) addBulkTagButtons(tags, paths, false);
}

async function changeTagForMany(paths: string[], id: TagId, enabled: boolean) {
  if (paths.length > MAX_BULK_TAG_ITEMS) {
    if (statusEl) statusEl.textContent = `Tag error: Tag at most ${MAX_BULK_TAG_ITEMS} items at a time`;
    return;
  }
  try {
    const result = await invoke<Record<string, string[]>>("set_items_tag", {
      location: "drive",
      relativePaths: paths,
      tag: id,
      enabled,
    });
    for (const [path, tags] of Object.entries(result)) {
      const sorted = sortTags(tags);
      if (sorted.length === 0) driveTags.delete(path);
      else driveTags.set(path, sorted);
    }
  } catch (error) {
    console.error("[ARXSHIP] Tags not changed:", error);
    if (statusEl) statusEl.textContent = `Tag error: ${errorText(error)}`;
    return;
  }

  paintGridTags();
  if (groupBy === "tags") rerenderListing();
  if (currentSelection().paths.length > 1) renderSelectionInspector();
  if (statusEl) statusEl.textContent = bulkTagMessage(tagDefinition(id)?.name ?? id, paths.length, enabled);

  const filter = searchResults !== null ? parseTagQuery(searchInput?.value ?? "") : null;
  if (filter) await runSearch(searchInput?.value.trim() ?? "");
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

function whereLabel(item: FileSystemItem): string {
  return item.location ? locationLabel(item.location) : currentPlaceLabel();
}

function itemLocationLabel(relativePath: string, location?: LocationId): string {
  const parent = relativePath.split("/").slice(0, -1).join("/");

  const root = locationLabel(
    location ?? (currentLocation === "recents" ? "drive" : currentLocation),
  );

  return parent ? `${root} / ${parent}` : root;
}

function currentPlaceLabel(): string {
  return locationLabel(
    currentLocation === "recents" ? "drive" : currentLocation,
  );
}

let inspectorToken = 0;
let pendingAgentAction: { anchorPath: string; actionId: string; markup: string } | null = null;
const versionSession = createVersionSession();
const versionPreviewSession = createVersionSession();
const forkSession = createForkSession();

type ShownExtraction = ExtractionPreview & {
  text: string;
  error: string | null;
};

// Private: holds extracted text. Replaced on every sign-in, sign-out,
// expiry, and switch (clearPrivateState).
let extractionViews = new Map<string, ShownExtraction>();

function extractionKey(location: string, relativePath: string): string {
  return `${location}\n${relativePath}`;
}

function openInspectorPanel() {
  document.querySelector("#inspector")?.classList.remove("collapsed");
}

function closeInspectorPanel() {
  document.querySelector("#inspector")?.classList.add("collapsed");
}

function renderInspectorError(message: string) {
  const inspector = document.querySelector("#inspector-content");

  if (!inspector) return;

  inspector.innerHTML = `
    <div class="inspector-empty">
      <h3>Info unavailable</h3>
      <p>${escapeHtml(message)}</p>
    </div>
  `;
}

function extractionMarkup(view: ShownExtraction | undefined): string {
  if (!view) return "";

  if (view.error) {
    return `
      <div class="extraction-result">
        <div class="inspector-row">
          <span>Source</span>
          <strong>${escapeHtml(view.sourceName)}</strong>
        </div>
        <div class="inspector-row">
          <span>Extraction</span>
          <strong>Failed</strong>
        </div>
        <p class="extraction-error">${escapeHtml(view.error)}</p>
      </div>
    `;
  }

  return `
    <div class="extraction-result">
      <div class="inspector-row">
        <span>Source</span>
        <strong>${escapeHtml(view.sourceName)}</strong>
      </div>
      <div class="inspector-row">
        <span>Extraction</span>
        <strong>${escapeHtml(view.status)}</strong>
      </div>
      <div class="inspector-row">
        <span>Result</span>
        <strong>${escapeHtml(view.savedPath)}</strong>
      </div>
      <pre class="extraction-preview" id="extraction-preview">${escapeHtml(view.preview)}</pre>
      ${
        view.truncated
          ? `<button class="secondary-button" id="inspector-extraction-more">Show full text</button>`
          : ""
      }
    </div>
  `;
}

function bindExtractionToggle(view: ShownExtraction | undefined) {
  if (!view || view.error || !view.truncated) return;

  document
    .querySelector("#inspector-extraction-more")
    ?.addEventListener("click", () => {
      const preview = document.querySelector("#extraction-preview");

      if (preview) preview.textContent = view.text;

      document.querySelector("#inspector-extraction-more")?.remove();
    });
}

async function showItemInfo(item: FileSystemItem) {
  const token = ++inspectorToken;
  const location = resultLocation(item);
  const relativePath = item.relative_path;

  openInspectorPanel();

  const request = inspectorRequest(location, relativePath);

  if ("error" in request) {
    renderInspectorError(request.error);
    return;
  }

  if (item.kind === "folder") {
    renderFolderInspector(item, null);
  } else {
    renderInspector(item);
  }

  try {
    const meta = await privateInvoke<FileSystemItem>("get_item_metadata", {
      location: request.location,
      relativePath: request.relativePath,
    });

    if (token !== inspectorToken) return;

    if (meta.kind === "folder") {
      const located = item.location ? { ...meta, location: item.location } : meta;
      renderFolderInspector(located, null);

      const children = await privateInvoke<FileSystemItem[]>("list_directory", {
        location: request.location,
        relativePath: request.relativePath,
      });

      if (token !== inspectorToken) return;

      renderFolderInspector(
        item.location ? { ...meta, location: item.location } : meta,
        children.length,
      );
      return;
    }

    renderInspector(item.location ? { ...meta, location: item.location } : meta);
  } catch (error) {
    if (token !== inspectorToken) return;

    renderInspectorError(errorText(error));
  }
}
function renderFolderInspector(item: FileSystemItem, itemCount: number | null) {
  const inspector = document.querySelector("#inspector-content");

  if (!inspector) return;

  const countLabel = itemCount === null ? "…" : String(itemCount);

  inspector.innerHTML = `
    <div class="selected-preview">
      <div class="document-icon folder-icon">${getFolderIconSvg()}</div>

      <h3>${escapeHtml(item.name)}</h3>

      <div class="inspector-row">
        <span>Kind</span>
        <strong>Folder</strong>
      </div>

      <div class="inspector-row">
        <span>Where</span>
        <strong>${escapeHtml(whereLabel(item))}</strong>
      </div>

      <div class="inspector-row">
        <span>Location</span>
        <strong>${escapeHtml(itemLocationLabel(item.relative_path, item.location))}</strong>
      </div>

      <div class="inspector-row">
        <span>Path</span>
        <strong>${escapeHtml(item.relative_path || "—")}</strong>
      </div>

      <div class="inspector-row">
        <span>Items</span>
        <strong>${countLabel}</strong>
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

        <button class="secondary-button" id="inspector-ask-folder">
          Ask ARXSHIP
        </button>
        ${
          canShowFork(item)
            ? `
              <button class="secondary-button" id="inspector-fork-folder">
                Create Fork
              </button>
            `
            : ""
        }
      </div>
    </div>
  `;

  document
    .querySelector("#inspector-open-folder")
    ?.addEventListener("click", () => {
      void openItem(item, "inspector");
    });

  document
    .querySelector("#inspector-ask-folder")
    ?.addEventListener("click", () => {
      setAskScope("folder");
      openAiPanel();
    });

  document
    .querySelector("#inspector-fork-folder")
    ?.addEventListener("click", () => {
      void openForkSheet(item);
    });

  appendTagSection(inspector, item);
  appendWorkspaceActivity(inspector, { relativePath: item.relative_path, kind: item.kind });
  appendPendingAction(inspector, item.relative_path);
}

function renderInspector(item: FileSystemItem) {
  const inspector = document.querySelector("#inspector-content");

  if (!inspector) return;

  const extension = getFileExtension(item.name);
  const extraction = extractionViews.get(
    extractionKey(resultLocation(item), item.relative_path),
  );

  inspector.innerHTML = `
    <div class="selected-preview">
      <div class="document-icon">${getFileIconMarkup(item.name)}</div>

      <h3>${escapeHtml(item.name)}</h3>

      <div class="inspector-row">
        <span>Kind</span>
        <strong>${fileKindHtml(item.name, "file")}</strong>
      </div>

      <div class="inspector-row">
        <span>Where</span>
        <strong>${escapeHtml(whereLabel(item))}</strong>
      </div>

      <div class="inspector-row">
        <span>Location</span>
        <strong>${escapeHtml(itemLocationLabel(item.relative_path, item.location))}</strong>
      </div>

      <div class="inspector-row">
        <span>Path</span>
        <strong>${escapeHtml(item.relative_path || "—")}</strong>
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

      ${extractionMarkup(extraction)}

      <div class="inspector-actions">
        <button class="secondary-button" id="inspector-open">
          Open
        </button>

        <button class="secondary-button" id="inspector-ask">
          Ask ARXSHIP
        </button>

        ${
          extension === "PDF" || extension === "DOCX"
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
        ${
          canShowVersionHistory(item)
            ? `
              <button class="secondary-button" id="inspector-versions">
                Version History
              </button>
            `
            : ""
        }
        ${
          canShowFork(item)
            ? `
              <button class="secondary-button" id="inspector-fork">
                Create Fork
              </button>
            `
            : ""
        }
      </div>
    </div>
  `;

  bindExtractionToggle(extraction);

  document
    .querySelector("#inspector-open")
    ?.addEventListener("click", () => {
      void openItem(item, "inspector");
    });

  document
    .querySelector("#inspector-ask")
    ?.addEventListener("click", () => {
      setAskScope(item.kind === "folder" ? "folder" : "file");
      openAiPanel();
    });

  document
    .querySelector("#inspector-extract")
    ?.addEventListener("click", () => {
      void extractPdf(item);
    });

  document
    .querySelector("#inspector-versions")
    ?.addEventListener("click", () => {
      void openVersionHistoryPanel(item);
    });

  document
    .querySelector("#inspector-fork")
    ?.addEventListener("click", () => {
      void openForkSheet(item);
    });

  appendTagSection(inspector, item);
  appendWorkspaceActivity(inspector, { relativePath: item.relative_path, kind: item.kind });
  appendPendingAction(inspector, item.relative_path);
}

function versionTargetFor(item: FileSystemItem): VersionTarget {
  return {
    viewLocation: currentLocation,
    itemLocation: resultLocation(item),
    kind: item.kind,
    relativePath: item.relative_path,
  };
}

function canShowVersionHistory(item: FileSystemItem): boolean {
  return versionHistoryEligible(versionTargetFor(item));
}

function forkTargetFor(item: FileSystemItem): ForkTarget {
  return {
    viewLocation: currentLocation,
    itemLocation: resultLocation(item),
    kind: item.kind,
    relativePath: item.relative_path,
  };
}

function canShowFork(item: FileSystemItem): boolean {
  return forkEligible(forkTargetFor(item));
}

function closeVersionHistoryPanel() {
  document.querySelector("#version-history")?.classList.remove("visible");
}

function versionHistoryBody(): HTMLElement | null {
  return document.querySelector("#version-history-body");
}

function showVersionMessage(message: string, isError: boolean) {
  const body = versionHistoryBody();

  if (!body) return;

  body.replaceChildren();
  const paragraph = document.createElement("p");
  paragraph.className = isError ? "version-error" : "version-empty";
  paragraph.textContent = message;
  body.appendChild(paragraph);
}

function renderVersionPanel(
  item: FileSystemItem,
  versions: FileVersion[],
  selectedId: string,
  preview: string,
  previewIsText: boolean,
  error: string,
) {
  const body = versionHistoryBody();

  if (!body) return;

  const status = versionStatusFor(item);
  const rows = versionRows(versions, status?.state ?? "unrecorded");
  const selected = rows.find((row) => row.id === selectedId) ?? rows[0];
  body.replaceChildren();

  const file = document.createElement("div");
  file.className = "version-file";
  const title = document.createElement("h3");
  title.textContent = item.name;
  const place = document.createElement("p");
  place.textContent = itemLocationLabel(item.relative_path, "drive");
  const path = document.createElement("p");
  path.textContent = item.relative_path;
  file.append(title, place, path);
  body.appendChild(file);

  if (rows.length === 0) {
    const empty = document.createElement("p");
    empty.className = "version-empty";
    empty.textContent =
      "ARXSHIP has no version history for this file. It was probably added outside ARXSHIP, so there is no earlier version to restore here.";
    body.appendChild(empty);
    return;
  }

  const notice = status ? currentFileNotice(status.state) : [];

  if (notice.length > 0) {
    const banner = document.createElement("div");
    banner.className = "version-outside";
    for (const line of notice) {
      const text = document.createElement("p");
      text.textContent = line;
      banner.appendChild(text);
    }
    body.appendChild(banner);
  } else if (!status) {
    const unknown = document.createElement("p");
    unknown.className = "version-error";
    unknown.textContent = "ARXSHIP could not read the current file. Reload Version History before restoring.";
    body.appendChild(unknown);
  }

  const list = document.createElement("div");
  list.className = "version-list";

  for (const row of rows) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "version-row";
    if (row.id === selected?.id) button.classList.add("selected");

    const id = document.createElement("span");
    id.className = "version-row-id";
    id.textContent = row.id;

    if (row.current) {
      const current = document.createElement("span");
      current.className = "version-current";
      current.textContent = "Current";
      id.appendChild(current);
    }

    const meta = document.createElement("span");
    meta.className = "version-row-meta";
    meta.textContent = `${formatVersionSize(row.sizeBytes)} · ${formatVersionTime(row.createdUnix)}`;
    button.append(id, meta);
    button.addEventListener("click", () => {
      void selectVersionPreview(item, versions, row.id);
    });
    if (resultLocation(item) === "drive") {
      button.addEventListener("pointerdown", (event) => {
        if (event.button !== 0) return;
        versionDrag = {
          relativePath: item.relative_path,
          name: item.name,
          versionId: row.id,
          pointerId: event.pointerId,
          startX: event.clientX,
          startY: event.clientY,
        };
      });
    }
    list.appendChild(button);
  }

  body.appendChild(list);

  const previewBox = document.createElement("div");
  previewBox.className = "version-preview";

  if (error) {
    const message = document.createElement("p");
    message.className = "version-error";
    message.textContent = error;
    previewBox.appendChild(message);
  } else if (previewIsText) {
    const pre = document.createElement("pre");
    pre.textContent = preview;
    previewBox.appendChild(pre);
  } else {
    const message = document.createElement("p");
    message.textContent = "No text preview for this file. Restore keeps every older version.";
    previewBox.appendChild(message);
  }

  body.appendChild(previewBox);

  if (selected && !selected.current && status) {
    const dialog = restoreDialog(status.state, selected.id);

    if (dialog.kind === "blocked") {
      const blocked = document.createElement("p");
      blocked.className = "version-error";
      blocked.textContent = dialog.message;
      body.appendChild(blocked);
      return;
    }

    const restore = document.createElement("button");
    restore.type = "button";
    restore.className = "secondary-button";
    restore.textContent = `Restore ${selected.id}`;
    restore.addEventListener("click", () => {
      void restoreVersion(item, versions, selected.id);
    });
    body.appendChild(restore);
  }
}

// Live-file state for the open Version History panel. Restore sends its
// hash, so a panel opened before an external change cannot overwrite it.
let versionStatusView: { relativePath: string; status: VersionStatus } | null = null;

function versionStatusFor(item: FileSystemItem): VersionStatus | null {
  return versionStatusView?.relativePath === item.relative_path
    ? versionStatusView.status
    : null;
}

async function openVersionHistoryPanel(item: FileSystemItem, selectId = "") {
  const opened = openVersionHistory(items, history);

  if (opened.history !== history || opened.navigations !== 0) return;
  if (!canShowVersionHistory(item)) return;

  const token = beginVersionRequest(versionSession);
  beginVersionRequest(versionPreviewSession);
  document.querySelector("#version-history")?.classList.add("visible");
  showVersionMessage("Loading…", false);

  const request = versionListRequest(versionTargetFor(item));

  if ("error" in request) {
    const failed = failVersionHistory(items, history, selectedItem);
    if (failed.history !== history || failed.navigations !== 0) return;
    showVersionMessage(request.error, true);
    return;
  }

  try {
    const versions = await privateInvoke<FileVersion[]>("list_file_versions", {
      location: request.location,
      relativePath: request.relativePath,
    });

    if (!isCurrentVersionRequest(versionSession, token)) return;

    versionStatusView = null;
    const statusRequest = versionStatusRequest(versionTargetFor(item));

    if (!("error" in statusRequest)) {
      try {
        const status = await privateInvoke<VersionStatus>("file_version_status", {
          location: statusRequest.location,
          relativePath: statusRequest.relativePath,
        });
        if (!isCurrentVersionRequest(versionSession, token)) return;
        versionStatusView = { relativePath: item.relative_path, status };
      } catch (error) {
        console.error("[ARXSHIP] Version status failed:", error);
      }
    }

    const latest = versions[versions.length - 1];

    if (!latest) {
      renderVersionPanel(item, versions, "", "", false, "");
      return;
    }

    const selected = versions.some((version) => version.id === selectId)
      ? selectId
      : latest.id;
    await selectVersionPreview(item, versions, selected, token);
  } catch (error) {
    if (!isCurrentVersionRequest(versionSession, token)) return;
    const failed = failVersionHistory(items, history, selectedItem);
    if (failed.history !== history || failed.selected !== selectedItem) return;
    showVersionMessage(errorText(error), true);
  }
}

async function selectVersionPreview(
  item: FileSystemItem,
  versions: FileVersion[],
  versionId: string,
  listToken = versionSession.token,
) {
  if (!isCurrentVersionRequest(versionSession, listToken)) return;

  const previewToken = beginVersionRequest(versionPreviewSession);
  const request = versionReadRequest(versionTargetFor(item), versionId);

  if ("error" in request) {
    renderVersionPanel(item, versions, versionId, "", false, request.error);
    return;
  }

  try {
    const bytes = await privateInvoke<number[]>("read_file_version", {
      location: request.location,
      relativePath: request.relativePath,
      versionId: request.versionId,
    });

    if (!isCurrentVersionRequest(versionSession, listToken)) return;
    if (!isCurrentVersionRequest(versionPreviewSession, previewToken)) return;

    const preview = versionPreview(item.name, Uint8Array.from(bytes));
    renderVersionPanel(
      item,
      versions,
      versionId,
      preview.kind === "text" ? preview.text : "",
      preview.kind === "text",
      "",
    );
  } catch (error) {
    if (!isCurrentVersionRequest(versionSession, listToken)) return;
    if (!isCurrentVersionRequest(versionPreviewSession, previewToken)) return;
    const failed = failVersionHistory(items, history, selectedItem);
    if (failed.history !== history) return;
    renderVersionPanel(item, versions, versionId, "", false, errorText(error));
  }
}

async function restoreVersion(
  item: FileSystemItem,
  versions: FileVersion[],
  versionId: string,
) {
  const listToken = versionSession.token;
  const status = versionStatusFor(item);

  if (!status) {
    renderVersionPanel(item, versions, versionId, "", false, RESTORE_STALE_MESSAGE);
    return;
  }

  const dialog = restoreDialog(status.state, versionId);

  if (dialog.kind === "blocked") {
    renderVersionPanel(item, versions, versionId, "", false, dialog.message);
    return;
  }

  const confirmed = await buildDialog({
    title: dialog.title,
    message: dialog.message,
    confirmLabel: dialog.confirmLabel,
    showInput: false,
    safeDefault: true,
  });

  if (confirmed === null) return;
  if (!isCurrentVersionRequest(versionSession, listToken)) return;

  const request = versionRestoreRequest(
    versionTargetFor(item),
    versionId,
    status.current_sha256,
    dialog.captureCurrent,
  );

  if ("error" in request) {
    renderVersionPanel(item, versions, versionId, "", false, request.error);
    return;
  }

  try {
    const outcome = await invoke<RestoreOutcome>(request.command, {
      location: request.location,
      relativePath: request.relativePath,
      versionId: request.versionId,
      expectedCurrentSha256: request.expectedCurrentSha256,
      captureCurrent: request.captureCurrent,
    });

    if (!isCurrentVersionRequest(versionSession, listToken)) return;

    const planned = applyVersionRestore(history, navigationSession);
    const nextItems = await fetchDirectory(planned.refresh.entry);

    if (!isCurrentVersionRequest(versionSession, listToken)) return;

    if (canApplyListingRefresh(navigationSession, planned.refresh, history)) {
      applyDirectory(nextItems);
    }

    if (statusEl) {
      statusEl.textContent =
        outcome.status === "unchanged"
          ? "The file already has this content."
          : outcome.captured
            ? `Saved the current file as ${outcome.captured.id}. Restored ${versionId} as ${outcome.version.id}.`
            : `Restored ${versionId} as ${outcome.version.id}.`;
    }

    await openVersionHistoryPanel(item, outcome.version.id);
  } catch (error) {
    if (!isCurrentVersionRequest(versionSession, listToken)) return;
    const failed = failVersionHistory(items, history, selectedItem);
    if (failed.history !== history || failed.navigations !== 0) return;
    renderVersionPanel(item, versions, versionId, "", false, errorText(error));
  }
}

function closeForkSheet() {
  document.querySelector("#fork-panel")?.classList.remove("visible");
}

function forkBody(): HTMLElement | null {
  return document.querySelector("#fork-panel-body");
}

type CreatedFork = {
  fork_id: string;
  source_path: string;
  kind: string;
  source_version_id: string;
  entries: { relative_path: string; kind: string }[];
};

async function openForkSheet(item: FileSystemItem) {
  const opened = openForkPanel(items, history);

  if (opened.history !== history || opened.navigations !== 0) return;
  if (!canShowFork(item)) return;

  const token = beginForkRequest(forkSession);
  document.querySelector("#fork-panel")?.classList.add("visible");
  const body = forkBody();

  if (!body) return;

  body.replaceChildren();
  const loading = document.createElement("p");
  loading.className = "version-empty";
  loading.textContent = "Creating fork…";
  body.appendChild(loading);

  const request = createForkRequest(forkTargetFor(item), canReadPrivate(auth));

  if ("error" in request) {
    const failed = failFork(items, history, selectedItem);
    if (failed.history !== history || failed.navigations !== 0) return;
    loading.className = "version-error";
    loading.textContent = request.error;
    return;
  }

  try {
    const fork = await invoke<CreatedFork>(request.command, {
      location: request.location,
      relativePath: request.relativePath,
      versionId: request.versionId,
    });

    if (!isCurrentForkRequest(forkSession, token)) return;
    renderCreatedFork(item, fork, token);
  } catch (error) {
    if (!isCurrentForkRequest(forkSession, token)) return;
    const failed = failFork(items, history, selectedItem);
    if (failed.history !== history || failed.selected !== selectedItem) return;
    loading.className = "version-error";
    loading.textContent = errorText(error);
  }
}

function renderCreatedFork(item: FileSystemItem, fork: CreatedFork, token: number) {
  const body = forkBody();

  if (!body || !isCurrentForkRequest(forkSession, token)) return;

  body.replaceChildren();
  const heading = document.createElement("div");
  heading.className = "version-file";
  const title = document.createElement("h3");
  title.textContent = item.name;
  const scope = document.createElement("p");
  scope.textContent = forkScopeLabel(fork.kind);
  const source = document.createElement("p");
  const place = fork.source_path ? `ARXSHIP Drive / ${fork.source_path}` : "ARXSHIP Drive";
  source.textContent = fork.source_version_id ? `${place} · ${fork.source_version_id}` : place;
  const identifier = document.createElement("p");
  identifier.textContent = fork.fork_id;
  heading.append(title, scope, source, identifier);
  body.appendChild(heading);

  if (fork.kind === "folder") {
    const files = fork.entries.filter((entry) => entry.kind === "file");
    const note = document.createElement("p");
    note.className = "version-empty";
    note.style.whiteSpace = "pre-wrap";
    note.textContent = files.length === 0
      ? "This folder snapshot has no files."
      : files.map((entry) => entry.relative_path).join("\n");
    body.appendChild(note);
  } else {
    void previewForkFile(item, fork.fork_id, token, body);
  }

  const discard = document.createElement("button");
  discard.type = "button";
  discard.className = "secondary-button";
  discard.textContent = "Discard Fork";
  discard.addEventListener("click", () => {
    void discardFork(fork.fork_id, token);
  });
  body.appendChild(discard);
}

async function previewForkFile(
  item: FileSystemItem,
  forkId: string,
  token: number,
  body: HTMLElement,
) {
  const request = readForkRequest(forkId, "", canReadPrivate(auth));

  if ("error" in request) return;

  try {
    const read = await privateInvoke<{ bytes: number[] }>("read_fork_item", {
      forkId: request.forkId,
      relativePath: request.relativePath,
    });

    if (!isCurrentForkRequest(forkSession, token)) return;

    const preview = versionPreview(item.name, Uint8Array.from(read.bytes));
    const box = document.createElement("div");
    box.className = "version-preview";

    if (preview.kind === "text") {
      const pre = document.createElement("pre");
      pre.textContent = preview.text;
      box.appendChild(pre);
    } else {
      const message = document.createElement("p");
      message.textContent = "No text preview for this fork.";
      box.appendChild(message);
    }

    body.insertBefore(box, body.lastElementChild);
  } catch (error) {
    if (!isCurrentForkRequest(forkSession, token)) return;
    const message = document.createElement("p");
    message.className = "version-error";
    message.textContent = errorText(error);
    body.insertBefore(message, body.lastElementChild);
  }
}

async function discardFork(forkId: string, token: number) {
  const request = deleteForkRequest(forkId, canReadPrivate(auth));

  if ("error" in request) return;

  try {
    await invoke(request.command, {
      forkId: request.forkId,
    });

    if (!isCurrentForkRequest(forkSession, token)) return;

    const failed = failFork(items, history, selectedItem);
    if (failed.history !== history || failed.navigations !== 0) return;

    const body = forkBody();

    if (!body) return;

    body.replaceChildren();
    const message = document.createElement("p");
    message.className = "version-empty";
    message.textContent = "Fork discarded. Primary Drive was left unchanged.";
    body.appendChild(message);
  } catch (error) {
    if (!isCurrentForkRequest(forkSession, token)) return;
    const body = forkBody();

    if (!body) return;

    const message = document.createElement("p");
    message.className = "version-error";
    message.textContent = errorText(error);
    body.appendChild(message);
  }
}

function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";

  const units = ["B", "KB", "MB", "GB", "TB"];
  const index = Math.floor(Math.log(bytes) / Math.log(1024));

  return `${(bytes / Math.pow(1024, index)).toFixed(index === 0 ? 0 : 1)} ${units[index]}`;
}

const DIALOG_ALTERNATIVE = "\u0000alternative";

function buildDialog(options: {
  title: string;
  message?: string;
  inputValue?: string;
  placeholder?: string;
  confirmLabel: string;
  /** Label of the button that dismisses ("Cancel" when not given). */
  cancelLabel?: string;
  showInput: boolean;
  /** Focus Cancel and do not confirm on Enter. */
  safeDefault?: boolean;
  /** A third button; choosing it resolves to DIALOG_ALTERNATIVE. */
  alternativeLabel?: string;
  /** No confirm button (only Cancel and the alternative). */
  hideConfirm?: boolean;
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

    if (options.message) {
      const message = document.createElement("p");
      message.className = "modal-message";
      message.textContent = options.message;
      modal.appendChild(message);
    }

    let input: HTMLInputElement | null = null;

    if (options.showInput) {
      input = document.createElement("input");
      input.className = "modal-input";
      input.type = "text";
      // Names and paths are typed exactly: no macOS autocorrect or capitals.
      input.setAttribute("autocapitalize", "off");
      input.setAttribute("autocorrect", "off");
      input.spellcheck = false;
      input.value = options.inputValue ?? "";
      input.placeholder = options.placeholder ?? "";
      modal.appendChild(input);
    }

    const actions = document.createElement("div");
    actions.className = "modal-actions";

    const cancelButton = document.createElement("button");
    cancelButton.className = "secondary-button";
    cancelButton.textContent = options.cancelLabel ?? "Cancel";

    const confirmButton = document.createElement("button");
    confirmButton.className = "primary-button";
    confirmButton.textContent = options.confirmLabel;

    actions.appendChild(cancelButton);
    if (options.alternativeLabel) {
      const alternativeButton = document.createElement("button");
      alternativeButton.className = "secondary-button";
      alternativeButton.textContent = options.alternativeLabel;
      alternativeButton.addEventListener("click", () => close(DIALOG_ALTERNATIVE));
      actions.appendChild(alternativeButton);
    }
    if (!options.hideConfirm) actions.appendChild(confirmButton);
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
      } else if (event.key === "Enter" && !options.safeDefault && !options.hideConfirm) {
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
    } else if (options.safeDefault || options.hideConfirm) {
      cancelButton.focus();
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

/**
 * F4-M2: before a request goes to Claude, show what Anthropic receives and
 * what it may cost; the person can send it, use Ollama for this request
 * instead, or cancel (null). Other providers pass straight through.
 */
async function providerForRequest(task: ClaudeTask, prompt: string): Promise<ProviderId | null> {
  if (selectedProvider !== "claude") return selectedProvider;
  let preview;
  try {
    const budget = await invoke<AiBudget>("ai_budget_status");
    preview = claudePreview(task, {
      prompt,
      model: budget.model,
      perRequest: budget.per_request_usd,
      remaining: budget.monthly_usd - budget.spent_usd,
    });
  } catch (error) {
    preview = { title: "Claude is not available", lines: [], blocked: `Claude's limits could not be read: ${errorText(error)}` };
  }
  const choice = await buildDialog({
    title: preview.title,
    message: [...(preview.blocked ? [preview.blocked] : []), ...preview.lines].join("\n"),
    confirmLabel: "Send to Claude",
    hideConfirm: preview.blocked !== null,
    alternativeLabel: "Use Ollama Instead",
    showInput: false,
    safeDefault: true,
  });
  if (choice === null) return null;
  return choice === DIALOG_ALTERNATIVE ? "ollama" : "claude";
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
      location: resultLocation(item),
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
      location: resultLocation(item),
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
  location: LocationId,
  sourceRelativePath: string,
  destinationRelativePath: string,
) {
  try {
    await invoke<string>("move_item", {
      location,
      sourceRelativePath,
      destinationRelativePath,
    });

    selectedItem = null;

    const refreshed = await reloadCurrent();

    if (refreshed && statusEl) {
      statusEl.textContent =
        `Moved to "${destinationRelativePath || locationLabel(location)}".`;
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
    resultLocation(item),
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

async function extractPdf(item: FileSystemItem) {
  const location = resultLocation(item);
  const request = extractionRequest(location, item.relative_path);

  openInspectorPanel();

  if ("error" in request) {
    if (statusEl) {
      statusEl.textContent = `Extraction failed: ${request.error}`;
    }
    return;
  }

  // V0.6.2 M0: a result (or error) that arrives after a sign-out, expiry,
  // or switch never settles, so it cannot repopulate the cleared state.
  const epoch = auth.epoch;

  try {
    // One Rust call reads, extracts, and stores the sidecar (V0.6.1). The
    // text is shown here but never sent back to be saved.
    const extraction = await whileSignedIn(
      invoke<{
        saved_path: string;
        text: string;
        truncated: boolean;
        failed_units: number;
      }>("extract_document_text", {
        location: request.location,
        relativePath: request.relativePath,
      }),
      epoch,
    );
    const text = extraction.text;
    const savedPath = extraction.saved_path;

    const preview = extractionPreview(item.name, text, savedPath);

    extractionViews.set(extractionKey(location, item.relative_path), {
      ...preview,
      text,
      error: null,
    });

    renderInspector(item);

    if (statusEl) {
      statusEl.textContent = extractionStatus(item.name, extraction.truncated, extraction.failed_units);
    }
  } catch (error) {
    const code =
      error && typeof error === "object" && "code" in error ? String((error as { code?: unknown }).code) : "";
    const message = extractionErrorText(code, errorText(error));

    extractionViews.set(extractionKey(location, item.relative_path), {
      sourceName: item.name,
      status: "Failed",
      preview: "",
      truncated: false,
      savedPath: "",
      text: "",
      error: message,
    });

    renderInspector(item);

    if (statusEl) {
      // An empty document is not a failure; say what was found.
      statusEl.textContent = code === "no_text" ? message : `Extraction failed: ${message}`;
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

    const actions: Record<TrashMenuAction, () => void> = {
      Restore: () => void restoreSelectedTrashItem(),
      "Restore As…": () => void restoreSelectedTrashItemAs(),
      "Delete Permanently…": () => void deleteSelectedTrashItem(),
      "Get Info": () => renderTrashInspector(trashItem),
    };
    for (const action of trashMenuActions(trashItem)) {
      addMenuItem(menu, action, actions[action]);
    }

    placeContextMenu(menu as HTMLElement, x, y);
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
      () => {
        void showItemInfo(item);
      },
      "Space",
    );

    if (isExtractable(item.name)) {
      addMenuItem(menu, "Extract Text", () => {
        void extractPdf(item);
      });
    }

    if (canShowVersionHistory(item)) {
      addMenuItem(menu, "Version History", () => {
        void openVersionHistoryPanel(item);
      });
    }

    addMenuItem(menu, "Ask ARXSHIP", openAiPanel);
  }

  if (!isVaultAliasEntry(resultLocation(item), item.relative_path)) {
    addMenuItem(menu, "Open With…", () => {
      void openWithPanel(item);
    });
  }

  if (item.kind === "file") {
    addMenuItem(menu, "Share…", () => {
      void shareItem(item);
    });
  }

  if (resultLocation(item) === "drive") {
    addMenuItem(menu, "Add to Launch Set…", () => void openLaunchSetsPanel([item.relative_path]));
    addMenuItem(menu, "Show Chain…", () => void openChainPanel(item));
  }

  if (item.kind === "file" && resultLocation(item) === "drive" && fillableExtension(item.name)) {
    addMenuItem(menu, "Fill with AI…", () => openTemplatePanel(item));
  }

  if (canShowFork(item)) {
    addMenuItem(menu, "Create Fork", () => {
      void openForkSheet(item);
    });
  }

  if (resultLocation(item) === "drive") {
    addMenuItem(menu, "Tags…", () => {
      void showItemInfo(item);
      openTagPickerFor = item.relative_path;
    });
  }

  // The ARXSHIP Vault alias is a shortcut, not a folder of its own.
  if (!isVaultAliasEntry(resultLocation(item), item.relative_path)) {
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
  }

  addMenuSeparator(menu);

  addMenuItem(
    menu,
    "Get Info",
    () => {
      void showItemInfo(item);
    },
    "⌘I",
  );

  placeContextMenu(menu as HTMLElement, x, y);
}

/** Show the menu, measure it, and keep it inside the window. */
function placeContextMenu(menu: HTMLElement, x: number, y: number): void {
  menu.style.maxHeight = "";
  menu.style.overflowY = "";
  menu.style.left = "0px";
  menu.style.top = "0px";
  menu.classList.add("visible");
  const box = menu.getBoundingClientRect();
  const at = menuPosition({ x, y }, { width: box.width, height: box.height }, { width: window.innerWidth, height: window.innerHeight });
  menu.style.left = `${at.left}px`;
  menu.style.top = `${at.top}px`;
  if (at.maxHeight !== null) {
    menu.style.maxHeight = `${at.maxHeight}px`;
    menu.style.overflowY = "auto";
  }
}

function hideContextMenu() {
  document
    .querySelector("#context-menu")
    ?.classList.remove("visible");
}

const askCoordinator = createAskCoordinator();

/**
 * Under the answer: how many PDF/DOCX files in the question's scope Ask
 * could not read, with Extract now (the existing sandboxed extractor, one
 * file at a time) and then Ask again. Counts only: no file names in it.
 */
async function showExtractNotice(card: HTMLElement, context: AskContext, prompt: string, epoch: number): Promise<void> {
  let pending: UnextractedDocument[];
  try {
    pending = await privateInvoke<UnextractedDocument[]>("unextracted_documents", {
      location: context.location,
      relativePath: context.relativePath,
      scope: context.scope,
    });
  } catch {
    return;
  }
  const text = extractNoticeText(pending.length);
  if (!text || auth.epoch !== epoch || !card.isConnected) return;
  document.querySelector("#ai-extract-notice")?.remove();

  const notice = document.createElement("div");
  notice.id = "ai-extract-notice";
  notice.className = "ai-extract-notice";
  const line = document.createElement("p");
  line.textContent = text;
  const extract = document.createElement("button");
  extract.type = "button";
  extract.className = "secondary-button";
  extract.textContent = "Extract now";
  extract.addEventListener("click", async () => {
    extract.disabled = true;
    let done = 0;
    let failed = 0;
    for (const [index, document_] of pending.entries()) {
      if (auth.epoch !== epoch || !notice.isConnected) return;
      line.textContent = extractProgressText(index + 1, pending.length);
      try {
        await whileSignedIn(
          invoke("extract_document_text", { location: document_.location, relativePath: document_.relative_path }),
          epoch,
        );
        done += 1;
      } catch {
        failed += 1;
      }
    }
    line.textContent = extractDoneText(done, failed);
    extract.remove();
    if (done > 0) {
      const again = document.createElement("button");
      again.type = "button";
      again.className = "secondary-button";
      again.textContent = "Ask again";
      again.addEventListener("click", () => void askArxship(prompt));
      notice.appendChild(again);
    }
  });
  notice.append(line, extract);
  card.after(notice);
}

/** The answer card while a question streams (M2): text only, never HTML. */
function renderAskStream(card: HTMLElement, state: AskStreamState, provider: ProviderId, onStop: () => void): void {
  const element = (tag: string, className: string, text = "") => {
    const node = document.createElement(tag);
    node.className = className;
    node.textContent = text;
    return node;
  };
  const parts: Node[] = [element("div", "ai-result-label", "ARXSHIP")];

  if (state.answer !== null) {
    parts.push(element("p", "ai-answer", state.answer));
  } else {
    const steps = element("ol", "ai-phases");
    for (const step of phaseSteps(state)) {
      const item = element("li", "ai-phase", step.label);
      item.dataset.phase = step.phase;
      item.dataset.state = step.state;
      steps.appendChild(item);
    }
    parts.push(steps);
  }

  const problem = askStreamProblem(state);
  if (problem) parts.push(element("p", "ai-stream-problem", problem));

  if (state.answer !== null && state.done) {
    parts.push(element("div", "ai-answered-by", `Answered by ${providerName(provider, providerStatuses)}`));
    // V0.6.2 M1: say which documents the answer could not use yet.
    const notice = indexingNotice(state.indexing);
    if (notice) parts.push(element("p", "ai-indexing-note", notice));
  }

  if (state.sources.length > 0) {
    const sources = element("div", "ai-sources");
    sources.appendChild(element("div", "ai-result-label", "Sources"));
    for (const source of state.sources.slice(0, 8)) {
      // Logical names only: a Drive path, or "Documents / …" for other places.
      sources.appendChild(element("p", "", sourcePlace(source)));
    }
    parts.push(sources);
  }

  if (!askStreamOver(state)) {
    const stop = element("button", "ai-stop", "Stop") as HTMLButtonElement;
    stop.id = "ai-stop";
    stop.type = "button";
    stop.addEventListener("click", onStop);
    parts.push(stop);
  }

  card.replaceChildren(...parts);
  // The answer may arrive below a long question: show where it starts.
  if (state.answer !== null) card.querySelector(".ai-answer")?.scrollIntoView({ block: "nearest" });
}

function showAskMessage(loading: HTMLElement, message: string): void {
  loading.innerHTML = `
    <div class="ai-result-label">ARXSHIP</div>
    <p>${escapeHtml(message)}</p>
  `;
}

// Merge conflicts seen in this session, by workspace id. Primary was not
// changed by any of them. Cleared by a later merge or a discard.
const workspaceConflicts = new Map<string, string[]>();

function rerenderSelectedInspector(): void {
  if (!selectedItem) return;
  if (selectedItem.kind === "folder") renderFolderInspector(selectedItem, null);
  else renderInspector(selectedItem);
}

function appendWorkspaceActivity(inspector: Element, scope: ActivityScope | null): void {
  if (!canReadPrivate(auth) || currentLocation !== "drive") return;

  const token = inspectorToken;

  void privateInvoke<{
    workspace_id: string;
    workspace_status: string;
    review_state: string;
    merge_state: string;
    entries: Array<TimelineEntry>;
  }>("drive_workspace_activity", {
    driveScope: "drive",
  })
    .then(async (activity) => {
      if (token !== inspectorToken || !inspector.isConnected) return;

      // Read-only preflight: the same check Merge runs, without writing.
      let preflight: MergePreflight | null = null;
      if (activity.entries.length > 0 && /^ws_[0-9a-f]{16}$/.test(activity.workspace_id)) {
        try {
          preflight = await privateInvoke<MergePreflight>("workspace_merge_preflight", {
            workspaceId: activity.workspace_id,
          });
        } catch {
          preflight = null;
        }
      }
      if (token !== inspectorToken || !inspector.isConnected) return;

      const markup = workspaceActivityMarkup(
        workspaceActivityView(
          activity.entries.map((entry) => ({
            actionType: entry.action_type,
            relativePath: entry.relative_path,
            newName: entry.new_name,
            destination: entry.destination,
            phase: entry.phase,
            status: entry.status,
          })),
          activity.review_state,
          activity.merge_state,
          scope,
          workspaceConflicts.get(activity.workspace_id) ?? [],
        ),
      );

      if (!markup) return;

      const state = workspaceStatus({
        workspaceStatus: activity.workspace_status,
        reviewState: activity.review_state,
        mergeState: activity.merge_state,
        pendingProposal: activity.entries.some((entry) => entry.phase === "pending"),
        preflightStatus: preflight?.status,
        knownConflict: (workspaceConflicts.get(activity.workspace_id) ?? []).length > 0 && !preflight,
      });
      const review = `
        <section class="workspace-review">
          <h4>Workspace Review</h4>
          ${statusBadgeMarkup(state.status, state.explanation)}
          ${preflight && activity.review_state === "pending" ? `<h5>Changes in the workspace</h5>${changeSummaryMarkup(changeSummary(preflight.changes))}` : ""}
          ${preflight && activity.review_state === "pending" ? preflightMarkup(preflight) : ""}
          ${timelineMarkup(workspaceTimeline(activity.entries, {
            workspaceStatus: activity.workspace_status,
            reviewState: activity.review_state,
            mergeState: activity.merge_state,
          }))}
        </section>
      `;

      // One workspace block per inspector: concurrent renders replace it
      // instead of stacking copies with duplicate buttons.
      const block = document.createElement("div");
      block.className = "workspace-block";
      block.innerHTML = review + markup;
      inspector.querySelectorAll(".workspace-block").forEach((old) => old.remove());

      const pending = inspector.querySelector(".ai-action");

      if (pending) pending.before(block);
      else inspector.append(block);

      bindDiffButtons(block, activity.workspace_id);

      const merge = block.querySelector("#inspector-workspace-merge");

      if (merge instanceof HTMLButtonElement && activity.review_state === "pending") {
        if (preflight?.status === "conflicts") {
          // Merge stays blocked while Primary has moved past the agent's base.
          merge.disabled = true;
          merge.title = "Merge is blocked by a conflict";
        }
        merge.addEventListener("click", () => {
          void mergeAgentWorkspace(activity.workspace_id);
        });
      }

      const discard = block.querySelector("#inspector-workspace-discard");

      if (discard instanceof HTMLButtonElement && activity.review_state === "pending") {
        discard.addEventListener("click", () => {
          void discardAgentWorkspace(activity.workspace_id);
        });
      }
    })
    .catch(() => undefined);

  void privateInvoke<{
    present: boolean;
    enabled: boolean;
    capabilities: string[];
    last_status: string;
    trigger: string;
    last_event_id: string;
    last_root_event_id: string;
    last_chain_depth: number;
  }>("drive_automation_state", {
    driveScope: "drive",
  })
    .then((state) => {
      if (token !== inspectorToken || !inspector.isConnected) return;

      const markup = automationStateMarkup({
        present: state.present,
        enabled: state.enabled,
        capabilities: state.capabilities,
        lastStatus: state.last_status,
        trigger: state.trigger,
        lastEventId: state.last_event_id,
        chainDepth: state.last_chain_depth,
      });

      if (!markup) return;

      const pending = inspector.querySelector(".ai-action");

      if (pending) pending.insertAdjacentHTML("beforebegin", markup);
      else inspector.insertAdjacentHTML("beforeend", markup);
    })
    .catch(() => undefined);
}

function appendPendingAction(inspector: Element, relativePath: string): void {
  if (!pendingAgentAction || pendingAgentAction.anchorPath !== relativePath) return;

  inspector.insertAdjacentHTML("beforeend", pendingAgentAction.markup);
  bindPendingActionButtons();
}

function bindPendingActionButtons(): void {
  document.querySelector("#inspector-action-accept")?.addEventListener("click", () => {
    void settlePendingAction("accept");
  });
  document.querySelector("#inspector-action-reject")?.addEventListener("click", () => {
    void settlePendingAction("reject");
  });
}

/** "Show diff" buttons in the change summary: a bounded, read-only diff from Rust. */
function bindDiffButtons(inspector: Element, workspaceId: string): void {
  inspector.querySelectorAll<HTMLButtonElement>(".review-diff-toggle").forEach((button) => {
    button.addEventListener("click", () => {
      const slot = button.parentElement?.querySelector(".review-diff-slot");
      if (!(slot instanceof HTMLElement)) return;
      if (slot.innerHTML) {
        slot.innerHTML = "";
        button.textContent = "Show diff";
        return;
      }
      const path = button.dataset.diffPath ?? "";
      button.disabled = true;
      void privateInvoke<ChangeDiff>("workspace_change_diff", {
        workspaceId,
        relativePath: path,
      })
        .then((diff) => {
          slot.innerHTML = diffMarkup(diff);
          button.textContent = "Hide diff";
        })
        .catch((error) => {
          slot.textContent = `No diff: ${errorText(error)}`;
        })
        .finally(() => {
          button.disabled = false;
        });
    });
  });
}

async function mergeAgentWorkspace(workspaceId: string): Promise<void> {
  if (!canReadPrivate(auth) || !/^ws_[0-9a-f]{16}$/.test(workspaceId)) {
    if (statusEl) statusEl.textContent = "Sign in to merge the agent workspace.";
    return;
  }

  // Preflight first: the same check Merge runs. A conflict never reaches
  // Merge from here, and Merge re-checks everything in Rust regardless.
  let preflight: MergePreflight;
  try {
    preflight = await privateInvoke<MergePreflight>("workspace_merge_preflight", {
      workspaceId,
    });
  } catch (error) {
    if (statusEl) statusEl.textContent = errorText(error);
    return;
  }

  if (preflight.status === "conflicts") {
    workspaceConflicts.set(workspaceId, mergeConflictPaths(preflight.conflicts));
    rerenderSelectedInspector();
    if (statusEl) statusEl.textContent = "Conflict: Merge is blocked. ARXSHIP Drive was not changed.";
    return;
  }

  if (preflight.status !== "ready") {
    if (statusEl) {
      statusEl.textContent =
        preflight.status === "no_changes"
          ? "Nothing to merge: ARXSHIP Drive already has these changes."
          : "This workspace cannot be merged right now.";
    }
    return;
  }

  const confirmed = await buildDialog({
    title: "Merge agent workspace changes into ARXSHIP Drive?",
    message: mergeConfirmation(preflight),
    confirmLabel: "Merge",
    showInput: false,
    safeDefault: true,
  });

  if (confirmed === null) return;

  try {
    const result = await invoke<{ status: string; conflicts?: MergeConflictRef[] }>(
      "merge_workspace",
      {
        workspaceId,
      },
    );

    const outcome = mergeOutcome(result.status);

    if (outcome === "merged") {
      workspaceConflicts.delete(workspaceId);
      await reloadCurrent();
      if (statusEl) statusEl.textContent = "Merged into Primary.";
      return;
    }

    if (outcome === "conflict") {
      workspaceConflicts.set(workspaceId, mergeConflictPaths(result.conflicts ?? []));
      rerenderSelectedInspector();
    }

    if (statusEl) {
      statusEl.textContent =
        outcome === "conflict"
          ? "Merge conflict. Primary was not changed."
          : "Merge did not complete.";
    }
  } catch (error) {
    if (statusEl) statusEl.textContent = errorText(error);
  }
}

// Discard is the existing workspace reject: it drops the Agent Workspace
// working changes and never touches Primary.
async function discardAgentWorkspace(workspaceId: string): Promise<void> {
  if (!canReadPrivate(auth) || !/^ws_[0-9a-f]{16}$/.test(workspaceId)) {
    if (statusEl) statusEl.textContent = "Sign in to discard the agent workspace.";
    return;
  }

  const confirmed = await buildDialog({
    title: "Discard the agent workspace changes? ARXSHIP Drive stays as it is.",
    message:
      "The workspace returns to its original snapshot. Nothing in ARXSHIP Drive is changed or deleted, and the action history stays in the activity log.",
    confirmLabel: "Discard",
    showInput: false,
    safeDefault: true,
  });

  if (confirmed === null) return;

  try {
    const result = await invoke<{ status: string }>("reject_workspace", {
      workspaceId,
    });

    if (result.status !== "rejected") {
      if (statusEl) statusEl.textContent = "Discard did not complete.";
      return;
    }

    workspaceConflicts.delete(workspaceId);
    rerenderSelectedInspector();
    if (statusEl) {
      statusEl.textContent =
        "Workspace changes discarded.";
    }
  } catch (error) {
    if (statusEl) statusEl.textContent = errorText(error);
  }
}

async function settlePendingAction(decision: "accept" | "reject"): Promise<void> {
  const pending = pendingAgentAction;

  if (!pending) return;

  const request =
    decision === "accept"
      ? acceptActionCommand(canReadPrivate(auth), pending.actionId)
      : rejectActionCommand(canReadPrivate(auth), pending.actionId);

  if ("error" in request || !request.actionId) {
    if (statusEl) statusEl.textContent = "error" in request ? request.error : "Action id is invalid";
    return;
  }

  try {
    await invoke(request.command, {
      actionId: request.actionId,
    });
    pendingAgentAction = null;
    if (statusEl) {
      statusEl.textContent =
        decision === "accept"
          ? "Accepted in the agent workspace."
          : "Rejected. No files were changed.";
    }
    if (selectedItem) void showItemInfo(selectedItem);
  } catch (error) {
    // Only an interrupted Accept can be retried; Rust has already closed a
    // conflict, denial, or failure, so the card must not offer Accept again.
    const code =
      error && typeof error === "object" && "code" in error ? String((error as { code?: unknown }).code) : "";
    if (code !== "interrupted") pendingAgentAction = null;
    if (statusEl) {
      statusEl.textContent =
        code === "conflict"
          ? `Conflict — not applied, nothing was overwritten. ${errorText(error)}`
          : errorText(error);
    }
  }
}

const ACTION_DRAFT_TIMEOUT_MS = 30_000;

async function submitClassifiedAction(
  loading: HTMLElement,
  classified: ClassifiedAction,
  sources: RagSource[],
  resources: WorkspaceResourceRef[],
  draftProvider: ProviderId,
): Promise<void> {
  const actionEpoch = auth.epoch;

  if (!canReadPrivate(auth)) {
    showAskMessage(loading, "Sign in to propose an action.");
    return;
  }

  if (currentLocation !== "drive") {
    showAskMessage(loading, "Agent actions stay on ARXSHIP Drive.");
    return;
  }

  const parentPath = classified.relativePath.split("/").slice(0, -1).join("/");
  showAskMessage(loading, "Preparing the Agent Workspace…");
  const bound = await invoke<{ agent_id: string; workspace_id: string }>(
    "ensure_drive_workspace",
    {
      driveScope: "drive",
      relativePath: classified.actionType.startsWith("create")
        ? parentPath
        : classified.relativePath,
    },
  );

  for (const grant of requiredGrants(classified)) {
    await invoke("grant_workspace_permission", {
      workspaceId: bound.workspace_id,
      scope: grant.scope,
      operation: grant.operation,
      location: "drive",
      relativePath: grant.relativePath,
    });
  }

  let expectedVersion = "";
  let baseSha = "";

  if (!classified.actionType.startsWith("create")) {
    const item = await privateInvoke<{ source_version_id: string; bytes?: number[] }>("read_workspace_item", {
      workspaceId: bound.workspace_id,
      relativePath: classified.relativePath,
    });
    expectedVersion = item.source_version_id;
    // A fingerprint of the base, so Review can tell if Primary moved since
    // the proposal even for files without version history. Display only.
    if (Array.isArray(item.bytes)) {
      const digest = await crypto.subtle.digest("SHA-256", new Uint8Array(item.bytes));
      baseSha = [...new Uint8Array(digest)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
    }
  }

  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  const operationId = `op_${[...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("")}`;
  let modelOutput: string | null = null;
  // The model draft is optional: it is validated against the typed request
  // and replaced by that request on any mismatch. Waiting is bounded so a
  // slow local model cannot hold the proposal; nothing is submitted until
  // the draft settles.
  const draftStarted = Date.now();
  const draftName = providerName(draftProvider, providerStatuses);
  let draftNote = "";
  const draftMessage = () =>
    `Drafting the proposal with ${draftName}… ${Math.round((Date.now() - draftStarted) / 1000)}s`;
  showAskMessage(loading, draftMessage());
  const draftTicker = window.setInterval(() => showAskMessage(loading, draftMessage()), 1000);

  try {
    // Rust calls the API with its own session (phase 6); the window stops
    // waiting after the draft timeout (Rust also gives up shortly after).
    const draftRequest = askRequest("ask_action_draft", canReadPrivate(auth), {
      prompt: loading.dataset.prompt ?? "",
      action_type: classified.actionType,
      resource_id: classified.relativePath,
      expected_version: expectedVersion,
      provider: draftProvider,
      sources: sources.slice(0, 8).map((source) => source.text),
    });
    if ("error" in draftRequest) throw new Error(draftRequest.error);
    const draft = await withTimeout(
      invoke<ApiReply>(draftRequest.command, { payload: draftRequest.payload }),
      ACTION_DRAFT_TIMEOUT_MS,
    );

    if (draft && draft.status >= 200 && draft.status < 300) {
      const body = (draft.body ?? {}) as { model_output?: unknown };
      modelOutput = typeof body.model_output === "string" ? body.model_output : null;
    }
  } catch {
    modelOutput = null;
  } finally {
    // The draft never decides the action, so the proposal still comes from
    // the request itself. Say so instead of implying the model wrote it.
    if (modelOutput === null) {
      draftNote = `${draftName} did not draft this. ARXSHIP built it from your request.`;
    }
    window.clearInterval(draftTicker);
  }

  // Signed out or switched account while drafting: propose nothing.
  if (auth.epoch !== actionEpoch) return;

  const context = {
    scope: classified.actionType.startsWith("create") ? ("folder" as const) : ("file" as const),
    relativePath: classified.relativePath,
    name: classified.resourceName,
  };
  const prompt = loading.dataset.prompt ?? "";
  const decided = resolveAskAction(
    prompt,
    classified.actionType.startsWith("create")
      ? {
          scope: parentPath ? "folder" : "drive",
          relativePath: parentPath,
          name: parentPath.split("/").pop() ?? "",
        }
      : context,
    {
      workspaceId: bound.workspace_id,
      agentId: bound.agent_id,
      expectedVersion,
      operationId,
    },
    modelOutput,
    resources,
  );

  if (decided.kind !== "proposal") {
    showAskMessage(
      loading,
      decided.kind === "error"
        ? decided.error
        : decided.kind === "message"
          ? decided.message
          : "That request stays a question.",
    );
    return;
  }

  const command = submitActionCommand(canReadPrivate(auth), decided.submitJson);

  if ("error" in command || !command.proposalJson) {
    showAskMessage(loading, "error" in command ? command.error : "Action could not be submitted.");
    return;
  }

  showAskMessage(loading, "Submitting the proposal for review…");
  const submitted = await invoke<{ action_id: string; status: string; capability?: string }>(command.command, {
    proposalJson: command.proposalJson,
  });

  // Phase 6.3: signed out or switched account while submitting: the card
  // (prompt, path, action) belongs to the old session; paint nothing.
  if (auth.epoch !== actionEpoch) return;

  if (submitted.status !== "proposed") {
    showAskMessage(loading, "The action was not left pending for review.");
    return;
  }

  let primarySince: "unchanged" | "changed" | "unknown" | undefined;
  if (!classified.actionType.startsWith("create")) {
    try {
      const status = await privateInvoke<{ state: string; latest_id: string; current_sha256: string }>("file_version_status", {
        location: "drive",
        relativePath: classified.relativePath,
      });
      primarySince = primarySinceProposal(expectedVersion, baseSha, status);
    } catch {
      primarySince = "unknown";
    }
  }
  const view = {
    ...inspectorView(decided.proposal, submitted.action_id, prompt),
    permission: submitted.capability ?? "",
    primarySince,
  };
  const anchorPath = classified.actionType.startsWith("create") ? parentPath : classified.relativePath;
  if (auth.epoch !== actionEpoch) return;
  pendingAgentAction = {
    anchorPath,
    actionId: submitted.action_id,
    markup: inspectorActionMarkup(view),
  };
  showAskActionCard(loading, view, draftNote);
  openInspectorPanel();

  if (selectedItem && selectedItem.relative_path === anchorPath) {
    if (selectedItem.kind === "folder") renderFolderInspector(selectedItem, null);
    else renderInspector(selectedItem);
    return;
  }

  const inspector = document.querySelector("#inspector-content");

  if (!inspector) return;

  inspector.innerHTML = pendingAgentAction.markup;
  bindPendingActionButtons();
  appendWorkspaceActivity(inspector, {
    relativePath: anchorPath,
    kind: classified.actionType.startsWith("create") ? "folder" : "file",
  });
}

/** The proposal as a review card in Ask. Accept/Reject are the existing commands. */
function showAskActionCard(loading: HTMLElement, view: ReturnType<typeof inspectorView>, note: string) {
  loading.classList.add("ai-result-plain");
  loading.innerHTML = askActionCardMarkup(view, note);
  const card = loading.querySelector<HTMLElement>(".ask-action-card");
  if (!card) return;

  card.querySelectorAll<HTMLButtonElement>("button[data-ask-command]").forEach((button) => {
    button.addEventListener("click", () => {
      const decision = button.dataset.askCommand === "accept_agent_action" ? "accept" : "reject";
      if (pendingAgentAction?.actionId !== view.actionId) {
        settleAskCard(card, "This proposal was already reviewed.");
        return;
      }
      card.querySelectorAll<HTMLButtonElement>("button").forEach((each) => (each.disabled = true));
      void settlePendingAction(decision).then(() => {
        if (pendingAgentAction?.actionId === view.actionId) {
          card.querySelectorAll<HTMLButtonElement>("button").forEach((each) => (each.disabled = false));
          return;
        }
        settleAskCard(card, statusEl?.textContent ?? "");
      });
    });
  });
}

function settleAskCard(card: HTMLElement, message: string) {
  card.querySelector(".ask-action-buttons")?.remove();
  const result = document.createElement("p");
  result.className = "ask-action-result";
  result.textContent = message;
  card.appendChild(result);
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

  const context = resolveAskContext({
    scope: currentAskScope(),
    currentLocation,
    currentPath,
    selected: selectedAskItem(),
  });

  if ("error" in context) {
    if (statusEl) statusEl.textContent = context.error;
    return;
  }

  const askedProvider = await providerForRequest("ask", prompt);
  if (!askedProvider) return;

  if (input) input.disabled = true;
  if (sendButton) sendButton.disabled = true;

  // One question in flight: this one replaces (and stops) any earlier one.
  const { id, previous } = askCoordinator.start();
  if (previous !== null) void tauriInvoke("ask_cancel", { id: previous }).catch(() => {});

  document.querySelector("#ai-result")?.remove();
  document.querySelector("#ai-extract-notice")?.remove();
  document.querySelector("#ai-question")?.remove();

  const question = document.createElement("div");
  question.id = "ai-question";
  question.className = "ai-question";
  question.textContent = prompt.trim();
  body?.appendChild(question);
  document.querySelector("#ai-panel")?.classList.add("has-thread");

  const loading = document.createElement("div");

  loading.id = "ai-result";
  loading.className = "ai-result";
  loading.dataset.prompt = prompt.trim();

  loading.innerHTML = `
    <div class="ai-result-label">ARXSHIP</div>
    <p>Thinking...</p>
  `;

  body?.appendChild(loading);
  updateAiContext();

  try {
    // A question needs readable sources. A file action does not: its text
    // only feeds the optional model draft. So a source failure (such as a
    // PDF that is not extracted yet) is raised only for a question.
    let collected: RagSource[] = [];
    let collectError: unknown = null;

    // Signed out: nothing is read, not even the sources of a question.
    if (!canReadPrivate(auth)) {
      showAskMessage(loading, ASK_SIGN_IN);
      return;
    }
    const askEpoch = auth.epoch;

    try {
      collected = await privateInvoke<RagSource[]>("collect_rag_sources", {
        location: context.location,
        relativePath: context.relativePath,
        scope: context.scope,
      });
    } catch (error) {
      collectError = error;
    }

    let resources: WorkspaceResourceRef[] = [];

    if (canReadPrivate(auth) && currentLocation === "drive") {
      try {
        const workspace = await privateInvoke<{
          resources?: Array<{ path?: unknown; kind?: unknown }>;
        }>("drive_workspace_context", {
          driveScope: "drive",
        });
        resources = (workspace.resources ?? []).flatMap((resource) => {
          if (resource.kind !== "file" && resource.kind !== "folder") return [];
          if (typeof resource.path !== "string" || !resource.path) return [];
          return [{ path: resource.path, kind: resource.kind }];
        });
      } catch {
        resources = [];
      }
    }

    const classified = classifyAsk(
      prompt,
      {
        scope: context.scope,
        relativePath: context.relativePath,
        name: context.relativePath.split("/").pop() ?? "",
      },
      resources,
    );

    if (classified.kind === "message") {
      showAskMessage(loading, classified.message);
      return;
    }

    if (classified.kind === "action") {
      await submitClassifiedAction(loading, classified, collected, resources, askedProvider);
      return;
    }

    if (collectError) throw collectError;

    const payload = askPayload(context, prompt, collected, askedProvider);

    if ("error" in payload) {
      throw new Error(payload.error);
    }

    // Rust sends the question with its own session (phase 6), and hands
    // back one checked event at a time (streaming M2).
    const request = askRequest("ask_chat_stream", canReadPrivate(auth), payload);

    // Ask reads PDF and DOCX only once extracted: say how many are not.
    if (!("error" in request)) void showExtractNotice(loading, context, prompt, askEpoch);

    if ("error" in request) {
      showAskMessage(loading, request.error);
      return;
    }

    let state = initialAskStream();
    const repaint = () => renderAskStream(loading, state, askedProvider, () => {
      if (!askCoordinator.end(id)) return;
      state = stopAskStream(state);
      repaint();
      void tauriInvoke("ask_cancel", { id }).catch(() => {});
    });
    const channel = new Channel<AskEvent>();
    channel.onmessage = (event) => {
      if (!askCoordinator.isActive(id) || auth.epoch !== askEpoch) return;
      state = applyAskEvent(state, event);
      repaint();
    };
    repaint();
    // A new question may be asked while this one runs; it replaces this one.
    if (input) input.disabled = false;
    if (sendButton) sendButton.disabled = false;

    const end = await whileSignedIn(
      invoke<StreamEnd>(request.command, { payload: request.payload, id, onEvent: channel }),
      askEpoch,
    );
    // Stopped or replaced: the card already says so, or is gone.
    if (!askCoordinator.end(id) || end.cancelled) return;

    const data = (end.body && typeof end.body === "object" ? end.body : {}) as Record<string, unknown>;
    const detail = typeof data.detail === "string" ? data.detail : "";

    if (end.status === 401) {
      // The API refused the session; Rust has already forgotten it.
      endSession("expired");
      showAskMessage(loading, ASK_SIGN_IN);
      return;
    }

    if (end.status === 503) {
      showAskMessage(
        loading,
        providerFailureMessage(askedProvider, providerStatuses, detail),
      );
      void refreshProviders();
      return;
    }

    if (end.status === 413) {
      showAskMessage(loading, ASK_TOO_LARGE);
      return;
    }

    if (end.status !== 200) {
      throw new Error(detail || `HTTP ${end.status}`);
    }

    void refreshProviders();
  } catch (error) {
    // A question replaced by a newer one has no card left to paint.
    if (!loading.isConnected) return;
    console.error("[ARXSHIP] RAG error:", error);

    const backendDown = error instanceof TypeError || apiUnreachable(error);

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
  void refreshProviders();

  document
    .querySelector("#ai-panel")
    ?.classList.add("visible");
}

function closeAiPanel() {
  document
    .querySelector("#ai-panel")
    ?.classList.remove("visible");
}

let dropHighlight: HTMLElement | null = null;

function currentDropPlace() {
  return { location: currentLocation, relativePath: currentPath };
}

function datasetDestination(element: Element | null) {
  const hit = element?.closest<HTMLElement>("[data-drop-kind]");
  const resolved = resolveDropDestination(
    hit
      ? {
          kind: hit.dataset.dropKind,
          location: hit.dataset.dropLocation,
          relativePath: hit.dataset.dropPath,
        }
      : null,
    currentDropPlace(),
  );

  // A drop on the ARXSHIP Vault alias lands in ARXSHIP Drive.
  return "error" in resolved ? resolved : driveIdentity(resolved);
}

function highlightDrop(element: HTMLElement | null) {
  if (dropHighlight === element) return;

  dropHighlight?.classList.remove("drag-over");
  dropHighlight = element;
  dropHighlight?.classList.add("drag-over");
}

function clearDropHighlight() {
  dropHighlight?.classList.remove("drag-over");
  dropHighlight = null;
}

function elementFromPhysical(position: { x: number; y: number }) {
  const scale = window.devicePixelRatio || 1;

  return document.elementFromPoint(position.x / scale, position.y / scale);
}

async function completeNativeDrop(position: { x: number; y: number }) {
  const destination = datasetDestination(elementFromPhysical(position));
  const plan = planFinderImport(destination);

  clearDropHighlight();

  const location = plan.action === "import" ? plan.location : "recents";
  const destinationRelativePath =
    plan.action === "import" ? plan.destinationRelativePath : "";

  try {
    const imported = await invoke<string[]>("import_native_drop", {
      location,
      destinationRelativePath,
    });

    if (plan.action !== "import") {
      if (statusEl) {
        statusEl.textContent = `Import error: ${plan.message}`;
      }
      return;
    }

    const sameLocation = plan.location === currentLocation;
    const refreshed = sameLocation ? await reloadCurrent() : true;

    if (statusEl && (refreshed || !sameLocation)) {
      const place =
        plan.destinationRelativePath || locationLabel(plan.location);
      statusEl.textContent =
        `Imported ${imported.length} file(s) into ${place}.`;
    }
  } catch (error) {
    console.error("[ARXSHIP] Import failed:", error);

    if (statusEl) {
      statusEl.textContent =
        plan.action === "reject"
          ? `Import error: ${plan.message}`
          : `Import error: ${errorText(error)}`;
    }
  }
}

// ---------- Drag to move (ARXSHIP Drive) ----------
// One item at a time. The drop resolves logical Drive paths and calls the
// existing move_item command, which locks, moves version history and tags,
// and records the change. Rust validates every move again.
type PointerDrag = {
  item: DriveDragItem;
  startX: number;
  startY: number;
  pointerId: number;
  source: HTMLElement;
  ghost: HTMLElement | null;
  target: HTMLElement | null;
};

let pointerDrag: PointerDrag | null = null;
let suppressNextClick = false;
/** B2: a native drag out is under way (a drop back here is not an import). */
let dragOutActive = false;
/** B2: a version row pressed in Version History, until it leaves the window. */
let versionDrag: { relativePath: string; name: string; versionId: string; pointerId: number; startX: number; startY: number } | null = null;

/** L1: the passphrase chosen for the ceremony in progress (forgotten after). */
let recoveryPassphrase = "";

function recoveryStep(step: "warn" | "words" | "quiz") {
  for (const name of ["warn", "words", "quiz"]) {
    const element = document.querySelector<HTMLElement>(`#recovery-step-${name}`);
    if (element) element.hidden = name !== step;
  }
}

/** Remove the words and typed answers from the page. */
function forgetRecoveryWords() {
  document.querySelector("#recovery-words")?.replaceChildren();
  document.querySelector("#recovery-quiz")?.replaceChildren();
  for (const id of ["#recovery-passphrase", "#recovery-passphrase-again"]) {
    const input = document.querySelector<HTMLInputElement>(id);
    if (input) input.value = "";
  }
  recoveryPassphrase = "";
}

async function refreshRecoveryStatus() {
  try {
    const status = await invoke<RecoveryStatus>("recovery_phrase_status");
    settingsText("#recovery-status", recoveryStatusText(status));
    const create = document.querySelector<HTMLButtonElement>("#recovery-create");
    if (create) create.disabled = status.configured;
  } catch (error) {
    settingsText("#recovery-status", errorText(error));
  }
}

function openRecoveryPanel() {
  forgetRecoveryWords();
  const list = document.querySelector("#recovery-warnings");
  list?.replaceChildren(...RECOVERY_WARNINGS.map((text) => {
    const item = document.createElement("li");
    item.textContent = text;
    return item;
  }));
  settingsTextIn("#recovery-passphrase-note", PASSPHRASE_NOTE);
  settingsTextIn("#recovery-message", "");
  const understand = document.querySelector<HTMLInputElement>("#recovery-understand");
  if (understand) understand.checked = false;
  const show = document.querySelector<HTMLButtonElement>("#recovery-show");
  if (show) show.disabled = true;
  recoveryStep("warn");
  document.querySelector("#recovery-panel")?.classList.add("visible");
}

async function showRecoveryWords() {
  const first = document.querySelector<HTMLInputElement>("#recovery-passphrase")?.value ?? "";
  const second = document.querySelector<HTMLInputElement>("#recovery-passphrase-again")?.value ?? "";
  const problem = checkPassphrase(first, second);
  if (problem) {
    settingsTextIn("#recovery-message", problem);
    return;
  }
  settingsTextIn("#recovery-message", "");
  try {
    // Rust also hides this window from screenshots and screen recording.
    const words = await invoke<string[]>("begin_recovery_phrase");
    recoveryPassphrase = first;
    const list = document.querySelector("#recovery-words");
    list?.replaceChildren(...words.map((word, index) => {
      const item = document.createElement("li");
      item.className = "recovery-word";
      const number = document.createElement("span");
      number.textContent = String(index + 1);
      item.append(number, word);
      return item;
    }));
    recoveryStep("words");
  } catch (error) {
    settingsTextIn("#recovery-message", errorText(error));
  }
}

async function startRecoveryQuiz() {
  document.querySelector("#recovery-words")?.replaceChildren();
  try {
    const positions = await invoke<number[]>("recovery_phrase_quiz");
    const quiz = document.querySelector("#recovery-quiz");
    quiz?.replaceChildren(...positions.flatMap((position) => {
      const label = document.createElement("label");
      label.textContent = quizLabel(position);
      label.htmlFor = `recovery-quiz-${position}`;
      const input = document.createElement("input");
      input.id = `recovery-quiz-${position}`;
      input.className = "settings-input";
      input.autocomplete = "off";
      input.spellcheck = false;
      input.setAttribute("autocapitalize", "off");
      input.setAttribute("autocorrect", "off");
      return [label, input];
    }));
    recoveryStep("quiz");
  } catch (error) {
    settingsTextIn("#recovery-message", errorText(error));
  }
}

async function confirmRecoveryPhrase() {
  const answers = [...document.querySelectorAll<HTMLInputElement>("#recovery-quiz input")].map((input) => input.value);
  settingsTextIn("#recovery-message", recoveryPassphrase ? "Checking and making the keys (a passphrase takes a moment)…" : "Checking…");
  try {
    const status = await invoke<RecoveryStatus>("confirm_recovery_phrase", { answers, passphrase: recoveryPassphrase });
    forgetRecoveryWords();
    document.querySelector("#recovery-panel")?.classList.remove("visible");
    settingsText("#recovery-status", recoveryStatusText(status));
    const create = document.querySelector<HTMLButtonElement>("#recovery-create");
    if (create) create.disabled = true;
  } catch (error) {
    settingsTextIn("#recovery-message", errorText(error));
  }
}

async function exportBackupIdentity() {
  const phrase = document.querySelector<HTMLTextAreaElement>("#identity-phrase");
  const passphrase = document.querySelector<HTMLInputElement>("#identity-passphrase");
  const args = { phrase: phrase?.value.trim() ?? "", passphrase: passphrase?.value ?? "" };
  if (phrase) phrase.value = "";
  if (passphrase) passphrase.value = "";
  if (!args.phrase) return;
  settingsText("#identity-message", "Checking the phrase…");
  try {
    const name = await invoke<string | null>("export_backup_identity", args);
    settingsText(
      "#identity-message",
      name ? `Saved ${name}. It opens your recovery-phrase backups with age; keep it as safe as the phrase.` : "",
    );
    const form = document.querySelector<HTMLElement>("#identity-export-form");
    if (form && name) form.hidden = true;
  } catch (error) {
    settingsText("#identity-message", errorText(error));
  }
}

async function cancelRecoveryPhrase() {
  // Once the words are shown, the × asks first: they may be on paper already.
  const shown = ["#recovery-step-words", "#recovery-step-quiz"].some(
    (id) => document.querySelector<HTMLElement>(id)?.hidden === false,
  );
  if (shown) {
    const choice = await buildDialog({
      title: "Cancel the recovery phrase? The words you wrote down will not be used, and a new phrase will have new words.",
      confirmLabel: "Cancel Phrase",
      cancelLabel: "Keep Going",
      showInput: false,
      safeDefault: true,
    });
    if (choice === null) return;
  }
  forgetRecoveryWords();
  document.querySelector("#recovery-panel")?.classList.remove("visible");
  try {
    await invoke("cancel_recovery_phrase");
  } catch {
    // Nothing was pending.
  }
}

/** B2: the drag left the window; Rust continues it as a native drag out. */
async function startDragOut(relativePath: string, name: string, versionId: string | null) {
  dragOutActive = true;
  try {
    const kind = await invoke<string>("start_drag_out", { relativePath, versionId });
    if (statusEl) statusEl.textContent = dragOutText(kind, name);
  } catch (error) {
    dragOutActive = false;
    if (statusEl) statusEl.textContent = errorText(error);
  }
}
const DRAG_THRESHOLD = 5;

function clearDropTargets() {
  clearDropHighlight();
  document.querySelectorAll(".drop-invalid").forEach((element) => element.classList.remove("drop-invalid"));
}

function endPointerDrag() {
  if (!pointerDrag) return;
  pointerDrag.ghost?.remove();
  pointerDrag.source.classList.remove("drag-source");
  document.body.classList.remove("dragging");
  clearDropTargets();
  pointerDrag = null;
}

function dropTargetAt(x: number, y: number): HTMLElement | null {
  const hit = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-drop-kind]") ?? null;
  // The grid background is the current folder, which is only meaningful outside search results.
  if (hit === documentListEl && searchResults !== null) return null;
  return hit;
}

function planForTarget(drag: PointerDrag, target: HTMLElement | null) {
  return planDriveMove(drag.item, target ? datasetDestination(target) : { error: "Drop on a folder" });
}

function showDropTarget(drag: PointerDrag, target: HTMLElement | null) {
  if (drag.target === target) return;
  clearDropTargets();
  drag.target = target;
  if (!target || target === drag.source) return;

  const plan = planForTarget(drag, target);
  if (plan.action === "move") highlightDrop(target);
  else if (plan.action === "reject") target.classList.add("drop-invalid");
}

async function finishPointerDrag(drag: PointerDrag) {
  const target = drag.target;
  const plan = target && target !== drag.source ? planForTarget(drag, target) : null;

  if (!plan) return;

  if (plan.action === "noop") {
    if (statusEl) statusEl.textContent = plan.message;
    return;
  }

  if (plan.action === "reject") {
    if (statusEl) statusEl.textContent = `Move error: ${plan.message}`;
    return;
  }

  const place = plan.destinationRelativePath
    ? (plan.destinationRelativePath.split("/").pop() ?? plan.destinationRelativePath)
    : locationLabel("drive");

  try {
    await invoke<string>("move_item", {
      location: "drive",
      sourceRelativePath: plan.sourceRelativePath,
      destinationRelativePath: plan.destinationRelativePath,
    });
  } catch (error) {
    console.error("[ARXSHIP] Move failed:", error);
    if (statusEl) statusEl.textContent = `Move error: ${errorText(error)}`;
    return;
  }

  if (selectedItem?.relative_path === plan.sourceRelativePath) selectedItem = null;

  const query = searchInput?.value.trim() ?? "";
  if (searchResults !== null && query) await runSearch(query);
  else await reloadCurrent();

  if (statusEl) statusEl.textContent = `Moved ${drag.item.name} to ${place}`;
}

function setupPointerDrag() {
  documentListEl?.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || viewMode === "trash" || pointerDrag) return;
    if ((event.target as Element).closest("button, input, select")) return;

    const row = (event.target as Element).closest<HTMLElement>(".document-item[data-drag-path]");
    if (!row || row.dataset.dragLocation !== "drive") return;

    const relativePath = row.dataset.dragPath ?? "";
    const kind = row.dataset.dragKind === "folder" ? "folder" : "file";
    if (!relativePath) return;

    pointerDrag = {
      item: { relativePath, kind, name: row.dataset.dragName ?? relativePath },
      startX: event.clientX,
      startY: event.clientY,
      pointerId: event.pointerId,
      source: row,
      ghost: null,
      target: null,
    };
  });

  document.addEventListener("pointermove", (event) => {
    const drag = pointerDrag;
    if (!drag || event.pointerId !== drag.pointerId) return;

    if (!drag.ghost) {
      if (Math.hypot(event.clientX - drag.startX, event.clientY - drag.startY) < DRAG_THRESHOLD) return;
      const ghost = document.createElement("div");
      ghost.className = "drag-ghost";
      ghost.textContent = drag.item.name;
      document.body.appendChild(ghost);
      drag.ghost = ghost;
      drag.source.classList.add("drag-source");
      document.body.classList.add("dragging");
      hideContextMenu();
    }

    if (leftWindow(event.clientX, event.clientY, window.innerWidth, window.innerHeight)) {
      // Out of the window: a file continues as a native drag (a copy);
      // a folder stays an in-app drag.
      if (drag.item.kind === "file") {
        const { relativePath, name } = drag.item;
        endPointerDrag();
        void startDragOut(relativePath, name, null);
        return;
      }
    }

    drag.ghost.style.left = `${event.clientX + 12}px`;
    drag.ghost.style.top = `${event.clientY + 10}px`;
    showDropTarget(drag, dropTargetAt(event.clientX, event.clientY));
  });

  document.addEventListener("pointerup", (event) => {
    const drag = pointerDrag;
    if (!drag || event.pointerId !== drag.pointerId) return;
    const dragged = drag.ghost !== null;
    if (dragged) showDropTarget(drag, dropTargetAt(event.clientX, event.clientY));
    endPointerDrag();
    if (!dragged) return;
    suppressNextClick = true;
    // Only the click that belongs to this drag is swallowed.
    window.setTimeout(() => {
      suppressNextClick = false;
    }, 0);
    void finishPointerDrag(drag);
  });

  // B2: a version row dragged out of the window becomes a read-only copy.
  document.addEventListener("pointermove", (event) => {
    const drag = versionDrag;
    if (!drag || event.pointerId !== drag.pointerId) return;
    if (Math.hypot(event.clientX - drag.startX, event.clientY - drag.startY) < DRAG_THRESHOLD) return;
    if (!leftWindow(event.clientX, event.clientY, window.innerWidth, window.innerHeight)) return;
    versionDrag = null;
    void startDragOut(drag.relativePath, drag.name, drag.versionId);
  });
  document.addEventListener("pointerup", () => {
    versionDrag = null;
  });
  document.addEventListener("pointerdown", () => {
    dragOutActive = false;
  }, true);

  document.addEventListener("pointercancel", endPointerDrag);
  window.addEventListener("blur", endPointerDrag);
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && pointerDrag) endPointerDrag();
  });

  // A finished drag must not also select or open the item under the pointer.
  document.addEventListener(
    "click",
    (event) => {
      if (!suppressNextClick) return;
      suppressNextClick = false;
      event.stopPropagation();
      event.preventDefault();
    },
    true,
  );
}

function setupDragAndDrop() {
  if (documentListEl) {
    documentListEl.dataset.dropKind = "current";
  }

  document
    .querySelectorAll<HTMLElement>(".sidebar-item")
    .forEach((button) => {
      const location = button.dataset.location;

      if (!location) return;

      button.dataset.dropKind = "sidebar";
      button.dataset.dropLocation = location;
      button.dataset.dropPath = "";
    });

  // Projects in the sidebar is a Drive folder shortcut, so it is a Drive drop target.
  const projects = document.querySelector<HTMLElement>("#sidebar-projects");
  if (projects) {
    projects.dataset.dropKind = "folder";
    projects.dataset.dropLocation = "drive";
    projects.dataset.dropPath = PROJECTS_FOLDER;
  }

  setupPointerDrag();

  try {
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        // B2: our own drag out over our window: no highlight, no import.
        if (dragOutActive) {
          if (event.payload.type === "drop") {
            dragOutActive = false;
            clearDropHighlight();
            if (statusEl) statusEl.textContent = "Dropped back on ARXSHIP: nothing was imported.";
          }
          return;
        }

        if (event.payload.type === "leave") {
          clearDropHighlight();
          return;
        }

        if (
          event.payload.type === "enter" ||
          event.payload.type === "over"
        ) {
          const element = elementFromPhysical(event.payload.position);
          highlightDrop(
            element?.closest<HTMLElement>("[data-drop-kind]") ?? null,
          );
          return;
        }

        if (event.payload.paths.length === 0) {
          clearDropHighlight();
          return;
        }

        void completeNativeDrop(event.payload.position);
      })
      .catch((error: unknown) => {
        console.error("[ARXSHIP] Native file drop unavailable:", error);
      });
  } catch (error) {
    console.error("[ARXSHIP] Native file drop unavailable:", error);
  }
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
      // The capability allows maximize, unmaximize, and isMaximized only.
      void appWindow
        .isMaximized()
        .then((maximized) => (maximized ? appWindow.unmaximize() : appWindow.maximize()))
        .catch((error: unknown) => {
          console.error("[ARXSHIP] Zoom failed:", error);
        });
    });
}

const PROJECTS_FOLDER = "Projects";

// ---------- Tags ----------
// Assignments live in Rust (vault/tags). This map is a display cache of
// existing Drive items only, refreshed after every listing.
let driveTags = new Map<string, TagId[]>();
let openTagPickerFor: string | null = null;

function tagDot(id: TagId): HTMLSpanElement {
  const dot = document.createElement("span");
  dot.className = "tag-dot";
  dot.dataset.tag = id;
  return dot;
}

function paintGridTags() {
  if (!documentListEl || viewMode === "trash") return;

  documentListEl.querySelectorAll<HTMLElement>(".document-item").forEach((row) => {
    row.querySelector(".grid-tags")?.remove();
    if (row.dataset.dragLocation !== "drive") return;

    const tags = driveTags.get(row.dataset.relativePath ?? "") ?? [];
    if (tags.length === 0) return;

    const strip = document.createElement("span");
    strip.className = "grid-tags";
    strip.title = tags.map((id) => tagDefinition(id)?.name ?? id).join(", ");
    for (const id of tags) strip.appendChild(tagDot(id));
    row.appendChild(strip);
  });
}

async function refreshDriveTags() {
  if (!canReadPrivate(auth)) return;
  try {
    const map = await privateInvoke<Record<string, string[]>>("drive_tag_map");
    const before = JSON.stringify([...driveTags]);
    driveTags = new Map(Object.entries(map).map(([path, tags]) => [path, sortTags(tags)]));
    if (groupBy === "tags" && JSON.stringify([...driveTags]) !== before) rerenderListing();
  } catch (error) {
    console.error("[ARXSHIP] Tags unavailable:", error);
    driveTags = new Map();
  }
  paintGridTags();
}

/** Sidebar tag: a Drive-wide tag filter. All Tags returns to ARXSHIP Drive. */
async function showTagFilter(id: string) {
  if (currentLocation !== "drive" || viewMode === "trash") {
    await navigateTo("drive", "", true);
  }

  const definition = tagDefinition(id);

  // A filter (or leaving one) is a new view: the previous selection may not be in it.
  selectedItem = null;
  syncSelectionHighlight();
  syncAskToSelection();
  renderEmptyInspector();

  if (!definition) {
    if (searchInput) searchInput.value = "";
    if (currentPath !== "") await navigateTo("drive", "", true);
    restoreCurrentListing();
    return;
  }

  if (searchInput) searchInput.value = tagQuery(definition.id);
  await runSearch(tagQuery(definition.id));
}

function renderTagChips(container: HTMLElement, item: FileSystemItem, tags: TagId[]) {
  const chips = container.querySelector<HTMLElement>(".tag-chips");
  const picker = container.querySelector<HTMLElement>(".tag-picker");
  if (!chips || !picker) return;

  chips.replaceChildren();

  if (tags.length === 0) {
    const none = document.createElement("span");
    none.className = "tag-none";
    none.textContent = "No tags";
    chips.appendChild(none);
  }

  for (const id of tags) {
    const chip = document.createElement("span");
    chip.className = "tag-chip";
    const label = document.createElement("span");
    label.textContent = tagDefinition(id)?.name ?? id;
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "tag-chip-remove";
    remove.textContent = "×";
    remove.setAttribute("aria-label", `Remove ${label.textContent} tag`);
    remove.addEventListener("click", () => void changeItemTag(container, item, id, false));
    chip.append(tagDot(id), label, remove);
    chips.appendChild(chip);
  }

  picker.querySelectorAll<HTMLButtonElement>("button[data-tag]").forEach((button) => {
    const on = tags.includes(button.dataset.tag as TagId);
    button.setAttribute("aria-pressed", String(on));
  });
}

async function changeItemTag(container: HTMLElement, item: FileSystemItem, id: TagId, enabled: boolean) {
  try {
    const tags = sortTags(
      await invoke<string[]>("set_item_tag", {
        location: "drive",
        relativePath: item.relative_path,
        tag: id,
        enabled,
      }),
    );

    if (container.isConnected) renderTagChips(container, item, tags);

    if (tags.length === 0) driveTags.delete(item.relative_path);
    else driveTags.set(item.relative_path, tags);
    paintGridTags();

    const filter = searchResults !== null ? parseTagQuery(searchInput?.value ?? "") : null;
    if (filter && !enabled && filter === id) void runSearch(searchInput?.value.trim() ?? "");
  } catch (error) {
    if (statusEl) statusEl.textContent = `Tag error: ${errorText(error)}`;
  }
}

/** Inspector Tags: chips with remove, and a compact Add Tag picker. Drive only. */
function appendTagSection(inspector: Element, item: FileSystemItem) {
  if (resultLocation(item) !== "drive") return;

  const token = inspectorToken;
  const section = document.createElement("div");
  section.className = "inspector-tags";

  const header = document.createElement("div");
  header.className = "inspector-tags-header";
  const title = document.createElement("span");
  title.textContent = "Tags";
  const add = document.createElement("button");
  add.type = "button";
  add.className = "tag-add";
  add.textContent = "Add Tag";
  add.setAttribute("aria-expanded", "false");
  header.append(title, add);

  const chips = document.createElement("div");
  chips.className = "tag-chips";

  const picker = document.createElement("div");
  picker.className = "tag-picker";
  picker.hidden = true;
  for (const definition of TAG_DEFINITIONS) {
    const option = document.createElement("button");
    option.type = "button";
    option.dataset.tag = definition.id;
    option.setAttribute("aria-pressed", "false");
    option.title = definition.name;
    const name = document.createElement("span");
    name.textContent = definition.name;
    option.append(tagDot(definition.id), name);
    option.addEventListener("click", () => {
      const on = option.getAttribute("aria-pressed") === "true";
      void changeItemTag(section, item, definition.id, !on);
    });
    picker.appendChild(option);
  }

  add.addEventListener("click", () => {
    picker.hidden = !picker.hidden;
    add.setAttribute("aria-expanded", String(!picker.hidden));
  });

  section.append(header, chips, picker);
  const actions = inspector.querySelector(".selected-preview .inspector-actions");
  if (actions) actions.before(section);
  else inspector.querySelector(".selected-preview")?.appendChild(section);

  void privateInvoke<string[]>("item_tags", { location: "drive", relativePath: item.relative_path })
    .then((tags) => {
      if (token !== inspectorToken || !section.isConnected) return;
      renderTagChips(section, item, sortTags(tags));
      if (openTagPickerFor === item.relative_path) {
        picker.hidden = false;
        add.setAttribute("aria-expanded", "true");
      }
    })
    .catch((error: unknown) => {
      if (token !== inspectorToken) return;
      chips.textContent = `Tags unavailable: ${errorText(error)}`;
    });
}

function closeMoreMenu() {
  document.querySelector("#more-menu")?.classList.remove("visible");
  document.querySelector("#more-button")?.setAttribute("aria-expanded", "false");
}

function readCollapsedSections(): string[] {
  try {
    const raw = window.localStorage.getItem("arxship.sidebar.collapsed");
    // Tags start collapsed: they are placeholders until tagging ships.
    const parsed: unknown = raw ? JSON.parse(raw) : ["tags"];
    return Array.isArray(parsed) ? parsed.filter((value) => typeof value === "string") : [];
  } catch {
    return ["tags"];
  }
}

function writeCollapsedSections(sections: string[]) {
  try {
    window.localStorage.setItem("arxship.sidebar.collapsed", JSON.stringify(sections));
  } catch {
    // A preference only. The sidebar works without it.
  }
}

async function openProjectsShortcut() {
  if (!canReadPrivate(auth)) {
    showLockedPlace("drive");
    return;
  }

  try {
    const meta = await privateInvoke<FileSystemItem>("get_item_metadata", {
      location: "drive",
      relativePath: PROJECTS_FOLDER,
    });

    if (meta.kind === "folder") {
      await navigateTo("drive", PROJECTS_FOLDER, true);
      return;
    }
  } catch {
    // Missing: explained below.
  }

  if (statusEl) {
    statusEl.textContent =
      `ARXSHIP Drive has no ${PROJECTS_FOLDER} folder yet. Create one with New Folder in ARXSHIP Drive.`;
  }
}

/** Toolbar and sidebar controls of the Finder-like shell. */
let openWithToken = 0;
/** In "choose" mode the panel picks an app (for a Launch Set item) instead of opening. */
let openWithChoose: ((app: AppChoice | null) => void) | null = null;

function closeOpenWithPanel() {
  openWithToken += 1;
  openWithChoose = null;
  document.querySelector("#open-with-panel")?.classList.remove("visible");
}

/**
 * The apps macOS lists for the item (default first); one click opens it
 * there, or, with `choose`, hands the app (null: the default app) back.
 */
async function openWithPanel(item: FileSystemItem, choose?: (app: AppChoice | null) => void) {
  const panel = document.querySelector("#open-with-panel");
  const list = document.querySelector("#open-with-list");
  if (!panel || !list) return;
  const token = ++openWithToken;
  openWithChoose = choose ?? null;
  const location = resultLocation(item);
  const useDefault = document.querySelector<HTMLButtonElement>("#open-with-default");
  if (useDefault) useDefault.hidden = !choose;
  settingsTextIn("#open-with-target", choose ? `Choose the app for “${item.name}”:` : `Open “${item.name}” with:`);
  settingsTextIn("#open-with-message", "Looking for apps…");
  list.innerHTML = "";
  panel.classList.add("visible");

  let apps: AppChoice[];
  try {
    apps = await privateInvoke<AppChoice[]>("open_with_apps", { location, relativePath: item.relative_path });
  } catch (error) {
    if (token === openWithToken) settingsTextIn("#open-with-message", errorText(error));
    return;
  }
  if (token !== openWithToken) return;
  settingsTextIn("#open-with-message", apps.length ? "" : "No app on this Mac can open this item.");
  for (const app of apps) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "open-with-app";
    const icon = document.createElement("img");
    icon.alt = "";
    icon.width = 24;
    icon.height = 24;
    const src = appIconSrc(app);
    if (src) icon.src = src;
    const name = document.createElement("span");
    name.textContent = app.name;
    button.append(icon, name);
    const notes = [app.is_default ? "Default" : "", app.uploads_online ? "May upload online" : ""].filter(Boolean);
    if (notes.length) {
      const badge = document.createElement("span");
      badge.className = "open-with-default";
      badge.textContent = notes.join(" · ");
      button.append(badge);
    }
    button.addEventListener("click", () => {
      const chosen = openWithChoose;
      if (chosen) {
        closeOpenWithPanel();
        chosen(app);
        return;
      }
      void openItemWithApp(item, app);
    });
    list.appendChild(button);
  }
}

async function openItemWithApp(item: FileSystemItem, app: AppChoice) {
  closeOpenWithPanel();
  // Allowed, but only after saying the file may leave this Mac.
  if (app.uploads_online) {
    const confirmed = await buildDialog({
      title: `Open in ${app.name}?`,
      message: onlineAppConfirmText(item.name, app.name),
      confirmLabel: "Open Anyway",
      showInput: false,
      safeDefault: true,
    });
    if (confirmed === null) return;
  }
  try {
    const result = await invoke<OpenResult>("open_item_with_app", {
      location: resultLocation(item),
      relativePath: item.relative_path,
      bundleId: app.bundle_id,
    });
    if (statusEl) statusEl.textContent = openedWithText(item.name, app.name, result.action);
  } catch (error) {
    console.error("[ARXSHIP] Open With failed:", error);
    if (statusEl) statusEl.textContent = `Open error: ${errorText(error)}`;
  }
}

/** The system share sheet for one file, after saying a copy leaves the vault. */
async function shareItem(item: FileSystemItem) {
  const confirmed = await buildDialog({
    title: "Share a copy?",
    message: shareConfirmText(item.name),
    confirmLabel: "Continue",
    showInput: false,
    safeDefault: true,
  });
  if (confirmed === null) return;
  try {
    await invoke("share_item", { location: resultLocation(item), relativePath: item.relative_path });
  } catch (error) {
    console.error("[ARXSHIP] Share failed:", error);
    if (statusEl) statusEl.textContent = `Share error: ${errorText(error)}`;
  }
}

function settingsTextIn(selector: string, text: string) {
  const element = document.querySelector(selector);
  if (element) element.textContent = text;
}

// ---------- New from Template (F4) ----------

let templateDraft: OfficeDraft | null = null;
let templateToken = 0;
/** The Office file being filled ("Fill with AI…"), or null for a new template. */
let templateFill: FileSystemItem | null = null;

function templateMessage(text: string) {
  settingsTextIn("#template-message", text);
}

function openTemplatePanel(fill: FileSystemItem | null = null) {
  templateFill = fill;
  const kindRow = document.querySelector<HTMLElement>("#template-kind-row");
  const nameRow = document.querySelector<HTMLElement>("#template-name-row");
  if (kindRow) kindRow.hidden = fill !== null;
  if (nameRow) nameRow.hidden = fill !== null;
  settingsTextIn(
    "#template-intro",
    fill
      ? `Fill “${fill.name}”. ${FILL_LIMITS}`
      : "Describe the file. A local model drafts its structure; ARXSHIP checks it and builds the file. You review it before anything is added to the Drive.",
  );
  if (fill === null && (currentLocation !== "drive" || viewMode === "trash")) {
    if (statusEl) statusEl.textContent = "Templates are made in an ARXSHIP Drive folder.";
    return;
  }
  const kind = document.querySelector<HTMLSelectElement>("#template-kind");
  if (kind && kind.options.length === 0) {
    for (const option of TEMPLATE_KINDS) kind.add(new Option(option.label, option.id));
  }
  templateDraft = null;
  templateToken += 1;
  templateMessage("");
  const review = document.querySelector("#template-review");
  if (review) review.textContent = "";
  const propose = document.querySelector<HTMLButtonElement>("#template-propose");
  if (propose) propose.disabled = true;
  document.querySelector("#template-panel")?.classList.add("visible");
}

function closeTemplatePanel() {
  templateToken += 1;
  templateDraft = null;
  document.querySelector("#template-panel")?.classList.remove("visible");
}

function templateKind(): (typeof TEMPLATE_KINDS)[number] {
  const value = document.querySelector<HTMLSelectElement>("#template-kind")?.value as TemplateKind | undefined;
  return TEMPLATE_KINDS.find((kind) => kind.id === value) ?? TEMPLATE_KINDS[0];
}

/** Ask the selected provider (Ollama unless chosen otherwise) for a draft. */
async function draftTemplate() {
  const kind = templateKind();
  const fill = templateFill;
  const named = fill
    ? { name: fill.name }
    : templateFileName(document.querySelector<HTMLInputElement>("#template-name")?.value ?? "", kind.extension);
  if ("error" in named) {
    templateMessage(named.error);
    return;
  }
  const prompt = document.querySelector<HTMLTextAreaElement>("#template-prompt")?.value.trim() ?? "";
  if (!prompt) {
    templateMessage("Describe the file to make.");
    return;
  }
  const chosenProvider = await providerForRequest(fill ? "fill" : "template", prompt);
  if (!chosenProvider) return;
  const token = ++templateToken;
  templateDraft = null;
  const propose = document.querySelector<HTMLButtonElement>("#template-propose");
  if (propose) propose.disabled = true;
  const review = document.querySelector("#template-review");
  if (review) review.textContent = "";
  const started = Date.now();
  const provider = providerName(chosenProvider, providerStatuses);
  const tick = () => templateMessage(`Drafting with ${provider}… ${Math.round((Date.now() - started) / 1000)} s`);
  tick();
  const ticker = window.setInterval(tick, 1000);
  try {
    const reply = fill
      ? await invoke<ApiReply>("office_fill_draft", {
          location: resultLocation(fill),
          relativePath: fill.relative_path,
          prompt,
          provider: chosenProvider,
        })
      : await invoke<ApiReply>("office_draft", {
          payload: { kind: kind.id, prompt, provider: chosenProvider },
        });
    if (token !== templateToken) return;
    const body = (reply.body ?? {}) as Partial<OfficeDraft> & { detail?: unknown };
    if (reply.status !== 200 || typeof body.file_base64 !== "string") {
      templateMessage(typeof body.detail === "string" ? body.detail : "The template could not be made. Try a more specific request.");
      return;
    }
    templateDraft = body as OfficeDraft;
    if (review) review.textContent = reviewLines(templateDraft.review).join("\n");
    templateMessage(draftDoneText(templateDraft));
    if (propose) propose.disabled = false;
  } catch (error) {
    if (token === templateToken) templateMessage(errorText(error));
  } finally {
    window.clearInterval(ticker);
  }
}

/**
 * Stage the drafted file (Rust checks the package) and propose it as an
 * agent change in this folder. It reaches the Drive only after Accept and
 * Merge in the Inspector, like any agent change.
 */
async function proposeTemplate() {
  const draft = templateDraft;
  if (!draft) return;
  if (templateFill) {
    await proposeFill(templateFill, draft);
    return;
  }
  const kind = templateKind();
  const named = templateFileName(document.querySelector<HTMLInputElement>("#template-name")?.value ?? "", kind.extension);
  if ("error" in named) {
    templateMessage(named.error);
    return;
  }
  if (items.some((item) => item.name.toLowerCase() === named.name.toLowerCase())) {
    templateMessage("A file with this name already exists here. Choose another name.");
    return;
  }
  const folder = currentPath;
  const relativePath = folder ? `${folder}/${named.name}` : named.name;
  const epoch = auth.epoch;
  try {
    const sha256 = await invoke<string>("stage_office_file", { relativePath, fileBase64: draft.file_base64 });
    const bound = await invoke<{ agent_id: string; workspace_id: string }>("ensure_drive_workspace", {
      driveScope: "drive",
      relativePath: folder,
    });
    for (const operation of ["read", "create"]) {
      await invoke("grant_workspace_permission", {
        workspaceId: bound.workspace_id,
        scope: "file",
        operation,
        location: "drive",
        relativePath,
      });
    }
    const bytes = new Uint8Array(16);
    crypto.getRandomValues(bytes);
    const operationId = `op_${[...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("")}`;
    const proposalJson = officeProposalJson({
      workspaceId: bound.workspace_id,
      agentId: bound.agent_id,
      operationId,
      relativePath,
      sha256,
    });
    const parsed = parseActionProposal(proposalJson);
    if ("error" in parsed) {
      templateMessage(parsed.error);
      return;
    }
    const submitted = await invoke<{ action_id: string; status: string; capability?: string }>("submit_agent_action", {
      proposalJson,
    });
    if (auth.epoch !== epoch) return;
    if (submitted.status !== "proposed") {
      templateMessage("The file was not left pending for review.");
      return;
    }
    closeTemplatePanel();
    pendingAgentAction = {
      anchorPath: folder,
      actionId: submitted.action_id,
      markup: inspectorActionMarkup({
        ...inspectorView(parsed, submitted.action_id, "Office template"),
        permission: submitted.capability ?? "",
      }),
    };
    openInspectorPanel();
    if (statusEl) statusEl.textContent = `${named.name} is proposed for review. Accept it, then Merge, to add it to the Drive.`;
  } catch (error) {
    templateMessage(errorText(error));
  }
}

/**
 * Propose the filled copy as a write to the existing file, on the version
 * the agent workspace reads now. The current file stays as a version.
 */
async function proposeFill(item: FileSystemItem, draft: OfficeDraft) {
  const relativePath = item.relative_path;
  const epoch = auth.epoch;
  try {
    const sha256 = await invoke<string>("stage_office_file", { relativePath, fileBase64: draft.file_base64 });
    const bound = await invoke<{ agent_id: string; workspace_id: string }>("ensure_drive_workspace", {
      driveScope: "drive",
      relativePath,
    });
    for (const operation of ["read", "write"]) {
      await invoke("grant_workspace_permission", {
        workspaceId: bound.workspace_id,
        scope: "file",
        operation,
        location: "drive",
        relativePath,
      });
    }
    const current = await privateInvoke<{ source_version_id: string }>("read_workspace_item", {
      workspaceId: bound.workspace_id,
      relativePath,
    });
    const bytes = new Uint8Array(16);
    crypto.getRandomValues(bytes);
    const operationId = `op_${[...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("")}`;
    const proposalJson = officeWriteProposalJson({
      workspaceId: bound.workspace_id,
      agentId: bound.agent_id,
      operationId,
      relativePath,
      expectedVersion: current.source_version_id,
      sha256,
    });
    const parsed = parseActionProposal(proposalJson);
    if ("error" in parsed) {
      templateMessage(parsed.error);
      return;
    }
    const submitted = await invoke<{ action_id: string; status: string; capability?: string }>("submit_agent_action", {
      proposalJson,
    });
    if (auth.epoch !== epoch) return;
    if (submitted.status !== "proposed") {
      templateMessage("The filled file was not left pending for review.");
      return;
    }
    closeTemplatePanel();
    pendingAgentAction = {
      anchorPath: relativePath,
      actionId: submitted.action_id,
      markup: inspectorActionMarkup({
        ...inspectorView(parsed, submitted.action_id, "Filled Office file"),
        permission: submitted.capability ?? "",
      }),
    };
    openInspectorPanel();
    if (statusEl) {
      statusEl.textContent = `The filled ${item.name} is proposed for review. Accept it, then Merge, to replace the file (the current one stays as a version).`;
    }
  } catch (error) {
    templateMessage(errorText(error));
  }
}

// ---------- Launch Sets (F3) ----------

let launchSets: LaunchSet[] = [];
/** Paths waiting to be added ("Add to Launch Set…"), or null. */
let launchSetAdding: string[] | null = null;

function launchSetsMessage(text: string) {
  settingsTextIn("#launch-sets-message", text);
}

async function openLaunchSetsPanel(adding: string[] | null = null) {
  launchSetAdding = adding;
  document.querySelector("#launch-sets-panel")?.classList.add("visible");
  launchSetsMessage("");
  await refreshLaunchSets();
}

/** B3: the audit chain of the Drive (no path) or of one Drive item. */
async function openChainPanel(item: FileSystemItem | null = null) {
  document.querySelector("#chain-panel")?.classList.add("visible");
  settingsTextIn("#chain-message", "");
  settingsTextIn(
    "#chain-scope",
    item ? `Changes to “${item.name}”, newest first.` : "All Drive changes, newest first.",
  );
  const list = document.querySelector<HTMLElement>("#chain-list");
  if (list) list.replaceChildren();
  try {
    const entries = await privateInvoke<ChainEntry[]>("chain_view", { relativePath: item ? item.relative_path : null });
    const rows = chainRows(entries, (iso) => new Date(iso).toLocaleString(undefined, {
      year: "numeric", month: "short", day: "numeric", hour: "numeric", minute: "2-digit", second: "2-digit",
    }));
    for (const row of rows) {
      const element = document.createElement("div");
      element.className = "chain-row";
      element.setAttribute("role", "listitem");
      const cells: [string, string][] = [
        ["chain-block", row.block],
        ["chain-event", `${row.event} · ${row.time}`],
        ["chain-status", row.status],
        ["chain-hash", row.hash],
      ];
      for (const [name, text] of cells) {
        const cell = document.createElement("span");
        cell.className = name;
        cell.textContent = text;
        element.appendChild(cell);
      }
      list?.appendChild(element);
    }
    if (rows.length === 0) settingsTextIn("#chain-message", item ? "No blocks for this item yet." : "No blocks yet: the chain starts with the first Drive change.");
  } catch (error) {
    settingsTextIn("#chain-message", errorText(error));
  }
}

/** B3 stage 2: Export Proof; Rust asks where, the window never sees the path. */
async function exportChainProof() {
  const includeEvents = document.querySelector<HTMLInputElement>("#export-events")?.checked ?? false;
  settingsTextIn("#chain-message", "Exporting…");
  try {
    const folder = await invoke<string | null>("export_chain_proof", { includeEvents });
    settingsTextIn("#chain-message", exportedText(folder, includeEvents));
  } catch (error) {
    settingsTextIn("#chain-message", errorText(error));
  }
}

function renderAnchoring(report: AnchorReport) {
  const toggle = document.querySelector<HTMLInputElement>("#anchor-enabled");
  if (toggle) toggle.checked = report.enabled;
  const now = document.querySelector<HTMLButtonElement>("#anchor-now");
  if (now) now.disabled = !report.enabled;
  settingsText("#anchor-status", anchorStatusText(report));
  settingsText("#anchor-hosts", hostsText(report));
}

async function refreshAnchoring() {
  try {
    renderAnchoring(await invoke<AnchorReport>("anchor_status"));
  } catch (error) {
    settingsText("#anchor-status", errorText(error));
  }
}

async function setAnchoring(enabled: boolean) {
  try {
    renderAnchoring(await invoke<AnchorReport>("set_anchoring", { enabled }));
  } catch (error) {
    settingsText("#anchor-status", errorText(error));
    void refreshAnchoring();
  }
}

async function anchorNow() {
  const button = document.querySelector<HTMLButtonElement>("#anchor-now");
  if (button) button.disabled = true;
  settingsText("#anchor-status", "Sending the chain's newest hash to the calendars…");
  try {
    renderAnchoring(await invoke<AnchorReport>("anchor_now"));
  } catch (error) {
    settingsText("#anchor-status", errorText(error));
    if (button) button.disabled = false;
  }
}

async function verifyChain() {
  settingsTextIn("#chain-message", "Checking every block…");
  try {
    settingsTextIn("#chain-message", verifyText(await privateInvoke<ChainReport>("verify_chain")));
  } catch (error) {
    settingsTextIn("#chain-message", errorText(error));
  }
}

function closeLaunchSetsPanel() {
  launchSetAdding = null;
  document.querySelector("#launch-sets-panel")?.classList.remove("visible");
}

async function refreshLaunchSets() {
  try {
    launchSets = await privateInvoke<LaunchSet[]>("list_launch_sets");
  } catch (error) {
    launchSets = [];
    launchSetsMessage(errorText(error));
  }
  renderLaunchSets();
}

/** Run a Launch Set change, then show the sets again. */
async function changeLaunchSets(command: string, args: Record<string, unknown>) {
  try {
    await invoke(command, args);
  } catch (error) {
    launchSetsMessage(errorText(error));
  }
  await refreshLaunchSets();
}

function launchSetButton(label: string, onClick: () => void, className = "secondary-button"): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = className;
  button.textContent = label;
  button.addEventListener("click", onClick);
  return button;
}

function renderLaunchSets() {
  const list = document.querySelector("#launch-sets-list");
  if (!list) return;
  list.innerHTML = "";
  settingsTextIn(
    "#launch-sets-intro",
    launchSetAdding ? addPrompt(launchSetAdding.length) : "Open several Drive items, each in its own app, with one click.",
  );
  if (launchSets.length === 0) {
    const empty = document.createElement("p");
    empty.className = "version-empty";
    empty.textContent = "No Launch Sets yet.";
    list.appendChild(empty);
    return;
  }
  for (const set of launchSets) {
    const section = document.createElement("section");
    section.className = "launch-set";
    const header = document.createElement("div");
    header.className = "launch-set-header";
    const name = document.createElement("span");
    name.className = "launch-set-name";
    name.textContent = set.name;
    header.appendChild(name);
    if (launchSetAdding) {
      const paths = launchSetAdding;
      header.appendChild(
        launchSetButton("Add Here", () => {
          launchSetAdding = null;
          void changeLaunchSets("add_launch_items", { id: set.id, relativePaths: paths });
        }),
      );
    }
    const openAll = launchSetButton("Open All", () => void openLaunchSet(set));
    openAll.disabled = set.items.length === 0;
    header.appendChild(openAll);
    header.appendChild(launchSetButton("Rename…", () => void renameLaunchSet(set)));
    header.appendChild(launchSetButton("Delete…", () => void deleteLaunchSet(set)));
    section.appendChild(header);
    for (const item of set.items) section.appendChild(launchItemRow(set, item));
    list.appendChild(section);
  }
}

function launchItemRow(set: LaunchSet, item: LaunchItem): HTMLElement {
  const row = document.createElement("div");
  row.className = "launch-item";
  const name = document.createElement("span");
  name.className = "launch-item-name";
  name.textContent = item.name;
  name.title = item.relative_path;
  row.appendChild(name);
  const status = itemStatusLabel(item);
  if (status) {
    const badge = document.createElement("span");
    badge.className = "launch-item-status";
    badge.textContent = status;
    row.appendChild(badge);
  }
  const app = launchSetButton(itemAppLabel(item), () => void chooseLaunchItemApp(set, item), "launch-item-app");
  app.disabled = item.status !== "available";
  row.appendChild(app);
  const remove = launchSetButton("×", () => {
    void changeLaunchSets("remove_launch_items", { id: set.id, relativePaths: [item.relative_path] });
  }, "launch-item-remove");
  remove.setAttribute("aria-label", "Remove from set");
  row.appendChild(remove);
  return row;
}

async function chooseLaunchItemApp(set: LaunchSet, item: LaunchItem) {
  const target = {
    name: item.name,
    relative_path: item.relative_path,
    kind: item.kind === "folder" ? "folder" : "file",
    size_bytes: 0,
    extension: "",
    modified_unix: 0,
    created_unix: null,
    location: "drive",
  } as FileSystemItem;
  await openWithPanel(target, (app) => {
    void changeLaunchSets("set_launch_item_app", {
      id: set.id,
      relativePath: item.relative_path,
      bundleId: app?.bundle_id ?? "",
    });
  });
}

/**
 * Open every item of a set, one after another, through the same path as
 * Open With (policy, version first, watching). An item in Trash or gone is
 * skipped; a missing app offers the default app; an AI or cloud app asks
 * first. One item's failure never stops the rest; a summary ends it. No
 * windows are arranged.
 */
async function openLaunchSet(set: LaunchSet) {
  const result: OpenAllResult = { opened: 0, skipped: [], failed: [] };
  launchSetsMessage(`Opening “${set.name}”…`);
  for (const item of set.items) {
    const status = itemStatusLabel(item);
    if (status) {
      result.skipped.push(`${item.name} (${status})`);
      continue;
    }
    let bundleId = item.bundle_id;
    let appName = item.app_name;
    let online = item.app_uploads_online;
    if (bundleId && !item.app_installed) {
      const choice = await buildDialog({
        title: "App not installed",
        message: notInstalledMessage(item.name),
        confirmLabel: "Open with Default",
        cancelLabel: "Skip",
        showInput: false,
        safeDefault: true,
      });
      if (choice === null) {
        result.skipped.push(`${item.name} (not installed)`);
        continue;
      }
      bundleId = "";
    }
    if (!bundleId) {
      let apps: AppChoice[];
      try {
        apps = await privateInvoke<AppChoice[]>("open_with_apps", { location: "drive", relativePath: item.relative_path });
      } catch (error) {
        result.failed.push(`${item.name}: ${errorText(error).replace(/\.$/, "")}`);
        continue;
      }
      const fallback = apps.find((app) => app.is_default) ?? apps[0];
      if (!fallback) {
        result.failed.push(`${item.name}: no app on this Mac can open it`);
        continue;
      }
      bundleId = fallback.bundle_id;
      appName = fallback.name;
      online = fallback.uploads_online;
    }
    if (online) {
      const confirmed = await buildDialog({
        title: `Open in ${appName}?`,
        message: onlineAppConfirmText(item.name, appName),
        confirmLabel: "Open Anyway",
        showInput: false,
        safeDefault: true,
      });
      if (confirmed === null) {
        result.skipped.push(`${item.name} (not opened in ${appName})`);
        continue;
      }
    }
    try {
      await invoke<OpenResult>("open_item_with_app", { location: "drive", relativePath: item.relative_path, bundleId });
      result.opened += 1;
    } catch (error) {
      result.failed.push(`${item.name}: ${errorText(error).replace(/\.$/, "")}`);
    }
  }
  const summary = openAllSummary(result);
  launchSetsMessage(summary);
  if (statusEl) statusEl.textContent = summary;
}

async function newLaunchSet() {
  const name = await buildDialog({ title: "New Launch Set", confirmLabel: "Create", showInput: true, placeholder: "Name" });
  if (name === null) return;
  let id: string;
  try {
    id = await invoke<string>("create_launch_set", { name });
  } catch (error) {
    launchSetsMessage(errorText(error));
    return;
  }
  const adding = launchSetAdding;
  if (adding) {
    launchSetAdding = null;
    await changeLaunchSets("add_launch_items", { id, relativePaths: adding });
    return;
  }
  await refreshLaunchSets();
}

async function renameLaunchSet(set: LaunchSet) {
  const name = await buildDialog({ title: "Rename Launch Set", inputValue: set.name, confirmLabel: "Rename", showInput: true });
  if (name === null) return;
  await changeLaunchSets("rename_launch_set", { id: set.id, name });
}

async function deleteLaunchSet(set: LaunchSet) {
  const confirmed = await buildDialog({
    title: "Delete Launch Set?",
    message: deleteSetMessage(set.name),
    confirmLabel: "Delete",
    showInput: false,
    safeDefault: true,
  });
  if (confirmed === null) return;
  await changeLaunchSets("delete_launch_set", { id: set.id });
}

let externalRefresh: number | null = null;

/**
 * Drive files saved in other apps, once settled (Rust records the versions).
 * The listing that shows one refreshes once per burst of changes.
 */
function onDriveChanges(changes: DriveChange[]) {
  if (!canReadPrivate(auth) || viewMode === "trash") return;
  const status = changeStatusText(changes);
  if (!changesTouchView(changes, { location: currentLocation, relativePath: currentPath, searching: searchResults !== null })) {
    if (status && statusEl) statusEl.textContent = status;
    return;
  }
  if (externalRefresh !== null) window.clearTimeout(externalRefresh);
  externalRefresh = window.setTimeout(() => {
    externalRefresh = null;
    void reloadCurrent().then((applied) => {
      if (applied && status && statusEl) statusEl.textContent = status;
      if (applied && selectedItem && changes.some((change) => change.relative_path === selectedItem?.relative_path)) {
        void showItemInfo(selectedItem);
      }
    });
  }, 250);
}

function setupShell() {
  const moreButton = document.querySelector<HTMLButtonElement>("#more-button");
  const moreMenu = document.querySelector<HTMLElement>("#more-menu");

  moreButton?.addEventListener("click", (event) => {
    event.stopPropagation();
    const open = !moreMenu?.classList.contains("visible");
    moreMenu?.classList.toggle("visible", open);
    moreButton.setAttribute("aria-expanded", String(open));
  });

  moreMenu?.addEventListener("click", (event) => {
    if ((event.target as Element).closest("button")) closeMoreMenu();
  });

  document.addEventListener("click", (event) => {
    if (!(event.target as Element).closest(".more-wrap")) closeMoreMenu();
  });

  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") closeMoreMenu();
  });

  void listen<DriveChange[]>("drive-items-changed", (event) => onDriveChanges(event.payload));
  document.querySelector("#close-open-with")?.addEventListener("click", closeOpenWithPanel);
  document.querySelector("#open-with-default")?.addEventListener("click", () => {
    const chosen = openWithChoose;
    closeOpenWithPanel();
    chosen?.(null);
  });
  document.querySelector("#more-launch-sets")?.addEventListener("click", () => void openLaunchSetsPanel());
  document.querySelector("#more-new-template")?.addEventListener("click", () => openTemplatePanel());
  document.querySelector("#close-template")?.addEventListener("click", closeTemplatePanel);
  document.querySelector("#template-draft")?.addEventListener("click", () => void draftTemplate());
  document.querySelector("#template-propose")?.addEventListener("click", () => void proposeTemplate());
  document.querySelector("#close-launch-sets")?.addEventListener("click", closeLaunchSetsPanel);
  document.querySelector("#more-chain")?.addEventListener("click", () => void openChainPanel());
  document.querySelector("#close-chain")?.addEventListener("click", () => document.querySelector("#chain-panel")?.classList.remove("visible"));
  document.querySelector("#chain-verify")?.addEventListener("click", () => void verifyChain());
  document.querySelector("#chain-export")?.addEventListener("click", () => void exportChainProof());
  document.querySelector<HTMLInputElement>("#anchor-enabled")?.addEventListener("change", (event) => {
    void setAnchoring((event.target as HTMLInputElement).checked);
  });
  document.querySelector("#anchor-now")?.addEventListener("click", () => void anchorNow());
  document.querySelector("#recovery-create")?.addEventListener("click", openRecoveryPanel);
  document.querySelector<HTMLInputElement>("#recovery-understand")?.addEventListener("change", (event) => {
    const show = document.querySelector<HTMLButtonElement>("#recovery-show");
    if (show) show.disabled = !(event.target as HTMLInputElement).checked;
  });
  document.querySelector("#recovery-show")?.addEventListener("click", () => void showRecoveryWords());
  document.querySelector("#recovery-written")?.addEventListener("click", () => void startRecoveryQuiz());
  document.querySelector("#recovery-confirm")?.addEventListener("click", () => void confirmRecoveryPhrase());
  document.querySelector("#recovery-cancel")?.addEventListener("click", () => void cancelRecoveryPhrase());
  document.querySelector("#identity-export-open")?.addEventListener("click", () => {
    const form = document.querySelector<HTMLElement>("#identity-export-form");
    if (form) form.hidden = !form.hidden;
  });
  document.querySelector("#identity-export")?.addEventListener("click", () => void exportBackupIdentity());
  for (const id of ["#backup-key-phrase", "#backup-key-password"]) {
    document.querySelector(id)?.addEventListener("change", () => renderBackupForm());
  }
  document.querySelector("#launch-set-new")?.addEventListener("click", () => void newLaunchSet());
  document.querySelector("#open-with-cancel")?.addEventListener("click", closeOpenWithPanel);

  document.querySelector("#more-new-folder")?.addEventListener("click", () => {
    void createFolder();
  });
  document.querySelector(".more-account")?.addEventListener("click", openAccountPanel);
  document.querySelector("#ask-button")?.addEventListener("click", openAiPanel);

  document.querySelector("#sidebar-search")?.addEventListener("click", () => {
    searchInput?.focus();
    searchInput?.select();
  });

  document.querySelector("#sidebar-projects")?.addEventListener("click", () => {
    void openProjectsShortcut();
  });

  document.querySelectorAll<HTMLButtonElement>(".tag-item").forEach((button) => {
    button.addEventListener("click", () => {
      void showTagFilter(button.dataset.tag ?? "");
    });
  });

  const collapsed = new Set(readCollapsedSections());

  document.querySelectorAll<HTMLElement>(".sidebar-section").forEach((section) => {
    const key = section.dataset.section ?? "";
    const heading = section.querySelector<HTMLButtonElement>(".sidebar-heading");

    const apply = (isCollapsed: boolean) => {
      section.classList.toggle("collapsed", isCollapsed);
      heading?.setAttribute("aria-expanded", String(!isCollapsed));
    };

    apply(collapsed.has(key));

    heading?.addEventListener("click", () => {
      const next = !section.classList.contains("collapsed");
      apply(next);
      if (next) collapsed.add(key);
      else collapsed.delete(key);
      writeCollapsedSections([...collapsed]);
    });
  });
}

function setupEvents() {
  setupProviderMenu();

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
      closeInspectorPanel();
    });

  document
    .querySelector("#close-version-history")
    ?.addEventListener("click", closeVersionHistoryPanel);

  document
    .querySelector("#version-history")
    ?.addEventListener("click", (event) => {
      if (event.target === event.currentTarget) closeVersionHistoryPanel();
    });

  document
    .querySelector("#close-fork-panel")
    ?.addEventListener("click", closeForkSheet);

  document.querySelector("#remote-drive")?.addEventListener("click", () => {
    if (statusEl) {
      statusEl.textContent =
        "Shared and remote drives use the ARXSHIP API. They are not part of this window yet.";
    }
  });

  setupShell();
  setupSettings();
  document.querySelector("#close-account-panel")?.addEventListener("click", closeAccountPanel);
  document.querySelector("#account-panel")?.addEventListener("click", (event) => {
    if (event.target === event.currentTarget) closeAccountPanel();
  });
  document.querySelector("#account-form")?.addEventListener("submit", (event) => {
    event.preventDefault();
    void submitAccount();
  });
  document.querySelector("#account-create")?.addEventListener("click", () => {
    // A new account starts from empty fields; nothing is carried over.
    clearAccountSecrets();
    createMessage("");
    showAccountView("create");
    renderPasswordHelp("create");
    const createName = document.querySelector("#create-name");
    if (createName instanceof HTMLInputElement) createName.focus();
  });
  document.querySelector("#account-create-form")?.addEventListener("submit", (event) => {
    event.preventDefault();
    void submitCreateAccount();
  });
  document.querySelector("#create-cancel")?.addEventListener("click", () => {
    clearAccountSecrets();
    showAccountView("signin");
  });
  for (const selector of ["#create-name", "#create-password", "#create-confirm"]) {
    document.querySelector(selector)?.addEventListener("input", () => renderPasswordHelp("create"));
  }
  document.querySelector("#account-sign-out")?.addEventListener("click", () => {
    void signOutAccount();
  });
  document.querySelector("#account-forgot")?.addEventListener("click", () => {
    // The rescue target is never taken from the sign-in form or the signed-in
    // account: it starts empty and must be typed.
    clearAccountSecrets();
    rescueMessage("");
    showAccountView("rescue");
    showRecoveryMethod();
    renderPasswordHelp("rescue");
    const rescueName = document.querySelector("#rescue-name");
    if (rescueName instanceof HTMLInputElement) rescueName.focus();
  });
  document.querySelector("#rescue-cancel")?.addEventListener("click", () => {
    clearAccountSecrets();
    showAccountView("signin");
  });
  for (const selector of ["#rescue-name", "#rescue-key", "#rescue-password", "#rescue-confirm"]) {
    document.querySelector(selector)?.addEventListener("input", () => renderPasswordHelp("rescue"));
  }
  for (const selector of ["#rescue-method-key", "#rescue-method-phrase", "#rescue-method-mac"]) {
    document.querySelector(selector)?.addEventListener("change", showRecoveryMethod);
  }
  document.querySelector("#account-rescue-form")?.addEventListener("submit", (event) => {
    event.preventDefault();
    reviewRescue();
  });
  document.querySelector("#rescue-confirm-go")?.addEventListener("click", () => {
    void submitRescue();
  });
  document.querySelector("#rescue-confirm-back")?.addEventListener("click", () => {
    pendingRescue = null;
    showAccountView("rescue");
  });
  document.querySelector("#recovery-saved")?.addEventListener("change", (event) => {
    const done = document.querySelector("#recovery-done");
    if (done instanceof HTMLButtonElement && event.target instanceof HTMLInputElement) {
      done.disabled = !event.target.checked;
    }
  });
  document.querySelector("#recovery-done")?.addEventListener("click", () => {
    if (recoveryKeyPending()) return;
    const created = recoveryKeyContext === "created";
    clearAccountSecrets();
    showAccountView("signin");
    if (created) closeAccountPanel();
  });
  // Typed passwords do not wait in an idle panel, and never outlive the page.
  document.querySelector("#account-panel")?.addEventListener("input", armSecretTimeout);
  window.addEventListener("pagehide", clearAccountSecrets);

  document
    .querySelector("#fork-panel")
    ?.addEventListener("click", (event) => {
      if (event.target === event.currentTarget) closeForkSheet();
    });

  document
    .querySelector("#search-input")
    ?.addEventListener("input", (event) => {
      const target = event.target as HTMLInputElement;

      if (!canReadPrivate(auth)) {
        showLockedPlace(currentLocation);
        return;
      }

      if (viewMode === "trash" && currentSearchScope() === "folder") {
        searchResults = null;
        renderTrashItems(target.value);
        return;
      }

      const query = target.value.trim();

      if (!query) {
        restoreCurrentListing();
        return;
      }

      void runSearch(query);
    });

  document
    .querySelector("#search-scope")
    ?.addEventListener("change", () => {
      const query = searchInput?.value.trim() ?? "";

      if (!query) return;

      if (!canReadPrivate(auth)) {
        showLockedPlace(currentLocation);
        return;
      }

      if (viewMode === "trash" && currentSearchScope() === "folder") {
        searchResults = null;
        renderTrashItems(query);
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
    syncAskToSelection();
    renderEmptyInspector();
  });

  document
    .querySelector("#ask-scope")
    ?.addEventListener("change", () => {
      updateAiContext();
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

      void showItemInfo(selectedItem);
    }

    if (
      keyboardEvent.metaKey &&
      !keyboardEvent.shiftKey &&
      keyboardEvent.key.toLowerCase() === "a" &&
      !isTyping &&
      !document.querySelector(".modal")
    ) {
      keyboardEvent.preventDefault();

      selectAllShown();
    }

    if (
      keyboardEvent.metaKey &&
      keyboardEvent.key === "Backspace" &&
      selectedItem &&
      !isTyping
    ) {
      keyboardEvent.preventDefault();

      // Moving many items at once is not offered: never move only one of them.
      if (currentSelection().paths.length > 1) {
        if (statusEl) statusEl.textContent = "Select one item to move it to Trash.";
        return;
      }

      void deleteSelectedItem();
    }
  });
}


/** `login` and `resume_session`: the session, its account, and its end. */
type AccountSession = SessionInfo;

function accountMessage(text: string): void {
  const message = document.querySelector("#account-message");
  if (message) message.textContent = text;
}

/** Display only: the signed-in name. Never used to choose a rescue target. */
let accountUsername = "";

/**
 * The one place the sign-in state changes. Every change is a new epoch:
 * private state from before is cleared first, so nothing of a previous
 * account or session is left, and late results of it are dropped.
 */
function applyAuth(next: AuthState): void {
  auth = next;
  accountUsername = next.username;
  const button = document.querySelector("#account-button");
  if (button) button.textContent = next.phase === "authenticated" ? next.username : "Sign in";

  clearPrivateState();
  scheduleExpiry();

  if (!canReadPrivate(next)) {
    renderLockedView(next.phase === "expired" ? SESSION_ENDED : next.phase === "loading" ? OPENING : SIGN_IN_TO_VIEW);
  }
}

/** Signed in, created an account, or switched account: start clean, then reload. */
function signIn(session: AccountSession): void {
  applyAuth(authenticate(auth, session));
  if (canReadPrivate(auth)) void reloadCurrent();
}

/** Signed out, or the session ended or was reset. */
function endSession(reason: "locked" | "expired"): void {
  applyAuth(lock(auth, reason));
}

function scheduleExpiry(): void {
  if (expiryTimer !== null) clearTimeout(expiryTimer);
  expiryTimer = null;
  const delay = expiryDelayMs(auth, Date.now());
  if (delay === null) return;
  const epoch = auth.epoch;
  // setTimeout cannot wait longer than ~24.8 days; sessions last 12 hours.
  expiryTimer = setTimeout(() => {
    if (auth.epoch === epoch && auth.phase === "authenticated") endSession("expired");
  }, Math.min(delay, 2_147_483_647));
}

/**
 * Forget everything private the window holds: listings, selections, search
 * results, tags, version views, Ask results, the Inspector (with its
 * workspace review and activity panels and agent action cards), and the
 * paths in Back/Forward history. Every in-flight request guard moves on.
 */
function clearPrivateState(): void {
  const empty = emptyPrivateState<FileSystemItem, TrashItem, TagId, ShownExtraction>();
  items = empty.items;
  selectedItem = empty.selectedItem;
  trashItems = empty.trashItems;
  selectedTrashItem = empty.selectedTrashItem;
  searchResults = empty.searchResults;
  driveTags = empty.driveTags;
  openTagPickerFor = empty.openTagPickerFor;
  // Selections and folder view settings belong to the session that read them.
  selection = EMPTY_SELECTION;
  groupBy = "none";
  groupByView = "";
  groupByRequest += 1;
  collapsedGroups.clear();
  versionStatusView = empty.versionStatusView;
  pendingAgentAction = empty.pendingAgentAction;
  extractionViews = empty.extractionViews;
  workspaceConflicts.clear();

  // Existing request guards, advanced so late results miss them too.
  beginNavigation(navigationSession);
  beginListingRefresh(navigationSession, history.current);
  beginVersionRequest(versionSession);
  beginVersionRequest(versionPreviewSession);
  beginForkRequest(forkSession);

  // Back/Forward hold private paths: keep only the place, at its top.
  rememberHistory({
    current: { location: currentLocation, relativePath: "" },
    back: [],
    forward: [],
  });

  if (searchInput) searchInput.value = "";
  if (documentListEl) documentListEl.innerHTML = "";
  renderEmptyInspector();
  closeVersionHistoryPanel();
  versionHistoryBody()?.replaceChildren();
  document.querySelector("#ai-question")?.remove();
  document.querySelector("#ai-result")?.remove();
  document.querySelector("#ai-extract-notice")?.remove();
  document.querySelector("#ai-panel")?.classList.remove("has-thread");
  const input = document.querySelector<HTMLInputElement>("#ai-input");
  const send = document.querySelector<HTMLButtonElement>("#ai-send");
  if (input) input.disabled = false;
  if (send) send.disabled = false;
  closeForkSheet();
  hideContextMenu();
  updateAiContext();
  updateNavigationUI();
}

const THIS_MAC_PLACES = ["Documents", "Downloads", "ARXSHIP Vault"];

/**
 * The locked Finder: the shell and sidebar stay; the place shows a sign-in
 * prompt and nothing private. This Mac shows only its three general places.
 */
function renderLockedView(message: string): void {
  viewMode = currentLocation === "trash" ? "trash" : "drive";
  updateNavigationUI();
  if (documentCountEl) documentCountEl.textContent = "";
  if (footerCountEl) footerCountEl.textContent = "";
  if (statusEl) statusEl.textContent = auth.phase === "loading" ? OPENING : message;
  if (!documentListEl) return;

  documentListEl.innerHTML = "";
  const panel = document.createElement("div");
  panel.className = "empty-state locked-state";
  panel.dataset.locked = auth.phase;

  const heading = document.createElement("h2");
  const note = document.createElement("p");

  if (auth.phase === "loading") {
    heading.textContent = OPENING;
    note.textContent = "Checking your sign-in.";
    panel.append(heading, note);
    documentListEl.appendChild(panel);
    return;
  }

  const place = currentLocation === "this-mac" ? "Files on This Mac" : locationLabel(currentLocation);
  heading.textContent = `${place} ${currentLocation === "this-mac" ? "are" : "is"} locked`;
  note.textContent = message;

  if (currentLocation === "this-mac") {
    const places = document.createElement("ul");
    places.className = "locked-places";
    for (const name of THIS_MAC_PLACES) {
      const entry = document.createElement("li");
      entry.textContent = name;
      places.appendChild(entry);
    }
    panel.appendChild(places);
  }

  const button = document.createElement("button");
  button.type = "button";
  button.className = "primary-button locked-sign-in";
  button.textContent = "Sign in";
  button.addEventListener("click", () => openAccountPanel());

  panel.prepend(heading, note);
  panel.appendChild(button);
  documentListEl.appendChild(panel);
}

/** Signed out: going to a place shows it locked, at its top, without a read. */
function showLockedPlace(location: LocationId): void {
  beginNavigation(navigationSession);
  rememberHistory({ current: { location, relativePath: "" }, back: [], forward: [] });
  searchResults = null;
  if (searchInput) searchInput.value = "";
  renderEmptyInspector();
  renderLockedView(auth.phase === "expired" ? SESSION_ENDED : SIGN_IN_TO_VIEW);
}

function openAccountPanel(): void {
  document.querySelector("#account-panel")?.classList.add("visible");
}

function closeAccountPanel(): void {
  // A recovery key must be acknowledged before it disappears for good.
  if (recoveryKeyPending()) return;
  document.querySelector("#account-panel")?.classList.remove("visible");
  clearAccountSecrets();
  showAccountView("signin");
}

type AccountView = "signin" | "create" | "rescue" | "confirm" | "key";

function showAccountView(view: AccountView): void {
  const sections: Record<AccountView, string> = {
    signin: "#account-form",
    create: "#account-create-form",
    rescue: "#account-rescue-form",
    confirm: "#account-rescue-confirm",
    key: "#account-recovery-key",
  };
  for (const [name, selector] of Object.entries(sections)) {
    const element = document.querySelector(selector);
    if (element instanceof HTMLElement) element.hidden = name !== view;
  }
}

function currentAccountView(): AccountView {
  for (const [view, selector] of [
    ["create", "#account-create-form"],
    ["rescue", "#account-rescue-form"],
    ["confirm", "#account-rescue-confirm"],
    ["key", "#account-recovery-key"],
  ] as const) {
    const element = document.querySelector(selector);
    if (element instanceof HTMLElement && !element.hidden) return view;
  }
  return "signin";
}

function recoveryKeyPending(): boolean {
  const view = document.querySelector("#account-recovery-key");
  const saved = document.querySelector("#recovery-saved");
  return view instanceof HTMLElement && !view.hidden && !(saved instanceof HTMLInputElement && saved.checked);
}

/** The rescue the user confirmed, built only from what was typed in the rescue form. */
let pendingRescue: RescueCommand | null = null;

/** Why the recovery key is on screen: a new account, or a reset. */
let recoveryKeyContext: "created" | "reset" = "reset";

const PASSWORD_FIELDS = [
  "#account-password",
  "#create-password",
  "#create-confirm",
  "#rescue-key",
  "#rescue-password",
  "#rescue-confirm",
];

/** Passwords, the rescue target, and the recovery key never stay in the page after use. */
function clearAccountSecrets(): void {
  pendingRescue = null;
  disarmSecretTimeout();
  for (const selector of [...PASSWORD_FIELDS, "#create-name", "#rescue-name"]) {
    const input = document.querySelector(selector);
    if (input instanceof HTMLInputElement) input.value = "";
  }
  const phraseInput = document.querySelector("#rescue-phrase");
  if (phraseInput instanceof HTMLTextAreaElement) phraseInput.value = "";
  const passphraseInput = document.querySelector("#rescue-passphrase");
  if (passphraseInput instanceof HTMLInputElement) passphraseInput.value = "";
  const methodKey = document.querySelector("#rescue-method-key");
  if (methodKey instanceof HTMLInputElement) methodKey.checked = true;
  const key = document.querySelector("#recovery-key-value");
  if (key) key.textContent = "";
  const saved = document.querySelector("#recovery-saved");
  if (saved instanceof HTMLInputElement) saved.checked = false;
  const done = document.querySelector("#recovery-done");
  if (done instanceof HTMLButtonElement) done.disabled = true;
  renderPasswordHelp("create");
  renderPasswordHelp("rescue");
}

/** Only the typed password fields; used after a failed attempt. */
function clearPasswordFields(): void {
  for (const selector of PASSWORD_FIELDS) {
    const input = document.querySelector(selector);
    if (input instanceof HTMLInputElement) input.value = "";
  }
  renderPasswordHelp("create");
  renderPasswordHelp("rescue");
}

/** Sets a form message and brings it into view (the sheet scrolls). */
function formMessage(selector: string, text: string): void {
  const message = document.querySelector(selector);
  if (!message) return;
  message.textContent = text;
  if (text && message instanceof HTMLElement) message.scrollIntoView({ block: "nearest" });
}

function rescueMessage(text: string): void {
  formMessage("#rescue-message", text);
}

function createMessage(text: string): void {
  formMessage("#create-message", text);
}

/** Typed secrets are cleared after a few idle minutes (never a shown recovery key). */
const SECRET_IDLE_MS = 3 * 60 * 1000;
let secretTimer: number | undefined;

function disarmSecretTimeout(): void {
  if (secretTimer !== undefined) window.clearTimeout(secretTimer);
  secretTimer = undefined;
}

function armSecretTimeout(): void {
  disarmSecretTimeout();
  secretTimer = window.setTimeout(() => {
    secretTimer = undefined;
    const view = currentAccountView();
    if (view === "key") return;
    pendingRescue = null;
    clearPasswordFields();
    if (view === "confirm") showAccountView("rescue");
    const notice = "For your security, the password fields were cleared.";
    if (view === "create") createMessage(notice);
    else if (view === "rescue" || view === "confirm") rescueMessage(notice);
    else accountMessage(notice);
  }, SECRET_IDLE_MS);
}

function inputValue(selector: string): string {
  const input = document.querySelector(selector);
  return input instanceof HTMLInputElement ? input.value : "";
}

function selectedRecoveryMethod(): RecoveryMethod {
  const checked = (id: string) => (document.querySelector(id) as HTMLInputElement | null)?.checked === true;
  if (checked("#rescue-method-mac")) return "mac";
  return checked("#rescue-method-phrase") ? "phrase" : "key";
}

function showRecoveryMethod(): void {
  const method = selectedRecoveryMethod();
  const keyField = document.querySelector("#rescue-key-field");
  if (keyField instanceof HTMLElement) keyField.hidden = method !== "key";
  const phraseField = document.querySelector("#rescue-phrase-field");
  if (phraseField instanceof HTMLElement) phraseField.hidden = method !== "phrase";
  const macNote = document.querySelector("#rescue-mac-note");
  if (macNote instanceof HTMLElement) macNote.hidden = method !== "mac";
  // A key or phrase typed before switching method is not kept.
  if (method !== "key") {
    const key = document.querySelector("#rescue-key");
    if (key instanceof HTMLInputElement) key.value = "";
  }
  if (method !== "phrase") {
    for (const id of ["#rescue-phrase", "#rescue-passphrase"]) {
      const field = document.querySelector(id) as HTMLInputElement | HTMLTextAreaElement | null;
      if (field) field.value = "";
    }
  }
  renderPasswordHelp("rescue");
}

/**
 * The live requirements, strength meter, and match hint under a new
 * password. Only met/unmet classes and fixed labels reach the page; the
 * password itself is never copied anywhere.
 */
function renderPasswordHelp(form: "create" | "rescue"): void {
  const password = inputValue(`#${form}-password`);
  const confirm = inputValue(`#${form}-confirm`);
  const name = inputValue(`#${form}-name`);

  const list = document.querySelector(`#${form}-checklist`);
  if (list) {
    list.replaceChildren(
      ...passwordChecklist(password, name).map((requirement) => {
        const item = document.createElement("li");
        item.className = requirement.met ? "met" : "";
        item.dataset.requirement = requirement.id;
        item.textContent = requirement.label;
        return item;
      }),
    );
  }

  const strength = passwordStrength(password, name);
  const meter = document.querySelector(`#${form}-strength`);
  if (meter instanceof HTMLElement) {
    meter.dataset.score = password.length === 0 ? "none" : String(strength.score);
    const label = meter.querySelector(".password-strength-label");
    if (label) label.textContent = strength.label;
  }

  const match = document.querySelector(`#${form}-match`);
  if (match) {
    match.textContent = confirm.length === 0 ? "" : confirm === password ? "Passwords match" : "Passwords do not match";
    match.className = confirm.length === 0 ? "password-match" : `password-match ${confirm === password ? "met" : "unmet"}`;
  }

  const submit = document.querySelector(`#${form}-submit`);
  if (submit instanceof HTMLButtonElement) {
    submit.disabled = newPasswordError(password, confirm, name) !== null;
  }
}

type AccountRescued = { username: string; recovery_key: string; sessions_revoked: number; audited: boolean; phrase?: boolean };
type AccountCreated = { recovery_key: string };

/** Shows a recovery key once, until the user confirms they saved it. */
function showRecoveryKey(key: string, context: "created" | "reset", intro: string): void {
  recoveryKeyContext = context;
  const value = document.querySelector("#recovery-key-value");
  if (value) value.textContent = key;
  const text = document.querySelector("#recovery-key-intro");
  if (text) text.textContent = intro;
  showAccountView("key");
}

/** Step 1: validate what was typed and show who exactly will be reset. */
function reviewRescue(): void {
  const name = document.querySelector("#rescue-name");
  const key = document.querySelector("#rescue-key");
  const password = document.querySelector("#rescue-password");
  const confirm = document.querySelector("#rescue-confirm");
  if (
    !(name instanceof HTMLInputElement) ||
    !(key instanceof HTMLInputElement) ||
    !(password instanceof HTMLInputElement) ||
    !(confirm instanceof HTMLInputElement)
  ) return;

  const phrase = (document.querySelector("#rescue-phrase") as HTMLTextAreaElement | null)?.value ?? "";
  const passphrase = (document.querySelector("#rescue-passphrase") as HTMLInputElement | null)?.value ?? "";
  const request = rescueRequest(name.value, password.value, confirm.value, selectedRecoveryMethod(), key.value, phrase, passphrase);
  if ("error" in request) {
    pendingRescue = null;
    rescueMessage(request.error);
    return;
  }

  const shown = rescueConfirmation(request, accountUsername);
  const target = document.querySelector("#rescue-confirm-name");
  const note = document.querySelector("#rescue-confirm-note");
  const method = document.querySelector("#rescue-confirm-method");
  const go = document.querySelector("#rescue-confirm-go");
  if (target) target.textContent = shown.target;
  if (note) note.textContent = shown.note;
  if (method) {
    method.textContent = request.command === "recover_with_key"
      ? "Your recovery key is checked first. It can be used only once."
      : request.command === "recover_with_phrase"
        ? "Your recovery phrase is checked first. It keeps working afterwards."
        : "macOS will name this account when it asks for Touch ID or your Mac password.";
  }
  if (go) go.textContent = request.command === "rescue_account" ? "Verify with Mac & Reset" : "Reset Account";
  pendingRescue = request;
  rescueMessage("");
  showAccountView("confirm");
}

/** Step 2: only the confirmed, typed target is sent. Rust resolves it and
 *  refuses an unknown name (generically) before a key is tried or macOS is asked. */
async function submitRescue(): Promise<void> {
  const request = pendingRescue;
  if (!request) {
    showAccountView("rescue");
    return;
  }

  const go = document.querySelector("#rescue-confirm-go");
  if (go instanceof HTMLButtonElement) go.disabled = true;
  const note = document.querySelector("#rescue-confirm-note");
  if (note) {
    note.textContent = request.command === "recover_with_phrase"
      ? "Checking the recovery phrase…"
      : request.command === "recover_with_key"
      ? "Checking the recovery key…"
      : "Waiting for macOS to verify the Mac owner…";
  }

  try {
    const rescued = await invoke<AccountRescued>(request.command, rescueArgs(request));
    clearAccountSecrets();

    if (rescued.phrase) {
      // The phrase still recovers this account: there is no new key to show.
      showAccountView("signin");
      accountMessage(
        rescued.audited
          ? `The password for ${rescued.username} was reset and it was signed out everywhere. Your recovery phrase still recovers this account. Sign in with your new password.`
          : `The password for ${rescued.username} was reset, but it could not be recorded in the audit log. Sign in with your new password.`,
      );
      if (recoveryEndsSession(auth, rescued.username)) endSession("locked");
      return;
    }

    if (!RECOVERY_KEY.test(rescued.recovery_key)) {
      showAccountView("rescue");
      rescueMessage("The password was reset, but the new recovery key could not be shown. Reset again with this Mac.");
      return;
    }

    showRecoveryKey(
      rescued.recovery_key,
      "reset",
      rescued.audited
        ? `The password for ${rescued.username} was reset and it was signed out everywhere. Your old recovery key no longer works.`
        : `The password for ${rescued.username} was reset, but it could not be recorded in the audit log.`,
    );
    accountMessage(`Password reset for ${rescued.username}. Sign in with your new password.`);
    // A reset ends every session of that account, including this window's.
    if (recoveryEndsSession(auth, rescued.username)) endSession("locked");
  } catch (error) {
    pendingRescue = null;
    clearPasswordFields();
    showAccountView("rescue");
    rescueMessage(errorText(error));
  } finally {
    if (go instanceof HTMLButtonElement) go.disabled = false;
  }
}

/** Startup's session step: the keychain session, if any. Settled by
 *  `startSession`, which bounds it and locks on failure. */
async function resumeAccount(): Promise<AccountSession> {
  return invoke<AccountSession>("resume_session");
}

/** Sign in with an existing account. The password field is cleared either way. */
async function submitAccount(): Promise<void> {
  const name = document.querySelector("#account-name");
  const password = document.querySelector("#account-password");
  if (!(name instanceof HTMLInputElement) || !(password instanceof HTMLInputElement)) return;
  const request = loginRequest(name.value, password.value);
  password.value = "";

  if ("error" in request) {
    accountMessage(request.error);
    return;
  }

  try {
    const session = await invoke<AccountSession>(request.command, {
      username: request.username,
      password: request.password,
    });
    signIn(session);
    accountMessage("");
    closeAccountPanel();
    if (offerIndexCleanupAfterSignIn) {
      offerIndexCleanupAfterSignIn = false;
      void cleanUpSearchIndex("after-restore");
    }
  } catch (error) {
    accountMessage(errorText(error));
  }
}

/** Create an account, sign in, then show its recovery key once. */
async function submitCreateAccount(): Promise<void> {
  const request = registerRequest(inputValue("#create-name"), inputValue("#create-password"), inputValue("#create-confirm"));
  if ("error" in request) {
    createMessage(request.error);
    return;
  }

  const submit = document.querySelector("#create-submit");
  if (submit instanceof HTMLButtonElement) submit.disabled = true;
  try {
    const created = await invoke<AccountCreated>(request.command, {
      username: request.username,
      password: request.password,
    });
    clearAccountSecrets();
    let signedIn = true;
    try {
      signIn(await invoke<AccountSession>("login", { username: request.username, password: request.password }));
    } catch {
      signedIn = false;
    }
    if (!RECOVERY_KEY.test(created.recovery_key)) {
      showAccountView("signin");
      accountMessage(`Account ${request.username} was created, but its recovery key could not be shown.`);
      return;
    }
    showRecoveryKey(
      created.recovery_key,
      "created",
      signedIn
        ? `Account ${request.username} was created and you are signed in.`
        : `Account ${request.username} was created. Sign in after saving your recovery key.`,
    );
  } catch (error) {
    clearPasswordFields();
    createMessage(errorText(error));
  } finally {
    renderPasswordHelp("create");
  }
}

async function signOutAccount(): Promise<void> {
  // Lock first: nothing private stays on screen while Rust signs out. Rust
  // signs out its own session, if any (phase 6); signing out twice is fine.
  endSession("locked");

  try {
    await invoke("logout");
  } catch (error) {
    accountMessage(errorText(error));
  }
}

/**
 * Startup: the shell and sidebar first, then the vault, then the session.
 * Nothing private is listed until the session has settled; no session, an
 * error, or a slow keychain settles locked, never a blank window.
 */
async function initializeVault(): Promise<void> {
  renderLockedView(OPENING);
  let vaultError = "";

  await startSession(() => auth, {
    initialize: async () => {
      try {
        await invoke<string>("initialize_vault");
      } catch (error) {
        console.error("[ARXSHIP] Vault error:", error);
        vaultError = `Vault error: ${errorText(error)}`;
        throw error;
      }
    },
    resume: resumeAccount,
    settle: (next) => applyAuth(next),
    reload: () => reloadCurrent(),
  });

  if (vaultError && statusEl) statusEl.textContent = vaultError;
}

// ------------------------------------------------------- Settings → Backup
// Rust opens the file dialogs and keeps the paths; the window sees file
// names, the manifest summary, and progress events only (commands/backup.rs).

type SettingsView = "overview" | "backup" | "restore" | "verify" | "confirm" | "progress" | "result";

let backupStatus: BackupStatus | null = null;
let backupTarget: BackupTarget | null = null;
/** Held only between Open Backup and Replace Vault, then cleared. */
let restorePassword = "";
/** L1-4: the phrase a restore was opened with, until it runs. */
let restorePhrase: { phrase: string; passphrase: string } | null = null;
let backupOperationRunning = false;
let offerIndexCleanupAfterSignIn = false;
let stopBackupProgress: UnlistenFn | null = null;

function showSettingsView(view: SettingsView): void {
  document.querySelectorAll<HTMLElement>("[data-settings-view]").forEach((element) => {
    element.hidden = element.dataset.settingsView !== view;
  });
}

function settingsText(selector: string, text: string): void {
  const element = document.querySelector(selector);
  if (element) element.textContent = text;
}

function clearBackupSecrets(): void {
  restorePassword = "";
  for (const id of ["#backup-password", "#backup-confirm", "#restore-password", "#verify-password"]) {
    const input = document.querySelector<HTMLInputElement>(id);
    if (input) input.value = "";
  }
  for (const id of ["#backup-acknowledge", "#restore-acknowledge"]) {
    const box = document.querySelector<HTMLInputElement>(id);
    if (box) box.checked = false;
  }
}

async function openSettingsPanel(): Promise<void> {
  document.querySelector("#settings-panel")?.classList.add("visible");
  if (!backupOperationRunning) showSettingsView("overview");
  await refreshBackupStatus();
}

function closeSettingsPanel(): void {
  // A running backup or restore keeps the sheet open: its progress is there.
  if (backupOperationRunning) return;
  clearBackupSecrets();
  document.querySelector("#settings-panel")?.classList.remove("visible");
}

async function refreshBackupStatus(): Promise<void> {
  const signedIn = canReadPrivate(auth);
  for (const id of ["#backup-start", "#restore-start", "#verify-start"]) {
    const button = document.querySelector<HTMLButtonElement>(id);
    if (button) button.disabled = !signedIn;
  }
  settingsText("#settings-message", signedIn ? "" : "Sign in to back up or restore this vault.");
  if (!signedIn) {
    backupStatus = null;
    renderBackupStatus();
    versionRetention = null;
    renderVersionRetention();
    return;
  }
  try {
    backupStatus = await invoke<BackupStatus>("vault_backup_status");
  } catch (error) {
    settingsText("#settings-message", errorText(error));
  }
  renderBackupStatus();
  await refreshVersionStorage();
  await refreshClaudeKey();
  await refreshClaudeBudget();
  await refreshAnchoring();
  await refreshRecoveryStatus();
}

type KeyStatus = { provider: string; configured: boolean; last4: string };

function claudeKeyText(status: KeyStatus | null): string {
  if (!status || !status.configured) return "Not configured. Ollama (on this Mac) stays the default model.";
  return `Key saved (ends in ${status.last4}). Not tested with the real Claude API yet.`;
}

function renderClaudeBudget(budget: AiBudget): void {
  const select = document.querySelector<HTMLSelectElement>("#claude-model");
  if (select && select.options.length === 0) {
    for (const model of CLAUDE_MODELS) select.add(new Option(model.name, model.id));
  }
  if (select) select.value = claudeModel(budget.model).id;
  const per = document.querySelector<HTMLInputElement>("#claude-per-request");
  const monthly = document.querySelector<HTMLInputElement>("#claude-monthly");
  if (per) per.value = budget.per_request_usd.toFixed(2);
  if (monthly) monthly.value = budget.monthly_usd.toFixed(2);
  settingsText("#claude-spent", budgetText(budget));
  settingsText(
    "#claude-prices",
    `${CLAUDE_MODELS.map(priceText).join(". ")}. Prices from Anthropic, checked ${PRICES_CHECKED}.`,
  );
}

async function refreshClaudeBudget(): Promise<void> {
  try {
    renderClaudeBudget(await invoke<AiBudget>("ai_budget_status"));
  } catch (error) {
    settingsText("#claude-spent", errorText(error));
  }
}

async function saveClaudeBudget(): Promise<void> {
  const per = document.querySelector<HTMLInputElement>("#claude-per-request")?.value ?? "";
  const monthly = document.querySelector<HTMLInputElement>("#claude-monthly")?.value ?? "";
  const model = document.querySelector<HTMLSelectElement>("#claude-model")?.value ?? CLAUDE_MODELS[0].id;
  const limits = checkLimits(per, monthly);
  if ("error" in limits) {
    settingsText("#claude-budget-message", limits.error);
    return;
  }
  try {
    renderClaudeBudget(
      await invoke<AiBudget>("set_ai_budget", { perRequestUsd: limits.perRequest, monthlyUsd: limits.monthly, model }),
    );
    settingsText("#claude-budget-message", "Saved.");
  } catch (error) {
    settingsText("#claude-budget-message", errorText(error));
  }
}

async function refreshClaudeKey(): Promise<void> {
  try {
    const status = await invoke<KeyStatus>("provider_key_status", { provider: "claude" });
    settingsText("#claude-key-status", claudeKeyText(status));
  } catch (error) {
    settingsText("#claude-key-status", errorText(error));
  }
}

/** The key goes to Rust (keychain) and is cleared from the field at once. */
async function saveClaudeKey(): Promise<void> {
  const input = document.querySelector<HTMLInputElement>("#claude-key");
  if (!input) return;
  const key = input.value.trim();
  input.value = "";
  settingsText("#claude-key-message", "");
  if (!key) return;
  try {
    const status = await invoke<KeyStatus>("save_provider_key", { provider: "claude", key });
    settingsText("#claude-key-status", claudeKeyText(status));
  } catch (error) {
    settingsText("#claude-key-message", errorText(error));
  }
  void refreshProviders();
}

async function clearClaudeKey(): Promise<void> {
  try {
    const status = await invoke<KeyStatus>("clear_provider_key", { provider: "claude" });
    settingsText("#claude-key-status", claudeKeyText(status));
    if (selectedProvider === "claude") selectedProvider = "ollama";
  } catch (error) {
    settingsText("#claude-key-message", errorText(error));
  }
  void refreshProviders();
}

let versionRetention: VersionRetention | null = null;

/**
 * Read-only: the space versions use and what Clean Up would remove. Opening
 * Settings never removes anything.
 */
async function refreshVersionStorage(): Promise<void> {
  settingsText("#version-storage", "Checking versions…");
  try {
    versionRetention = await privateInvoke<VersionRetention>("version_retention");
    renderVersionRetention();
  } catch (error) {
    versionRetention = null;
    renderVersionRetention();
    settingsText("#version-storage", errorText(error));
  }
}

function renderVersionRetention(): void {
  const retention = versionRetention;
  settingsText("#version-retention", retention ? versionRetentionText(retention) : "");
  settingsText("#version-storage", retention ? versionStorageText(retention) : "");
  settingsText("#version-preview", retention ? retentionPreviewText(retention) : "");
  settingsText("#version-auto-text", retention ? autoCleanupText(retention) : "");
  const cleanup = document.querySelector<HTMLButtonElement>("#version-cleanup");
  if (cleanup) cleanup.disabled = !retention || !canCleanUp(retention);
  const auto = document.querySelector<HTMLInputElement>("#version-auto-cleanup");
  if (auto) {
    auto.disabled = !retention;
    auto.checked = retention?.auto_cleanup ?? false;
  }
}

/** The only way old versions are removed by hand: shown first, confirmed, permanent. */
async function cleanUpOldVersions(): Promise<void> {
  const retention = versionRetention;
  if (!retention || !canCleanUp(retention)) return;
  const confirmed = await buildDialog({
    title: "Clean up old versions?",
    message: cleanupConfirmText(retention),
    confirmLabel: "Remove Versions",
    showInput: false,
    safeDefault: true,
  });
  if (confirmed === null) return;
  try {
    const done = await invoke<{ removed_versions: number; removed_bytes: number }>("clean_up_versions", {
      expectedVersions: retention.removable_versions,
      expectedBytes: retention.removable_bytes,
    });
    settingsText("#settings-message", cleanupDoneText(done.removed_versions, done.removed_bytes));
  } catch (error) {
    settingsText("#settings-message", errorText(error));
  }
  await refreshVersionStorage();
}

async function setAutoCleanup(enabled: boolean): Promise<void> {
  try {
    await invoke("set_version_auto_cleanup", { enabled });
  } catch (error) {
    settingsText("#settings-message", errorText(error));
  }
  await refreshVersionStorage();
}

function renderBackupStatus(): void {
  const now = new Date();
  const banner = document.querySelector<HTMLElement>("#backup-banner");
  const reminder = backupStatus ? backupBanner(backupStatus, now) : null;
  if (banner) {
    banner.hidden = reminder === null;
    banner.textContent = reminder ?? "";
  }
  settingsText("#backup-last", backupStatus ? lastBackupText(backupStatus, now) : "");
  const list = document.querySelector("#backup-old-vaults");
  if (list) list.innerHTML = backupStatus ? previousVaultsMarkup(backupStatus.previous) : "";
}

async function deleteOldVault(index: number): Promise<void> {
  const vault = backupStatus?.previous[index];
  if (!vault) return;
  const confirmed = await buildDialog({
    title: "Delete this earlier vault?",
    message: deleteOldVaultMessage(vault),
    confirmLabel: "Delete Permanently",
    showInput: false,
    safeDefault: true,
  });
  if (confirmed === null) return;
  try {
    await invoke("delete_previous_vault", { name: vault.name });
    settingsText("#settings-message", "The earlier vault was deleted.");
  } catch (error) {
    settingsText("#settings-message", errorText(error));
  }
  await refreshBackupStatus();
}

async function beginBackup(): Promise<void> {
  try {
    const target = await invoke<BackupTarget | null>("choose_backup_destination");
    if (!target) return;
    backupTarget = target;
  } catch (error) {
    settingsText("#settings-message", errorText(error));
    return;
  }
  clearBackupSecrets();
  settingsText("#backup-file-name", backupTarget.file_name);
  settingsText("#backup-form-message", "");
  // L1-4: with a recovery phrase, backups go to it by default.
  const phraseReady = await invoke<RecoveryStatus>("recovery_phrase_status")
    .then((status) => status.configured)
    .catch(() => false);
  const choice = document.querySelector<HTMLElement>("#backup-key-choice");
  if (choice) choice.hidden = !phraseReady;
  const usePhrase = document.querySelector<HTMLInputElement>("#backup-key-phrase");
  if (usePhrase) usePhrase.checked = phraseReady;
  const usePassword = document.querySelector<HTMLInputElement>("#backup-key-password");
  if (usePassword) usePassword.checked = !phraseReady;
  showSettingsView("backup");
  renderBackupForm();
  document.querySelector<HTMLInputElement>("#backup-password")?.focus();
}

/** L1-4: the backup goes to the recovery phrase (chosen and available). */
function backupUsesPhrase(): boolean {
  const choice = document.querySelector<HTMLElement>("#backup-key-choice");
  return Boolean(choice && !choice.hidden && document.querySelector<HTMLInputElement>("#backup-key-phrase")?.checked);
}

function renderBackupForm(): void {
  const fields = document.querySelector<HTMLElement>("#backup-password-fields");
  if (fields) fields.hidden = backupUsesPhrase();
  const password = inputValue("#backup-password");
  const confirm = inputValue("#backup-confirm");
  const acknowledged = document.querySelector<HTMLInputElement>("#backup-acknowledge")?.checked ?? false;

  document.querySelector("#backup-checklist")?.replaceChildren(
    ...passwordChecklist(password, "").map((requirement) => {
      const item = document.createElement("li");
      item.className = requirement.met ? "met" : "";
      item.dataset.requirement = requirement.id;
      item.textContent = requirement.label;
      return item;
    }),
  );
  const meter = document.querySelector<HTMLElement>("#backup-strength");
  if (meter) {
    const strength = passwordStrength(password, "");
    meter.dataset.score = password.length === 0 ? "none" : String(strength.score);
    const label = meter.querySelector(".password-strength-label");
    if (label) label.textContent = strength.label;
  }
  const match = document.querySelector("#backup-match");
  if (match) {
    match.textContent = confirm.length === 0 ? "" : confirm === password ? "Passwords match" : "Passwords do not match";
    match.className = confirm.length === 0 ? "password-match" : `password-match ${confirm === password ? "met" : "unmet"}`;
  }

  const view = backupFormView({
    password,
    confirm,
    acknowledged,
    target: backupTarget ?? { file_name: "", same_volume: false },
  });
  const warning = document.querySelector<HTMLElement>("#backup-same-volume");
  if (warning) {
    warning.hidden = view.warning === null;
    warning.textContent = view.warning ?? "";
  }
  const phrase = backupUsesPhrase();
  settingsText("#backup-form-message", phrase ? "" : (view.error ?? ""));
  const submit = document.querySelector<HTMLButtonElement>("#backup-submit");
  // To the recovery phrase: nothing to type.
  if (submit) submit.disabled = phrase ? false : !view.canStart;
}

function setSettingsClosable(closable: boolean): void {
  const close = document.querySelector<HTMLButtonElement>("#close-settings-panel");
  if (close) close.disabled = !closable;
}

async function watchBackupProgress(operation: BackupProgress["operation"]): Promise<void> {
  backupOperationRunning = true;
  setSettingsClosable(false);
  const first = operation === "backup" ? "snapshot" : "verifying";
  renderBackupProgress({ operation, stage: first, done: 0, total: 0, can_cancel: true });
  const cancel = document.querySelector<HTMLButtonElement>("#backup-progress-cancel");
  if (cancel) cancel.textContent = "Cancel";
  showSettingsView("progress");
  stopBackupProgress = await listen<BackupProgress>("vault-backup-progress", (event) => {
    if (event.payload.operation === operation) renderBackupProgress(event.payload);
  });
}

function renderBackupProgress(event: BackupProgress): void {
  const view = progressView(event);
  settingsText("#backup-progress-step", `Step ${view.step} of ${view.steps}`);
  settingsText("#backup-progress-label", view.percent === null ? view.label : `${view.label} — ${view.percent}%`);
  const fill = document.querySelector<HTMLElement>("#backup-progress-fill");
  fill?.parentElement?.classList.toggle("indeterminate", view.percent === null);
  if (fill) fill.style.width = view.percent === null ? "" : `${view.percent}%`;
  const cancel = document.querySelector<HTMLButtonElement>("#backup-progress-cancel");
  if (cancel && cancel.textContent !== "Cancelling…") cancel.disabled = !view.canCancel;
}

function endBackupProgress(): void {
  stopBackupProgress?.();
  stopBackupProgress = null;
  backupOperationRunning = false;
  setSettingsClosable(true);
}

function showBackupResult(text: string): void {
  settingsText("#backup-result-message", text);
  showSettingsView("result");
}

function wasCancelled(error: unknown): boolean {
  return typeof error === "object" && error !== null && (error as { code?: unknown }).code === "cancelled";
}

function showBackupWarning(text: string | null): void {
  const warning = document.querySelector<HTMLElement>("#backup-result-warning");
  if (!warning) return;
  warning.textContent = text ?? "";
  warning.hidden = text === null;
}

async function runBackup(): Promise<void> {
  const usePhrase = backupUsesPhrase();
  const password = usePhrase ? "" : inputValue("#backup-password");
  const target = backupTarget;
  clearBackupSecrets();
  if (!target) return;
  await watchBackupProgress("backup");
  showBackupWarning(null);
  try {
    const summary = await invoke<{ files: number; bytes: number; skipped_outside_links?: number }>("start_vault_backup", { password, usePhrase });
    const saved = `Backup saved as ${target.file_name}: ${summary.files} files, ${formatBackupBytes(summary.bytes)}.`;
    showBackupResult(target.same_volume ? `${saved} It is on this Mac's disk: also keep a copy elsewhere.` : saved);
    showBackupWarning(skippedLinksWarning(summary.skipped_outside_links));
  } catch (error) {
    showBackupResult(wasCancelled(error) ? "Backup cancelled. Nothing was saved." : errorText(error));
  } finally {
    endBackupProgress();
    void refreshBackupStatus();
  }
}

async function beginRestore(): Promise<void> {
  let name: string | null;
  try {
    name = await invoke<string | null>("choose_backup_file");
  } catch (error) {
    settingsText("#settings-message", errorText(error));
    return;
  }
  if (!name) return;
  clearBackupSecrets();
  settingsText("#restore-file-name", name);
  settingsText("#restore-form-message", "");
  showSettingsView("restore");
  document.querySelector<HTMLInputElement>("#restore-password")?.focus();
}

// Settings → Verify backup…: read-only. Its file is held in its own slot in
// Rust (never Restore's), and the password is cleared as soon as it is sent.
async function beginVerify(): Promise<void> {
  let name: string | null;
  try {
    name = await invoke<string | null>("choose_verify_file");
  } catch (error) {
    settingsText("#settings-message", errorText(error));
    return;
  }
  if (!name) return;
  clearBackupSecrets();
  settingsText("#verify-file-name", name);
  settingsText("#verify-message", "");
  const result = document.querySelector<HTMLElement>("#verify-result");
  if (result) {
    result.hidden = true;
    result.replaceChildren();
  }
  showSettingsView("verify");
  document.querySelector<HTMLInputElement>("#verify-password")?.focus();
}

/** L1-4: the typed recovery phrase (and passphrase) of a form, cleared at once. */
function takePhrase(prefix: string): { phrase: string; passphrase: string } {
  const phraseInput = document.querySelector<HTMLTextAreaElement>(`#${prefix}-phrase`);
  const passInput = document.querySelector<HTMLInputElement>(`#${prefix}-passphrase`);
  const taken = { phrase: phraseInput?.value.trim() ?? "", passphrase: passInput?.value ?? "" };
  if (phraseInput) phraseInput.value = "";
  if (passInput) passInput.value = "";
  return taken;
}

async function runVerify(): Promise<void> {
  const { phrase, passphrase } = takePhrase("verify");
  const password = phrase ? "" : inputValue("#verify-password");
  if (!phrase && password.length === 0) return;
  const input = document.querySelector<HTMLInputElement>("#verify-password");
  if (input) input.value = "";
  const submit = document.querySelector<HTMLButtonElement>("#verify-submit");
  if (submit) submit.disabled = true;
  const result = document.querySelector<HTMLElement>("#verify-result");
  if (result) result.hidden = true;
  settingsText("#verify-message", VERIFY_RUNNING);
  try {
    const verified = await invoke<BackupPreview>("verify_backup_file", phrase ? { password, phrase, passphrase } : { password });
    settingsText("#verify-message", VERIFY_OK);
    if (result) {
      result.replaceChildren(
        ...verifyRows(verified).map(([label, value]) => {
          const row = document.createElement("div");
          row.className = "backup-row";
          const name = document.createElement("span");
          name.textContent = label;
          const shown = document.createElement("strong");
          shown.textContent = value;
          row.append(name, shown);
          return row;
        }),
      );
      result.hidden = false;
    }
  } catch (error) {
    settingsText("#verify-message", verifyFailure(error));
  } finally {
    if (submit) submit.disabled = false;
  }
}

async function openBackupForRestore(): Promise<void> {
  const { phrase, passphrase } = takePhrase("restore");
  const password = phrase ? "" : inputValue("#restore-password");
  if (!phrase && password.length === 0) return;
  settingsText("#restore-form-message", "Opening the backup…");
  try {
    const preview = await invoke<BackupPreview>("inspect_backup", phrase ? { password, phrase, passphrase } : { password });
    restorePassword = password;
    restorePhrase = phrase ? { phrase, passphrase } : null;
    const input = document.querySelector<HTMLInputElement>("#restore-password");
    if (input) input.value = "";
    const box = document.querySelector("#restore-preview");
    if (box) box.innerHTML = previewMarkup(preview);
    settingsText("#restore-consequence", restoreConsequence());
    const acknowledge = document.querySelector<HTMLInputElement>("#restore-acknowledge");
    if (acknowledge) acknowledge.checked = false;
    const submit = document.querySelector<HTMLButtonElement>("#restore-submit");
    if (submit) submit.disabled = true;
    showSettingsView("confirm");
  } catch (error) {
    settingsText("#restore-form-message", errorText(error));
  }
}

async function runRestore(): Promise<void> {
  const password = restorePassword;
  const phrase = restorePhrase;
  restorePhrase = null;
  clearBackupSecrets();
  await watchBackupProgress("restore");
  try {
    await invoke("start_vault_restore", phrase ? { password, ...phrase } : { password });
    endBackupProgress();
    closeSettingsPanel();
    // The restored vault has no sessions: back to sign-in.
    endSession("locked");
    // After the next sign-in, offer to clean the index of accounts the
    // restored vault no longer has (counted first, then confirmed).
    offerIndexCleanupAfterSignIn = true;
    openAccountPanel();
    accountMessage("The vault was restored. Sign in with an account from the backup.");
  } catch (error) {
    endBackupProgress();
    showBackupResult(wasCancelled(error) ? "Restore cancelled. The vault was not changed." : errorText(error));
    void refreshBackupStatus();
  }
}

/**
 * Count Ask index rows of accounts this vault no longer has, show the
 * count, and remove exactly those only after the user confirms. Offered
 * after a restore (once signed in again) and from Settings; never automatic.
 */
async function cleanUpSearchIndex(context: "settings" | "after-restore"): Promise<void> {
  const say = (text: string) => {
    settingsText("#index-cleanup-message", text);
    // After a restore the Settings sheet is closed: report in the status line.
    if (context === "after-restore" && text && statusEl) statusEl.textContent = text;
  };
  say(context === "settings" ? "Counting…" : "");
  let counted: IndexReply;
  try {
    counted = await invoke<IndexReply>("index_orphans_count");
  } catch (error) {
    if (context === "settings") say(errorText(error));
    return;
  }
  const problem = indexReplyError(counted);
  if (problem || !isOrphanCounts(counted.body)) {
    if (context === "settings") say(problem ?? "The search index answered unexpectedly.");
    return;
  }
  const counts = counted.body;
  if (!hasOrphans(counts)) {
    if (context === "settings") say("The search index has nothing to clean up.");
    return;
  }
  say("");
  const confirmed = await buildDialog({
    title: context === "after-restore" ? "Clean up the search index after the restore?" : "Clean up the search index?",
    message: orphanConfirmMessage(counts),
    confirmLabel: "Clean Up",
    showInput: false,
    safeDefault: true,
  });
  if (confirmed === null) return;
  try {
    const reply = await invoke<IndexReply>("index_orphans_cleanup", { ...counts });
    const failure = indexReplyError(reply);
    say(failure ?? `Removed ${counts.documents} ${counts.documents === 1 ? "document" : "documents"} from the search index.`);
  } catch (error) {
    say(errorText(error));
  }
}

function setupSettings(): void {
  document.querySelector("#more-settings")?.addEventListener("click", () => void openSettingsPanel());
  document.querySelector("#version-cleanup")?.addEventListener("click", () => void cleanUpOldVersions());
  document.querySelector("#claude-key-save")?.addEventListener("click", () => void saveClaudeKey());
  document.querySelector("#claude-key-clear")?.addEventListener("click", () => void clearClaudeKey());
  document.querySelector("#claude-budget-save")?.addEventListener("click", () => void saveClaudeBudget());
  document.querySelector<HTMLInputElement>("#version-auto-cleanup")?.addEventListener("change", (event) => {
    void setAutoCleanup((event.target as HTMLInputElement).checked);
  });

  // Group By changes only by a click on one of its menu items.
  const groupByButton = document.querySelector<HTMLButtonElement>("#group-by");
  const groupByMenu = document.querySelector<HTMLElement>("#group-by-menu");
  groupByButton?.addEventListener("click", (event) => {
    event.stopPropagation();
    const open = !groupByMenu?.classList.contains("visible");
    groupByMenu?.classList.toggle("visible", open);
    groupByButton.setAttribute("aria-expanded", String(open));
  });
  groupByMenu?.addEventListener("click", (event) => {
    const option = (event.target as Element).closest<HTMLButtonElement>("[data-group-by]");
    if (!option || option.disabled) return;
    closeGroupByMenu();
    void changeGroupBy(option.dataset.groupBy ?? "");
  });
  document.addEventListener("click", (event) => {
    if (!(event.target as Element).closest(".group-by-wrap")) closeGroupByMenu();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape") closeGroupByMenu();
  });
  document.querySelector("#close-settings-panel")?.addEventListener("click", closeSettingsPanel);
  document.querySelector("#settings-panel")?.addEventListener("click", (event) => {
    if (event.target === event.currentTarget) closeSettingsPanel();
  });
  document.querySelector("#backup-start")?.addEventListener("click", () => void beginBackup());
  document.querySelector("#restore-start")?.addEventListener("click", () => void beginRestore());
  document.querySelector("#verify-start")?.addEventListener("click", () => void beginVerify());
  document.querySelector("#verify-form")?.addEventListener("submit", (event) => {
    event.preventDefault();
    void runVerify();
  });
  document.querySelector("#backup-form")?.addEventListener("input", renderBackupForm);
  document.querySelector("#backup-form")?.addEventListener("change", renderBackupForm);
  document.querySelector("#backup-form")?.addEventListener("submit", (event) => {
    event.preventDefault();
    void runBackup();
  });
  document.querySelector("#restore-form")?.addEventListener("submit", (event) => {
    event.preventDefault();
    void openBackupForRestore();
  });
  document.querySelector("#restore-acknowledge")?.addEventListener("change", (event) => {
    const submit = document.querySelector<HTMLButtonElement>("#restore-submit");
    if (submit) submit.disabled = !(event.target as HTMLInputElement).checked;
  });
  document.querySelector("#restore-submit")?.addEventListener("click", () => void runRestore());
  for (const id of ["#backup-cancel-form", "#restore-cancel-form", "#restore-back", "#backup-result-done", "#verify-cancel-form"]) {
    document.querySelector(id)?.addEventListener("click", () => {
      clearBackupSecrets();
      showSettingsView("overview");
    });
  }
  document.querySelector("#backup-progress-cancel")?.addEventListener("click", (event) => {
    const button = event.currentTarget as HTMLButtonElement;
    button.disabled = true;
    button.textContent = "Cancelling…";
    void invoke("cancel_vault_operation");
  });
  document.querySelector("#index-cleanup")?.addEventListener("click", () => void cleanUpSearchIndex("settings"));
  document.querySelector("#backup-old-vaults")?.addEventListener("click", (event) => {
    const button = (event.target as Element).closest<HTMLButtonElement>("[data-old-vault]");
    if (button) void deleteOldVault(Number(button.dataset.oldVault));
  });
}

window.addEventListener("DOMContentLoaded", () => {
  documentListEl = document.querySelector("#document-list");
  statusEl = document.querySelector("#status");
  documentCountEl = document.querySelector("#document-count");
  footerCountEl = document.querySelector("#footer-count");
  searchInput = document.querySelector("#search-input");

  setupWindowControls();
  setupEvents();
  setupDragAndDrop();
  void initializeVault();
});
