import {
  authenticate,
  canReadPrivate,
  emptyPrivateState,
  expiryDelayMs,
  guardEpoch,
  initialAuthState,
  isCurrentEpoch,
  isGuardedRead,
  isSessionRejection,
  lock,
  lockedError,
  PRIVATE_READ_COMMANDS,
  PRIVATE_REGIONS,
  recoveryEndsSession,
  refusalEndsSession,
  sessionCall,
  RESUME_TIMEOUT_MS,
  SESSION_READ_COMMANDS,
  SIGN_IN_TO_VIEW,
  startSession,
  withTimeout,
  type AuthState,
  type SessionInfo,
} from "./authState.ts";

function assert(condition: boolean, message: string): void {
  if (!condition) throw new Error(message);
}

// What Rust returns since phase 6: the account and expiry, never a token.
const alice: SessionInfo = { username: "alice", expires_unix: 2_000_000_000 };
const bob: SessionInfo = { username: "bob", expires_unix: 2_000_000_100 };

const tick = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

let checks = 0;
function check(name: string, body: () => void | Promise<void>): Promise<void> {
  return Promise.resolve(body()).then(() => {
    checks += 1;
  }, (error: unknown) => {
    throw new Error(`${name}: ${error instanceof Error ? error.message : String(error)}`);
  });
}

await check("startup state is loading and reads nothing private", () => {
  const state = initialAuthState();
  assert(state.phase === "loading" && state.epoch === 0 && state.username === "", "initial");
  assert(!canReadPrivate(state), "loading must not read private data");
});

await check("sign-in, sign-out, expiry, and switching each start a new epoch", () => {
  const start = initialAuthState();
  const signedIn = authenticate(start, alice);
  assert(signedIn.phase === "authenticated" && canReadPrivate(signedIn), "signed in");
  assert(signedIn.epoch === start.epoch + 1, "sign-in bumps the epoch");
  assert(signedIn.username === "alice" && signedIn.expiresUnix === 2_000_000_000, "account kept");
  assert(!("token" in signedIn), "the window state holds no token");

  const switched = authenticate(signedIn, bob);
  assert(switched.epoch === signedIn.epoch + 1, "switch bumps the epoch");
  assert(switched.username === "bob", "only the new account remains");
  assert(!isCurrentEpoch(switched, signedIn.epoch), "work from the previous account is stale");

  const out = lock(switched, "locked");
  assert(out.phase === "locked" && out.username === "" && out.expiresUnix === 0, "sign-out clears");
  assert(out.epoch === switched.epoch + 1 && !canReadPrivate(out), "sign-out bumps and locks");

  const expired = lock(signedIn, "expired");
  assert(expired.phase === "expired" && !canReadPrivate(expired) && expired.username === "", "expiry locks");
});

await check("a malformed session never authenticates", () => {
  const start = initialAuthState();
  for (const bad of [
    null,
    { ...alice, expires_unix: 0 },
    { ...alice, expires_unix: -5 },
    { username: 7, expires_unix: 2_000_000_000 } as unknown as SessionInfo,
    { ...alice, username: "" },
    { ...alice, expires_unix: Number.NaN },
  ] as Array<SessionInfo | null>) {
    const next = authenticate(start, bad);
    assert(next.phase === "locked" && !canReadPrivate(next) && next.username === "", `rejected ${JSON.stringify(bad)}`);
    assert(next.epoch === start.epoch + 1, "still a new epoch");
  }
});

await check("private reads are listed for phases 3–4 and carry no session (phase 6)", () => {
  const state = authenticate(initialAuthState(), alice);
  assert(canReadPrivate(state), "signed in");
  assert(JSON.stringify(state).match(/ses_|token/i) === null, "no credential in the window's state");
  const planned = [
    "list_directory", "get_item_metadata", "search_drive", "tagged_drive_items", "drive_tag_map",
    "item_tags", "list_trash", "list_file_versions", "read_file_version", "file_version_status",
    "collect_rag_sources", "unextracted_documents", "open_item", "view_group_by", "version_retention", "open_with_apps", "list_launch_sets",
  ];
  assert(JSON.stringify([...PRIVATE_READ_COMMANDS].sort()) === JSON.stringify([...planned].sort()), "planned set");
  for (const command of [...PRIVATE_READ_COMMANDS, ...SESSION_READ_COMMANDS]) {
    assert(isGuardedRead(command), `${command} is guarded`);
  }
  for (const command of ["chain_view", "verify_chain"]) {
    assert(isGuardedRead(command), `${command} (the audit chain names Drive changes) is guarded`);
  }
  for (const command of ["login", "resume_session", "initialize_vault", "create_folder", "logout"]) {
    assert(!isGuardedRead(command), `${command} is not a private read`);
  }
  const error = lockedError();
  assert(error.code === "unauthorized" && error.message === SIGN_IN_TO_VIEW, "locked error contract");
  assert(SIGN_IN_TO_VIEW === "Sign in to view files.", "approved wording");
});

await check("only Rust's session refusal locks the window", () => {
  assert(isSessionRejection({ code: "unauthorized", message: "Session is not valid" }), "object form");
  assert(isSessionRejection("Session is not valid"), "string form");
  // A foreign workspace or fork is refused, but the session is fine.
  assert(!isSessionRejection({ code: "unauthorized", message: "Access denied" }), "access denied");
  assert(!isSessionRejection({ code: "unauthorized", message: "Fork access denied" }), "fork denied");
  assert(!isSessionRejection({ code: "not_found", message: "Session is not valid" }), "code must match");
  assert(!isSessionRejection(null) && !isSessionRejection(undefined) && !isSessionRejection(42), "junk");
});

await check("expiry and recovery of the signed-in account", () => {
  const state = authenticate(initialAuthState(), alice);
  assert(expiryDelayMs(state, 1_999_999_000 * 1000) === 1_000_000, "time left");
  assert(expiryDelayMs(state, 2_000_000_001 * 1000) === 0, "already over");
  assert(expiryDelayMs(lock(state, "locked"), 0) === null, "no timer while locked");
  assert(recoveryEndsSession(state, "alice") && recoveryEndsSession(state, " ALICE "), "same account");
  assert(!recoveryEndsSession(state, "bob"), "another account");
  assert(!recoveryEndsSession(lock(state, "locked"), "alice"), "nothing to end while locked");
});

await check("a late result after the epoch changes is dropped, never painted", async () => {
  let state: AuthState = authenticate(initialAuthState(), alice);
  const painted: string[] = [];

  let finish!: (value: string) => void;
  const slow = new Promise<string>((resolve) => (finish = resolve));
  const started = state.epoch;
  guardEpoch(() => state.epoch, started, slow).then((value) => painted.push(value), () => painted.push("error"));

  state = lock(state, "locked"); // sign out while the listing is in flight
  finish("PRIVATE-LISTING");
  await tick();
  await tick();
  assert(painted.length === 0, `late result painted: ${painted.join(",")}`);

  // Errors are dropped the same way.
  let fail!: (error: unknown) => void;
  const failing = new Promise<string>((_, reject) => (fail = reject));
  const epoch = state.epoch;
  guardEpoch(() => state.epoch, epoch, failing).catch(() => painted.push("late error"));
  state = authenticate(state, bob); // account switch
  fail(new Error("x"));
  await tick();
  assert(painted.length === 0, "late error painted");

  // A result in the same epoch arrives normally.
  const same = await guardEpoch(() => state.epoch, state.epoch, Promise.resolve("ok"));
  assert(same === "ok", "current result delivered");
  await guardEpoch(() => state.epoch, state.epoch, Promise.reject(new Error("boom"))).then(
    () => assert(false, "should reject"),
    (error: Error) => assert(error.message === "boom", "current error delivered"),
  );
});

await check("startup restores the session before any private listing", async () => {
  let state = initialAuthState();
  const calls: string[] = [];
  const result = await startSession(() => state, {
    initialize: async () => calls.push("initialize_vault"),
    resume: async () => {
      calls.push("resume_session");
      return alice;
    },
    settle: (next) => {
      calls.push(`settle:${next.phase}`);
      state = next;
    },
    reload: async () => calls.push("list_directory"),
  });
  assert(
    calls.join(" > ") === "initialize_vault > resume_session > settle:authenticated > list_directory",
    `order: ${calls.join(" > ")}`,
  );
  assert(result.phase === "authenticated" && state.username === "alice", "signed in");
});

await check("no session at startup: locked, no listing", async () => {
  let state = initialAuthState();
  const calls: string[] = [];
  const result = await startSession(() => state, {
    initialize: async () => calls.push("initialize_vault"),
    resume: async () => {
      calls.push("resume_session");
      throw { code: "unauthorized", message: "Session is not valid" };
    },
    settle: (next) => {
      calls.push(`settle:${next.phase}`);
      state = next;
    },
    reload: async () => calls.push("list_directory"),
  });
  assert(calls.join(" > ") === "initialize_vault > resume_session > settle:locked", calls.join(" > "));
  assert(result.phase === "locked" && !canReadPrivate(result), "locked");
});

await check("a slow keychain times out to the locked state, and its late session is ignored", async () => {
  let state = initialAuthState();
  const calls: string[] = [];
  let lateResume!: (session: SessionInfo) => void;
  let fireTimer!: () => void;
  const running = startSession(() => state, {
    initialize: async () => calls.push("initialize_vault"),
    resume: () => new Promise<SessionInfo>((resolve) => (lateResume = resolve)),
    settle: (next) => {
      calls.push(`settle:${next.phase}`);
      state = next;
    },
    reload: async () => calls.push("list_directory"),
    timeoutMs: 50,
    setTimer: (callback) => (fireTimer = callback),
  });
  await tick();
  fireTimer();
  const result = await running;
  lateResume(alice);
  await tick();
  assert(result.phase === "locked" && state.phase === "locked", "timed out to locked");
  assert(!calls.includes("list_directory"), "no listing after a timeout");
  assert(RESUME_TIMEOUT_MS >= 10_000, "longer than two keychain deadlines");
});

await check("a vault error still settles (locked or signed in), never blank", async () => {
  let state = initialAuthState();
  const result = await startSession(() => state, {
    initialize: async () => {
      throw new Error("vault");
    },
    resume: async () => {
      throw new Error("no session");
    },
    settle: (next) => (state = next),
    reload: async () => undefined,
  });
  assert(result.phase === "locked" && state.phase === "locked", "settled locked");
});

await check("a sign-in during startup is not overwritten by a late resume", async () => {
  let state = initialAuthState();
  let finishResume!: (session: SessionInfo) => void;
  const settled: string[] = [];
  const running = startSession(() => state, {
    initialize: async () => undefined,
    resume: () => new Promise<SessionInfo>((resolve) => (finishResume = resolve)),
    settle: (next) => {
      settled.push(next.username);
      state = next;
    },
    reload: async () => undefined,
  });
  await tick();
  state = authenticate(state, bob); // the user signed in by hand
  finishResume(alice);
  const result = await running;
  assert(result.username === "bob" && state.username === "bob", "manual sign-in kept");
  assert(settled.length === 0, "late resume did not settle");
});

// ---- Phase 6.1 audit E: expiry and switching with delayed responses ----

const REFUSED = { code: "unauthorized", message: "Session is not valid" };

/** The window's private read: locked → refused; else the session call, guarded by epoch. */
function privateCall<T>(get: () => AuthState, expire: () => void, call: () => Promise<T>): Promise<T> {
  if (!canReadPrivate(get())) return Promise.reject({ code: "unauthorized", message: SIGN_IN_TO_VIEW });
  const epoch = get().epoch;
  return guardEpoch(() => get().epoch, epoch, sessionCall(get, expire, call));
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((ok, fail) => {
    resolve = ok;
    reject = fail;
  });
  return { promise, resolve, reject };
}

await check("a session refusal mid-navigation locks once and paints nothing", async () => {
  let state: AuthState = authenticate(initialAuthState(), alice);
  let expirations = 0;
  const expire = () => {
    expirations += 1;
    state = lock(state, "expired");
  };
  const painted: string[] = [];
  const listing = deferred<string>();
  privateCall(() => state, expire, () => listing.promise).then(
    (value) => painted.push(value),
    (error) => painted.push(`error ${JSON.stringify(error)}`),
  );
  listing.reject(REFUSED); // Rust: the session expired while navigating
  await tick();
  await tick();
  assert(expirations === 1 && state.phase === "expired", "locked as expired, once");
  assert(painted.length === 0, `painted after expiry: ${painted.join()}`);
  // Locked: the next navigation reads nothing.
  let ran = false;
  await privateCall(() => state, expire, async () => {
    ran = true;
    return "x";
  }).catch(() => undefined);
  assert(!ran && expirations === 1, "no read while locked");
});

await check("an earlier account's late refusal or result never touches the new account", async () => {
  let state: AuthState = authenticate(initialAuthState(), alice);
  let expirations = 0;
  const expire = () => {
    expirations += 1;
    state = lock(state, "expired");
  };
  const painted: string[] = [];
  const refused = deferred<string>();
  const succeeded = deferred<string>();
  privateCall(() => state, expire, () => refused.promise).then((v) => painted.push(v), () => painted.push("error"));
  privateCall(() => state, expire, () => succeeded.promise).then((v) => painted.push(v), () => painted.push("error"));
  state = authenticate(state, bob); // switch while both are in flight
  refused.reject(REFUSED);
  succeeded.resolve("ALICE-LISTING");
  await tick();
  await tick();
  assert(expirations === 0 && state.phase === "authenticated" && state.username === "bob", "bob stays signed in");
  assert(painted.length === 0, `alice's results painted for bob: ${painted.join()}`);
  // Bob's own reads work.
  const own = await privateCall(() => state, expire, async () => "BOB-LISTING");
  assert(own === "BOB-LISTING", "current reads deliver");
});

// ---- Phase 6.3: Ask replies in flight across expiry, sign-out, and switch ----

/** The window's Ask: Rust's reply, settled only while the epoch it started in holds. */
function askCall(get: () => AuthState, expire: () => void, reply: Promise<{ status: number; body: unknown }>) {
  const epoch = get().epoch;
  return guardEpoch(() => get().epoch, epoch, sessionCall(get, expire, () => reply));
}

await check("an Ask answer that arrives after expiry, sign-out, or a switch is never shown", async () => {
  for (const ending of ["expired", "signed out", "switched"] as const) {
    let state: AuthState = authenticate(initialAuthState(), alice);
    let expirations = 0;
    const expire = () => {
      expirations += 1;
      state = lock(state, "expired");
    };
    const shown: string[] = [];
    const answer = deferred<{ status: number; body: unknown }>();
    const refusal = deferred<{ status: number; body: unknown }>();
    askCall(() => state, expire, answer.promise).then((reply) => shown.push(String((reply.body as { response: string }).response)), () => shown.push("error"));
    // The API's 401 for the old session, delivered late, must not end the new one.
    askCall(() => state, expire, refusal.promise).then((reply) => {
      if (reply.status === 401) expire();
      shown.push("401");
    });
    if (ending === "expired") state = lock(state, "expired");
    if (ending === "signed out") state = lock(state, "locked");
    if (ending === "switched") state = authenticate(state, bob);
    answer.resolve({ status: 200, body: { response: "ALICE-PRIVATE-ANSWER" } });
    refusal.resolve({ status: 401, body: { detail: "Session is not valid" } });
    await tick();
    await tick();
    assert(shown.length === 0, `${ending}: late Ask reply shown: ${shown.join()}`);
    assert(expirations === 0, `${ending}: a late 401 ended a session`);
    if (ending === "switched") assert(state.phase === "authenticated" && state.username === "bob", "bob stays signed in");
  }
});

await check("Rust's refusal of a late reply ends nothing after a switch", async () => {
  let state: AuthState = authenticate(initialAuthState(), alice);
  let expirations = 0;
  const expire = () => {
    expirations += 1;
    state = lock(state, "expired");
  };
  const late = deferred<{ status: number; body: unknown }>();
  const settled: string[] = [];
  askCall(() => state, expire, late.promise).then(() => settled.push("ok"), () => settled.push("error"));
  state = authenticate(state, bob);
  late.reject(REFUSED); // Rust dropped alice's answer (session no longer active)
  await tick();
  await tick();
  assert(expirations === 0 && state.username === "bob" && settled.length === 0, "bob untouched, nothing settled");
});

// ---- V0.6.2 M0: extracted text is private state ----

type Extraction = { text: string };

/** The window's extraction state, as main.ts keeps it: a map replaced on
 *  every auth change (applyAuth → clearPrivateState → emptyPrivateState). */
function extractionWindow(initial: AuthState) {
  let state = initial;
  let views = emptyPrivateState<never, never, never, Extraction>().extractionViews;
  let expirations = 0;
  const apply = (next: AuthState) => {
    state = next;
    views = emptyPrivateState<never, never, never, Extraction>().extractionViews;
  };
  const expire = () => {
    expirations += 1;
    apply(lock(state, "expired"));
  };
  /** extractPdf: epoch taken first; the result is stored only if it settles. */
  const extract = (key: string, reply: Promise<{ text: string }>) => {
    const epoch = state.epoch;
    return guardEpoch(() => state.epoch, epoch, sessionCall(() => state, expire, () => reply)).then(
      (result) => void views.set(key, { text: result.text }),
      () => void views.set(key, { text: "" }),
    );
  };
  return {
    apply,
    extract,
    get state() {
      return state;
    },
    get views() {
      return views;
    },
    get expirations() {
      return expirations;
    },
  };
}

await check("extracted text is gone after sign-out, a switch, or expiry", async () => {
  for (const ending of ["signed out", "switched", "expired"] as const) {
    const window = extractionWindow(authenticate(initialAuthState(), alice));
    await window.extract("drive\nreport.pdf", Promise.resolve({ text: "ALICE-PRIVATE-TEXT" }));
    assert(window.views.get("drive\nreport.pdf")?.text === "ALICE-PRIVATE-TEXT", `${ending}: extracted while signed in`);
    if (ending === "signed out") window.apply(lock(window.state, "locked"));
    if (ending === "switched") window.apply(authenticate(window.state, bob));
    if (ending === "expired") window.apply(lock(window.state, "expired"));
    assert(window.views.size === 0, `${ending}: extracted text kept`);
  }
});

await check("a late extraction never repopulates the state after sign-out or expiry", async () => {
  for (const ending of ["signed out", "expired"] as const) {
    const window = extractionWindow(authenticate(initialAuthState(), alice));
    const late = deferred<{ text: string }>();
    const failing = deferred<{ text: string }>();
    const done = window.extract("drive\nreport.pdf", late.promise);
    window.extract("drive\nother.pdf", failing.promise);
    window.apply(lock(window.state, ending === "expired" ? "expired" : "locked"));
    late.resolve({ text: "ALICE-PRIVATE-TEXT" });
    failing.reject(new Error("could not be read"));
    await tick();
    await tick();
    assert(window.views.size === 0, `${ending}: a late result or error was stored`);
    let settled = false;
    void done.then(() => (settled = true));
    await tick();
    assert(!settled, "the late result never settles");
  }
});

await check("an earlier account's late extraction never overwrites the new account's", async () => {
  const window = extractionWindow(authenticate(initialAuthState(), alice));
  const aliceLate = deferred<{ text: string }>();
  const aliceRefused = deferred<{ text: string }>();
  window.extract("drive\nreport.pdf", aliceLate.promise);
  window.extract("drive\nnotes.pdf", aliceRefused.promise);
  window.apply(authenticate(window.state, bob));
  await window.extract("drive\nreport.pdf", Promise.resolve({ text: "BOB-TEXT" }));
  aliceLate.resolve({ text: "ALICE-PRIVATE-TEXT" });
  aliceRefused.reject(REFUSED); // Rust refused alice's ended session
  await tick();
  await tick();
  assert(window.views.get("drive\nreport.pdf")?.text === "BOB-TEXT", "bob's extraction kept");
  assert(!window.views.has("drive\nnotes.pdf") && window.views.size === 1, "nothing of alice's stored");
  assert(window.expirations === 0 && window.state.username === "bob", "alice's refusal did not end bob's session");
});

await check("extraction still works for the signed-in session", async () => {
  const window = extractionWindow(authenticate(initialAuthState(), alice));
  await window.extract("drive\na.pdf", Promise.resolve({ text: "A" }));
  await window.extract("documents\nb.docx", Promise.resolve({ text: "B" }));
  await window.extract("drive\nbroken.pdf", Promise.reject({ code: "extraction_failed", message: "x" }));
  assert(window.views.get("drive\na.pdf")?.text === "A" && window.views.get("documents\nb.docx")?.text === "B", "results stored");
  assert(window.views.get("drive\nbroken.pdf")?.text === "", "a failure is shown for the current session");
  assert(window.expirations === 0 && window.state.phase === "authenticated", "still signed in");
});

await check("only the session's own refusal locks", async () => {
  const state = authenticate(initialAuthState(), alice);
  assert(refusalEndsSession(state, state.epoch, REFUSED), "own refusal");
  assert(!refusalEndsSession(state, state.epoch - 1, REFUSED), "an earlier epoch's refusal");
  assert(!refusalEndsSession(state, state.epoch, { code: "unauthorized", message: "Access denied" }), "foreign workspace");
  assert(!refusalEndsSession(lock(state, "locked"), state.epoch, REFUSED), "already locked");
  let expirations = 0;
  await sessionCall(() => state, () => (expirations += 1), () => Promise.reject({ code: "not_found", message: "x" })).catch(() => undefined);
  assert(expirations === 0, "other errors pass through");
});

await check("withTimeout resolves the work, null on error or timeout", async () => {
  assert((await withTimeout(Promise.resolve(5), 1000)) === 5, "value");
  assert((await withTimeout(Promise.reject(new Error("x")), 1000)) === null, "error");
  let fire!: () => void;
  const pending = withTimeout(new Promise<number>(() => undefined), 10, (callback) => (fire = callback));
  fire();
  assert((await pending) === null, "timeout");
});

await check("the private state reset holds nothing", () => {
  const empty = emptyPrivateState<{ name: string }, { name: string }, string>();
  assert(empty.items.length === 0 && empty.selectedItem === null, "items");
  assert(empty.trashItems.length === 0 && empty.selectedTrashItem === null, "trash");
  assert(empty.searchResults === null && empty.driveTags.size === 0 && empty.openTagPickerFor === null, "search/tags");
  assert(empty.workspaceConflicts.size === 0, "workspace");
  assert(empty.versionStatusView === null && empty.pendingAgentAction === null, "versions/agent");
  assert(empty.extractionViews.size === 0, "extracted text");
  // Fresh containers each time: clearing never shares state with the previous account.
  const again = emptyPrivateState<{ name: string }, { name: string }, string>();
  assert(again.items !== empty.items && again.driveTags !== empty.driveTags, "fresh containers");
  assert(again.extractionViews !== empty.extractionViews, "fresh extraction map");
  for (const region of ["#document-list", "#inspector-content", "#version-history-body", "#ai-result"]) {
    assert((PRIVATE_REGIONS as readonly string[]).includes(region), `${region} is cleared`);
  }
});

console.log(`authState tests passed (${checks} checks)`);
