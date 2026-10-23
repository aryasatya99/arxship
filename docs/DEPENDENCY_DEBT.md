# Dependency debt

Known advisories in `src-tauri/Cargo.lock`, from `cargo audit` (cargo-audit 0.22.2, 2026-10-22). Re-run `cd src-tauri && cargo audit` before each release and update this list.

## Accepted

| Crate | Advisory | Kind | Comes from | Decision |
|---|---|---|---|---|
| `basic-toml` 0.1.10 | RUSTSEC-2026-0374 | unmaintained | `age` 0.12.1 → `i18n-embed-fl` / `i18n-embed-impl` (proc-macros) → `i18n-config` | Accepted with `age` for the backup format (decision 2026-10-22). No vulnerability. Build time only: the proc-macros read age's own translation config while compiling; it is not in the app binary and never sees user input. Revisit when `age` drops or replaces it. |

## Fixed

| Crate | Advisories | Fixed in | Date |
|---|---|---|---|
| `rustls` 0.23.45 | RUSTSEC-2026-0346, -0347, -0348, -0349 | 0.23.46 | 2026-10-22 |
| `rustls-webpki` 0.103.15 | RUSTSEC-2026-0382 | 0.103.16 | 2026-10-22 |
| `webpki-roots` 1.0.9 | RUSTSEC-2026-0381 | 1.0.10 | 2026-10-22 |

All three come only from `ureq` 2.12.1, the app's one HTTP client. The fix was `cargo update -p rustls@0.23.45 -p rustls-webpki@0.103.15 -p webpki-roots@1.0.9`: patch releases inside the ranges `ureq` 2 already allows, so only `Cargo.lock` changed (no `ureq` upgrade, no code change). `cargo audit` then reported 0 vulnerabilities.

Exposure before the fix was low. `ureq` is used in two places, both plain HTTP to the local API by default, where rustls is never used:

- `src-tauri/src/api_proxy.rs`: Ask and the search-index cleanup, fixed to `http://127.0.0.1:8000`.
- `src-tauri/src/remote.rs`: the remote Drive client, `http://127.0.0.1:8000` unless `ARXSHIP_REMOTE_API` is set (audit G4). TLS, and so these advisories, only apply if that variable points at an `https://` server.

Even then: -0346 needs the app to `Debug`-print a TLS session (it never does), -0347 needs ECH (`ureq` 2 does not enable it), -0348 needs rustls' `brotli` feature (not enabled). -0349, -0381 and -0382 would weaken certificate or key-exchange checks against an `https://` remote server.

## Planned: ureq 3

`ureq` 2 cannot stop a request from another thread: a blocking read only ends at its own timeout. Ask streaming (`src-tauri/src/ask_stream.rs`, 2026-10-23) therefore uses a small HTTP/1.1 client of its own over `std::net::TcpStream`, so that Stop, a newer question, a sign-out, or a closed window can `shutdown()` the socket at once and the API stops the model. It talks only to loopback (`127.0.0.1` or `::1`, written as an address, never resolved), plain HTTP, and is tested against malformed replies (oversized or cut-off headers, invalid or giant chunk sizes, odd line endings, connections dropped mid-header or mid-body).

Plan: move `api_proxy.rs`, `remote.rs`, and `ask_stream.rs` to `ureq` 3 when it can be cancelled from outside the request (or with a timeout per read plus a cancellation check), then delete the hand-written client. Keep the loopback lock and the malformed-reply tests.

## Other warnings

`cargo audit` also lists unmaintained or unsound warnings in Tauri's Linux GTK stack (`glib`, `zvariant`, and others). They come from `tauri` itself and are not used by the macOS build's own code.

## notify 8.2.0 (added 2026-10-23)

Pinned `=8.2.0`, `default-features = false`, feature `macos_fsevent` only. It watches the folders of Drive files ARXSHIP opened in another app (FSEvents, no polling). New transitive crates: `fsevent-sys`, `notify-types`, `walkdir` (and `bitflags`, `log`, `libc`, already present). `cargo audit` on 2026-10-23: no advisory for any of them; the six allowed warnings (see Other warnings) are unchanged.
