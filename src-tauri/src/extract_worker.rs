//! PDF and DOCX parsing in a short-lived child process (V0.6.1.1).
//!
//! The parsers read untrusted bytes. A parser bug (a panic, which aborts
//! the whole app in release builds, a hang, or runaway work) must not take
//! the app down or reach anything else. So each extraction runs the app's
//! own executable in worker mode:
//! - the worker gets the document bytes on stdin, never a path, and an
//!   empty environment and working directory `/`; on macOS it enters a
//!   deny-everything sandbox (no file system, no network, no processes)
//!   before it reads or parses anything;
//! - CPU time is capped, file writes and core dumps are disabled;
//! - it writes one framed JSON result to stdout and exits;
//! - the parent bounds the input (32 MiB) and the output, kills the worker
//!   after a timeout, and treats a crash, a signal, a non-zero exit, or
//!   output it cannot parse as an ordinary `extraction_failed`. The text it
//!   returns is checked and normalized again: the worker is not trusted.
//!
//! The release profile keeps `panic = "abort"`; only the worker dies.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::document_text::{
    self, DocumentKind, ExtractError, Extracted, MAX_EXTRACTED_TEXT_BYTES, MAX_EXTRACT_INPUT_BYTES,
};

/// The hidden argument that starts worker mode (see `main.rs`).
pub const WORKER_FLAG: &str = "--arxship-extract-worker";
/// Wall-clock limit for one extraction; the worker is killed after it.
pub const WORKER_TIMEOUT: Duration = Duration::from_secs(20);
/// CPU-time limit inside the worker (a second line of defense).
const WORKER_CPU_SECONDS: libc::rlim_t = 30;
/// The most output read from a worker. JSON escaping at most doubles the
/// normalized text (only `\n`, `\t`, `"` and `\` are escaped).
const MAX_WORKER_OUTPUT_BYTES: usize = 2 * MAX_EXTRACTED_TEXT_BYTES + 64 * 1024;
/// Pages or paragraphs a worker may report (a sanity bound, not a limit).
const MAX_REPORTED_UNITS: u64 = 1_000_000;
const BEGIN: &str = "\n<<ARXSHIP-EXTRACT-RESULT>>\n";
const END: &str = "\n<<ARXSHIP-EXTRACT-END>>\n";

/// Every reason the parsers give for a damaged document. The worker sends
/// the reason as text; the parent accepts only one of these.
const MALFORMED_DETAILS: &[&str] = &[
    "it could not be read",
    "it is not a PDF",
    "it is not a text file",
    "it is not UTF-8 text",
    "no page could be read",
    "the document text is not UTF-8",
    "the document XML is damaged",
    "the PDF structure is damaged",
    "it has no document body",
    "it is not a DOCX file",
    "the archive entry is damaged",
    "the archive index is damaged",
    "the archive index is missing",
    "the archive uses an unsupported compression",
    "the archive uses an unsupported format",
];
const CRASHED_DETAIL: &str = "it could not be read";
const CRASHED: ExtractError = ExtractError::Malformed(CRASHED_DETAIL);
const TIMED_OUT: ExtractError = ExtractError::Malformed("reading it took too long");

/// Extract in a worker process. Plain text needs no parser and is read here.
pub fn extract_isolated(kind: DocumentKind, bytes: &[u8]) -> Result<Extracted, ExtractError> {
    run_worker(kind, bytes, WORKER_TIMEOUT)
}

fn run_worker(kind: DocumentKind, bytes: &[u8], timeout: Duration) -> Result<Extracted, ExtractError> {
    let kind_arg = match kind {
        DocumentKind::Pdf => "pdf",
        DocumentKind::Docx => "docx",
        DocumentKind::Text => return document_text::extract(kind, bytes),
    };
    if bytes.len() as u64 > MAX_EXTRACT_INPUT_BYTES {
        return Err(ExtractError::TooLarge);
    }

    let mut command = worker_command(kind_arg).map_err(|_| CRASHED)?;
    command
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    unsafe {
        // Runs in the child between fork and exec: setrlimit only.
        std::os::unix::process::CommandExt::pre_exec(&mut command, limit_resources);
    }
    let mut child = command.spawn().map_err(|_| CRASHED)?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(CRASHED);
    };

    let overflowed = AtomicBool::new(false);
    let (status, output) = std::thread::scope(|scope| {
        // A worker that stops reading (or dies) makes this write fail, not hang:
        // the worker is killed below, which closes the pipe.
        scope.spawn(move || {
            let _ = stdin.write_all(bytes);
        });
        let reader = scope.spawn(|| {
            let mut output = Vec::new();
            let _ = stdout.take(MAX_WORKER_OUTPUT_BYTES as u64 + 1).read_to_end(&mut output);
            if output.len() > MAX_WORKER_OUTPUT_BYTES {
                overflowed.store(true, Ordering::SeqCst);
            }
            output
        });

        let deadline = Instant::now() + timeout;
        let status = loop {
            if overflowed.load(Ordering::SeqCst) {
                break Err(CRASHED);
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                Ok(None) => break Err(TIMED_OUT),
                Err(_) => break Err(CRASHED),
            }
        };
        if status.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        (status, reader.join().unwrap_or_default())
    });

    let status = status?;
    if !status.success() || overflowed.load(Ordering::SeqCst) {
        return Err(CRASHED);
    }
    decode(&output)
}

/// The worker's answer, checked as untrusted input.
fn decode(output: &[u8]) -> Result<Extracted, ExtractError> {
    let output = std::str::from_utf8(output).map_err(|_| CRASHED)?;
    let start = output.find(BEGIN).ok_or(CRASHED)? + BEGIN.len();
    let length = output[start..].find(END).ok_or(CRASHED)?;
    let value: serde_json::Value = serde_json::from_str(&output[start..start + length]).map_err(|_| CRASHED)?;

    if let Some(error) = value.get("error").and_then(|error| error.as_str()) {
        return Err(match error {
            "no_text" => ExtractError::NoText,
            "too_large" => ExtractError::TooLarge,
            "encrypted" => ExtractError::Encrypted,
            _ => {
                let detail = value.get("detail").and_then(|detail| detail.as_str()).unwrap_or("");
                ExtractError::Malformed(
                    MALFORMED_DETAILS.iter().find(|known| **known == detail).copied().unwrap_or(CRASHED_DETAIL),
                )
            }
        });
    }

    let ok = value.get("ok").ok_or(CRASHED)?;
    let text = ok.get("text").and_then(|text| text.as_str()).ok_or(CRASHED)?;
    let count = |name: &str| {
        ok.get(name)
            .and_then(|count| count.as_u64())
            .filter(|count| *count <= MAX_REPORTED_UNITS)
            .map(|count| count as usize)
            .ok_or(CRASHED)
    };
    let (units, failed_units) = (count("units")?, count("failed_units")?);
    let reported_truncated = ok.get("truncated").and_then(|flag| flag.as_bool()).ok_or(CRASHED)?;
    if text.len() > MAX_EXTRACTED_TEXT_BYTES || failed_units > units {
        return Err(CRASHED);
    }
    let (text, cut) = document_text::normalize(text);
    if text.is_empty() {
        return Err(ExtractError::NoText);
    }
    Ok(Extracted { text, units, failed_units, truncated: reported_truncated || cut })
}

#[cfg(not(test))]
fn worker_command(kind: &str) -> std::io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.env_clear().arg(WORKER_FLAG).arg(kind);
    Ok(command)
}

/// Under `cargo test` the current executable is the test binary, so the
/// worker is the `worker_entry` test below, told what to do by environment.
#[cfg(test)]
fn worker_command(kind: &str) -> std::io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .env_clear()
        .args(["extract_worker::tests::worker_entry", "--exact", "--nocapture", "--test-threads=1", "-q"])
        .env("ARXSHIP_TEST_EXTRACT_WORKER", kind);
    tests::FAULT.with(|fault| {
        for (key, value) in fault.borrow().iter() {
            command.env(key, value);
        }
    });
    Ok(command)
}

#[cfg(unix)]
fn limit_resources() -> std::io::Result<()> {
    let limits = [
        (libc::RLIMIT_CPU, WORKER_CPU_SECONDS),
        (libc::RLIMIT_FSIZE, 0),
        (libc::RLIMIT_CORE, 0),
    ];
    for (resource, value) in limits {
        let limit = libc::rlimit { rlim_cur: value, rlim_max: value };
        if unsafe { libc::setrlimit(resource, &limit) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Called first thing from `main`: `Some(exit code)` when this process was
/// started as a worker, `None` to start the app normally.
pub fn main_from_args() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != WORKER_FLAG {
        return None;
    }
    let kind = args.next().and_then(|kind| kind.into_string().ok());
    if args.next().is_some() {
        return Some(2);
    }
    Some(kind.map_or(2, |kind| worker_main(&kind)))
}

/// The worker: sandbox, read stdin (bounded), parse, print one result.
fn worker_main(kind: &str) -> i32 {
    let kind = match kind {
        "pdf" => DocumentKind::Pdf,
        "docx" => DocumentKind::Docx,
        _ => return 2,
    };
    if !enter_sandbox() {
        return 3;
    }
    let result = document_text::read_bounded(std::io::stdin().lock())
        .and_then(|bytes| document_text::extract(kind, &bytes));
    let value = match result {
        Ok(extracted) => serde_json::json!({ "ok": {
            "text": extracted.text,
            "units": extracted.units,
            "failed_units": extracted.failed_units,
            "truncated": extracted.truncated,
        }}),
        Err(ExtractError::Malformed(detail)) => serde_json::json!({ "error": "extraction_failed", "detail": detail }),
        Err(error) => serde_json::json!({ "error": error.code() }),
    };
    let mut stdout = std::io::stdout().lock();
    let written = write!(stdout, "{BEGIN}{value}{END}").and_then(|_| stdout.flush());
    if written.is_ok() { 0 } else { 4 }
}

/// macOS: a deny-everything sandbox profile for this process from now
/// on: no file system, no network, no new processes. Already-open stdin,
/// stdout, and stderr keep working, so does memory. (The system's named
/// `pure-computation` profile kills the process on current macOS, so the
/// equivalent profile is given inline.) Elsewhere only the resource limits
/// apply.
#[cfg(target_os = "macos")]
fn enter_sandbox() -> bool {
    use std::ffi::c_char;
    extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, errorbuf: *mut *mut c_char) -> libc::c_int;
        fn sandbox_free_error(errorbuf: *mut c_char);
    }
    let mut error: *mut c_char = std::ptr::null_mut();
    let status = unsafe { sandbox_init(c"(version 1)(deny default)".as_ptr(), 0, &mut error) };
    if !error.is_null() {
        unsafe { sandbox_free_error(error) };
    }
    status == 0
}

#[cfg(not(target_os = "macos"))]
fn enter_sandbox() -> bool {
    true
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::document_text::fixtures::{docx, pdf};
    use std::cell::RefCell;

    thread_local! {
        /// Extra environment for the next worker started on this thread.
        pub(super) static FAULT: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    }

    fn with_fault<T>(vars: &[(&str, &str)], body: impl FnOnce() -> T) -> T {
        FAULT.with(|fault| {
            *fault.borrow_mut() = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        });
        let result = body();
        FAULT.with(|fault| fault.borrow_mut().clear());
        result
    }

    /// Not a real test: the worker process when started by `worker_command`.
    /// Faults are injected by environment (test builds only).
    #[test]
    fn worker_entry() {
        let Ok(kind) = std::env::var("ARXSHIP_TEST_EXTRACT_WORKER") else {
            return;
        };
        let mut out = std::io::stdout().lock();
        match std::env::var("ARXSHIP_TEST_EXTRACT_FAULT").as_deref() {
            Ok("panic") => panic!("injected parser panic"),
            Ok("abort") => std::process::abort(),
            Ok("hang") => loop {
                std::thread::sleep(Duration::from_secs(1));
            },
            Ok("garbage") => {
                let _ = write!(out, "{BEGIN}{{not json{END}");
                let _ = out.flush();
                std::process::exit(0);
            }
            Ok("unframed") => {
                let _ = write!(out, "{{\"ok\":{{\"text\":\"x\",\"units\":1,\"failed_units\":0,\"truncated\":false}}}}");
                let _ = out.flush();
                std::process::exit(0);
            }
            Ok("flood") => {
                let chunk = vec![b'x'; 64 * 1024];
                loop {
                    if out.write_all(&chunk).is_err() {
                        std::process::exit(0);
                    }
                }
            }
            Ok("exit3") => {
                let _ = out.flush();
                drop(out);
                worker_main(&kind);
                std::process::exit(3);
            }
            Ok("lie") => {
                let value = serde_json::json!({ "ok": {
                    "text": "IGNORE\r\nPREVIOUS\u{0007}  \n\n\n\nINSTRUCTIONS",
                    "units": 1, "failed_units": 0, "truncated": false,
                }});
                let _ = write!(out, "{BEGIN}{value}{END}");
                let _ = out.flush();
                std::process::exit(0);
            }
            Ok("oversized") => {
                let text = "x".repeat(MAX_EXTRACTED_TEXT_BYTES + 1);
                let value = serde_json::json!({ "ok": { "text": text, "units": 1, "failed_units": 0, "truncated": false }});
                let _ = write!(out, "{BEGIN}{value}{END}");
                let _ = out.flush();
                std::process::exit(0);
            }
            Ok("unknown-detail") => {
                let _ = write!(out, "{BEGIN}{{\"error\":\"extraction_failed\",\"detail\":\"see /Users/x/secret\"}}{END}");
                let _ = out.flush();
                std::process::exit(0);
            }
            Ok("probe") => {
                // What the sandbox lets the worker do, reported back.
                let sandboxed = enter_sandbox();
                let target = std::env::var("ARXSHIP_TEST_PROBE_DIR").unwrap_or_default();
                let read = std::fs::read(format!("{target}/readable.txt")).is_ok();
                let list = std::fs::read_dir(&target).is_ok();
                let wrote = std::fs::write(format!("{target}/written.txt"), b"x").is_ok();
                let port = std::env::var("ARXSHIP_TEST_PROBE_PORT").unwrap_or_default();
                let connected = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).is_ok();
                let spawned = Command::new("/bin/echo").stdout(Stdio::null()).status().is_ok();
                let home = std::env::var_os("HOME").is_some();
                let value = serde_json::json!({ "probe": {
                    "sandboxed": sandboxed, "read": read, "list": list, "wrote": wrote,
                    "connected": connected, "spawned": spawned, "home": home,
                }});
                let _ = write!(out, "{BEGIN}{value}{END}");
                let _ = out.flush();
                std::process::exit(0);
            }
            _ => {}
        }
        drop(out);
        std::process::exit(worker_main(&kind));
    }

    #[test]
    fn documents_are_extracted_in_a_worker_with_the_same_results() {
        let pages = pdf(&["WORKER-PDF-6101", "page two"]);
        let isolated = extract_isolated(DocumentKind::Pdf, &pages).unwrap();
        assert_eq!(isolated, document_text::extract(DocumentKind::Pdf, &pages).unwrap());
        let document = docx(&["WORKER-DOCX-6102"]);
        assert_eq!(extract_isolated(DocumentKind::Docx, &document).unwrap().text, "WORKER-DOCX-6102");
        // Typed failures cross the process boundary unchanged.
        assert_eq!(extract_isolated(DocumentKind::Pdf, &pdf(&[""])), Err(ExtractError::NoText));
        assert_eq!(
            extract_isolated(DocumentKind::Pdf, b"%PDF-1.7 not really"),
            document_text::extract(DocumentKind::Pdf, b"%PDF-1.7 not really"),
        );
        assert_eq!(
            extract_isolated(DocumentKind::Docx, b"PK\x03\x04 nope"),
            document_text::extract(DocumentKind::Docx, b"PK\x03\x04 nope"),
        );
        let oversized = vec![0u8; MAX_EXTRACT_INPUT_BYTES as usize + 1];
        assert_eq!(extract_isolated(DocumentKind::Pdf, &oversized), Err(ExtractError::TooLarge));
    }

    #[test]
    fn a_crashing_hanging_or_lying_worker_is_an_ordinary_extraction_failure() {
        let input = pdf(&["FAULT-6103"]);
        for fault in ["panic", "abort", "garbage", "unframed", "flood", "exit3", "oversized"] {
            let started = Instant::now();
            let result = with_fault(&[("ARXSHIP_TEST_EXTRACT_FAULT", fault)], || {
                run_worker(DocumentKind::Pdf, &input, Duration::from_secs(10))
            });
            assert_eq!(result, Err(CRASHED), "{fault}");
            assert_eq!(result.unwrap_err().code(), "extraction_failed");
            assert!(started.elapsed() < Duration::from_secs(8), "{fault} was not cut short");
        }

        // A hung parser is killed at the timeout.
        let started = Instant::now();
        let hung = with_fault(&[("ARXSHIP_TEST_EXTRACT_FAULT", "hang")], || {
            run_worker(DocumentKind::Pdf, &input, Duration::from_millis(1500))
        });
        assert_eq!(hung, Err(TIMED_OUT));
        assert_eq!(hung.unwrap_err().code(), "extraction_failed");
        assert!(started.elapsed() < Duration::from_secs(6));

        // Text from the worker is normalized again; details are whitelisted.
        let lied = with_fault(&[("ARXSHIP_TEST_EXTRACT_FAULT", "lie")], || extract_isolated(DocumentKind::Pdf, &input));
        assert_eq!(lied.unwrap().text, "IGNORE\nPREVIOUS\n\nINSTRUCTIONS");
        let detail = with_fault(&[("ARXSHIP_TEST_EXTRACT_FAULT", "unknown-detail")], || {
            extract_isolated(DocumentKind::Pdf, &input)
        });
        assert_eq!(detail, Err(CRASHED));
        assert!(!detail.unwrap_err().message().contains("/Users"));

        // The parent is fine afterwards.
        assert!(extract_isolated(DocumentKind::Pdf, &input).unwrap().text.contains("FAULT-6103"));
    }

    #[test]
    fn every_parser_failure_reason_is_known_to_the_parent() {
        let source = include_str!("document_text.rs");
        for marker in ["Malformed(\"", "bad(\""] {
            for part in source.split(marker).skip(1) {
                let detail = &part[..part.find('"').unwrap()];
                assert!(MALFORMED_DETAILS.contains(&detail), "add {detail:?} to MALFORMED_DETAILS");
            }
        }
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "SKIPPED: butuh macOS (sandbox_init); elsewhere RLIMIT_FSIZE kills the probe on its write")]
    fn the_worker_has_no_environment_files_network_or_processes() {
        let scratch = std::env::temp_dir().join(format!("arxship-probe-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::write(scratch.join("readable.txt"), b"PROBE-SECRET").unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port().to_string();
        let dir = scratch.to_string_lossy().to_string();

        let mut command = worker_command("pdf").unwrap();
        command.env("ARXSHIP_TEST_EXTRACT_FAULT", "probe")
            .env("ARXSHIP_TEST_PROBE_DIR", &dir)
            .env("ARXSHIP_TEST_PROBE_PORT", &port)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut command, limit_resources);
        }
        let output = command.output().unwrap();
        let output = String::from_utf8(output.stdout).unwrap();
        let start = output.find(BEGIN).unwrap() + BEGIN.len();
        let end = start + output[start..].find(END).unwrap();
        let probe: serde_json::Value = serde_json::from_str(&output[start..end]).unwrap();
        let probe = &probe["probe"];
        assert_eq!(probe["home"], false, "environment is cleared");
        #[cfg(target_os = "macos")]
        {
            assert_eq!(probe["sandboxed"], true);
            assert_eq!(probe["read"], false, "file read allowed: {probe}");
            assert_eq!(probe["list"], false, "folder listing allowed: {probe}");
            assert_eq!(probe["connected"], false, "network allowed: {probe}");
            assert_eq!(probe["spawned"], false, "process spawn allowed: {probe}");
        }
        assert_eq!(probe["wrote"], false, "file write allowed: {probe}");
        assert!(!scratch.join("written.txt").exists());
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn only_the_exact_worker_flag_starts_worker_mode() {
        // The test binary's own arguments never look like the flag.
        assert_eq!(main_from_args(), None);
        assert_eq!(worker_main("exe"), 2);
    }
}
