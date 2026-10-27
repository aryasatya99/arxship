//! Ask ARXSHIP with progress (Ask streaming M2).
//!
//! The window's question goes to the local API's POST /chat/stream with the
//! native session, as `api_proxy` does for POST /chat. The API answers with
//! one JSON event per line (NDJSON); each is checked here and handed to the
//! window through a Tauri channel. The answer itself arrives whole, already
//! through the API's output firewall.
//!
//! The connection is a plain HTTP/1.1 socket of our own, to loopback only
//! (127.0.0.1 or ::1, never a name to resolve), so that Stop, a newer
//! question, or a sign-out can shut it down at once (ureq 2 cannot be
//! interrupted from another thread; see docs/DEPENDENCY_DEBT.md): the API sees the disconnect and stops indexing or the
//! model. Every read waits at most `read_idle` (the API sends a heartbeat
//! every 15 s) and never past the `total` deadline.
//!
//! Checks per line: at most `max_event_bytes`, at most `max_stream_bytes`
//! in all, an unknown or malformed event is dropped, and nothing is handed
//! on once the session that asked has ended. Only a refusal before the
//! stream (401, 413, 400, 422) is an HTTP status for the window; anything
//! after that is an `error` event with a fixed message.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

use crate::api_proxy::{MAX_REQUEST_BYTES, REQUEST_TOO_LARGE, UNREACHABLE};
use crate::native_session::{self, NativeSession};
use crate::storage::{StorageError, SESSION_INVALID};

pub const STREAM_PATH: &str = "/chat/stream";

pub const STREAM_ENDED: &str = "ARXSHIP stopped answering before it finished.";
pub const TIMED_OUT: &str = "ARXSHIP took too long to answer.";
pub const INVALID_REPLY: &str = "ARXSHIP sent a reply this app cannot read.";

const PHASES: [&str; 4] = ["indexing", "searching", "thinking", "writing"];
const MAX_HEAD_BYTES: usize = 16 * 1024;
const MAX_ERROR_CODE: usize = 64;
const MAX_ERROR_MESSAGE: usize = 1000;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_event_bytes: usize,
    pub max_stream_bytes: usize,
    pub read_idle: Duration,
    pub total: Duration,
    pub connect: Duration,
}

impl Limits {
    pub const DEFAULT: Limits = Limits {
        max_event_bytes: 64 * 1024,
        max_stream_bytes: 4 * 1024 * 1024,
        read_idle: Duration::from_secs(60),
        total: Duration::from_secs(300),
        connect: Duration::from_secs(10),
    };
}

/// What the window is told, one event at a time.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AskEvent {
    Phase { phase: String },
    Heartbeat,
    Sources { sources: Vec<serde_json::Value> },
    Answer { text: String, indexing: serde_json::Value },
    Error { code: String, message: String },
    /// `cost_usd`: what a cloud provider charged for the answer, if any.
    Done {
        #[serde(skip_serializing_if = "Option::is_none")]
        cost_usd: Option<f64>,
    },
}

impl AskEvent {
    fn error(code: &str, message: &str) -> Self {
        Self::Error { code: code.to_string(), message: message.to_string() }
    }

    fn ends(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Error { .. })
    }
}

/// How the request ended, for the window: the API's status and body when
/// it refused before streaming, or `cancelled` (Stop, a newer question).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct StreamEnd {
    pub status: u16,
    pub body: serde_json::Value,
    pub cancelled: bool,
}

impl StreamEnd {
    fn finished() -> Self {
        Self { status: 200, body: serde_json::Value::Null, cancelled: false }
    }

    fn cancelled() -> Self {
        Self { status: 0, body: serde_json::Value::Null, cancelled: true }
    }
}

/// A cost above this is not believed (one request is capped far lower).
const MAX_COST_USD: f64 = 100.0;

/// One NDJSON line from the API, checked. `None`: dropped.
pub fn parse_event(line: &[u8]) -> Option<AskEvent> {
    let value: serde_json::Value = serde_json::from_slice(line).ok()?;
    let text = |name: &str| value.get(name).and_then(serde_json::Value::as_str);
    match text("type")? {
        "phase" => {
            let phase = text("phase")?;
            PHASES.contains(&phase).then(|| AskEvent::Phase { phase: phase.to_string() })
        }
        "heartbeat" => Some(AskEvent::Heartbeat),
        "sources" => Some(AskEvent::Sources { sources: value.get("sources")?.as_array()?.clone() }),
        "answer" => Some(AskEvent::Answer {
            text: text("text")?.to_string(),
            indexing: value.get("indexing").cloned().unwrap_or(serde_json::Value::Null),
        }),
        "error" => {
            let code = text("code")?;
            let message = text("message")?;
            let plain = !code.is_empty()
                && code.len() <= MAX_ERROR_CODE
                && code.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_');
            (plain && message.chars().count() <= MAX_ERROR_MESSAGE)
                .then(|| AskEvent::error(code, message))
        }
        "done" => Some(AskEvent::Done {
            cost_usd: value
                .get("cost_usd")
                .and_then(serde_json::Value::as_f64)
                .filter(|cost| cost.is_finite() && *cost > 0.0 && *cost <= MAX_COST_USD),
        }),
        _ => None,
    }
}

// ---- The question in flight: one per app, so one per session ----

struct Active {
    id: u64,
    socket: Option<TcpStream>,
    cancelled: Arc<AtomicBool>,
}

static ACTIVE_ASK: Mutex<Option<Active>> = Mutex::new(None);

fn active_slot() -> std::sync::MutexGuard<'static, Option<Active>> {
    ACTIVE_ASK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn stop(active: Active) {
    active.cancelled.store(true, Ordering::SeqCst);
    if let Some(socket) = active.socket {
        let _ = socket.shutdown(Shutdown::Both);
    }
}

/// A new question: whatever was in flight is cancelled first.
fn begin(id: u64) -> Arc<AtomicBool> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let previous = active_slot().replace(Active { id, socket: None, cancelled: cancelled.clone() });
    if let Some(previous) = previous {
        stop(previous);
    }
    cancelled
}

/// The connection of question `id`, so that it can be shut down. False if
/// it was cancelled (or replaced) while connecting.
fn attach(id: u64, socket: &TcpStream) -> bool {
    let mut slot = active_slot();
    match slot.as_mut() {
        Some(active) if active.id == id && !active.cancelled.load(Ordering::SeqCst) => {
            active.socket = socket.try_clone().ok();
            active.socket.is_some()
        }
        _ => false,
    }
}

fn finish(id: u64) {
    let mut slot = active_slot();
    if slot.as_ref().is_some_and(|active| active.id == id) {
        *slot = None;
    }
}

/// Stop: cancels question `id` if it is still the one in flight.
pub fn cancel(id: u64) -> bool {
    let mut slot = active_slot();
    if slot.as_ref().is_some_and(|active| active.id == id) {
        stop(slot.take().unwrap());
        return true;
    }
    false
}

/// Sign-out: cancels whatever is in flight.
pub fn cancel_active() {
    if let Some(active) = active_slot().take() {
        stop(active);
    }
}

// ---- HTTP/1.1 over the socket ----

/// Every read waits at most `idle`, and never past `deadline`.
struct Timed {
    socket: TcpStream,
    deadline: Instant,
    idle: Duration,
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.socket.set_read_timeout(Some(left.min(self.idle)))?;
        self.socket.read(buf).map_err(|error| match error.kind() {
            io::ErrorKind::WouldBlock => io::ErrorKind::TimedOut.into(),
            _ => error,
        })
    }
}

/// A `Transfer-Encoding: chunked` body. A chunk larger than `max` (the
/// whole stream's budget) is refused before anything of it is read.
struct Chunked<R> {
    inner: R,
    left: usize,
    done: bool,
    max: usize,
}

impl<R: BufRead> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            let mut size_line = Vec::new();
            (&mut self.inner).take(1024).read_until(b'\n', &mut size_line)?;
            if size_line.is_empty() {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            if !size_line.ends_with(b"\n") {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let size = std::str::from_utf8(&size_line)
                .ok()
                .and_then(|line| line.split(';').next())
                .and_then(|hex| usize::from_str_radix(hex.trim(), 16).ok())
                .ok_or(io::ErrorKind::InvalidData)?;
            if size == 0 {
                self.done = true;
                return Ok(0);
            }
            if size > self.max {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.left = size;
        }
        let wanted = buf.len().min(self.left);
        let read = self.inner.read(&mut buf[..wanted])?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= read;
        if self.left == 0 {
            let mut crlf = [0u8; 2];
            self.inner.read_exact(&mut crlf)?;
            if &crlf != b"\r\n" {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        Ok(read)
    }
}

struct Head {
    status: u16,
    chunked: bool,
    length: Option<usize>,
}

fn read_head(reader: &mut impl BufRead) -> io::Result<Head> {
    let mut read = 0usize;
    let mut line = Vec::new();
    let mut next_line = |line: &mut Vec<u8>| -> io::Result<()> {
        line.clear();
        let budget = MAX_HEAD_BYTES - read;
        reader.take(budget as u64).read_until(b'\n', line)?;
        read += line.len();
        if !line.ends_with(b"\n") {
            // Over the limit, or the connection closed mid-header.
            let kind = if line.len() == budget { io::ErrorKind::InvalidData } else { io::ErrorKind::UnexpectedEof };
            return Err(kind.into());
        }
        Ok(())
    };
    next_line(&mut line)?;
    let status_line = String::from_utf8_lossy(&line).to_string();
    let mut parts = status_line.split_whitespace();
    if !parts.next().is_some_and(|version| version.starts_with("HTTP/1.")) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let status = parts.next().and_then(|code| code.parse::<u16>().ok()).ok_or(io::ErrorKind::InvalidData)?;
    let mut head = Head { status, chunked: false, length: None };
    loop {
        next_line(&mut line)?;
        if line == b"\r\n" || line == b"\n" {
            return Ok(head);
        }
        let header = String::from_utf8_lossy(&line).to_ascii_lowercase();
        if let Some((name, value)) = header.split_once(':') {
            match name.trim() {
                "transfer-encoding" => head.chunked = value.contains("chunked"),
                "content-length" => head.length = value.trim().parse().ok(),
                _ => {}
            }
        }
    }
}

fn body_reader<'a>(reader: BufReader<Timed>, head: &Head, max: usize) -> Box<dyn BufRead + 'a> {
    if head.chunked {
        Box::new(BufReader::new(Chunked { inner: reader, left: 0, done: false, max }))
    } else if let Some(length) = head.length {
        Box::new(BufReader::new(reader.take(length as u64)))
    } else {
        Box::new(reader)
    }
}

/// The API's address: plain HTTP to 127.0.0.1 or ::1, written as an
/// address (nothing is resolved). Anything else is refused.
fn address(base: &str) -> Option<SocketAddr> {
    let address: SocketAddr = base.strip_prefix("http://")?.trim_end_matches('/').parse().ok()?;
    matches!(address.ip(), IpAddr::V4(ip) if ip == Ipv4Addr::LOCALHOST)
        .then_some(address)
        .or_else(|| matches!(address.ip(), IpAddr::V6(ip) if ip == Ipv6Addr::LOCALHOST).then_some(address))
}

/// Ask question `id` and hand each checked event to `emit` (false: the
/// window is gone, which cancels). Returns when the stream ends.
pub fn stream(
    session: &NativeSession,
    base: &str,
    id: u64,
    payload: &serde_json::Value,
    limits: Limits,
    emit: &mut dyn FnMut(AskEvent) -> bool,
) -> Result<StreamEnd, StorageError> {
    let token = session.token()?;
    let body = serde_json::to_vec(payload).map_err(|_| StorageError::invalid_path("Request is invalid"))?;
    if body.len() > MAX_REQUEST_BYTES {
        // Nothing is sent; the window shows its usual "too large" message.
        return Ok(StreamEnd { status: 413, body: serde_json::json!({ "detail": REQUEST_TOO_LARGE }), cancelled: false });
    }
    // A cloud provider's key (F4-M1), only when the question chose it.
    let key_header = Zeroizing::new(
        crate::provider_keys::headers_for(payload)
            .iter()
            .map(|(name, value)| format!("{name}: {}\r\n", value.as_str()))
            .collect::<String>(),
    );
    let cancelled = begin(id);
    let mut emit_and_record = |event: AskEvent| {
        if let AskEvent::Done { cost_usd } = &event {
            crate::provider_keys::record_cost(payload, *cost_usd);
        }
        emit(event)
    };
    let result = exchange(session, base, id, &token, &key_header, &body, limits, &cancelled, &mut emit_and_record);
    finish(id);
    result
}

#[allow(clippy::too_many_arguments)]
fn exchange(
    session: &NativeSession,
    base: &str,
    id: u64,
    token: &str,
    key_header: &str,
    body: &[u8],
    limits: Limits,
    cancelled: &AtomicBool,
    emit: &mut dyn FnMut(AskEvent) -> bool,
) -> Result<StreamEnd, StorageError> {
    let started = Instant::now();
    let unreachable = || StorageError::io(UNREACHABLE);
    let address = address(base).ok_or_else(unreachable)?;
    let socket = TcpStream::connect_timeout(&address, limits.connect).map_err(|_| unreachable())?;
    if !attach(id, &socket) {
        let _ = socket.shutdown(Shutdown::Both);
        return Ok(StreamEnd::cancelled());
    }
    let is_cancelled = || cancelled.load(Ordering::SeqCst);

    // Wiped when dropped; the socket's own buffers are outside this.
    let request = Zeroizing::new(format!(
        "POST {STREAM_PATH} HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\n\
         Accept: application/x-ndjson\r\nAuthorization: Bearer {token}\r\n{key_header}Content-Length: {}\r\n\
         Connection: close\r\n\r\n",
        body.len()
    ));
    let sent = socket
        .set_write_timeout(Some(limits.read_idle))
        .and_then(|_| (&socket).write_all(request.as_bytes()))
        .and_then(|_| (&socket).write_all(body));
    if sent.is_err() {
        return if is_cancelled() { Ok(StreamEnd::cancelled()) } else { Err(unreachable()) };
    }

    let timed = Timed {
        socket: socket.try_clone().map_err(|_| unreachable())?,
        deadline: started + limits.total,
        idle: limits.read_idle,
    };
    let mut reader = BufReader::new(timed);
    let head = match read_head(&mut reader) {
        Ok(head) => head,
        Err(_) if is_cancelled() => return Ok(StreamEnd::cancelled()),
        Err(error) if error.kind() == io::ErrorKind::TimedOut => return Err(StorageError::timeout(TIMED_OUT)),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => return Err(StorageError::io(INVALID_REPLY)),
        Err(_) => return Err(unreachable()),
    };
    let mut body = body_reader(reader, &head, limits.max_stream_bytes);

    if head.status != 200 {
        // Refused before streaming: the status and JSON body, as POST /chat.
        let mut bytes = Vec::new();
        let complete = (&mut body).take(limits.max_stream_bytes as u64 + 1).read_to_end(&mut bytes);
        if is_cancelled() {
            return Ok(StreamEnd::cancelled());
        }
        complete.map_err(|_| unreachable())?;
        if head.status == 401 {
            native_session::end_after_refusal(session, token);
        } else if !session.holds(token) {
            return Err(StorageError::unauthorized(SESSION_INVALID));
        }
        let reply = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        return Ok(StreamEnd { status: head.status, body: reply, cancelled: false });
    }

    let mut total = 0usize;
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = (&mut body).take(limits.max_event_bytes as u64 + 1).read_until(b'\n', &mut line);
        if is_cancelled() {
            return Ok(StreamEnd::cancelled());
        }
        let event = match read {
            Ok(0) => AskEvent::error("stream_ended", STREAM_ENDED),
            Ok(_) if line.len() > limits.max_event_bytes => AskEvent::error("invalid_reply", INVALID_REPLY),
            Ok(_) if total + line.len() > limits.max_stream_bytes => AskEvent::error("invalid_reply", INVALID_REPLY),
            Ok(_) if !line.ends_with(b"\n") => AskEvent::error("stream_ended", STREAM_ENDED),
            Ok(read) => {
                total += read;
                match parse_event(&line) {
                    Some(event) => event,
                    None => continue,
                }
            }
            Err(error) if error.kind() == io::ErrorKind::TimedOut => AskEvent::error("timed_out", TIMED_OUT),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => AskEvent::error("invalid_reply", INVALID_REPLY),
            Err(_) => AskEvent::error("stream_ended", STREAM_ENDED),
        };
        if !session.holds(token) {
            // Phase 6.3: signed out or switched while waiting. Nothing more
            // reaches the window, and the API is told to stop.
            let _ = socket.shutdown(Shutdown::Both);
            return Err(StorageError::unauthorized(SESSION_INVALID));
        }
        let ends = event.ends();
        if !emit(event) {
            let _ = socket.shutdown(Shutdown::Both);
            return Ok(StreamEnd::cancelled());
        }
        if ends {
            let _ = socket.shutdown(Shutdown::Both);
            return Ok(StreamEnd::finished());
        }
    }
}

#[cfg(test)]
#[path = "ask_stream_tests.rs"]
mod tests;
