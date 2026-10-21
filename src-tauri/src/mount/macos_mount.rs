//! macOS FSKit mount. The kernel mounts filesystem type `arxship`.
//! A localhost listener only forwards authorized Drive operations.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::storage::StorageError;

use super::{DriveView, MountBackend, MountRecord, MountService, MountState};

pub struct MacOSMountBackend {
    mounts: HashMap<String, MountRecord>,
    locations: HashMap<String, (PathBuf, PathBuf)>,
}

impl MacOSMountBackend {
    pub fn new() -> Self {
        Self { mounts: HashMap::new(), locations: HashMap::new() }
    }
}

impl MountBackend for MacOSMountBackend {
    fn kind(&self) -> &'static str {
        "macos"
    }

    fn attach(&mut self, record: MountRecord) -> Result<(), StorageError> {
        if self.mounts.len() >= 8 {
            return Err(StorageError::unsupported("Too many mounts"));
        }
        self.mounts.insert(record.mount_id.clone(), record);
        Ok(())
    }

    fn detach(&mut self, mount_id: &str) -> Result<(), StorageError> {
        if let Some(record) = self.mounts.get_mut(mount_id) {
            record.state = MountState::Unmounted;
        }
        self.mounts.remove(mount_id);
        self.locations.remove(mount_id);
        Ok(())
    }

    fn lookup(&self, mount_id: &str) -> Option<MountRecord> {
        self.mounts.get(mount_id).cloned()
    }

    fn set_location(&mut self, mount_id: &str, mount_path: &Path, session_path: &Path) {
        if let Some(record) = self.mounts.get_mut(mount_id) {
            record.mount_path = mount_path.display().to_string();
        }
        self.locations.insert(mount_id.to_string(), (mount_path.to_path_buf(), session_path.to_path_buf()));
    }

    fn location(&self, mount_id: &str) -> Option<(PathBuf, PathBuf)> {
        self.locations.get(mount_id).cloned()
    }
}

pub fn ensure_listener<V>(service: &MountService<V>) -> Result<u16, StorageError>
where
    V: DriveView + Send + Sync + 'static,
{
    let mut slot = service.inner.port.lock().expect("mount port");
    if let Some(port) = *slot {
        return Ok(port);
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| StorageError::io(error.to_string()))?;
    let port = listener.local_addr().map_err(|error| StorageError::io(error.to_string()))?.port();
    let background = service.clone();
    thread::spawn(move || serve(background, listener));
    *slot = Some(port);
    Ok(port)
}

pub fn install_extension() -> Result<(), StorageError> {
    let app = build_extension()?;
    let appex = app.join("Contents/Extensions/ArxshipFS.appex");
    run("/usr/bin/pluginkit", &["-a", &appex.display().to_string()])?;
    run("/usr/bin/pluginkit", &["-e", "use", "-i", "com.arxship.fs.module"])?;
    Ok(())
}

pub fn mount_filesystem(source: &Path, point: &Path) -> Result<(), StorageError> {
    fs::create_dir_all(point).map_err(|error| StorageError::io(error.to_string()))?;
    let mut child = Command::new("/sbin/mount")
        .args(["-F", "-t", "arxship", "-o", "rdonly"])
        .arg(source)
        .arg(point)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| StorageError::io(error.to_string()))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > Duration::from_secs(25) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(StorageError::timeout("Filesystem mount timed out"));
            }
            Ok(None) => thread::sleep(Duration::from_millis(40)),
            Err(error) => return Err(StorageError::io(error.to_string())),
        }
    };
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    if !status.success() {
        return Err(StorageError::io(public_failure(&stderr)));
    }
    let kind = filesystem_type(point)?;
    if kind != "arxship" {
        let _ = unmount_filesystem(point);
        return Err(StorageError::io(format!("macOS did not register an arxship filesystem ({kind})")));
    }
    Ok(())
}

pub fn unmount_filesystem(point: &Path) -> Result<(), StorageError> {
    let output = Command::new("/sbin/umount").arg(point).output().map_err(|error| StorageError::io(error.to_string()))?;
    if output.status.success() {
        return Ok(());
    }
    Err(StorageError::io(public_failure(&String::from_utf8_lossy(&output.stderr))))
}

pub fn filesystem_type(point: &Path) -> Result<String, StorageError> {
    let output = Command::new("/usr/bin/stat")
        .args(["-f", "%T"])
        .arg(point)
        .output()
        .map_err(|error| StorageError::io(error.to_string()))?;
    if !output.status.success() {
        return Err(StorageError::io(public_failure(&String::from_utf8_lossy(&output.stderr))));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn serve<V>(service: MountService<V>, listener: TcpListener)
where
    V: DriveView + Send + Sync + 'static,
{
    for incoming in listener.incoming() {
        let Ok(stream) = incoming else { continue };
        let peer_ok = stream.peer_addr().ok().map(|address| address.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST)).unwrap_or(false);
        if !peer_ok {
            continue;
        }
        let service = service.clone();
        thread::spawn(move || {
            let _ = handle(service, stream);
        });
    }
}

fn handle<V>(service: MountService<V>, mut stream: TcpStream) -> std::io::Result<()>
where
    V: DriveView + Send + Sync + 'static,
{
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let header = read_header(&mut stream)?;
    let mut lines = header.split("\r\n");
    let Some(request) = lines.next() else {
        return respond(&mut stream, 400, b"{\"code\":\"invalid_request\"}");
    };
    let mut parts = request.split(' ');
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if method != "GET" {
        return respond(&mut stream, 400, b"{\"code\":\"invalid_request\"}");
    }
    let mut mount_id = String::new();
    let mut token = String::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        if name.eq_ignore_ascii_case("X-Arxship-Mount") {
            mount_id = value.to_string();
        } else if name.eq_ignore_ascii_case("X-Arxship-Session") {
            token = value.to_string();
        }
    }
    let (route, query) = target.split_once('?').unwrap_or((target, ""));
    let fields = query_map(query);
    let path = fields.get("path").cloned().unwrap_or_default();
    let result = match route {
        "/stat" => service.stat(&token, &mount_id, &path).map(|entry| {
            json!({ "name": entry.name, "kind": entry.kind, "size": entry.size, "file_id": entry.file_id }).to_string()
        }),
        "/list" => service.list(&token, &mount_id, &path).map(|entries| {
            json!({
                "entries": entries.into_iter().map(|entry| json!({
                    "name": entry.name,
                    "kind": entry.kind,
                    "size": entry.size,
                    "file_id": entry.file_id,
                })).collect::<Vec<_>>()
            })
            .to_string()
        }),
        "/read" => {
            let start = fields.get("start").and_then(|value| value.parse::<u64>().ok());
            let end = fields.get("end").and_then(|value| value.parse::<u64>().ok());
            match (start, end) {
                (Some(start), Some(end)) => service.read_at(&token, &mount_id, &path, start, end).map(|bytes| {
                    let _ = respond_bytes(&mut stream, &bytes);
                    String::new()
                }),
                _ => Err(StorageError::invalid_path("Path is invalid")),
            }
        }
        _ => Err(StorageError::invalid_path("Path is invalid")),
    };
    match result {
        Ok(_body) if route == "/read" => Ok(()),
        Ok(body) => respond(&mut stream, 200, body.as_bytes()),
        Err(error) => {
            let status = match error.code {
                "not_found" => 404,
                "unauthorized" | "unauthenticated" => 403,
                _ => 400,
            };
            let body = format!("{{\"code\":\"{}\"}}", error.code);
            respond(&mut stream, status, body.as_bytes())
        }
    }
}

fn read_header(stream: &mut TcpStream) -> std::io::Result<String> {
    let mut buffer = Vec::new();
    let mut byte = [0u8; 1];
    while buffer.len() < 8192 {
        let count = stream.read(&mut byte)?;
        if count == 0 {
            break;
        }
        buffer.push(byte[0]);
        if buffer.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8(buffer).map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
}

fn query_map(query: &str) -> HashMap<String, String> {
    let mut fields = HashMap::new();
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else { continue };
        if let Ok(decoded) = percent_decode(value) {
            fields.insert(key.to_string(), decoded);
        }
    }
    fields
}

fn percent_decode(value: &str) -> Result<String, ()> {
    let bytes = value.as_bytes();
    let mut output = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(());
            }
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).map_err(|_| ())?;
            let decoded = u8::from_str_radix(hex, 16).map_err(|_| ())?;
            if decoded == 0 {
                return Err(());
            }
            output.push(decoded);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).map_err(|_| ())
}

fn respond(stream: &mut TcpStream, status: u16, body: &[u8]) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    };
    let header = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    Ok(())
}

fn respond_bytes(stream: &mut TcpStream, body: &[u8]) -> std::io::Result<()> {
    let header = format!("HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    Ok(())
}

fn build_extension() -> Result<PathBuf, StorageError> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("macos-fskit");
    let build = root.join("build");
    let app = build.join("ArxshipFS.app");
    let appex = app.join("Contents/Extensions/ArxshipFS.appex");
    let binary = appex.join("Contents/MacOS/ArxshipFS");
    let source = root.join("Module.swift");
    let plist = root.join("Info.plist");
    let source_time = fs::metadata(&source).and_then(|meta| meta.modified()).ok();
    let plist_time = fs::metadata(&plist).and_then(|meta| meta.modified()).ok();
    let binary_time = fs::metadata(&binary).and_then(|meta| meta.modified()).ok();
    let fresh = binary.exists()
        && source_time.zip(binary_time).map(|(source, built)| built >= source).unwrap_or(false)
        && plist_time.zip(binary_time).map(|(plist, built)| built >= plist).unwrap_or(false);
    if fresh {
        return Ok(app);
    }
    fs::create_dir_all(appex.join("Contents/MacOS")).map_err(|error| StorageError::io(error.to_string()))?;
    fs::create_dir_all(app.join("Contents/MacOS")).map_err(|error| StorageError::io(error.to_string()))?;
    fs::copy(root.join("Info.plist"), appex.join("Contents/Info.plist")).map_err(|error| StorageError::io(error.to_string()))?;
    fs::copy(root.join("HostInfo.plist"), app.join("Contents/Info.plist")).map_err(|error| StorageError::io(error.to_string()))?;
    run(
        "swiftc",
        &[
            "-parse-as-library",
            "-module-name",
            "ArxshipFS",
            "-target",
            "arm64-apple-macos27.0",
            "-framework",
            "FSKit",
            "-framework",
            "ExtensionFoundation",
            "-framework",
            "Foundation",
            "-o",
            binary.to_str().unwrap_or(""),
            source.to_str().unwrap_or(""),
        ],
    )?;
    let host = app.join("Contents/MacOS/ArxshipFSHost");
    run("clang", &["-o", host.to_str().unwrap_or(""), root.join("host.c").to_str().unwrap_or("")])?;
    let identity = signing_identity();
    run(
        "/usr/bin/codesign",
        &["--force", "--sign", &identity, "--entitlements", root.join("ArxshipFS.entitlements").to_str().unwrap_or(""), appex.to_str().unwrap_or("")],
    )?;
    run(
        "/usr/bin/codesign",
        &["--force", "--sign", &identity, "--entitlements", root.join("Host.entitlements").to_str().unwrap_or(""), app.to_str().unwrap_or("")],
    )?;
    Ok(app)
}

fn run(program: &str, args: &[&str]) -> Result<(), StorageError> {
    let output = Command::new(program).args(args).output().map_err(|error| StorageError::io(format!("{program}: {error}")))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    Err(StorageError::io(public_failure(&format!("{program} failed: {stderr} {stdout}"))))
}

fn signing_identity() -> String {
    let Ok(output) = Command::new("security").args(["find-identity", "-v", "-p", "codesigning"]).output() else {
        return "-".to_string();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    text.split('"').nth(1).filter(|value| !value.is_empty()).unwrap_or("-").to_string()
}

fn public_failure(text: &str) -> String {
    let mut clean = String::new();
    for word in text.split_whitespace() {
        if word.contains("ses_") {
            continue;
        }
        clean.push_str(word);
        clean.push(' ');
        if clean.len() > 280 {
            break;
        }
    }
    let clean = clean.trim();
    if clean.is_empty() { "Filesystem mount failed".to_string() } else { clean.to_string() }
}
