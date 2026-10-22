/**
 * Runs in the page before the app: stands in for Tauri's IPC. Commands are
 * answered from `window.__mock`; events reach `listen()` handlers through
 * `window.__mock.emit`. A progress run can pause at a step until the test
 * calls `window.__mock.release()`.
 */
export function installTauriMock(): void {
  type Call = { cmd: string; args: Record<string, unknown> };
  const callbacks = new Map<number, (payload: unknown) => void>();
  const listeners: { event: string; handler: number; id: number }[] = [];
  let nextId = 1;
  let release: (() => void) | null = null;
  let cancelled = false;
  const calls: Call[] = [];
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

  const state = {
    status: {
      last_backup_utc: new Date(now - 10 * day).toISOString(),
      file_name: "ARXSHIP-2026-10-12.arxbackup",
      previous: [{ name: "ARXSHIP-Vault.before-restore-20261001T080000Z", created_utc: "2026-10-01T08:00:00Z", bytes: 12_400_000 }],
    },
    pauseBackupAt: "writing" as string | null,
    pauseRestoreAt: "replacing" as string | null,
    restorePassword: "harbor-Lamp-5826-quiet",
    orphans: { users: 1, documents: 2, chunks: 5 },
    /** Answer the index calls as the API does when the vault cannot be read. */
    vaultUnreadable: false,
  };

  const commands: Record<string, (args: Record<string, unknown>) => unknown> = {
    initialize_vault: () => "ARXSHIP-Vault",
    resume_session: () => ({ username: "naufal", expires_unix: Math.floor(now / 1000) + 3600 }),
    vault_backup_status: () => state.status,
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
      return { files: 3000, bytes: 300_000_000, lock_wait_us: 10, lock_held_us: 9700, snapshot: "apfs_clone" };
    },
    cancel_vault_operation: () => {
      cancelled = true;
      release?.();
      return null;
    },
    choose_backup_file: () => "ARXSHIP-2026-10-20.arxbackup",
    inspect_backup: (args) => {
      if (args.password !== state.restorePassword) {
        throw { code: "wrong_password", message: "The password does not open this backup." };
      }
      return { format_version: 1, app_version: "0.1.0", created_utc: "2026-10-20T09:30:00Z", embedding_model: "nomic-embed-text", files: 3000, bytes: 300_000_000 };
    },
    start_vault_restore: async (args) => {
      if (args.password !== state.restorePassword) throw { code: "wrong_password", message: "The password does not open this backup." };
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
    },
  });
}
