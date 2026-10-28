use super::*;
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread::JoinHandle;

/// The question in flight is one per process: tests that ask run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn signed_in(token: &str) -> NativeSession {
    let session = NativeSession::new();
    native_session::tests_support::begin(&session, token);
    session
}

fn token(seed: &str) -> String {
    format!("ses_{}", seed.repeat(32))
}

/// One connection: reads the request, then hands the socket to `respond`.
/// Returns the request it saw and what `respond` returned.
fn serve<T: Send + 'static>(
    respond: impl FnOnce(&mut TcpStream) -> T + Send + 'static,
) -> (String, JoinHandle<(String, T)>) {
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
        let outcome = respond(&mut stream);
        (format!("{head}\n{}", String::from_utf8(payload).unwrap()), outcome)
    });
    (base, handle)
}

fn ok_head(stream: &mut TcpStream) {
    stream
        .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ntransfer-encoding: chunked\r\n\r\n")
        .unwrap();
}

fn chunk(stream: &mut TcpStream, data: &str) {
    let _ = write!(stream, "{:x}\r\n{data}\r\n", data.len());
    let _ = stream.flush();
}

fn last_chunk(stream: &mut TcpStream) {
    let _ = stream.write_all(b"0\r\n\r\n");
}

/// Waits until the client closes the connection; true if it did in time.
fn closed_by_client(stream: &mut TcpStream, within: Duration) -> bool {
    // macOS refuses a timeout (EINVAL) on a socket the client already closed:
    // that is the answer this waits for.
    if stream.set_read_timeout(Some(within)).is_err() {
        return true;
    }
    let mut buf = [0u8; 64];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => return true,
            Ok(_) => continue,
            Err(error) => return error.kind() == io::ErrorKind::ConnectionReset,
        }
    }
}

fn quick() -> Limits {
    Limits { read_idle: Duration::from_millis(400), total: Duration::from_secs(3), connect: Duration::from_secs(1), ..Limits::DEFAULT }
}

fn ask(session: &NativeSession, base: &str, id: u64, limits: Limits) -> (Result<StreamEnd, StorageError>, Vec<AskEvent>) {
    let mut events = Vec::new();
    let result = stream(session, base, id, &serde_json::json!({ "prompt": "q" }), limits, &mut |event| {
        events.push(event);
        true
    });
    (result, events)
}

fn phase(name: &str) -> AskEvent {
    AskEvent::Phase { phase: name.to_string() }
}

#[test]
fn events_arrive_checked_and_in_order_across_chunk_boundaries() {
    let _serial = serial();
    let token = token("ab");
    let session = signed_in(&token);
    let (base, server) = serve(|stream| {
        ok_head(stream);
        chunk(stream, "{\"type\":\"phase\",\"phase\":\"indexing\"}\n{\"type\":\"heart");
        chunk(stream, "beat\"}\n{\"type\":\"surprise\"}\n{\"type\":\"phase\",\"phase\":\"hacking\"}\nnot json\n");
        chunk(stream, "{\"type\":\"sources\",\"sources\":[{\"relative_path\":\"a.txt\"}]}\n");
        chunk(stream, "{\"type\":\"answer\",\"text\":\"<b>hi</b>\",\"indexing\":{\"complete\":true}}\n{\"type\":\"done\"}\n");
        chunk(stream, "{\"type\":\"answer\",\"text\":\"after done\"}\n");
        last_chunk(stream);
    });
    let (result, events) = ask(&session, &base, 1, Limits::DEFAULT);
    let (request, ()) = server.join().unwrap();
    assert_eq!(result.unwrap(), StreamEnd::finished());
    assert_eq!(
        events,
        vec![
            phase("indexing"),
            AskEvent::Heartbeat,
            AskEvent::Sources { sources: vec![serde_json::json!({ "relative_path": "a.txt" })] },
            AskEvent::Answer { text: "<b>hi</b>".into(), indexing: serde_json::json!({ "complete": true }) },
            AskEvent::Done { cost_usd: None },
        ]
    );
    assert!(request.starts_with("POST /chat/stream HTTP/1.1"), "{request}");
    assert!(request.to_ascii_lowercase().contains(&format!("authorization: bearer {token}")));
    assert!(request.ends_with(r#"{"prompt":"q"}"#), "{request}");
    assert!(!serde_json::to_string(&events).unwrap().contains(&token), "no event carries the token");
    assert!(session.is_active());
}

#[test]
fn an_event_over_64_kib_or_a_stream_over_its_budget_ends_it() {
    let _serial = serial();
    let session = signed_in(&token("cd"));
    let oversized = format!("{{\"type\":\"answer\",\"text\":\"{}\"}}\n", "x".repeat(64 * 1024));
    let (base, server) = serve(move |stream| {
        ok_head(stream);
        chunk(stream, "{\"type\":\"phase\",\"phase\":\"indexing\"}\n");
        chunk(stream, &oversized);
        chunk(stream, "{\"type\":\"done\"}\n");
        last_chunk(stream);
    });
    let (result, events) = ask(&session, &base, 2, Limits::DEFAULT);
    server.join().unwrap();
    assert_eq!(result.unwrap(), StreamEnd::finished());
    assert_eq!(events, vec![phase("indexing"), AskEvent::error("invalid_reply", INVALID_REPLY)]);

    // An exactly 64 KiB event is still one.
    assert_eq!(Limits::DEFAULT.max_event_bytes, 64 * 1024);
    assert_eq!(Limits::DEFAULT.max_stream_bytes, 4 * 1024 * 1024);

    let (base, server) = serve(|stream| {
        ok_head(stream);
        for _ in 0..10 {
            chunk(stream, "{\"type\":\"heartbeat\"}\n");
        }
        last_chunk(stream);
    });
    let small = Limits { max_stream_bytes: 60, ..Limits::DEFAULT };
    let (_result, events) = ask(&session, &base, 3, small);
    server.join().unwrap();
    // 21 bytes per heartbeat: two fit in 60, the third does not.
    assert_eq!(events, vec![AskEvent::Heartbeat, AskEvent::Heartbeat, AskEvent::error("invalid_reply", INVALID_REPLY)]);
}

#[test]
fn a_stream_that_stops_without_done_is_an_error() {
    let _serial = serial();
    let session = signed_in(&token("ef"));
    let (base, server) = serve(|stream| {
        ok_head(stream);
        chunk(stream, "{\"type\":\"phase\",\"phase\":\"thinking\"}\n");
        last_chunk(stream);
    });
    let (_result, events) = ask(&session, &base, 4, Limits::DEFAULT);
    server.join().unwrap();
    assert_eq!(events, vec![phase("thinking"), AskEvent::error("stream_ended", STREAM_ENDED)]);

    // The connection drops in the middle of a chunk.
    let (base, server) = serve(|stream| {
        ok_head(stream);
        chunk(stream, "{\"type\":\"phase\",\"phase\":\"indexing\"}\n");
        let _ = stream.write_all(b"40\r\n{\"type\":\"pha");
        let _ = stream.shutdown(Shutdown::Both);
    });
    let (_result, events) = ask(&session, &base, 5, Limits::DEFAULT);
    server.join().unwrap();
    assert_eq!(events, vec![phase("indexing"), AskEvent::error("stream_ended", STREAM_ENDED)]);
}

#[test]
fn refusals_before_the_stream_are_statuses_and_a_401_ends_the_session() {
    let _serial = serial();
    let session = signed_in(&token("gh"));
    for (status, body) in [
        ("413 Payload Too Large", r#"{"detail":"The request is too large. Ask about a smaller folder or a single file."}"#),
        ("400 Bad Request", r#"{"detail":"Ask ARXSHIP requires a context"}"#),
        ("422 Unprocessable Entity", r#"{"detail":"Request is invalid"}"#),
    ] {
        let (base, server) = serve(move |stream| {
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).unwrap();
        });
        let (result, events) = ask(&session, &base, 6, Limits::DEFAULT);
        server.join().unwrap();
        let end = result.unwrap();
        assert_eq!(end.status, status[..3].parse::<u16>().unwrap());
        assert_eq!(end.body, serde_json::from_str::<serde_json::Value>(body).unwrap());
        assert!(events.is_empty(), "no events for a refusal");
    }
    assert!(session.is_active());

    let (base, server) = serve(|stream| {
        let body = r#"{"detail":"Session is not valid"}"#;
        let reply = format!("HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        stream.write_all(reply.as_bytes()).unwrap();
    });
    let (result, _events) = ask(&session, &base, 7, Limits::DEFAULT);
    server.join().unwrap();
    assert_eq!(result.unwrap().status, 401);
    assert!(!session.is_active(), "a 401 ends the native session");
}

#[test]
fn nothing_is_sent_without_a_session_or_over_the_request_limit() {
    let _serial = serial();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());

    let nobody = NativeSession::new();
    assert!(ask(&nobody, &base, 8, Limits::DEFAULT).0.is_err());

    let session = signed_in(&token("ij"));
    let huge = serde_json::json!({ "prompt": "x".repeat(MAX_REQUEST_BYTES) });
    let end = stream(&session, &base, 9, &huge, Limits::DEFAULT, &mut |_| true).unwrap();
    assert_eq!((end.status, end.body["detail"].as_str()), (413, Some(REQUEST_TOO_LARGE)));
    assert!(listener.accept().is_err(), "a request was sent");

    drop(listener);
    let error = ask(&session, &base, 10, Limits::DEFAULT).0.unwrap_err();
    assert_eq!(error.message, UNREACHABLE);
}

#[test]
fn a_silent_api_times_out_after_the_idle_wait() {
    let _serial = serial();
    let session = signed_in(&token("kl"));
    let (base, server) = serve(|stream| {
        ok_head(stream);
        chunk(stream, "{\"type\":\"phase\",\"phase\":\"indexing\"}\n");
        closed_by_client(stream, Duration::from_secs(5))
    });
    let started = Instant::now();
    let (_result, events) = ask(&session, &base, 11, quick());
    let waited = started.elapsed();
    assert!(server.join().unwrap().1, "the connection was closed");
    assert_eq!(events, vec![phase("indexing"), AskEvent::error("timed_out", TIMED_OUT)]);
    assert!(waited >= Duration::from_millis(400) && waited < Duration::from_secs(2), "{waited:?}");
    assert_eq!(Limits::DEFAULT.read_idle, Duration::from_secs(60));
}

#[test]
fn heartbeats_do_not_extend_the_total_deadline() {
    let _serial = serial();
    let session = signed_in(&token("mn"));
    let (base, server) = serve(|stream| {
        ok_head(stream);
        for _ in 0..100 {
            chunk(stream, "{\"type\":\"heartbeat\"}\n");
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    let started = Instant::now();
    let limits = Limits { total: Duration::from_millis(600), ..quick() };
    let (_result, events) = ask(&session, &base, 12, limits);
    let waited = started.elapsed();
    server.join().unwrap();
    assert_eq!(events.last(), Some(&AskEvent::error("timed_out", TIMED_OUT)));
    assert!(waited < Duration::from_millis(1200), "{waited:?}");
    assert_eq!(Limits::DEFAULT.total, Duration::from_secs(300));
}

#[test]
fn stop_closes_the_connection_at_once_and_emits_nothing_more() {
    let _serial = serial();
    let session = signed_in(&token("op"));
    let (base, server) = serve(|stream| {
        ok_head(stream);
        chunk(stream, "{\"type\":\"phase\",\"phase\":\"thinking\"}\n");
        let closed = closed_by_client(stream, Duration::from_secs(5));
        chunk(stream, "{\"type\":\"answer\",\"text\":\"too late\"}\n{\"type\":\"done\"}\n");
        (closed, Instant::now())
    });
    let (seen, first) = mpsc::channel();
    let asking = std::thread::spawn(move || {
        let mut events = Vec::new();
        let end = stream(&session, &base, 13, &serde_json::json!({}), Limits::DEFAULT, &mut |event| {
            events.push(event);
            let _ = seen.send(());
            true
        });
        (end, events)
    });
    first.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!cancel(12), "a stale Stop cancels nothing");
    let stopped = Instant::now();
    assert!(cancel(13));
    let (end, events) = asking.join().unwrap();
    let (_request, (closed, at)) = server.join().unwrap();
    assert_eq!(end.unwrap(), StreamEnd::cancelled());
    assert_eq!(events, vec![phase("thinking")]);
    assert!(closed && at.duration_since(stopped) < Duration::from_secs(1), "the API did not see the disconnect");
}

#[test]
fn a_newer_question_cancels_the_one_in_flight() {
    let _serial = serial();
    let token = token("qr");
    let first_session = Arc::new(signed_in(&token));
    let (slow_base, slow) = serve(|stream| {
        ok_head(stream);
        chunk(stream, "{\"type\":\"phase\",\"phase\":\"indexing\"}\n");
        closed_by_client(stream, Duration::from_secs(5))
    });
    let (seen, first) = mpsc::channel();
    let session = first_session.clone();
    let asking = std::thread::spawn(move || {
        let mut events = Vec::new();
        let end = stream(&session, &slow_base, 20, &serde_json::json!({}), Limits::DEFAULT, &mut |event| {
            events.push(event);
            let _ = seen.send(());
            true
        });
        (end, events)
    });
    first.recv_timeout(Duration::from_secs(5)).unwrap();

    let (quick_base, quick_server) = serve(|stream| {
        ok_head(stream);
        chunk(stream, "{\"type\":\"done\"}\n");
        last_chunk(stream);
    });
    let (second, second_events) = ask(&first_session, &quick_base, 21, Limits::DEFAULT);
    quick_server.join().unwrap();
    let (first_end, first_events) = asking.join().unwrap();
    assert!(slow.join().unwrap().1, "the first question's connection was closed");
    assert_eq!(first_end.unwrap(), StreamEnd::cancelled());
    assert_eq!(first_events, vec![phase("indexing")]);
    assert_eq!((second.unwrap(), second_events), (StreamEnd::finished(), vec![AskEvent::Done { cost_usd: None }]));
}

#[test]
fn a_question_cancelled_while_connecting_never_attaches() {
    let _serial = serial();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let _cancelled = begin(30);
    assert!(cancel(30));
    assert!(!attach(30, &socket), "a cancelled question must not start");

    let _older = begin(31);
    let _newer = begin(32);
    assert!(!attach(31, &socket), "a replaced question must not start");
    assert!(attach(32, &socket));
    finish(32);
    assert!(!cancel(32), "finished questions are forgotten");
}

#[test]
fn nothing_reaches_the_window_after_sign_out() {
    let _serial = serial();
    let session = Arc::new(signed_in(&token("st")));
    let (signed_out_tx, signed_out) = mpsc::channel::<()>();
    let (base, server) = serve(move |stream| {
        ok_head(stream);
        chunk(stream, "{\"type\":\"phase\",\"phase\":\"searching\"}\n");
        signed_out.recv_timeout(Duration::from_secs(5)).unwrap();
        chunk(stream, "{\"type\":\"sources\",\"sources\":[]}\n{\"type\":\"answer\",\"text\":\"private\"}\n");
        closed_by_client(stream, Duration::from_secs(5))
    });
    let watcher = session.clone();
    let mut events = Vec::new();
    let result = stream(&session, &base, 40, &serde_json::json!({}), Limits::DEFAULT, &mut |event| {
        events.push(event);
        native_session::tests_support::end(&watcher);
        let _ = signed_out_tx.send(());
        true
    });
    let error = result.unwrap_err();
    assert!(native_session::is_session_refusal(&error), "{error:?}");
    assert_eq!(events, vec![phase("searching")]);
    assert!(server.join().unwrap().1, "the API was told to stop");
}

#[test]
fn a_closed_window_cancels_the_question() {
    let _serial = serial();
    let session = signed_in(&token("uv"));
    let (base, server) = serve(|stream| {
        ok_head(stream);
        chunk(stream, "{\"type\":\"phase\",\"phase\":\"indexing\"}\n");
        closed_by_client(stream, Duration::from_secs(5))
    });
    let end = stream(&session, &base, 50, &serde_json::json!({}), Limits::DEFAULT, &mut |_| false).unwrap();
    assert_eq!(end, StreamEnd::cancelled());
    assert!(server.join().unwrap().1);
}

#[test]
fn only_plain_error_codes_and_bounded_messages_pass() {
    let error = |code: &str, message: &str| {
        parse_event(serde_json::json!({ "type": "error", "code": code, "message": message }).to_string().as_bytes())
    };
    assert_eq!(error("provider_unavailable", "Ollama Local is unavailable."), Some(AskEvent::error("provider_unavailable", "Ollama Local is unavailable.")));
    assert_eq!(error("", "x"), None);
    assert_eq!(error("Bad Code", "x"), None);
    assert_eq!(error("<script>", "x"), None);
    assert_eq!(error(&"a".repeat(65), "x"), None);
    assert_eq!(error("long", &"m".repeat(1001)), None);
    assert_eq!(parse_event(br#"{"type":"sources","sources":"a.txt"}"#), None);
    assert_eq!(parse_event(br#"{"type":"answer"}"#), None);
    assert_eq!(parse_event(br#"{"type":"phase","phase":"generating"}"#), None, "M1's phase is gone");
    assert_eq!(parse_event(br#"{"type":"phase","phase":"writing"}"#), Some(phase("writing")));
    assert_eq!(parse_event(br#"{"type":"thinking","text":"the rules say"}"#), None);
    assert_eq!(parse_event(br#"{"type":"phase","phase":"thinking","text":"the rules say"}"#), Some(phase("thinking")), "extra fields are not handed on");
}

// ---- The connection: loopback only, and malformed replies ----

#[test]
fn only_a_loopback_address_is_ever_contacted() {
    for base in [
        "http://10.0.0.1:8000",
        "http://127.0.0.2:8000",
        "http://0.0.0.0:8000",
        "http://localhost:8000",
        "http://example.com:80",
        "https://127.0.0.1:8000",
        "http://[::2]:8000",
        "http://127.0.0.1",
        "127.0.0.1:8000",
    ] {
        assert_eq!(address(base), None, "{base} must be refused");
    }
    assert_eq!(address("http://127.0.0.1:8000").map(|a| a.to_string()), Some("127.0.0.1:8000".to_string()));
    assert_eq!(address("http://[::1]:8000/").map(|a| a.to_string()), Some("[::1]:8000".to_string()));

    let _serial = serial();
    let session = signed_in(&token("wx"));
    let started = Instant::now();
    let error = ask(&session, "http://10.255.255.1:8000", 60, Limits::DEFAULT).0.unwrap_err();
    assert_eq!(error.message, UNREACHABLE);
    assert!(started.elapsed() < Duration::from_millis(200), "it tried to connect");

    // ::1 works where the machine has it.
    if let Ok(listener) = TcpListener::bind("[::1]:0") {
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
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
            // Read the whole request first: closing with unread bytes resets
            // the connection, and the client could lose the reply.
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).unwrap();
            ok_head(&mut stream);
            chunk(&mut stream, "{\"type\":\"done\"}\n");
            last_chunk(&mut stream);
            closed_by_client(&mut stream, Duration::from_secs(5));
        });
        let (result, events) = ask(&session, &base, 61, Limits::DEFAULT);
        server.join().unwrap();
        assert_eq!((result.unwrap(), events), (StreamEnd::finished(), vec![AskEvent::Done { cost_usd: None }]));
    }
}

/// The reply bytes as given, then the connection closes.
fn raw_reply(bytes: Vec<u8>) -> (String, JoinHandle<(String, ())>) {
    serve(move |stream| {
        let _ = stream.write_all(&bytes);
        let _ = stream.shutdown(Shutdown::Write);
        // Hold the socket until the client is done, so nothing is reset early.
        closed_by_client(stream, Duration::from_secs(5));
    })
}

#[test]
fn a_malformed_head_is_refused_before_any_event() {
    let _serial = serial();
    let session = signed_in(&token("yz"));
    let mut huge = b"HTTP/1.1 200 OK\r\n".to_vec();
    huge.extend(format!("x-padding: {}\r\n\r\n", "a".repeat(20 * 1024)).bytes());
    for (reply, message) in [
        (huge, INVALID_REPLY),
        (b"HTTP/2 200 OK\r\n\r\n".to_vec(), INVALID_REPLY),
        (b"garbage\r\n\r\n".to_vec(), INVALID_REPLY),
        (b"HTTP/1.1 OK\r\n\r\n".to_vec(), INVALID_REPLY),
        (b"HTTP/1.1 200 OK\r\ncontent-ty".to_vec(), UNREACHABLE),
        (b"HTTP/1.1 20".to_vec(), UNREACHABLE),
        (Vec::new(), UNREACHABLE),
    ] {
        let shown = String::from_utf8_lossy(&reply[..reply.len().min(30)]).to_string();
        let (base, server) = raw_reply(reply);
        let (result, events) = ask(&session, &base, 62, Limits::DEFAULT);
        server.join().unwrap();
        assert_eq!(result.unwrap_err().message, message, "{shown}");
        assert!(events.is_empty(), "{shown}");
    }
    assert!(session.is_active());
}

#[test]
fn malformed_chunked_bodies_end_the_stream_without_allocating() {
    let _serial = serial();
    let session = signed_in(&token("za"));
    let head = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n";
    let first = "{\"type\":\"phase\",\"phase\":\"indexing\"}\n";
    let lead = format!("{head}{:x}\r\n{first}\r\n", first.len());
    for (tail, code) in [
        ("zz\r\nabc\r\n0\r\n\r\n", "invalid_reply"),                // not hex
        ("ffffffffffffffffffffffff\r\n", "invalid_reply"),          // overflows
        ("7fffffff\r\n{\"type\":\"done\"}\n", "invalid_reply"),     // 2 GiB chunk
        ("10\r\n{\"type\":\"done\"}\nXY", "invalid_reply"),         // 16 bytes, then no CRLF
        (&*format!("{}\r\n", "1".repeat(2000)), "invalid_reply"), // size line too long
        ("10\r\n{\"type\":\"do", "stream_ended"),                   // drops mid-chunk
        ("", "stream_ended"),                                        // drops between chunks
    ] {
        let (base, server) = raw_reply(format!("{lead}{tail}").into_bytes());
        let (result, events) = ask(&session, &base, 63, Limits::DEFAULT);
        server.join().unwrap();
        assert_eq!(result.unwrap(), StreamEnd::finished(), "{tail:?}");
        assert_eq!(events.len(), 2, "{tail:?}: {events:?}");
        assert_eq!(events[0], phase("indexing"));
        assert!(matches!(&events[1], AskEvent::Error { code: c, .. } if c == code), "{tail:?}: {events:?}");
    }
}

#[test]
fn line_endings_vary_but_events_still_parse() {
    let _serial = serial();
    let session = signed_in(&token("zb"));
    // Bare LF in the head, CRLF-terminated events, a chunk extension, and a
    // reply framed by Content-Length instead of chunks.
    let events = "{\"type\":\"phase\",\"phase\":\"indexing\"}\r\n{\"type\":\"done\"}\r\n";
    let chunked = format!("HTTP/1.1 200 OK\ntransfer-encoding: chunked\n\n{:x};name=x\r\n{events}\r\n0\r\n\r\n", events.len());
    let sized = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{events}", events.len());
    for reply in [chunked, sized] {
        let (base, server) = raw_reply(reply.into_bytes());
        let (result, got) = ask(&session, &base, 64, Limits::DEFAULT);
        server.join().unwrap();
        assert_eq!((result.unwrap(), got), (StreamEnd::finished(), vec![phase("indexing"), AskEvent::Done { cost_usd: None }]));
    }

    // A Content-Length reply that stops short.
    let short = "HTTP/1.1 200 OK\r\ncontent-length: 500\r\n\r\n{\"type\":\"phase\",\"phase\":\"indexing\"}\n";
    let (base, server) = raw_reply(short.as_bytes().to_vec());
    let (_result, got) = ask(&session, &base, 65, Limits::DEFAULT);
    server.join().unwrap();
    assert_eq!(got, vec![phase("indexing"), AskEvent::error("stream_ended", STREAM_ENDED)]);
}

#[test]
fn a_done_event_carries_only_a_believable_cost() {
    assert_eq!(parse_event(br#"{"type":"done","cost_usd":0.0125}"#), Some(AskEvent::Done { cost_usd: Some(0.0125) }));
    for line in [&br#"{"type":"done","cost_usd":1e9}"#[..], br#"{"type":"done","cost_usd":-1}"#, br#"{"type":"done","cost_usd":"1"}"#] {
        assert_eq!(parse_event(line), Some(AskEvent::Done { cost_usd: None }));
    }
    assert_eq!(serde_json::to_string(&AskEvent::Done { cost_usd: None }).unwrap(), r#"{"type":"done"}"#);
}
