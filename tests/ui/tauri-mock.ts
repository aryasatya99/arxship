/**
 * Runs in the page before the app: stands in for Tauri's IPC. Commands are
 * answered from `window.__mock`; events reach `listen()` handlers through
 * `window.__mock.emit`. A progress run can pause at a step until the test
 * calls `window.__mock.release()`.
 *
 * Ask streaming: `ask_chat_stream` plays `state.askScripts[n]` for the n-th
 * question through its Tauri channel. A `{ pause: true }` step waits for
 * `window.__mock.releaseAsk()`. Like Rust, a newer question or
 * `ask_cancel` stops the one in flight, unless `state.askKeepsSending`
 * (to prove the window drops a replaced question's events itself).
 *
 * ARXSHIP Drive is a small in-memory tree (`state.drive`, folder path ->
 * children). `state.listDelay[path]` and `state.searchDelay[query]` slow a
 * listing or a search down (milliseconds); `state.failNext[command]` makes
 * that command's next call throw the given Rust error.
 */
export function installTauriMock(): void {
  type Call = { cmd: string; args: Record<string, unknown> };
  const callbacks = new Map<number, (payload: unknown) => void>();
  const listeners: { event: string; handler: number; id: number }[] = [];
  let nextId = 1;
  let release: (() => void) | null = null;
  let cancelled = false;
  const calls: Call[] = [];
  type AskStep = { event: unknown } | { pause: true } | { sleep: number } | { refuse: { status: number; body: unknown } };
  type AskRun = { id: number; cancelled: boolean; release: (() => void) | null };
  const askRuns: AskRun[] = [];
  let askCount = 0;
  const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
  const day = 24 * 60 * 60 * 1000;
  const now = Date.now();

  const emit = (event: string, payload: unknown) => {
    for (const listener of listeners.filter((entry) => entry.event === event)) {
      callbacks.get(listener.handler)?.({ event, id: listener.id, payload });
    }
  };
  const pause = () => new Promise<void>((resolve) => (release = resolve));
  const progress = (operation: string, stage: string, done: number, total: number) =>
    emit("vault-backup-progress", { operation, stage, done, total, can_cancel: stage !== "replacing" });

  /** L1: the only phrase the mock accepts (a public BIP39 test vector). */
  const TEST_PHRASE = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";
  const state = {
    status: {
      last_backup_utc: new Date(now - 10 * day).toISOString(),
      file_name: "ARXSHIP-2026-10-12.arxbackup",
      previous: [{ name: "ARXSHIP-Vault.before-restore-20261001T080000Z", created_utc: "2026-10-01T08:00:00Z", bytes: 12_400_000 }],
    },
    pauseBackupAt: "writing" as string | null,
    pauseRestoreAt: "replacing" as string | null,
    restorePassword: "harbor-Lamp-5826-quiet",
    verifyFile: "ARXSHIP-2026-10-23.arxbackup" as string | null,
    verifyCorrupt: false,
    /** Links out of the vault a backup left out (Rust counts, never names them). */
    skippedLinks: 0,
    /** PDF/DOCX in an Ask scope without extracted text. */
    unextracted: [] as { location: string; relative_path: string; name: string }[],
    extractFails: [] as string[],
    orphans: { users: 1, documents: 2, chunks: 5 },
    /** Answer the index calls as the API does when the vault cannot be read. */
    vaultUnreadable: false,
    askScripts: [] as AskStep[][],
    askKeepsSending: false,
    drive: null as unknown,
    failNext: null as unknown,
    listDelay: null as unknown,
    searchDelay: null as unknown,
    trash: null as unknown,
    /** Version History space and clean-up preview (`version_retention`). */
    retention: {
      files: 3, versions: 7, bytes: 2_400_000, removable_versions: 2, removable_blobs: 2, removable_bytes: 600_000,
      blocked: "", auto_cleanup: false, auto_since_unix: 0, max_versions: 50, max_age_days: 30,
    },
    failNextAfter: null as number | null,
    officeFails: false,
    /** The Claude key Rust would hold in the keychain ("" = none). */
    claudeKey: "",
    /** The audit chain Rust keeps (B3), newest first, and its check. */
    chain: [
      { n: 2, time: "2026-10-27T10:05:00Z", hash: "a1b2c3d4e5f6", mutation: "rename", result: "success", anchor: "Local only", path: "readme.txt" },
      { n: 1, time: "2026-10-27T10:04:00Z", hash: "0f0f0f0f0f0f", mutation: "create_folder", result: "success", anchor: "Local only", path: "Projects" },
      { n: 0, time: "2026-10-27T10:00:00Z", hash: "ffffffffffff", mutation: "chain_genesis", result: "", anchor: "Local only", path: "" },
    ],
    chainReport: {
      ok: true, blocks: 3, head: "ab".repeat(32), problem: null as null | { block: number; reason: string }, key_changes: [] as number[], cross_signed: [] as number[],
      message: "Chain verified: 3 blocks, every signature and link checked, the audit log matches.",
    },
    /** L1: the recovery phrase (a TEST phrase; nothing real). */
    recovery: { configured: false, passphrase: false, created: 0, verifier: "" },
    /** Anchoring in Bitcoin (B3 stage 2): off until turned on. */
    anchoring: {
      enabled: false,
      message: "",
      calendars: ["https://alice.btc.calendar.opentimestamps.org", "https://bob.btc.calendar.opentimestamps.org", "https://finney.calendar.eternitywall.com"],
      explorers: ["https://mempool.space", "https://blockstream.info"],
      anchors: [] as { head: number; status: string; created: number; reason: string; calendars: number; last_error: string }[],
    },
    /** The Claude limits and this month's spending Rust keeps in the vault. */
    aiBudget: { per_request_usd: 0.5, monthly_usd: 10, model: "claude-sonnet-5-5", month: "2026-10", spent_usd: 1.25 },
    /** Launch Sets: items hold path, bundle id, and status ("available", "in_trash", "missing"). */
    launchSets: [] as { id: string; name: string; items: { relative_path: string; bundle_id: string; status: string; kind: string }[] }[],
    /** Apps installed for Launch Sets, by bundle id. */
    installedApps: {
      "com.apple.Preview": "Preview",
      "com.microsoft.VSCode": "Visual Studio Code",
      "com.example.cloudai": "Cloud Helper",
    } as Record<string, string>,
    /** Drive tags by path, as `drive_tag_map` answers. */
    tags: {} as Record<string, string[]>,
    /** Group By per folder view, keyed "location:path". */
    views: {} as Record<string, string>,
  };
  type Entry = { name: string; kind: "folder" | "file"; size_bytes: number; modified_unix?: number };
  const drive: Record<string, Entry[]> = {
    "": [
      { name: "Projects", kind: "folder", size_bytes: 0 },
      { name: "Notes", kind: "folder", size_bytes: 0 },
      { name: "readme.txt", kind: "file", size_bytes: 120 },
    ],
    Projects: [
      { name: "brief.txt", kind: "file", size_bytes: 300 },
      { name: "plan.md", kind: "file", size_bytes: 512 },
    ],
    Notes: [{ name: "todo.txt", kind: "file", size_bytes: 40 }],
  };
  const trash: { name: string; location: string; original_path: string; kind: "folder" | "file"; size_bytes: number; modified_unix: number }[] = [];
  const failNext: Record<string, { code: string; message: string }> = {};
  const listDelay: Record<string, number> = {};
  const searchDelay: Record<string, number> = {};
  const join = (parent: string, name: string) => (parent ? `${parent}/${name}` : name);
  const parentOf = (path: string) => (path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "");
  const baseName = (path: string) => path.slice(path.lastIndexOf("/") + 1);
  const toItem = (parent: string, entry: Entry) => ({
    name: entry.name,
    relative_path: join(parent, entry.name),
    kind: entry.kind,
    size_bytes: entry.size_bytes,
    extension: entry.kind === "file" && entry.name.includes(".") ? entry.name.slice(entry.name.lastIndexOf(".") + 1) : "",
    modified_unix: entry.modified_unix ?? Math.floor(now / 1000) - 3600,
    created_unix: Math.floor(now / 1000) - 7200,
  });
  const failing = (command: string) => {
    const error = failNext[command];
    if (error) {
      delete failNext[command];
      throw error;
    }
  };
  const findEntry = (path: string) => (drive[parentOf(path)] ?? []).find((entry) => entry.name === baseName(path));
  Object.assign(state, { drive, failNext, listDelay, searchDelay, trash });
  const stopAsk = (run: AskRun) => {
    run.cancelled = true;
    run.release?.();
    run.release = null;
  };

  const commands: Record<string, (args: Record<string, unknown>) => unknown> = {
    initialize_vault: () => "ARXSHIP-Vault",
    resume_session: () => ({ username: "naufal", expires_unix: Math.floor(now / 1000) + 3600 }),
    vault_backup_status: () => state.status,
    version_retention: () => ({ ...state.retention }),
    clean_up_versions: (args) => {
      const retention = state.retention;
      if (args.expectedVersions !== retention.removable_versions || args.expectedBytes !== retention.removable_bytes) {
        throw { code: "conflict", message: "Versions changed since the preview. Check again before cleaning up." };
      }
      const done = { removed_versions: retention.removable_versions, removed_blobs: retention.removable_blobs, removed_bytes: retention.removable_bytes };
      retention.versions -= retention.removable_versions;
      retention.bytes -= retention.removable_bytes;
      Object.assign(retention, { removable_versions: 0, removable_blobs: 0, removable_bytes: 0 });
      return done;
    },
    set_version_auto_cleanup: (args) => {
      state.retention.auto_cleanup = Boolean(args.enabled);
      state.retention.auto_since_unix = args.enabled ? Math.floor(now / 1000) : 0;
    },
    choose_backup_destination: () => ({ file_name: "ARXSHIP-2026-10-22.arxbackup", same_volume: true }),
    start_vault_backup: async () => {
      cancelled = false;
      progress("backup", "snapshot", 0, 0);
      await sleep(80);
      for (const done of [75, 150]) {
        if (cancelled) throw { code: "cancelled", message: "Cancelled. Nothing was changed." };
        progress("backup", "writing", done * 1_000_000, 300_000_000);
        if (state.pauseBackupAt === "writing" && done === 150) await pause();
        await sleep(60);
      }
      if (cancelled) throw { code: "cancelled", message: "Cancelled. Nothing was changed." };
      progress("backup", "writing", 300_000_000, 300_000_000);
      state.status = { ...state.status, last_backup_utc: new Date().toISOString(), file_name: "ARXSHIP-2026-10-22.arxbackup" };
      return { files: 3000, bytes: 300_000_000, lock_wait_us: 10, lock_held_us: 9700, snapshot: "apfs_clone", skipped_outside_links: state.skippedLinks };
    },
    cancel_vault_operation: () => {
      cancelled = true;
      release?.();
      return null;
    },
    choose_backup_file: () => "ARXSHIP-2026-10-20.arxbackup",
    choose_verify_file: () => state.verifyFile,
    verify_backup_file: async (args) => {
      await sleep(60);
      if (state.verifyCorrupt) throw { code: "backup_corrupt", message: "The backup is damaged, incomplete, or not safe to open." };
      if (args.phrase ? args.phrase !== TEST_PHRASE : args.password !== state.restorePassword) throw { code: "wrong_password", message: "The password does not open this backup." };
      return { format_version: 1, app_version: "0.1.0", created_utc: "2026-10-23T00:30:00Z", embedding_model: "nomic-embed-text", files: 3000, bytes: 300_000_000, skipped_outside_links: state.skippedLinks };
    },
    inspect_backup: (args) => {
      if (args.phrase ? args.phrase !== TEST_PHRASE : args.password !== state.restorePassword) {
        throw { code: "wrong_password", message: "The password does not open this backup." };
      }
      return { format_version: 1, app_version: "0.1.0", created_utc: "2026-10-20T09:30:00Z", embedding_model: "nomic-embed-text", files: 3000, bytes: 300_000_000 };
    },
    start_vault_restore: async (args) => {
      if (args.phrase ? args.phrase !== TEST_PHRASE : args.password !== state.restorePassword) throw { code: "wrong_password", message: "The password does not open this backup." };
      for (const stage of ["verifying", "extracting", "checking"]) {
        progress("restore", stage, stage === "checking" ? 0 : 150_000_000, stage === "checking" ? 0 : 300_000_000);
        await sleep(60);
        if (cancelled) throw { code: "cancelled", message: "Cancelled. Nothing was changed." };
      }
      progress("restore", "replacing", 0, 0);
      if (state.pauseRestoreAt === "replacing") await pause();
      return { files: 3000, bytes: 300_000_000, previous: "ARXSHIP-Vault.before-restore-20261022T120000Z" };
    },
    delete_previous_vault: (args) => {
      state.status = { ...state.status, previous: state.status.previous.filter((vault) => vault.name !== args.name) };
      return null;
    },
    logout: () => null,
    login: (args) => ({ username: String(args.username), expires_unix: Math.floor(Date.now() / 1000) + 3600 }),
    index_orphans_count: () =>
      state.vaultUnreadable
        ? { status: 409, body: { detail: "The vault's accounts cannot be read." } }
        : { status: 200, body: state.orphans },
    index_orphans_cleanup: (args) => {
      const expected = state.orphans;
      if (args.users !== expected.users || args.documents !== expected.documents || args.chunks !== expected.chunks) {
        return { status: 409, body: { detail: "The search index changed. Count again before cleaning up." } };
      }
      state.orphans = { users: 0, documents: 0, chunks: 0 };
      return { status: 200, body: { deleted: expected } };
    },
    list_directory: async (args) => {
      failing("list_directory");
      const path = String(args.relativePath ?? "");
      if (args.location !== "drive") return [];
      await sleep(listDelay[path] ?? 0);
      return (drive[path] ?? []).map((entry) => toItem(path, entry));
    },
    // Rust always answers with a map (no tags yet: an empty one).
    drive_tag_map: () => ({ ...state.tags }),
    set_items_tag: (args) => {
      failing("set_items_tag");
      const result: Record<string, string[]> = {};
      for (const path of args.relativePaths as string[]) {
        const tags = new Set(state.tags[path] ?? []);
        if (args.enabled) tags.add(String(args.tag));
        else tags.delete(String(args.tag));
        const order = ["red", "orange", "yellow", "green", "blue", "purple", "gray"];
        const sorted = order.filter((tag) => tags.has(tag));
        if (sorted.length) state.tags[path] = sorted;
        else delete state.tags[path];
        result[path] = sorted;
      }
      return result;
    },
    share_item: (args) => {
      failing("share_item");
      const entry = findEntry(String(args.relativePath ?? ""));
      if (!entry || entry.kind !== "file") throw { code: "unsupported", message: "Share works for one file at a time" };
    },
    office_draft: (args) => {
      const payload = args.payload as { kind: string; prompt: string };
      if (state.officeFails) return { status: 422, body: { detail: "The template could not be made. Try a more specific request." } };
      const extension = ({ spreadsheet: "xlsx", document: "docx", presentation: "pptx" } as Record<string, string>)[payload.kind];
      const review =
        payload.kind === "presentation"
          ? { title: "Launch", slides: [{ title: "Goals", bullets: 3 }, { title: "Next steps", bullets: 1 }] }
          : payload.kind === "document"
            ? { title: "Leave request", headings: ["Opening", "Details", "Closing"] }
            : { title: "Budget", sheets: [{ name: "Month", columns: ["Item", "Planned", "Actual"], rows: 3, formulas: ["=SUM(B2:B4)"] }] };
      return {
        status: 200,
        body: { kind: payload.kind, extension, file_base64: "UEsDBA==", attempts: 2, model: "qwen3:4b", seconds: 41.6, review },
      };
    },
    stage_office_file: () => "a".repeat(64),
    provider_key_status: () => ({ provider: "claude", configured: state.claudeKey !== "", last4: state.claudeKey.slice(-4) }),
    save_provider_key: (args) => {
      const key = String(args.key).trim();
      if (!key.startsWith("sk-ant-")) throw { code: "invalid_name", message: "That does not look like an Anthropic API key (it starts with sk-ant-)" };
      state.claudeKey = key;
      return { provider: "claude", configured: true, last4: key.slice(-4) };
    },
    chain_view: (args) => {
      const path = args.relativePath as string | null;
      return state.chain
        .filter((entry) => path === null || entry.path === path)
        .map(({ path: _path, ...entry }) => entry);
    },
    verify_chain: () => ({ ...state.chainReport }),
    anchor_status: () => ({ ...state.anchoring, message: "" }),
    set_anchoring: (args) => {
      state.anchoring.enabled = Boolean(args.enabled);
      return { ...state.anchoring, message: state.anchoring.enabled ? "Anchoring is on." : "Anchoring is off." };
    },
    anchor_now: () => {
      if (!state.anchoring.enabled) throw { code: "invalid_path", message: "Anchoring is off. Turn it on in Settings → Audit Chain." };
      state.anchoring.anchors = [{ head: 6, status: "Pending Bitcoin", created: 1_800_000_000, reason: "manual", calendars: 2, last_error: "" }];
      return { ...state.anchoring, message: "Block #6 was sent to 2 calendar(s); Bitcoin confirmation takes a few hours." };
    },
    export_chain_proof: () => "ARXSHIP-chain-proof-20261027-120000",
    start_drag_out: (args) => (args.versionId ? "version" : "file"),
    recovery_phrase_status: () => ({ ...state.recovery }),
    export_backup_identity: (args) => {
      if (args.phrase !== TEST_PHRASE) throw { code: "invalid_name", message: "That is not the recovery phrase of this vault." };
      return "arxship-backup-identity.txt";
    },
    begin_recovery_phrase: () => ["abandon", ...Array.from({ length: 22 }, (_, index) => `word${index + 2}`), "art"],
    recovery_phrase_quiz: () => [2, 9, 15, 23],
    cancel_recovery_phrase: () => null,
    confirm_recovery_phrase: (args) => {
      const answers = args.answers as string[];
      const expected = ["word2", "word9", "word15", "word23"];
      const wrong = answers.findIndex((answer, index) => answer.trim().toLowerCase() !== expected[index]);
      if (wrong >= 0) throw { code: "invalid_name", message: `Word ${[2, 9, 15, 23][wrong]} does not match. Look at your paper again.` };
      state.recovery = { configured: true, passphrase: Boolean(args.passphrase), created: 1_800_000_000, verifier: "012dd1a3" };
      return { ...state.recovery };
    },
    list_file_versions: () => [
      { id: "v_newer", sha256: "b".repeat(64), size_bytes: 120, created_unix: 1_800_000_500 },
      { id: "v_older", sha256: "a".repeat(64), size_bytes: 100, created_unix: 1_800_000_000 },
    ],
    file_version_status: () => ({ state: "current", latest_id: "v_newer", current_sha256: "b".repeat(64), size_bytes: 120 }),
    read_file_version: () => [104, 105],
    ai_budget_status: () => ({ ...state.aiBudget }),
    set_ai_budget: (args) => {
      state.aiBudget = { ...state.aiBudget, per_request_usd: Number(args.perRequestUsd), monthly_usd: Number(args.monthlyUsd), model: String(args.model) };
      return { ...state.aiBudget };
    },
    clear_provider_key: () => {
      state.claudeKey = "";
      return { provider: "claude", configured: false, last4: "" };
    },
    office_fill_draft: () => ({
      status: 200,
      body: {
        kind: "docx", extension: "docx", file_base64: "UEsDBA==", attempts: 1, model: "qwen3:4b", seconds: 6.2,
        review: { targets: ["{{nama}} → Budi", "{{tanggal}} → 27 Oktober 2026"], skipped: ["nomor"] },
      },
    }),
    read_workspace_item: () => ({ source_version_id: "v3", bytes: [80, 75] }),
    ensure_drive_workspace: () => ({ agent_id: "ag_0123456789abcdef", workspace_id: "ws_0123456789abcdef" }),
    grant_workspace_permission: () => ({}),
    submit_agent_action: () => ({ action_id: "aa_0123456789abcdef", status: "proposed", capability: "create" }),
    list_launch_sets: () =>
      state.launchSets.map((set) => ({
        id: set.id,
        name: set.name,
        items: set.items.map((item) => ({
          ...item,
          name: item.relative_path.split("/").pop(),
          app_name: state.installedApps[item.bundle_id] ?? "",
          app_installed: item.bundle_id === "" || item.bundle_id in state.installedApps,
          app_uploads_online: item.bundle_id === "com.example.cloudai",
        })),
      })),
    create_launch_set: (args) => {
      failing("create_launch_set");
      const name = String(args.name).trim();
      if (state.launchSets.some((set) => set.name.toLowerCase() === name.toLowerCase())) {
        throw { code: "already_exists", message: "A Launch Set with this name already exists" };
      }
      const id = `ls_${String(state.launchSets.length + 1).padStart(16, "0")}`;
      state.launchSets.push({ id, name, items: [] });
      return id;
    },
    rename_launch_set: (args) => {
      const set = state.launchSets.find((entry) => entry.id === args.id);
      if (set) set.name = String(args.name).trim();
    },
    delete_launch_set: (args) => {
      state.launchSets = state.launchSets.filter((entry) => entry.id !== args.id);
    },
    add_launch_items: (args) => {
      const set = state.launchSets.find((entry) => entry.id === args.id)!;
      for (const path of args.relativePaths as string[]) {
        if (!set.items.some((item) => item.relative_path === path)) {
          const entry = findEntry(path);
          set.items.push({ relative_path: path, bundle_id: "", status: "available", kind: entry?.kind ?? "file" });
        }
      }
    },
    remove_launch_items: (args) => {
      const set = state.launchSets.find((entry) => entry.id === args.id)!;
      set.items = set.items.filter((item) => !(args.relativePaths as string[]).includes(item.relative_path));
    },
    set_launch_item_app: (args) => {
      const set = state.launchSets.find((entry) => entry.id === args.id)!;
      const item = set.items.find((entry) => entry.relative_path === args.relativePath)!;
      item.bundle_id = String(args.bundleId);
    },
    open_with_apps: () => [
      { name: "Preview", bundle_id: "com.apple.Preview", is_default: true, icon_png_base64: "iVBORw0KGgo=", uploads_online: false },
      { name: "Visual Studio Code", bundle_id: "com.microsoft.VSCode", is_default: false, icon_png_base64: "", uploads_online: false },
      { name: "Cloud Helper", bundle_id: "com.example.cloudai", is_default: false, icon_png_base64: "", uploads_online: true },
    ],
    open_item_with_app: (args) => {
      failing("open_item_with_app");
      // Refuse the call after this many more (Open All tests).
      if (typeof state.failNextAfter === "number") {
        if (state.failNextAfter === 0) {
          state.failNextAfter = null;
          throw { code: "unsupported", message: "ARXSHIP does not open this item in that app. Open it from Finder if you trust it." };
        }
        state.failNextAfter -= 1;
      }
      const path = String(args.relativePath ?? "");
      const entry = findEntry(path);
      if (!entry) throw { code: "not_found", message: "Item not found" };
      return { action: entry.kind === "folder" ? "open_project" : "open", relative_path: path };
    },
    view_group_by: (args) => state.views[`${args.location}:${args.relativePath}`] ?? "",
    set_view_group_by: (args) => {
      failing("set_view_group_by");
      const key = `${args.location}:${args.relativePath}`;
      if (args.groupBy === "none") delete state.views[key];
      else state.views[key] = String(args.groupBy);
    },
    move_item: (args) => {
      const source = String(args.sourceRelativePath);
      const destination = String(args.destinationRelativePath);
      const from = drive[parentOf(source)] ?? [];
      const index = from.findIndex((entry) => entry.name === baseName(source));
      if (index < 0) throw { code: "not_found", message: "Item not found" };
      const [entry] = from.splice(index, 1);
      (drive[destination] ??= []).push(entry);
      return join(destination, entry.name);
    },
    open_item: (args) => {
      failing("open_item");
      const path = String(args.relativePath ?? "");
      const entry = findEntry(path);
      if (!entry) throw { code: "not_found", message: "Item not found" };
      return { action: entry.kind === "folder" ? "navigate" : "opened", relative_path: path };
    },
    get_item_metadata: (args) => {
      const path = String(args.relativePath ?? "");
      const entry = findEntry(path);
      if (!entry) throw { code: "not_found", message: "Item not found" };
      return toItem(parentOf(path), entry);
    },
    create_folder: (args) => {
      failing("create_folder");
      const parent = String(args.relativePath ?? "");
      const name = String(args.name);
      const children = (drive[parent] ??= []);
      if (children.some((entry) => entry.name === name)) throw { code: "already_exists", message: "An item with this name already exists" };
      children.push({ name, kind: "folder", size_bytes: 0 });
      drive[join(parent, name)] = [];
      return join(parent, name);
    },
    rename_item: (args) => {
      failing("rename_item");
      const path = String(args.relativePath);
      const entry = findEntry(path);
      if (!entry) throw { code: "not_found", message: "Item not found" };
      const next = join(parentOf(path), String(args.newName));
      if (drive[path]) {
        drive[next] = drive[path];
        delete drive[path];
      }
      entry.name = String(args.newName);
      return next;
    },
    delete_item: (args) => {
      failing("delete_item");
      const path = String(args.relativePath);
      const entry = findEntry(path);
      if (!entry) throw { code: "not_found", message: "Item not found" };
      drive[parentOf(path)] = drive[parentOf(path)].filter((other) => other !== entry);
      // Like Rust: the item's own name, made unique only on a clash.
      let trashName = entry.name;
      for (let n = 2; trash.some((other) => other.name === trashName); n += 1) trashName = `${entry.name} ${n}`;
      trash.push({ name: trashName, location: "drive", original_path: path, kind: entry.kind, size_bytes: entry.size_bytes, modified_unix: Math.floor(now / 1000) });
      return path;
    },
    list_trash: () => trash.map((entry) => ({ ...entry, hidden_name: entry.name.startsWith(".") })),
    // Like Rust: a taken name is refused unless keep_both ("name 2.ext");
    // a dot name comes back only under a new name (choice "as").
    restore_item: (args) => {
      failing("restore_item");
      const index = trash.findIndex((entry) => entry.name === args.trashName);
      if (index < 0) throw { code: "not_found", message: "Item not found in Trash" };
      const entry = trash[index];
      const parent = parentOf(entry.original_path);
      const siblings = (drive[parent] ??= []);
      let name = baseName(entry.original_path);
      if (args.choice === "as") {
        name = String(args.newName ?? "").trim();
        if (!name || name.startsWith(".")) throw { code: "invalid_name", message: "Names that start with a dot are hidden in ARXSHIP. Choose another name." };
      } else if (name.startsWith(".") || entry.name.startsWith(".")) {
        throw { code: "invalid_name", message: "This item has a hidden name. Use Restore As\u2026 to give it a name." };
      }
      if (siblings.some((other) => other.name === name)) {
        if (args.choice !== "keep_both") throw { code: "already_exists", message: "An item with this name already exists in the original location" };
        const dot = name.lastIndexOf(".");
        const [stem, ext] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
        let n = 2;
        while (siblings.some((other) => other.name === `${stem} ${n}${ext}`)) n += 1;
        name = `${stem} ${n}${ext}`;
      }
      trash.splice(index, 1);
      siblings.push({ name, kind: entry.kind as "file" | "folder", size_bytes: entry.size_bytes });
      return join(parent, name);
    },
    unextracted_documents: () => state.unextracted,
    extract_document_text: async (args) => {
      await sleep(30);
      if (state.extractFails.includes(String(args.relativePath))) throw { code: "io", message: "The document could not be read" };
      state.unextracted = state.unextracted.filter((doc: { relative_path: string }) => doc.relative_path !== args.relativePath);
      return { saved_path: "extracted/x.txt", text: "text", truncated: false, failed_units: 0 };
    },
    delete_trash_item: (args) => {
      const index = trash.findIndex((entry) => entry.name === args.trashName);
      if (index < 0) throw { code: "not_found", message: "Trash item does not exist" };
      trash.splice(index, 1);
      return null;
    },
    search_drive: async (args) => {
      failing("search_drive");
      const query = String(args.query).toLowerCase();
      await sleep(searchDelay[query] ?? 0);
      return Object.entries(drive).flatMap(([parent, entries]) =>
        entries.filter((entry) => entry.name.toLowerCase().includes(query)).map((entry) => toItem(parent, entry)));
    },
    collect_rag_sources: () => [
      { location: "drive", relative_path: "Projects/brief.txt", filename: "brief.txt", file_type: "txt", source_type: "plain_text", text: "The reference is AR-1." },
    ],
    drive_workspace_context: () => ({ resources: [] }),
    ask_chat_stream: async (args) => {
      const run: AskRun = { id: Number(args.id), cancelled: false, release: null };
      // Like Rust: one question in flight; a newer one stops the older.
      for (const other of askRuns) if (!other.cancelled) stopAsk(other);
      askRuns.push(run);
      const channel = args.onEvent as { id: number };
      const script = state.askScripts[askCount++] ?? [];
      let index = 0;
      const send = (message: unknown) => callbacks.get(channel.id)?.({ index: index++, message });
      for (const step of script) {
        if (run.cancelled && !state.askKeepsSending) break;
        if ("pause" in step) await new Promise<void>((resolve) => (run.release = resolve));
        else if ("sleep" in step) await sleep(step.sleep);
        else if ("refuse" in step) return { ...step.refuse, cancelled: false };
        else send(step.event);
      }
      return run.cancelled ? { status: 0, body: null, cancelled: true } : { status: 200, body: null, cancelled: false };
    },
    ask_cancel: (args) => {
      const run = askRuns.find((entry) => entry.id === Number(args.id) && !entry.cancelled);
      if (run) stopAsk(run);
      return Boolean(run);
    },
    "plugin:event|listen": (args) => {
      const id = nextId++;
      listeners.push({ event: String(args.event), handler: Number(args.handler), id });
      return id;
    },
    "plugin:event|unlisten": (args) => {
      const index = listeners.findIndex((entry) => entry.id === args.eventId);
      if (index >= 0) listeners.splice(index, 1);
      return null;
    },
  };

  const internals = {
    transformCallback(callback: (payload: unknown) => void) {
      const id = nextId++;
      callbacks.set(id, callback);
      return id;
    },
    unregisterCallback(id: number) {
      callbacks.delete(id);
    },
    async invoke(cmd: string, args: Record<string, unknown> = {}) {
      calls.push({ cmd, args });
      const command = commands[cmd];
      if (command) return command(args);
      // Listings and other reads the shell makes while starting.
      if (/^(list_|search|recent)/.test(cmd)) return [];
      return null;
    },
    convertFileSrc: (path: string) => path,
    metadata: { currentWindow: { label: "main" }, currentWebview: { windowLabel: "main", label: "main" } },
  };

  Object.assign(window, {
    __TAURI_INTERNALS__: internals,
    __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener: () => {} },
    __mock: {
      state,
      calls,
      release: () => {
        release?.();
        release = null;
      },
      paused: () => release !== null,
      /** Let every paused question go on (a cancelled one, too). */
      releaseAsk: () => {
        for (const run of askRuns) {
          run.release?.();
          run.release = null;
        }
      },
      askPaused: () => askRuns.some((run) => run.release !== null),
      /** Deliver a Rust event to the window's listen() handlers. */
      emit,
    },
  });
}
