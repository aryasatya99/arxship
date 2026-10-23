//! The app's own log file, for bug reports (docs/BUG_REPORT.md).
//!
//! macOS: ~/Library/Logs/com.naufalaryasatya.arxship/arxship.log (elsewhere
//! the local data folder), or ARXSHIP_APP_LOG_DIR. At 1 MiB the file moves
//! to arxship.log.1 (and .1 to .2); older lines are dropped.
//!
//! What is written: start and stop, panics, and errors in the window. None
//! of it may carry user data: messages go through `scrub`, which keeps code
//! locations and error names and replaces quoted text, paths, file names,
//! e-mail addresses, and anything token-shaped. Window lines are also
//! rate-limited, so a loop of errors cannot fill the disk.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const FILE_NAME: &str = "arxship.log";
pub const MAX_BYTES: u64 = 1024 * 1024;
const KEPT: u32 = 2;
const MAX_MESSAGE_CHARS: usize = 300;
const MAX_STACK_FRAMES: usize = 8;
const WINDOW_LINES_PER_MINUTE: u32 = 30;

static FILE: Mutex<()> = Mutex::new(());
static WINDOW_BUDGET: Mutex<Option<(Instant, u32)>> = Mutex::new(None);

pub fn dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ARXSHIP_APP_LOG_DIR") {
        return Some(PathBuf::from(dir));
    }
    #[cfg(target_os = "macos")]
    {
        dirs::home_dir().map(|home| home.join("Library/Logs/com.naufalaryasatya.arxship"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        dirs::data_local_dir().map(|data| data.join("com.naufalaryasatya.arxship/logs"))
    }
}

/// One line. A failure to log never stops the app.
pub fn write(level: &str, target: &str, message: &str) {
    if let Some(dir) = dir() {
        let _ = write_in(&dir, level, target, message);
    }
}

pub(crate) fn write_in(dir: &Path, level: &str, target: &str, message: &str) -> io::Result<()> {
    let _file = FILE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    fs::create_dir_all(dir)?;
    let path = dir.join(FILE_NAME);
    rotate(&path)?;
    let line = format!(
        "{} {level} {target}: {}\n",
        chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ"),
        message.replace(['\n', '\r'], " ")
    );
    OpenOptions::new().create(true).append(true).open(&path)?.write_all(line.as_bytes())
}

fn rotate(path: &Path) -> io::Result<()> {
    match fs::metadata(path) {
        Ok(meta) if meta.len() >= MAX_BYTES => {}
        _ => return Ok(()),
    }
    let numbered = |n: u32| path.with_file_name(format!("{FILE_NAME}.{n}"));
    for n in (1..KEPT).rev() {
        if numbered(n).exists() {
            fs::rename(numbered(n), numbered(n + 1))?;
        }
    }
    fs::rename(path, numbered(1))
}

/// Panics go to the log too (scrubbed), then to the default handler.
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info.location().map(|at| format!("{}:{}", at.file(), at.line())).unwrap_or_default();
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|text| text.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        write("ERROR", "panic", &format!("at {location}: {}", scrub(&payload)));
        default(info);
    }));
}

// ---- scrubbing ----

const DOCUMENT_EXTENSIONS: &[&str] = &[
    "txt", "md", "markdown", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "tsv", "rtf", "odt", "pages",
    "numbers", "key", "png", "jpg", "jpeg", "heic", "gif", "webp", "tif", "tiff", "svg", "mov", "mp4", "m4a", "mp3",
    "wav", "zip", "tar", "gz", "7z", "arxbackup", "epub", "eml", "ics", "vcf", "log", "yml", "yaml", "xml", "ini",
    "conf", "env",
];
const APP_ORIGINS: &[&str] = &["http://localhost:1420/", "tauri://localhost/", "http://tauri.localhost/", "http://127.0.0.1:1420/"];

/// Replace quoted text (whatever the quotes), then judge each word.
pub fn scrub(text: &str) -> String {
    let mut unquoted = String::with_capacity(text.len());
    let mut closing: Option<char> = None;
    for ch in text.chars() {
        match closing {
            Some(end) if ch == end => {
                closing = None;
                unquoted.push('…');
                unquoted.push(end);
            }
            Some(_) => {}
            None => {
                unquoted.push(ch);
                closing = match ch {
                    '"' => Some('"'),
                    '\'' => Some('\''),
                    '`' => Some('`'),
                    '“' => Some('”'),
                    '‘' => Some('’'),
                    '«' => Some('»'),
                    _ => None,
                };
            }
        }
    }
    if closing.is_some() {
        unquoted.push('…');
    }
    let words: Vec<String> = unquoted.split_whitespace().map(scrub_word).collect();
    let joined = words.join(" ");
    if joined.chars().count() > MAX_MESSAGE_CHARS {
        joined.chars().take(MAX_MESSAGE_CHARS).collect::<String>() + " […]"
    } else {
        joined
    }
}

fn scrub_word(word: &str) -> String {
    let core = word.trim_matches(|c: char| "()[]{}<>,;!?".contains(c));
    if core.is_empty() {
        return word.to_string();
    }
    let replace = |marker: &str| word.replacen(core, marker, 1);
    // The app's own code (a stack frame may name its function first:
    // `render@http://localhost:1420/...`): keep the name, file, and position.
    for origin in APP_ORIGINS {
        if let Some(at) = core.find(origin) {
            let function = &core[..at];
            let plain = function.is_empty()
                || (function.ends_with('@')
                    && function[..function.len() - 1].chars().all(|c| c.is_ascii_alphanumeric() || "_$.<>".contains(c)));
            if plain {
                let rest = &core[at + origin.len()..];
                let file = rest.rsplit('/').next().unwrap_or(rest);
                return replace(&format!("{function}<app>/{file}"));
            }
        }
    }
    let lower = core.to_ascii_lowercase();
    if lower.starts_with("bearer") || lower.starts_with("ses_") || lower.starts_with("sk-") || lower.starts_with("eyj") {
        return replace("[TOKEN]");
    }
    if core.contains('@') && core.contains('.') {
        return replace("[EMAIL]");
    }
    if core.contains("://") {
        return replace("[URL]");
    }
    if core.contains('/') || core.contains('\\') || core.starts_with('~') {
        return replace("[PATH]");
    }
    if let Some((_, extension)) = core.rsplit_once('.') {
        let extension = extension.split(':').next().unwrap_or(extension).to_ascii_lowercase();
        if DOCUMENT_EXTENSIONS.contains(&extension.as_str()) {
            return replace("[FILE]");
        }
    }
    let hexish = core.chars().filter(char::is_ascii_hexdigit).count();
    if core.len() >= 24 && hexish * 10 >= core.len() * 8 {
        return replace("[ID]");
    }
    word.to_string()
}

// ---- errors in the window ----

fn window_allowed(now: Instant) -> bool {
    let mut budget = WINDOW_BUDGET.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match budget.as_mut() {
        Some((start, count)) if now.duration_since(*start) < Duration::from_secs(60) => {
            *count += 1;
            *count <= WINDOW_LINES_PER_MINUTE
        }
        _ => {
            *budget = Some((now, 1));
            true
        }
    }
}

/// The line for an error in the window: kind, error name, scrubbed message,
/// where it happened, and a few scrubbed stack frames.
pub(crate) fn window_line(kind: &str, name: &str, message: &str, location: &str, stack: &[String]) -> Option<String> {
    let kind = match kind {
        "error" | "unhandledrejection" | "console" => kind,
        _ => return None,
    };
    let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect();
    let frames: Vec<String> = stack.iter().take(MAX_STACK_FRAMES).map(|frame| scrub(frame)).collect();
    let mut line = format!("{kind} {}: {}", if name.is_empty() { "Error" } else { &name }, scrub(message));
    if !location.is_empty() {
        line.push_str(&format!(" at {}", scrub(location)));
    }
    if !frames.is_empty() {
        line.push_str(&format!(" | {}", frames.join(" < ")));
    }
    Some(line)
}

/// Refusals a person causes and reads on screen (a taken name, a wrong
/// password): logged, but they are not failures.
const EXPECTED_CODES: &[&str] = &[
    "invalid_name", "already_exists", "invalid_path", "path_traversal", "not_found", "not_a_directory", "not_a_file",
    "wrong_password", "password_reused", "cancelled", "conflict", "unsupported", "rate_limited",
];
/// Conditions worth a look that are not ARXSHIP failing (an ended session,
/// a busy vault, a damaged backup file).
const ATTENTION_CODES: &[&str] = &[
    "unauthorized", "unauthenticated", "timeout", "busy", "outside_root", "backup_corrupt", "unsupported_version",
    "link_outside_vault", "interrupted",
];

/// The level for a window error by its name: a Rust refusal is
/// `StorageError_<code>`; anything else (a TypeError, an unknown code) is
/// a real failure.
pub(crate) fn window_level(name: &str) -> &'static str {
    match name.strip_prefix("StorageError_") {
        Some(code) if EXPECTED_CODES.contains(&code) => "INFO",
        Some(code) if ATTENTION_CODES.contains(&code) => "WARN",
        _ => "ERROR",
    }
}

/// The window reports an error (an uncaught exception, a rejected promise,
/// or console.error). Nothing is returned; nothing of it is trusted.
#[tauri::command]
pub fn log_window_error(kind: String, name: String, message: String, location: String, stack: Vec<String>) {
    if !window_allowed(Instant::now()) {
        return;
    }
    if let Some(line) = window_line(&kind, &name, &message, &location, &stack) {
        write(window_level(&name), "window", &line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arxship-app-log-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn lines_are_timestamped_single_lines() {
        let dir = scratch("lines");
        write_in(&dir, "INFO", "app", "started ARXSHIP 0.1.0\nsecond line").unwrap();
        let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        let line = text.lines().next().unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(line.ends_with(" INFO app: started ARXSHIP 0.1.0 second line"), "{line}");
        assert!(chrono::DateTime::parse_from_rfc3339(line.split(' ').next().unwrap()).is_ok(), "{line}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_file_rotates_at_its_size_and_keeps_two_older_copies() {
        let dir = scratch("rotate");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        for round in 0..4 {
            fs::write(&path, vec![b'x'; MAX_BYTES as usize]).unwrap();
            write_in(&dir, "INFO", "app", &format!("round {round}")).unwrap();
            assert!(fs::read_to_string(&path).unwrap().contains(&format!("round {round}")));
            assert!(fs::metadata(&path).unwrap().len() < 200, "the current file starts over");
        }
        assert!(dir.join("arxship.log.1").exists() && dir.join("arxship.log.2").exists());
        assert!(!dir.join("arxship.log.3").exists(), "only two older copies are kept");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scrubbing_keeps_code_and_drops_user_data() {
        let cases = [
            ("Cannot open \"Projects/Q3 salaries.xlsx\"", "Cannot open \"…\""),
            ("Cannot read properties of undefined (reading 'name')", "Cannot read properties of undefined (reading '…')"),
            ("ENOENT /Users/naufal/ARXSHIP-Vault/drive/secret", "ENOENT [PATH]"),
            ("failed for alice@example.com", "failed for [EMAIL]"),
            ("token ses_abcdef0123456789abcdef", "token [TOKEN]"),
            ("Bearer abc.def", "[TOKEN] abc.def"),
            ("key sk-ant-api03-SECRET", "key [TOKEN]"),
            ("opened budget.pdf and notes.md", "opened [FILE] and [FILE]"),
            ("at http://localhost:1420/src/main.ts:3921:7", "at <app>/main.ts:3921:7"),
            ("at tauri://localhost/assets/index-DJ3prjzA.js:1:2345", "at <app>/index-DJ3prjzA.js:1:2345"),
            ("sent to https://evil.example/x?q=1", "sent to [URL]"),
            ("doc 3f9a1c2b4d5e6f708192a3b4c5d6e7f8 gone", "doc [ID] gone"),
            ("TypeError in renderAskStream", "TypeError in renderAskStream"),
            ("unclosed \"quote that never ends", "unclosed \"…"),
            ("“curly” and ‘single’", "“…” and ‘…’"),
        ];
        for (input, expected) in cases {
            assert_eq!(scrub(input), expected, "{input}");
        }
        assert!(scrub(&"word ".repeat(200)).ends_with(" […]"));
    }

    #[test]
    fn window_lines_carry_no_user_data_and_unknown_kinds_are_dropped() {
        let stack = vec![
            "renderAskStream@http://localhost:1420/src/main.ts:3200:9".to_string(),
            "showFile@tauri://localhost/assets/index-a.js:1:99 \"Diary 2026.txt\"".to_string(),
        ];
        let line = window_line(
            "error",
            "TypeError<script>",
            "x is undefined while opening \"Diary 2026.txt\" from /Users/n/ARXSHIP-Vault",
            "http://localhost:1420/src/main.ts:3200:9",
            &stack,
        )
        .unwrap();
        assert_eq!(
            line,
            "error TypeErrorscript: x is undefined while opening \"…\" from [PATH] at <app>/main.ts:3200:9 \
             | renderAskStream@<app>/main.ts:3200:9 < showFile@<app>/index-a.js:1:99 \"…\""
        );
        for leaked in ["Diary", "/Users", "ARXSHIP-Vault", "<script>"] {
            assert!(!line.contains(leaked), "{leaked}: {line}");
        }
        assert_eq!(window_line("debug", "E", "m", "", &[]), None);
    }

    #[test]
    fn start_and_stop_are_both_logged() {
        let lib = include_str!("lib.rs");
        assert!(lib.contains("app_log::write(\"INFO\", \"app\", &format!(\"started ARXSHIP"), "start is logged");
        // `Builder::run` never returns: "stopped" must come from RunEvent::Exit.
        let exit = lib.find("tauri::RunEvent::Exit").expect("the exit event is handled");
        assert!(lib[exit..].contains("app_log::write(\"INFO\", \"app\", \"stopped\")"), "stop is logged on exit");
        assert!(!lib.contains(".run(tauri::generate_context!())"), "run(context) exits without returning");
    }

    #[test]
    fn expected_refusals_are_info_or_warn_and_only_real_failures_are_error() {
        for code in ["invalid_name", "already_exists", "invalid_path", "not_found", "wrong_password", "cancelled", "conflict"] {
            assert_eq!(window_level(&format!("StorageError_{code}")), "INFO", "{code}");
        }
        for code in ["unauthorized", "timeout", "busy", "backup_corrupt"] {
            assert_eq!(window_level(&format!("StorageError_{code}")), "WARN", "{code}");
        }
        for name in ["StorageError_io", "StorageError_audit_failed", "StorageError_something_new", "TypeError", "Error", ""] {
            assert_eq!(window_level(name), "ERROR", "{name}");
        }
    }

    #[test]
    fn a_flood_of_window_errors_is_cut_off_each_minute() {
        let start = Instant::now();
        *WINDOW_BUDGET.lock().unwrap() = None;
        let allowed = (0..100).filter(|_| window_allowed(start)).count();
        assert_eq!(allowed, WINDOW_LINES_PER_MINUTE as usize);
        assert!(window_allowed(start + Duration::from_secs(61)), "a new minute, a new budget");
    }
}
