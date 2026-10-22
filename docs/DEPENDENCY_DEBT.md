# Dependency debt

Known advisories in `src-tauri/Cargo.lock`, from `cargo audit` (cargo-audit 0.22.2, 2026-10-22). Re-run `cd src-tauri && cargo audit` before each release and update this list.

## Accepted

| Crate | Advisory | Kind | Comes from | Decision |
|---|---|---|---|---|
| `basic-toml` 0.1.10 | RUSTSEC-2026-0374 | unmaintained | `age` 0.12.1 → `i18n-embed-fl` / `i18n-embed-impl` (proc-macros) → `i18n-config` | Accepted with `age` for the backup format (decision 2026-10-22). No vulnerability. Build time only: the proc-macros read age's own translation config while compiling; it is not in the app binary and never sees user input. Revisit when `age` drops or replaces it. |

## Scheduled after backup M5

| Crate | Advisories | Kind | Comes from |
|---|---|---|---|
| `rustls` 0.23.45 | RUSTSEC-2026-0346, -0347, -0348, -0349 | vulnerability | `ureq` 2 (remote Drive client, `src-tauri/src/remote.rs`) |
| `rustls-webpki` 0.103.15 | RUSTSEC-2026-0382 | vulnerability | `ureq` 2 |
| `webpki-roots` 1.0.9 | RUSTSEC-2026-0381 | vulnerability | `ureq` 2 |

These were present before the backup work. The plan: update `ureq` (or its `rustls` / `webpki-roots` pins) to fixed versions and re-run `cargo audit` and `npm run test:all`.

## Other warnings

`cargo audit` also lists unmaintained or unsound warnings in Tauri's Linux GTK stack (`glib`, `zvariant`, and others). They come from `tauri` itself and are not used by the macOS build's own code.
