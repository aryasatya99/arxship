//! Ask ARXSHIP's calls to the local ARXSHIP API, made natively (phase 6).
//! Questions themselves stream through `ask_stream`; this is the rest.
//!
//! The API authenticates with the desktop session as a bearer token. The
//! window no longer has that token, so Rust sends these two requests for it,
//! adding the header itself. The window chooses neither the server nor the
//! path: both are fixed here. The API contract is unchanged.

use std::io::Read;
use std::time::Duration;

use crate::native_session::{self, NativeSession};
use crate::storage::{StorageError, SESSION_INVALID};

/// The local ARXSHIP API. Fixed, so the session can only go here.
pub const API_BASE: &str = "http://127.0.0.1:8000";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiRoute {
    ActionProposal,
    /// Settings → Clean up search index: the dry run, then the cleanup.
    IndexOrphansCount,
    IndexOrphansCleanup,
    /// F4: a model drafts an Office file (a JSON spec the API checks and builds).
    OfficeDraft,
    /// F4-M5: a model fills the safe places of an existing Office file.
    OfficeFill,
}

impl ApiRoute {
    fn path(self) -> &'static str {
        match self {
            Self::ActionProposal => "/chat/action-proposal",
            Self::IndexOrphansCount => "/index/orphans/count",
            Self::IndexOrphansCleanup => "/index/orphans/cleanup",
            Self::OfficeDraft => "/office/draft",
            Self::OfficeFill => "/office/fill",
        }
    }

    /// A drafted Office file comes back as base64 (at most 10 MB of file).
    fn max_reply_bytes(self) -> u64 {
        match self {
            Self::OfficeDraft | Self::OfficeFill => 16 * 1024 * 1024,
            _ => MAX_REPLY_BYTES,
        }
    }

    /// A proposal draft is cut off sooner than an index cleanup.
    fn timeout(self) -> Duration {
        match self {
            Self::ActionProposal => Duration::from_secs(35),
            Self::IndexOrphansCount | Self::IndexOrphansCleanup => Duration::from_secs(60),
            // Up to three tries of a local model, each bounded by the API.
            Self::OfficeDraft | Self::OfficeFill => Duration::from_secs(420),
        }
    }
}

/// The API's answer: its status and JSON body (null if not JSON).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ApiReply {
    pub status: u16,
    pub body: serde_json::Value,
}

const MAX_REPLY_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const UNREACHABLE: &str = "ARXSHIP API is not reachable";

/// The API's default Ask body limit (backend `MAX_CHAT_BODY_BYTES`, 32 MiB;
/// V0.6.2 M1). A larger request would only be refused there with HTTP 413,
/// so it is answered with the same 413 here instead of being sent. The API
/// stays the authority: if it is configured lower, it still refuses.
pub const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
/// The API's own 413 text (backend `CHAT_TOO_LARGE`).
pub(crate) const REQUEST_TOO_LARGE: &str = "The request is too large. Ask about a smaller folder or a single file.";

/// POST `payload` to `route` with the active session. No session: refused
/// without a request. A body over `MAX_REQUEST_BYTES`: the API's 413,
/// without a request. A 401 ends the session here too. An answer that
/// arrives after that session ended (sign-out, switch) is refused instead.
pub fn post(
    session: &NativeSession,
    base: &str,
    route: ApiRoute,
    payload: &serde_json::Value,
) -> Result<ApiReply, StorageError> {
    let token = session.token()?;
    let body = serde_json::to_vec(payload).map_err(|_| StorageError::invalid_path("Request is invalid"))?;
    if body.len() > MAX_REQUEST_BYTES {
        // Nothing is sent; the window shows its usual "too large" message.
        return Ok(ApiReply { status: 413, body: serde_json::json!({ "detail": REQUEST_TOO_LARGE }) });
    }
    // Wiped when dropped; the HTTP client keeps its own copy of the header.
    let authorization = zeroize::Zeroizing::new(format!("Bearer {}", token.as_str()));
    let agent = ureq::AgentBuilder::new().timeout(route.timeout()).build();
    let mut request = agent
        .post(&format!("{base}{}", route.path()))
        .set("Content-Type", "application/json")
        .set("Authorization", &authorization);
    // A cloud provider's key, model and limits (F4), only when the request chose it.
    for (name, value) in crate::provider_keys::headers_for(payload) {
        request = request.set(name, &value);
    }
    let result = request.send_bytes(&body);

    let (status, response) = match result {
        Ok(response) => (response.status(), response),
        Err(ureq::Error::Status(status, response)) => (status, response),
        // Never the URL, the header, or the transport's own text.
        Err(ureq::Error::Transport(_)) => return Err(StorageError::io(UNREACHABLE)),
    };

    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(route.max_reply_bytes() + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| StorageError::io(UNREACHABLE))?;
    if bytes.len() as u64 > route.max_reply_bytes() {
        return Err(StorageError::io("The ARXSHIP API answer is too large"));
    }

    if status == 401 {
        native_session::end_after_refusal(session, &token);
    } else if !session.holds(&token) {
        // Phase 6.3: signed out or switched while waiting. The answer
        // belongs to the ended session; drop it here, unread by the window.
        return Err(StorageError::unauthorized(SESSION_INVALID));
    }
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    // What a cloud provider charged, also on failures after paid tries.
    crate::provider_keys::record_cost(payload, body.get("cost_usd").and_then(serde_json::Value::as_f64));
    Ok(ApiReply { status, body })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    /// A one-request local HTTP server: returns the request it saw.
    fn serve_once(status: &'static str, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                head.push_str(&line);
            }
            let mut payload = vec![0u8; length];
            reader.read_exact(&mut payload).unwrap();
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).unwrap();
            format!("{head}\n{}", String::from_utf8(payload).unwrap())
        });
        (base, handle)
    }

    fn signed_in(token: &str) -> NativeSession {
        let session = NativeSession::new();
        native_session::tests_support::begin(&session, token);
        session
    }

    #[test]
    fn the_session_goes_only_in_the_header_and_never_comes_back() {
        let token = format!("ses_{}", "ab".repeat(32));
        let session = signed_in(&token);
        let (base, server) = serve_once("200 OK", r#"{"response":"hi","sources":[]}"#);
        let reply = post(&session, &base, ApiRoute::ActionProposal, &serde_json::json!({ "prompt": "x" })).unwrap();
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /chat/action-proposal HTTP/1.1"), "{request}");
        assert!(request.to_ascii_lowercase().contains(&format!("authorization: bearer {token}")));
        assert!(request.ends_with(r#"{"prompt":"x"}"#));
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body["response"], "hi");
        assert!(!serde_json::to_string(&reply).unwrap().contains(&token), "the reply carries no token");
        assert!(session.is_active());
    }

    #[test]
    fn a_providers_key_goes_only_to_requests_that_chose_it() {
        let _lock = crate::provider_keys::TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = "sk-ant-api03-TESTONLY-headerkey-0000000000";
        crate::provider_keys::save("claude", key).unwrap();
        let vault = crate::provider_keys::use_scratch_budget_vault("proxy");
        let session = signed_in(&format!("ses_{}", "ef".repeat(32)));

        // What Claude charged is recorded, even on a failure after paid tries.
        let (base, server) = serve_once("422 Unprocessable Entity", r#"{"detail":"x","cost_usd":0.125}"#);
        post(&session, &base, ApiRoute::OfficeDraft, &serde_json::json!({ "kind": "document", "prompt": "x", "provider": "claude" })).unwrap();
        let request = server.join().unwrap();
        let (head, body) = request.split_once("\n\n").unwrap();
        assert!(head.to_ascii_lowercase().contains(&format!("x-arxship-anthropic-key: {}", key.to_ascii_lowercase())), "{head}");
        assert!(!body.contains(key), "the key is never in the body");
        assert!(head.to_ascii_lowercase().contains("x-arxship-claude-budget: 0.5000;10.0000"), "{head}");
        assert!((crate::storage::StorageBackend::ai_budget(&vault).unwrap().spent_usd - 0.125).abs() < 1e-9);

        let (base, server) = serve_once("200 OK", r#"{"model_output":"{}","cost_usd":9}"#);
        post(&session, &base, ApiRoute::OfficeDraft, &serde_json::json!({ "kind": "document", "prompt": "x", "provider": "ollama" })).unwrap();
        assert!(!server.join().unwrap().contains(key), "a local request carries no key");
        assert!((crate::storage::StorageBackend::ai_budget(&vault).unwrap().spent_usd - 0.125).abs() < 1e-9, "only Claude is billed");
        crate::provider_keys::clear("claude").unwrap();
    }

    #[test]
    fn a_refused_session_ends_and_failures_say_nothing_private() {
        let token = format!("ses_{}", "cd".repeat(32));
        let session = signed_in(&token);
        let (base, server) = serve_once("401 Unauthorized", r#"{"detail":"Session is not valid"}"#);
        let reply = post(&session, &base, ApiRoute::ActionProposal, &serde_json::json!({})).unwrap();
        assert!(server.join().unwrap().starts_with("POST /chat/action-proposal "));
        assert_eq!(reply.status, 401);
        assert!(!session.is_active(), "a 401 ends the native session");

        // Without a session nothing is sent.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        assert!(post(&session, &base, ApiRoute::ActionProposal, &serde_json::json!({})).is_err());
        assert!(listener.accept().is_err(), "a request was sent without a session");

        // Unreachable: a generic error, no address or token.
        let session = signed_in(&token);
        drop(listener);
        let error = post(&session, &base, ApiRoute::ActionProposal, &serde_json::json!({})).unwrap_err();
        assert_eq!(error.message, UNREACHABLE);
        assert!(!error.message.contains(&token) && !error.message.contains("127.0.0.1"));
    }

    #[test]
    fn the_api_address_is_fixed() {
        assert_eq!(API_BASE, "http://127.0.0.1:8000");
        assert_eq!(ApiRoute::ActionProposal.path(), "/chat/action-proposal");
        let api = include_str!("../../backend/app/main.py");
        for route in [ApiRoute::IndexOrphansCount, ApiRoute::IndexOrphansCleanup] {
            assert!(api.contains(&format!("@app.post(\"{}\"", route.path())), "{} is not an API route", route.path());
        }
    }

    // ---- Phase 6.3: Ask replies in flight across sign-out, switch, expiry ----

    use std::sync::{Arc, Barrier};

    /// A local server that holds its reply until the test releases it: the
    /// request is in flight between the two barriers.
    fn serve_held(status: &'static str, body: &'static str) -> (String, Arc<Barrier>, Arc<Barrier>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (received, release) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
        let (seen, go) = (received.clone(), release.clone());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut payload = vec![0u8; length];
            reader.read_exact(&mut payload).unwrap();
            seen.wait();
            go.wait();
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        });
        (base, received, release)
    }

    /// Ask with `session`; while the request waits, run `meanwhile`.
    fn ask_across(
        session: &'static NativeSession,
        status: &'static str,
        body: &'static str,
        meanwhile: impl FnOnce(),
    ) -> Result<ApiReply, StorageError> {
        let (base, received, release) = serve_held(status, body);
        let request = std::thread::spawn(move || post(session, &base, ApiRoute::ActionProposal, &serde_json::json!({ "prompt": "q" })));
        received.wait();
        meanwhile();
        release.wait();
        request.join().unwrap()
    }

    const OLD: &str = "ses_1111111111111111111111111111111111111111111111111111111111111111";
    const NEW: &str = "ses_2222222222222222222222222222222222222222222222222222222222222222";
    const ANSWER: &str = r#"{"response":"PRIVATE-ANSWER","sources":[{"text":"PRIVATE-SOURCE"}]}"#;

    #[test]
    fn an_answer_that_arrives_after_sign_out_is_dropped_and_restores_nothing() {
        static SESSION: NativeSession = NativeSession::new();
        native_session::tests_support::begin(&SESSION, OLD);
        let late = ask_across(&SESSION, "200 OK", ANSWER, || native_session::tests_support::end(&SESSION));
        let error = late.expect_err("an answer was handed on after sign-out");
        assert!(native_session::is_session_refusal(&error));
        assert!(!error.message.contains("PRIVATE"));
        assert!(!SESSION.is_active(), "the late answer signed nobody back in");
        // While signed in, answers still arrive.
        native_session::tests_support::begin(&SESSION, OLD);
        let reply = ask_across(&SESSION, "200 OK", ANSWER, || ()).unwrap();
        assert_eq!(reply.body["response"], "PRIVATE-ANSWER");
    }

    #[test]
    fn an_old_accounts_answer_or_refusal_never_reaches_or_ends_the_new_account() {
        static SESSION: NativeSession = NativeSession::new();
        native_session::tests_support::begin(&SESSION, OLD);
        let late = ask_across(&SESSION, "200 OK", ANSWER, || {
            native_session::tests_support::end(&SESSION);
            native_session::tests_support::begin(&SESSION, NEW);
        });
        assert!(late.is_err(), "the old account's answer reached the new account");
        assert!(SESSION.holds(NEW));

        // The backend refuses the old session (revoked) while the new one is active.
        native_session::tests_support::begin(&SESSION, OLD);
        let refused = ask_across(&SESSION, "401 Unauthorized", r#"{"detail":"Session is not valid"}"#, || {
            native_session::tests_support::begin(&SESSION, NEW);
        })
        .unwrap();
        assert_eq!(refused.status, 401);
        assert!(SESSION.holds(NEW), "a stale 401 never ends a newer session");
    }

    #[test]
    fn a_session_that_expires_while_asking_ends_and_shows_nothing() {
        static SESSION: NativeSession = NativeSession::new();
        native_session::tests_support::begin(&SESSION, OLD);
        // The API checked the session after it expired.
        let reply = ask_across(&SESSION, "401 Unauthorized", r#"{"detail":"Session is not valid"}"#, || ()).unwrap();
        assert_eq!((reply.status, reply.body["detail"].as_str()), (401, Some("Session is not valid")));
        assert!(!SESSION.is_active(), "the expired session is forgotten");
        // A draft request after that sends nothing.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        assert!(post(&SESSION, &base, ApiRoute::ActionProposal, &serde_json::json!({})).is_err());
        assert!(listener.accept().is_err());
    }

    // ---- V0.6.2 M1 audit fix: oversized Ask bodies are not sent ----

    /// A payload whose JSON is exactly `size` bytes: `{"p":"xxx…"}`.
    fn payload_of(size: usize) -> serde_json::Value {
        let value = serde_json::json!({ "p": "x".repeat(size - 8) });
        assert_eq!(serde_json::to_vec(&value).unwrap().len(), size);
        value
    }

    #[test]
    fn an_oversized_request_gets_the_apis_413_without_being_sent() {
        let token = format!("ses_{}", "ef".repeat(32));
        let session = signed_in(&token);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let reply = post(&session, &base, ApiRoute::ActionProposal, &payload_of(MAX_REQUEST_BYTES + 1)).unwrap();
        assert_eq!(reply.status, 413);
        assert_eq!(reply.body["detail"], REQUEST_TOO_LARGE);
        assert!(listener.accept().is_err(), "an oversized request was sent");
        assert!(session.is_active(), "a 413 ends nothing");
        // Without a session, the usual refusal comes first.
        let signed_out = NativeSession::new();
        assert!(native_session::is_session_refusal(
            &post(&signed_out, &base, ApiRoute::ActionProposal, &payload_of(MAX_REQUEST_BYTES + 1)).unwrap_err()
        ));
    }

    #[test]
    fn a_request_at_the_limit_is_sent_unchanged() {
        let token = format!("ses_{}", "aa".repeat(32));
        let session = signed_in(&token);
        let (base, server) = serve_once("200 OK", r#"{"response":"ok","sources":[]}"#);
        let reply = post(&session, &base, ApiRoute::ActionProposal, &payload_of(MAX_REQUEST_BYTES)).unwrap();
        let request = server.join().unwrap();
        assert_eq!(reply.status, 200);
        assert!(request.to_ascii_lowercase().contains(&format!("content-length: {MAX_REQUEST_BYTES}")));
    }

    #[test]
    fn the_limit_and_message_match_the_api() {
        let api = include_str!("../../backend/app/main.py");
        let mib = MAX_REQUEST_BYTES / (1024 * 1024);
        assert_eq!(mib * 1024 * 1024, MAX_REQUEST_BYTES);
        assert!(api.contains(&format!("MAX_PUBLIC_FILE_BYTES = {mib} * 1024 * 1024")), "the API's limit is this one");
        assert!(api.contains("return value if value > 0 else MAX_PUBLIC_FILE_BYTES"), "the Ask limit defaults to it");
        assert!(
            api.contains("return MAX_CHAT_BODY_BYTES, lambda: JSONResponse(status_code=413, content={\"detail\": CHAT_TOO_LARGE})"),
            "/chat bodies are held to the Ask limit with this 413"
        );
        assert!(api.contains("if declared > limit:") && api.contains("if size > limit:"), "over, not at, the limit");
        assert_eq!(MAX_REQUEST_BYTES, 32 * 1024 * 1024);
        assert!(api.contains(&format!("CHAT_TOO_LARGE = \"{REQUEST_TOO_LARGE}\"")));
    }
}
