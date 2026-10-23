//! Remote ARXSHIP Drive client.
//!
//! This backend talks only to the ARXSHIP API. It does not open PostgreSQL,
//! and it does not read or write the local vault. Forks, workspaces, merge,
//! trash, and host locations stay on `LocalStorageBackend`.
//!
//! Mutations are not retried. A retry of a completed write must reuse the
//! same operation id so the server can return the original result.

use std::io::Read;
use std::sync::Mutex;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use zeroize::Zeroizing;

use crate::storage::{
    AccountCreated, AgentInfo, AuthSession, FileSystemItem, FileVersion, ForkInfo, ForkRead,
    MergeResult, OpenIntent, RagSource, RestoreOutcome, StorageBackend, StorageError, TrashItem,
    VersionStatus, WorkspaceInfo, WorkspacePermission, WorkspaceReview,
};

const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;

pub trait RemoteTransport: Send + Sync {
    fn exchange(&self, request: &RemoteRequest) -> Result<RemoteResponse, StorageError>;
}

#[derive(Clone)]
pub struct RemoteRequest {
    pub method: &'static str,
    pub path: String,
    /// The remote session for this request, wiped when dropped (phase 6.2).
    pub token: Zeroizing<String>,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

/// Never prints the remote session (phase 6.2).
impl std::fmt::Debug for RemoteRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RemoteRequest")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("token", &if self.token.is_empty() { "" } else { "<redacted>" })
            .field("body_bytes", &self.body.len())
            .field("headers", &self.headers)
            .finish()
    }
}

#[derive(Clone)]
pub struct RemoteResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

pub struct UreqTransport {
    base: String,
    agent: ureq::Agent,
}

impl UreqTransport {
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_string(),
            agent: ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(10))
                .build(),
        }
    }

    fn from_env() -> Self {
        let base = std::env::var("ARXSHIP_REMOTE_API")
            .unwrap_or_else(|_| "http://127.0.0.1:8000".to_string());
        Self::new(base)
    }
}

impl RemoteTransport for UreqTransport {
    fn exchange(&self, request: &RemoteRequest) -> Result<RemoteResponse, StorageError> {
        let url = format!("{}{}", self.base, request.path);
        let mut call = self.agent.request(request.method, &url);
        if !request.token.is_empty() {
            // Wiped when dropped; the HTTP client keeps its own copy.
            let authorization = Zeroizing::new(format!("Bearer {}", request.token.as_str()));
            call = call.set("Authorization", &authorization);
        }
        for (name, value) in &request.headers {
            call = call.set(name, value);
        }

        let result = if request.body.is_empty() {
            call.call()
        } else {
            call.send_bytes(&request.body)
        };

        match result {
            Ok(response) => read_response(response.status(), response),
            Err(ureq::Error::Status(status, response)) => read_response(status, response),
            Err(ureq::Error::Transport(error)) => {
                let timed_out = format!("{error:?}").to_ascii_lowercase().contains("timeout");
                if timed_out {
                    Err(StorageError::timeout("Remote drive timed out"))
                } else {
                    Err(StorageError::io("Remote drive is unavailable"))
                }
            }
        }
    }
}

fn read_response(status: u16, response: ureq::Response) -> Result<RemoteResponse, StorageError> {
    let mut body = Vec::new();
    response
        .into_reader()
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|_| StorageError::io("Remote drive is unavailable"))?;

    if body.len() > MAX_FILE_BYTES {
        return Err(StorageError::invalid_path("File is too large"));
    }

    Ok(RemoteResponse { status, body })
}

pub struct RemoteStorageBackend {
    drive_id: String,
    session_token: Zeroizing<String>,
    transport: Box<dyn RemoteTransport>,
}

impl RemoteStorageBackend {
    pub fn anonymous(transport: Box<dyn RemoteTransport>) -> Self {
        Self {
            drive_id: String::new(),
            session_token: Zeroizing::new(String::new()),
            transport,
        }
    }

    pub fn bound(
        drive_id: impl Into<String>,
        session_token: impl Into<String>,
        transport: Box<dyn RemoteTransport>,
    ) -> Self {
        Self {
            drive_id: drive_id.into(),
            session_token: Zeroizing::new(session_token.into()),
            transport,
        }
    }

    fn local_only() -> StorageError {
        StorageError::unsupported("This operation stays on the local ARXSHIP vault")
    }

    fn send(&self, request: RemoteRequest) -> Result<RemoteResponse, StorageError> {
        self.transport.exchange(&request)
    }

    fn send_json(&self, request: RemoteRequest) -> Result<serde_json::Value, StorageError> {
        let response = self.send(request)?;
        decode(response.status, &response.body)
    }

    pub fn login(&self, username: &str, password: &str) -> Result<RemoteLogin, StorageError> {
        let body = serde_json::to_vec(&json!({ "username": username, "password": password }))
            .map_err(|_| StorageError::io("Remote drive request failed"))?;
        let value = self.send_json(RemoteRequest {
            method: "POST",
            path: "/remote/login".to_string(),
            token: Zeroizing::new(String::new()),
            body,
            headers: Vec::new(),
        })?;
        Ok(RemoteLogin {
            session_id: text(&value, "session_id")?,
            user_id: text(&value, "user_id")?,
            expires_unix: value["expires_unix"].as_u64().unwrap_or(0),
        })
    }

    pub fn register_remote(&self, username: &str, password: &str) -> Result<String, StorageError> {
        let body = serde_json::to_vec(&json!({ "username": username, "password": password }))
            .map_err(|_| StorageError::io("Remote drive request failed"))?;
        let value = self.send_json(RemoteRequest {
            method: "POST",
            path: "/remote/register".to_string(),
            token: Zeroizing::new(String::new()),
            body,
            headers: Vec::new(),
        })?;
        text(&value, "user_id")
    }

    pub fn logout_remote(&self) -> Result<(), StorageError> {
        self.send_json(RemoteRequest {
            method: "POST",
            path: "/remote/logout".to_string(),
            token: self.session_token.clone(),
            body: Vec::new(),
            headers: Vec::new(),
        })?;
        Ok(())
    }

    pub fn create_remote_drive(&self, operation_id: &str) -> Result<RemoteDriveInfo, StorageError> {
        require_operation(operation_id)?;
        let body = serde_json::to_vec(&json!({ "operation_id": operation_id }))
            .map_err(|_| StorageError::io("Remote drive request failed"))?;
        let value = self.send_json(RemoteRequest {
            method: "POST",
            path: "/remote/drives".to_string(),
            token: self.session_token.clone(),
            body,
            headers: Vec::new(),
        })?;
        Ok(RemoteDriveInfo {
            drive_id: text(&value, "drive_id")?,
            generation: text(&value, "generation")?,
        })
    }

    pub fn list_remote_drives(&self) -> Result<Vec<RemoteDriveInfo>, StorageError> {
        let value = self.send_json(RemoteRequest {
            method: "GET",
            path: "/remote/drives".to_string(),
            token: self.session_token.clone(),
            body: Vec::new(),
            headers: Vec::new(),
        })?;
        let drives = value["drives"].as_array().cloned().unwrap_or_default();
        drives
            .iter()
            .map(|drive| {
                Ok(RemoteDriveInfo {
                    drive_id: text(drive, "drive_id")?,
                    generation: text(drive, "generation")?,
                })
            })
            .collect()
    }

    pub fn list_remote(&self, relative_path: &str) -> Result<RemoteListing, StorageError> {
        let path = logical_path(relative_path)?;
        let value = self.send_json(self.drive_get(&format!(
            "/items?path={}",
            query_component(&path)
        ))?)?;
        let items = value["items"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(item_from_json)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(RemoteListing {
            drive_id: self.drive_id.clone(),
            generation: text(&value, "generation")?,
            items,
        })
    }

    pub fn list_changes(
        &self,
        cursor: &str,
        relative_path: &str,
    ) -> Result<RemoteChanges, StorageError> {
        if !cursor.is_empty()
            && (cursor.len() > 128
                || !cursor
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '-' || character == '_'))
        {
            return Err(StorageError::invalid_path("Page cursor is invalid"));
        }
        let mut suffix = format!("/changes?cursor={}", query_component(cursor));
        if !relative_path.is_empty() {
            let path = logical_path(relative_path)?;
            suffix.push_str("&path=");
            suffix.push_str(&query_component(&path));
        }
        let value = self.send_json(self.drive_get(&suffix)?)?;
        let changes = value["changes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(change_from_json)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(RemoteChanges {
            drive_id: self.drive_id.clone(),
            generation: text(&value, "generation")?,
            changes,
            next_cursor: value["next_cursor"].as_str().unwrap_or("").to_string(),
        })
    }

    pub fn stat_remote(&self, relative_path: &str) -> Result<FileSystemItem, StorageError> {
        let path = logical_path(relative_path)?;
        let value = self.send_json(self.drive_get(&format!(
            "/stat?path={}",
            query_component(&path)
        ))?)?;
        item_from_json(&value)
    }

    pub fn read_remote(&self, relative_path: &str) -> Result<Vec<u8>, StorageError> {
        let path = logical_path(relative_path)?;
        let response = self.send(self.drive_get(&format!(
            "/content?path={}",
            query_component(&path)
        ))?)?;
        if !(200..300).contains(&response.status) {
            return decode(response.status, &response.body).map(|_| Vec::new());
        }
        Ok(response.body)
    }

    pub fn write_remote(
        &self,
        relative_path: &str,
        bytes: &[u8],
        expected_generation: &str,
        expected_version_id: &str,
        operation_id: &str,
    ) -> Result<RemoteMutation, StorageError> {
        let path = logical_path(relative_path)?;
        if path.is_empty() {
            return Err(StorageError::invalid_path("Path is invalid"));
        }
        require_operation(operation_id)?;
        if bytes.len() > MAX_FILE_BYTES {
            return Err(StorageError::invalid_path("File is too large"));
        }

        let response = self.send(RemoteRequest {
            method: "PUT",
            path: format!("/remote/drives/{}/content", self.drive_id),
            token: self.session_token.clone(),
            body: bytes.to_vec(),
            headers: vec![
                ("x-arxship-path".to_string(), path),
                ("x-arxship-expected-generation".to_string(), expected_generation.to_string()),
                ("x-arxship-expected-version".to_string(), expected_version_id.to_string()),
                ("x-arxship-operation-id".to_string(), operation_id.to_string()),
            ],
        })?;
        mutation_from_response(response)
    }

    pub fn mutate_remote(
        &self,
        action: &str,
        body: serde_json::Value,
    ) -> Result<RemoteMutation, StorageError> {
        let response = self.send(RemoteRequest {
            method: "POST",
            path: format!("/remote/drives/{drive}/{action}", drive = self.drive_id),
            token: self.session_token.clone(),
            body: serde_json::to_vec(&body)
                .map_err(|_| StorageError::io("Remote drive request failed"))?,
            headers: Vec::new(),
        })?;
        mutation_from_response(response)
    }

    fn drive_get(&self, suffix: &str) -> Result<RemoteRequest, StorageError> {
        if !valid_drive_id(&self.drive_id) {
            return Err(StorageError::invalid_path("Drive is invalid"));
        }
        Ok(RemoteRequest {
            method: "GET",
            path: format!("/remote/drives/{}{suffix}", self.drive_id),
            token: self.session_token.clone(),
            body: Vec::new(),
            headers: Vec::new(),
        })
    }
}

#[derive(serde::Serialize)]
pub struct RemoteLogin {
    pub session_id: String,
    pub user_id: String,
    pub expires_unix: u64,
}

/// Never prints the remote session (phase 6.1).
impl std::fmt::Debug for RemoteLogin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RemoteLogin")
            .field("session_id", &"<redacted>")
            .field("user_id", &self.user_id)
            .field("expires_unix", &self.expires_unix)
            .finish()
    }
}

#[derive(Debug, serde::Serialize)]
pub struct RemoteDriveInfo {
    pub drive_id: String,
    pub generation: String,
}

#[derive(Debug, serde::Serialize)]
pub struct RemoteListing {
    pub drive_id: String,
    pub generation: String,
    pub items: Vec<FileSystemItem>,
}

#[derive(Debug, serde::Serialize)]
pub struct RemoteChange {
    pub file_id: String,
    pub relative_path: String,
    pub kind: String,
    pub mutation: String,
    pub version_id: String,
    pub operation_id: String,
    pub actor_kind: String,
    pub generation_before: String,
    pub generation_after: String,
}

#[derive(Debug, serde::Serialize)]
pub struct RemoteChanges {
    pub drive_id: String,
    pub generation: String,
    pub changes: Vec<RemoteChange>,
    pub next_cursor: String,
}

#[derive(Debug, serde::Serialize)]
pub struct RemoteMutation {
    pub drive_id: String,
    pub generation: String,
    pub relative_path: String,
    pub version_id: String,
}

#[derive(Deserialize)]
struct ItemJson {
    name: String,
    relative_path: String,
    kind: String,
    size_bytes: u64,
}

fn item_from_json(value: &serde_json::Value) -> Result<FileSystemItem, StorageError> {
    let item: ItemJson = serde_json::from_value(value.clone())
        .map_err(|_| StorageError::io("Remote drive request failed"))?;
    let extension = Path::new(&item.name)
        .extension()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(FileSystemItem {
        name: item.name,
        relative_path: item.relative_path,
        kind: item.kind,
        size_bytes: item.size_bytes,
        extension,
        modified_unix: 0,
        created_unix: None,
    })
}

fn change_from_json(value: &serde_json::Value) -> Result<RemoteChange, StorageError> {
    Ok(RemoteChange {
        file_id: text(value, "file_id")?,
        relative_path: logical_path(value["relative_path"].as_str().unwrap_or(""))?,
        kind: text(value, "kind")?,
        mutation: text(value, "mutation")?,
        version_id: value["version_id"].as_str().unwrap_or("").to_string(),
        operation_id: text(value, "operation_id")?,
        actor_kind: text(value, "actor_kind")?,
        generation_before: text(value, "generation_before")?,
        generation_after: text(value, "generation_after")?,
    })
}

fn mutation_from_response(response: RemoteResponse) -> Result<RemoteMutation, StorageError> {
    let value = decode(response.status, &response.body)?;
    Ok(RemoteMutation {
        drive_id: text(&value, "drive_id")?,
        generation: text(&value, "generation")?,
        relative_path: value["relative_path"].as_str().unwrap_or("").to_string(),
        version_id: value["version_id"].as_str().unwrap_or("").to_string(),
    })
}

fn decode(status: u16, body: &[u8]) -> Result<serde_json::Value, StorageError> {
    if (200..300).contains(&status) {
        return serde_json::from_slice(body)
            .map_err(|_| StorageError::io("Remote drive request failed"));
    }

    let value: serde_json::Value = serde_json::from_slice(body).unwrap_or_else(|_| json!({}));
    let message = sanitize(value["error"]["message"].as_str().unwrap_or("Remote drive request failed"));
    Err(match status {
        401 => StorageError::unauthenticated(message),
        403 => StorageError::unauthorized(message),
        404 => StorageError::not_found(message),
        409 => StorageError::conflict(message),
        400 => StorageError::invalid_path(message),
        429 => StorageError::new("rate_limited", message),
        _ => StorageError::io("Remote drive request failed"),
    })
}

fn sanitize(message: &str) -> String {
    let lower = message.to_ascii_lowercase();
    if lower.contains("://")
        || lower.contains("password")
        || lower.contains("postgres")
        || lower.contains("/users")
        || lower.contains("arxship-vault")
    {
        "Remote drive request failed".to_string()
    } else {
        message.to_string()
    }
}

fn text(value: &serde_json::Value, key: &str) -> Result<String, StorageError> {
    value[key]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| StorageError::io("Remote drive request failed"))
}

pub(crate) fn logical_path(value: &str) -> Result<String, StorageError> {
    if value.is_empty() {
        return Ok(String::new());
    }

    if value.len() > 1024
        || value.contains('\0')
        || value.contains('\\')
        || value.contains('%')
        || value.starts_with('/')
        || value.starts_with('~')
        || (value.len() >= 2 && value.as_bytes()[1] == b':')
    {
        return Err(StorageError::invalid_path("Path is invalid"));
    }

    if value
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(StorageError::path_traversal("Path is invalid"));
    }

    Ok(value.to_string())
}

fn query_component(value: &str) -> String {
    value
        .bytes()
        .flat_map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                vec![byte]
            }
            _ => format!("%{byte:02X}").into_bytes(),
        })
        .map(char::from)
        .collect()
}

fn valid_drive_id(value: &str) -> bool {
    value.len() == 20
        && value.starts_with("drv_")
        && value[4..].chars().all(|character| character.is_ascii_hexdigit())
}

fn require_operation(value: &str) -> Result<(), StorageError> {
    if value.len() == 35
        && value.starts_with("op_")
        && value[3..].chars().all(|character| character.is_ascii_hexdigit())
    {
        Ok(())
    } else {
        Err(StorageError::invalid_path("Operation is invalid"))
    }
}

fn endpoint() -> Box<dyn RemoteTransport> {
    Box::new(UreqTransport::from_env())
}

/// The Remote Drive API session, held natively (phase 6.2). The window
/// never receives it: `remote_login` keeps it here and returns only the
/// account and expiry; every remote command takes it from here. It lives
/// only in this process's memory (a restart signs out of the remote drive),
/// in a buffer wiped when dropped. The server contract is unchanged: the
/// same bearer token on the same routes, checked there for format,
/// existence, expiry, and Drive ownership.
pub struct RemoteSession {
    active: Mutex<Option<Zeroizing<String>>>,
}

pub static REMOTE: RemoteSession = RemoteSession::new();

/// What the window may know about the remote session: never the token.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RemoteSessionStatus {
    pub user_id: String,
    pub expires_unix: u64,
}

impl RemoteSession {
    pub const fn new() -> Self {
        Self { active: Mutex::new(None) }
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Zeroizing<String>>> {
        self.active.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn is_active(&self) -> bool {
        self.slot().is_some()
    }

    fn token(&self) -> Result<Zeroizing<String>, StorageError> {
        self.slot()
            .clone()
            .ok_or_else(|| StorageError::unauthenticated("Sign in to the remote drive"))
    }

    fn holds(&self, token: &str) -> bool {
        self.slot().as_deref().map(String::as_str) == Some(token)
    }

    fn end_if(&self, token: &str) {
        let mut slot = self.slot();
        if slot.as_deref().map(String::as_str) == Some(token) {
            *slot = None;
        }
    }
}

/// Sign in to the remote drive: the session stays here.
pub fn remote_sign_in(
    session: &RemoteSession,
    transport: Box<dyn RemoteTransport>,
    username: &str,
    password: &str,
) -> Result<RemoteSessionStatus, StorageError> {
    let RemoteLogin { session_id, user_id, expires_unix } =
        RemoteStorageBackend::anonymous(transport).login(username, password)?;
    *session.slot() = Some(Zeroizing::new(session_id));
    Ok(RemoteSessionStatus { user_id, expires_unix })
}

/// Run `body` with the remote session; none is refused without a request.
/// A 401 from the API (session not valid or expired) forgets it here too,
/// and a result that arrives after that session ended is refused.
pub fn with_remote<T>(
    session: &RemoteSession,
    body: impl FnOnce(&str) -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    let token = session.token()?;
    let result = body(&token);
    if matches!(&result, Err(error) if error.code == "unauthenticated") {
        session.end_if(&token);
    }
    // Phase 6.3: signed out (or signed in again) while waiting. The result
    // belongs to the ended session and is not handed on.
    if result.is_ok() && !session.holds(&token) {
        return Err(StorageError::unauthenticated("Sign in to the remote drive"));
    }
    result
}

/// Sign out of the remote drive: the session leaves memory first, then the
/// API revokes it. One the API no longer knows is already signed out.
pub fn remote_sign_out(
    session: &RemoteSession,
    transport: Box<dyn RemoteTransport>,
) -> Result<(), StorageError> {
    let Some(token) = session.slot().take() else {
        return Ok(());
    };
    match RemoteStorageBackend::bound("", token.as_str(), transport).logout_remote() {
        Err(error) if error.code == "unauthenticated" => Ok(()),
        other => other,
    }
}

#[tauri::command]
pub fn remote_register(username: String, password: String) -> Result<String, StorageError> {
    RemoteStorageBackend::anonymous(endpoint()).register_remote(&username, &password)
}

/// Sign in to the remote drive (phase 6.2): the token stays in Rust.
#[tauri::command]
pub fn remote_login(username: String, password: String) -> Result<RemoteSessionStatus, StorageError> {
    remote_sign_in(&REMOTE, endpoint(), &username, &password)
}

#[tauri::command]
pub fn remote_logout() -> Result<(), StorageError> {
    remote_sign_out(&REMOTE, endpoint())
}

#[tauri::command]
pub fn remote_create_drive(
    operation_id: String,
) -> Result<RemoteDriveInfo, StorageError> {
    with_remote(&REMOTE, |token| {
        RemoteStorageBackend::bound("", token, endpoint()).create_remote_drive(&operation_id)
    })
}

#[tauri::command]
pub fn remote_list_drives() -> Result<Vec<RemoteDriveInfo>, StorageError> {
    with_remote(&REMOTE, |token| {
        RemoteStorageBackend::bound("", token, endpoint()).list_remote_drives()
    })
}

#[tauri::command]
pub fn remote_list_directory(
    drive_id: String,
    relative_path: String,
) -> Result<RemoteListing, StorageError> {
    with_remote(&REMOTE, |token| {
        RemoteStorageBackend::bound(drive_id, token, endpoint()).list_remote(&relative_path)
    })
}

#[tauri::command]
pub fn remote_stat(
    drive_id: String,
    relative_path: String,
) -> Result<FileSystemItem, StorageError> {
    with_remote(&REMOTE, |token| {
        RemoteStorageBackend::bound(drive_id, token, endpoint()).stat_remote(&relative_path)
    })
}

#[tauri::command]
pub fn remote_read_file(
    drive_id: String,
    relative_path: String,
) -> Result<Vec<u8>, StorageError> {
    with_remote(&REMOTE, |token| {
        RemoteStorageBackend::bound(drive_id, token, endpoint()).read_remote(&relative_path)
    })
}

#[tauri::command]
pub fn remote_write_file(
    drive_id: String,
    relative_path: String,
    bytes: Vec<u8>,
    expected_generation: String,
    expected_version_id: String,
    operation_id: String,
) -> Result<RemoteMutation, StorageError> {
    with_remote(&REMOTE, |token| {
        RemoteStorageBackend::bound(drive_id, token, endpoint()).write_remote(
            &relative_path,
            &bytes,
            &expected_generation,
            &expected_version_id,
            &operation_id,
        )
    })
}

#[tauri::command]
pub fn remote_create_folder(
    drive_id: String,
    relative_path: String,
    expected_generation: String,
    operation_id: String,
) -> Result<RemoteMutation, StorageError> {
    with_remote(&REMOTE, |token| {
        let backend = RemoteStorageBackend::bound(drive_id, token, endpoint());
        logical_path(&relative_path)?;
        require_operation(&operation_id)?;
        backend.mutate_remote(
            "folders",
            json!({
                "relative_path": relative_path,
                "expected_generation": expected_generation,
                "operation_id": operation_id
            }),
        )
    })
}

#[tauri::command]
pub fn remote_rename(
    drive_id: String,
    relative_path: String,
    new_name: String,
    expected_generation: String,
    expected_version_id: String,
    operation_id: String,
) -> Result<RemoteMutation, StorageError> {
    with_remote(&REMOTE, |token| {
        let backend = RemoteStorageBackend::bound(drive_id, token, endpoint());
        logical_path(&relative_path)?;
        require_operation(&operation_id)?;
        backend.mutate_remote(
            "rename",
            json!({
                "relative_path": relative_path,
                "new_name": new_name,
                "expected_generation": expected_generation,
                "expected_version_id": expected_version_id,
                "operation_id": operation_id
            }),
        )
    })
}

#[tauri::command]
pub fn remote_move(
    drive_id: String,
    relative_path: String,
    destination_directory: String,
    expected_generation: String,
    expected_version_id: String,
    operation_id: String,
) -> Result<RemoteMutation, StorageError> {
    with_remote(&REMOTE, |token| {
        let backend = RemoteStorageBackend::bound(drive_id, token, endpoint());
        logical_path(&relative_path)?;
        logical_path(&destination_directory)?;
        require_operation(&operation_id)?;
        backend.mutate_remote(
            "move",
            json!({
                "relative_path": relative_path,
                "destination_directory": destination_directory,
                "expected_generation": expected_generation,
                "expected_version_id": expected_version_id,
                "operation_id": operation_id
            }),
        )
    })
}

#[tauri::command]
pub fn remote_delete(
    drive_id: String,
    relative_path: String,
    expected_generation: String,
    expected_version_id: String,
    operation_id: String,
) -> Result<RemoteMutation, StorageError> {
    with_remote(&REMOTE, |token| {
        let backend = RemoteStorageBackend::bound(drive_id, token, endpoint());
        logical_path(&relative_path)?;
        require_operation(&operation_id)?;
        backend.mutate_remote(
            "delete",
            json!({
                "relative_path": relative_path,
                "expected_generation": expected_generation,
                "expected_version_id": expected_version_id,
                "operation_id": operation_id
            }),
        )
    })
}

#[tauri::command]
pub fn remote_list_versions(
    drive_id: String,
    relative_path: String,
) -> Result<Vec<FileVersion>, StorageError> {
    with_remote(&REMOTE, |token| {
        let backend = RemoteStorageBackend::bound(drive_id, token, endpoint());
        let path = logical_path(&relative_path)?;
        let value = backend.send_json(backend.drive_get(&format!(
            "/versions?path={}",
            query_component(&path)
        ))?)?;
        versions_from_json(&value)
    })
}

#[tauri::command]
pub fn remote_read_version(
    drive_id: String,
    version_id: String,
) -> Result<Vec<u8>, StorageError> {
    with_remote(&REMOTE, |token| {
        if version_id.len() != 20 || !version_id.starts_with("ver_") {
            return Err(StorageError::invalid_path("Version is invalid"));
        }
        let backend = RemoteStorageBackend::bound(drive_id, token, endpoint());
        let response = backend.send(backend.drive_get(&format!("/versions/{version_id}"))?)?;
        if !(200..300).contains(&response.status) {
            return decode(response.status, &response.body).map(|_| Vec::new());
        }
        Ok(response.body)
    })
}

#[tauri::command]
pub fn remote_restore_version(
    drive_id: String,
    relative_path: String,
    version_id: String,
    expected_generation: String,
    operation_id: String,
) -> Result<RemoteMutation, StorageError> {
    with_remote(&REMOTE, |token| {
        let backend = RemoteStorageBackend::bound(drive_id, token, endpoint());
        logical_path(&relative_path)?;
        require_operation(&operation_id)?;
        backend.mutate_remote(
            "restore",
            json!({
                "relative_path": relative_path,
                "version_id": version_id,
                "expected_generation": expected_generation,
                "operation_id": operation_id
            }),
        )
    })
}

fn versions_from_json(value: &serde_json::Value) -> Result<Vec<FileVersion>, StorageError> {
    let versions = value["versions"].as_array().cloned().unwrap_or_default();
    versions
        .iter()
        .map(|version| {
            Ok(FileVersion {
                id: text(version, "version_id")?,
                sha256: text(version, "content_hash")?,
                size_bytes: version["size_bytes"].as_u64().unwrap_or(0),
                created_unix: version["created_unix"].as_u64().unwrap_or(0),
                origin: String::new(),
            })
        })
        .collect()
}

impl StorageBackend for RemoteStorageBackend {
    fn initialize(&self) -> Result<String, StorageError> {
        Ok("ARXSHIP-Remote".to_string())
    }

    fn list_documents(&self) -> Result<Vec<String>, StorageError> {
        Err(Self::local_only())
    }

    fn list_directory(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<Vec<FileSystemItem>, StorageError> {
        if location != "drive" {
            return Err(Self::local_only());
        }
        Ok(self.list_remote(relative_path)?.items)
    }

    fn create_folder(
        &self,
        _location: &str,
        _relative_path: &str,
        _name: &str,
    ) -> Result<String, StorageError> {
        Err(StorageError::unsupported(
            "Remote folder creation requires a drive revision",
        ))
    }

    fn rename(
        &self,
        _location: &str,
        _relative_path: &str,
        _new_name: &str,
    ) -> Result<String, StorageError> {
        Err(StorageError::unsupported(
            "Remote rename requires a drive revision",
        ))
    }

    fn move_item(
        &self,
        _location: &str,
        _source_relative_path: &str,
        _destination_relative_path: &str,
    ) -> Result<String, StorageError> {
        Err(StorageError::unsupported(
            "Remote move requires a drive revision",
        ))
    }

    fn delete_to_trash(&self, _location: &str, _relative_path: &str) -> Result<String, StorageError> {
        Err(Self::local_only())
    }

    fn list_trash(&self) -> Result<Vec<TrashItem>, StorageError> {
        Err(Self::local_only())
    }

    fn restore_from_trash(&self, _trash_name: &str) -> Result<String, StorageError> {
        Err(Self::local_only())
    }

    fn search(
        &self,
        _location: &str,
        _relative_path: &str,
        _query: &str,
        _scope: &str,
    ) -> Result<Vec<FileSystemItem>, StorageError> {
        Err(Self::local_only())
    }

    fn collect_rag_sources(
        &self,
        _location: &str,
        _relative_path: &str,
        _scope: &str,
    ) -> Result<Vec<RagSource>, StorageError> {
        Err(Self::local_only())
    }

    fn record_version(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<FileVersion, StorageError> {
        if location != "drive" {
            return Err(Self::local_only());
        }
        let path = logical_path(relative_path)?;
        let value = self.send_json(self.drive_get(&format!("/stat?path={}", query_component(&path)))?)?;
        if value["kind"] != "file" {
            return Err(StorageError::not_a_file("Item is not a file"));
        }
        Ok(FileVersion {
            id: text(&value, "version_id")?,
            sha256: text(&value, "content_hash")?,
            size_bytes: value["size_bytes"].as_u64().unwrap_or(0),
            created_unix: 0,
            origin: String::new(),
        })
    }

    fn list_versions(
        &self,
        location: &str,
        relative_path: &str,
    ) -> Result<Vec<FileVersion>, StorageError> {
        if location != "drive" {
            return Err(Self::local_only());
        }
        let path = logical_path(relative_path)?;
        let value = self.send_json(
            self.drive_get(&format!("/versions?path={}", query_component(&path)))?,
        )?;
        versions_from_json(&value)
    }

    fn read_version(
        &self,
        location: &str,
        _relative_path: &str,
        version_id: &str,
    ) -> Result<Vec<u8>, StorageError> {
        if location != "drive" {
            return Err(Self::local_only());
        }
        let response = self.send(self.drive_get(&format!("/versions/{version_id}"))?)?;
        if !(200..300).contains(&response.status) {
            return decode(response.status, &response.body).map(|_| Vec::new());
        }
        Ok(response.body)
    }

    fn version_status(
        &self,
        _location: &str,
        _relative_path: &str,
    ) -> Result<VersionStatus, StorageError> {
        Err(StorageError::unsupported(
            "Remote restore requires a drive revision",
        ))
    }

    fn restore_version(
        &self,
        _location: &str,
        _relative_path: &str,
        _version_id: &str,
        _expected_current_sha256: &str,
        _capture_current: bool,
    ) -> Result<RestoreOutcome, StorageError> {
        Err(StorageError::unsupported(
            "Remote restore requires a drive revision",
        ))
    }

    fn create_fork(
        &self,
        _principal_id: &str,
        _location: &str,
        _relative_path: &str,
        _version_id: &str,
    ) -> Result<ForkInfo, StorageError> {
        Err(Self::local_only())
    }

    fn list_forks(&self, _principal_id: &str) -> Result<Vec<ForkInfo>, StorageError> {
        Err(Self::local_only())
    }

    fn get_fork(&self, _principal_id: &str, _fork_id: &str) -> Result<ForkInfo, StorageError> {
        Err(Self::local_only())
    }

    fn read_fork_item(
        &self,
        _principal_id: &str,
        _fork_id: &str,
        _relative_path: &str,
    ) -> Result<ForkRead, StorageError> {
        Err(Self::local_only())
    }

    fn delete_fork(&self, _principal_id: &str, _fork_id: &str) -> Result<(), StorageError> {
        Err(Self::local_only())
    }

    fn create_agent(&self, _principal_id: &str) -> Result<AgentInfo, StorageError> {
        Err(Self::local_only())
    }

    fn get_agent(&self, _principal_id: &str, _agent_id: &str) -> Result<AgentInfo, StorageError> {
        Err(Self::local_only())
    }

    fn create_workspace(
        &self,
        _principal_id: &str,
        _agent_id: &str,
        _source_fork_id: &str,
    ) -> Result<WorkspaceInfo, StorageError> {
        Err(Self::local_only())
    }

    fn get_workspace(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
    ) -> Result<WorkspaceInfo, StorageError> {
        Err(Self::local_only())
    }

    fn grant_workspace_permission(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
        _scope: &str,
        _operation: &str,
        _location: &str,
        _relative_path: &str,
    ) -> Result<WorkspacePermission, StorageError> {
        Err(Self::local_only())
    }

    fn revoke_workspace_permission(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
        _scope: &str,
        _operation: &str,
        _location: &str,
        _relative_path: &str,
    ) -> Result<(), StorageError> {
        Err(Self::local_only())
    }

    fn list_workspace_permissions(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
    ) -> Result<Vec<WorkspacePermission>, StorageError> {
        Err(Self::local_only())
    }

    fn authorize_workspace_operation(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
        _location: &str,
        _relative_path: &str,
        _operation: &str,
    ) -> Result<(), StorageError> {
        Err(Self::local_only())
    }

    fn read_workspace_item(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
        _relative_path: &str,
    ) -> Result<ForkRead, StorageError> {
        Err(Self::local_only())
    }

    fn workspace_item_exists(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
        _relative_path: &str,
    ) -> Result<bool, StorageError> {
        Err(Self::local_only())
    }

    fn write_workspace_file(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
        _relative_path: &str,
        _bytes: &[u8],
    ) -> Result<ForkRead, StorageError> {
        Err(Self::local_only())
    }

    fn create_workspace_file(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
        _relative_path: &str,
        _bytes: &[u8],
    ) -> Result<ForkRead, StorageError> {
        Err(Self::local_only())
    }

    fn create_workspace_folder(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
        _relative_path: &str,
    ) -> Result<ForkRead, StorageError> {
        Err(Self::local_only())
    }

    fn delete_workspace_item(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
        _relative_path: &str,
    ) -> Result<ForkRead, StorageError> {
        Err(Self::local_only())
    }

    fn rename_workspace_item(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
        _relative_path: &str,
        _new_name: &str,
    ) -> Result<ForkRead, StorageError> {
        Err(Self::local_only())
    }

    fn move_workspace_item(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
        _relative_path: &str,
        _destination_directory: &str,
    ) -> Result<ForkRead, StorageError> {
        Err(Self::local_only())
    }

    fn review_workspace(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
    ) -> Result<WorkspaceReview, StorageError> {
        Err(Self::local_only())
    }

    fn accept_workspace(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
    ) -> Result<MergeResult, StorageError> {
        Err(Self::local_only())
    }

    fn reject_workspace(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
    ) -> Result<MergeResult, StorageError> {
        Err(Self::local_only())
    }

    fn merge_workspace(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
    ) -> Result<MergeResult, StorageError> {
        Err(Self::local_only())
    }

    fn reopen_workspace(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
    ) -> Result<WorkspaceInfo, StorageError> {
        Err(Self::local_only())
    }

    fn close_workspace(
        &self,
        _principal_id: &str,
        _workspace_id: &str,
    ) -> Result<WorkspaceInfo, StorageError> {
        Err(Self::local_only())
    }

    fn register_account(
        &self,
        _username: &str,
        _password: &str,
    ) -> Result<AccountCreated, StorageError> {
        Err(Self::local_only())
    }

    fn login(&self, _username: &str, _password: &str) -> Result<AuthSession, StorageError> {
        Err(Self::local_only())
    }

    fn logout(&self, _session_token: &str) -> Result<(), StorageError> {
        Err(Self::local_only())
    }

    fn resume_session(&self) -> Result<AuthSession, StorageError> {
        Err(Self::local_only())
    }

    fn principal_for_session(&self, _session_token: &str) -> Result<String, StorageError> {
        Err(Self::local_only())
    }

    fn claim_legacy_principal(
        &self,
        _session_token: &str,
        _legacy_principal_id: &str,
    ) -> Result<(), StorageError> {
        Err(Self::local_only())
    }

    fn metadata(&self, location: &str, relative_path: &str) -> Result<FileSystemItem, StorageError> {
        if location != "drive" {
            return Err(Self::local_only());
        }
        self.stat_remote(relative_path)
    }

    fn import_file(
        &self,
        _location: &str,
        _source_path: &str,
        _destination_relative_path: &str,
    ) -> Result<String, StorageError> {
        Err(Self::local_only())
    }

    fn import_dropped_files(
        &self,
        _location: &str,
        _destination_relative_path: &str,
        _source_paths: &[PathBuf],
    ) -> Result<Vec<String>, StorageError> {
        Err(Self::local_only())
    }

    fn prepare_open(&self, _location: &str, _relative_path: &str) -> Result<OpenIntent, StorageError> {
        Err(Self::local_only())
    }

    fn read_file_bytes(&self, location: &str, relative_path: &str) -> Result<Vec<u8>, StorageError> {
        if location != "drive" {
            return Err(Self::local_only());
        }
        self.read_remote(relative_path)
    }

    fn write_extracted_text(
        &self,
        _location: &str,
        _relative_path: &str,
        _text: &str,
    ) -> Result<String, StorageError> {
        Err(Self::local_only())
    }

    fn note_opened_file(&self, _canonical_path: &Path) -> Result<(), StorageError> {
        Err(Self::local_only())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::drive::DriveService;

    struct Script {
        calls: Arc<Mutex<Vec<RemoteRequest>>>,
        status: u16,
        body: Vec<u8>,
    }

    impl RemoteTransport for Script {
        fn exchange(&self, request: &RemoteRequest) -> Result<RemoteResponse, StorageError> {
            self.calls.lock().expect("calls").push(request.clone());
            Ok(RemoteResponse {
                status: self.status,
                body: self.body.clone(),
            })
        }
    }

    fn script(status: u16, body: Vec<u8>) -> (Arc<Mutex<Vec<RemoteRequest>>>, Script) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        (
            calls.clone(),
            Script {
                calls,
                status,
                body,
            },
        )
    }

    // ---- Phase 6.2: the remote session stays native ----

    const REMOTE_TOKEN_A: &str = "ses_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn login_script() -> (Arc<Mutex<Vec<RemoteRequest>>>, Script) {
        script(
            200,
            serde_json::to_vec(&json!({ "session_id": REMOTE_TOKEN_A, "user_id": "usr_remote", "expires_unix": 4_000_000_000u64 }))
                .unwrap(),
        )
    }

    #[test]
    fn remote_sign_in_keeps_the_token_native_and_requests_carry_it() {
        let session = RemoteSession::new();
        let (logins, transport) = login_script();
        let status = remote_sign_in(&session, Box::new(transport), "remote-user", "pw-remote-123").unwrap();
        let json = serde_json::to_string(&status).unwrap();
        assert_eq!(json, r#"{"user_id":"usr_remote","expires_unix":4000000000}"#, "only the account and expiry");
        assert!(!json.contains(REMOTE_TOKEN_A));
        assert!(logins.lock().unwrap()[0].token.is_empty(), "login sends no session");
        assert!(session.is_active());

        let (calls, transport) = script(200, br#"{"drives":[]}"#.to_vec());
        let drives = with_remote(&session, |token| {
            RemoteStorageBackend::bound("", token, Box::new(transport)).list_remote_drives()
        })
        .unwrap();
        assert!(drives.is_empty());
        let sent = calls.lock().unwrap();
        assert_eq!(sent[0].token.as_str(), REMOTE_TOKEN_A, "the native session is sent");
        assert_eq!(sent[0].path, "/remote/drives");
        // Debug output never carries it.
        let printed = format!("{:?}", sent[0]);
        assert!(printed.contains("<redacted>") && !printed.contains(REMOTE_TOKEN_A), "{printed}");
    }

    #[test]
    fn remote_commands_refuse_without_a_session_and_forget_a_refused_one() {
        let session = RemoteSession::new();
        let (calls, transport) = script(200, Vec::new());
        let refused = with_remote(&session, |token| {
            RemoteStorageBackend::bound("drv_0123456789abcdef", token, Box::new(transport)).list_remote("")
        });
        assert_eq!(refused.err().map(|error| error.code), Some("unauthenticated"));
        assert!(calls.lock().unwrap().is_empty(), "nothing sent without a session");

        let (_, transport) = login_script();
        remote_sign_in(&session, Box::new(transport), "remote-user", "pw-remote-123").unwrap();
        // 403: not this account's Drive. The session stays.
        let (_, forbidden) = script(403, br#"{"error":{"code":"unauthorized","message":"Drive is not available"}}"#.to_vec());
        let denied = with_remote(&session, |token| {
            RemoteStorageBackend::bound("drv_0123456789abcdef", token, Box::new(forbidden)).list_remote("")
        });
        assert_eq!(denied.err().map(|error| error.code), Some("unauthorized"));
        assert!(session.is_active());
        // 401: the session expired or was revoked. It is forgotten.
        let (_, expired) = script(401, br#"{"error":{"code":"unauthenticated","message":"Session is not valid"}}"#.to_vec());
        let gone = with_remote(&session, |token| {
            RemoteStorageBackend::bound("drv_0123456789abcdef", token, Box::new(expired)).list_remote("")
        });
        assert_eq!(gone.err().map(|error| error.code), Some("unauthenticated"));
        assert!(!session.is_active());

        // A refused sign-in stores nothing.
        let (_, wrong) = script(401, br#"{"error":{"code":"unauthenticated","message":"Sign-in failed"}}"#.to_vec());
        assert!(remote_sign_in(&session, Box::new(wrong), "remote-user", "wrong").is_err());
        assert!(!session.is_active());
    }

    #[test]
    fn remote_sign_out_revokes_and_forgets() {
        let session = RemoteSession::new();
        let (_, transport) = login_script();
        remote_sign_in(&session, Box::new(transport), "remote-user", "pw-remote-123").unwrap();
        let (calls, transport) = script(200, br#"{"status":"signed-out"}"#.to_vec());
        remote_sign_out(&session, Box::new(transport)).unwrap();
        let sent = calls.lock().unwrap().clone();
        assert_eq!((sent[0].path.as_str(), sent[0].token.as_str()), ("/remote/logout", REMOTE_TOKEN_A));
        assert!(!session.is_active());
        // Again: nothing to sign out, nothing sent.
        let (calls, transport) = script(200, Vec::new());
        remote_sign_out(&session, Box::new(transport)).unwrap();
        assert!(calls.lock().unwrap().is_empty());
        // A session the API no longer knows is already signed out.
        let (_, transport) = login_script();
        remote_sign_in(&session, Box::new(transport), "remote-user", "pw-remote-123").unwrap();
        let (_, expired) = script(401, br#"{"error":{"code":"unauthenticated","message":"Session is not valid"}}"#.to_vec());
        remote_sign_out(&session, Box::new(expired)).unwrap();
        assert!(!session.is_active());
    }

    #[test]
    fn the_transport_sends_the_session_only_as_a_bearer_header() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                head.push_str(&line);
            }
            let body = r#"{"drives":[]}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            head
        });
        let backend = RemoteStorageBackend::bound("", REMOTE_TOKEN_A, Box::new(UreqTransport::new(base)));
        backend.list_remote_drives().unwrap();
        let head = server.join().unwrap();
        assert!(head.starts_with("GET /remote/drives "), "{head}");
        assert!(head.to_ascii_lowercase().contains(&format!("authorization: bearer {REMOTE_TOKEN_A}")));
        assert_eq!(head.matches(REMOTE_TOKEN_A).count(), 1, "the session appears once, in the header");
    }

    #[test]
    fn no_remote_command_takes_or_returns_the_remote_token() {
        let source = include_str!("remote.rs");
        let production = source.split("\n#[cfg(test)]\nmod tests").next().unwrap();
        let commands: Vec<&str> = production.split("#[tauri::command]").skip(1).collect();
        assert_eq!(commands.len(), 16);
        for command in commands {
            let signature = &command[..command.find('{').unwrap()];
            let name = signature.split("fn ").nth(1).unwrap().split('(').next().unwrap();
            assert!(!signature.contains("session_token") && !signature.contains("token:"), "{name} takes a token");
            assert!(!signature.contains("RemoteLogin"), "{name} returns the remote token");
        }
        assert!(production.contains("pub fn remote_login(username: String, password: String) -> Result<RemoteSessionStatus, StorageError>"));
        assert!(production.contains("pub fn remote_logout() -> Result<(), StorageError>"));
    }

    #[test]
    fn remote_backend_rejects_unsafe_paths_and_local_authority() {
        let (calls, transport) = script(200, Vec::new());
        let backend = RemoteStorageBackend::bound(
            "drv_0123456789abcdef",
            format!("ses_{}", "ab".repeat(32)),
            Box::new(transport),
        );
        assert_eq!(backend.initialize().unwrap(), "ARXSHIP-Remote");

        for path in ["/etc/passwd", "../secret", "a/%2e%2e/b", "a/%2f/b", "~/vault"] {
            assert!(backend.list_remote(path).is_err(), "{path}");
        }
        assert!(calls.lock().expect("calls").is_empty());

        let drive = DriveService::remote(RemoteStorageBackend::bound(
            "drv_0123456789abcdef",
            format!("ses_{}", "cd".repeat(32)),
            Box::new(script(200, Vec::new()).1),
        ));
        assert_eq!(
            drive
                .create_fork("pr_0000000000000001", "drive", "notes.txt", "")
                .expect_err("fork")
                .code,
            "unsupported"
        );
        assert_eq!(drive.list_trash().err().expect("trash").code, "unsupported");
    }

    #[test]
    fn remote_write_sends_revision_once_and_hides_server_details() {
        let (calls, transport) = script(
            409,
            serde_json::to_vec(&json!({
                "error": {"code": "conflict", "message": "Drive revision has changed"}
            }))
            .unwrap(),
        );
        let backend = RemoteStorageBackend::bound(
            "drv_0123456789abcdef",
            format!("ses_{}", "ab".repeat(32)),
            Box::new(transport),
        );
        let error = backend
            .write_remote(
                "notes.txt",
                b"beta",
                "gen_0123456789abcdef",
                "ver_0123456789abcdef",
                &format!("op_{}", "12".repeat(16)),
            )
            .unwrap_err();
        assert_eq!(error.code, "conflict");
        let recorded = calls.lock().expect("calls");
        assert_eq!(recorded.len(), 1);
        let request = &recorded[0];
        assert_eq!(request.body, b"beta");
        assert!(request
            .headers
            .iter()
            .any(|(name, value)| name == "x-arxship-expected-generation" && value.starts_with("gen_")));
        let rendered = format!("{request:?}");
        assert!(!rendered.contains("user_id"));
        assert!(!rendered.contains("principal"));
        assert!(!rendered.contains("password"));

        let server = decode(
            500,
            br#"{"error":{"code":"server_error","message":"postgresql://vfs:secret@localhost/vfs"}}"#,
        )
        .unwrap_err();
        assert_eq!(server.code, "io_error");
        assert!(!server.message.contains("secret"));
        assert!(!server.message.contains("postgres"));

        let (change_calls, change_transport) = script(
            200,
            serde_json::to_vec(&json!({
                "drive_id": "drv_0123456789abcdef",
                "generation": "gen_0123456789abcdef",
                "changes": [{
                    "file_id": "fil_0123456789abcdef",
                    "relative_path": "notes.txt",
                    "kind": "file",
                    "mutation": "file_modified",
                    "version_id": "ver_0123456789abcdef",
                    "operation_id": format!("op_{}", "12".repeat(16)),
                    "actor_kind": "user",
                    "generation_before": "gen_0000000000000000",
                    "generation_after": "gen_0123456789abcdef"
                }],
                "next_cursor": ""
            }))
            .unwrap(),
        );
        let change_backend = RemoteStorageBackend::bound(
            "drv_0123456789abcdef",
            format!("ses_{}", "ab".repeat(32)),
            Box::new(change_transport),
        );
        assert!(change_backend.list_changes("", "/etc/passwd").is_err());
        assert!(change_calls.lock().expect("calls").is_empty());
        let changes = change_backend.list_changes("", "notes.txt").expect("changes");
        assert_eq!(changes.changes[0].mutation, "file_modified");
        assert_eq!(changes.changes[0].actor_kind, "user");
        assert_eq!(change_calls.lock().expect("calls").len(), 1);
    }

    // ---- Phase 6.3: remote replies in flight across sign-out and switch ----

    const REMOTE_TOKEN_B: &str = "ses_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// A transport that answers only when the test releases it: the request
    /// is "in flight" between `sent` and `release`.
    struct Held {
        sent: Arc<std::sync::Barrier>,
        release: Arc<std::sync::Barrier>,
        status: u16,
        body: Vec<u8>,
    }

    impl RemoteTransport for Held {
        fn exchange(&self, _request: &RemoteRequest) -> Result<RemoteResponse, StorageError> {
            self.sent.wait();
            self.release.wait();
            Ok(RemoteResponse { status: self.status, body: self.body.clone() })
        }
    }

    /// Start a remote file read that waits for the test, then run `meanwhile`.
    fn read_across(
        session: &'static RemoteSession,
        status: u16,
        body: &[u8],
        meanwhile: impl FnOnce(),
    ) -> Result<Vec<u8>, StorageError> {
        let sent = Arc::new(std::sync::Barrier::new(2));
        let release = Arc::new(std::sync::Barrier::new(2));
        let held = Held { sent: sent.clone(), release: release.clone(), status, body: body.to_vec() };
        let request = std::thread::spawn(move || {
            with_remote(session, |token| {
                RemoteStorageBackend::bound("drv_0123456789abcdef", token, Box::new(held)).read_remote("notes.txt")
            })
        });
        sent.wait();
        meanwhile();
        release.wait();
        request.join().unwrap()
    }

    fn sign_in_as(session: &RemoteSession, token: &str) {
        let (_, transport) = script(
            200,
            serde_json::to_vec(&json!({ "session_id": token, "user_id": "usr_remote", "expires_unix": 4_000_000_000u64 })).unwrap(),
        );
        remote_sign_in(session, Box::new(transport), "remote-user", "pw-remote-123").unwrap();
    }

    fn sign_out_now(session: &RemoteSession) {
        let (_, transport) = script(200, br#"{"status":"signed-out"}"#.to_vec());
        remote_sign_out(session, Box::new(transport)).unwrap();
    }

    #[test]
    fn a_remote_read_that_returns_after_sign_out_is_dropped() {
        static SESSION: RemoteSession = RemoteSession::new();
        sign_in_as(&SESSION, REMOTE_TOKEN_A);
        let late = read_across(&SESSION, 200, b"PRIVATE-REMOTE-CONTENT", || sign_out_now(&SESSION));
        let error = late.expect_err("content handed on after sign-out");
        assert_eq!(error.code, "unauthenticated");
        assert!(!error.message.contains("PRIVATE"));
        assert!(!SESSION.is_active(), "the late success did not sign anyone back in");
        // A read while signed in still delivers.
        sign_in_as(&SESSION, REMOTE_TOKEN_A);
        assert_eq!(read_across(&SESSION, 200, b"ok", || ()).unwrap(), b"ok");
    }

    #[test]
    fn an_old_remote_reply_never_reaches_or_ends_the_next_session() {
        // Success for the old session, after signing in again.
        static SESSION: RemoteSession = RemoteSession::new();
        sign_in_as(&SESSION, REMOTE_TOKEN_A);
        let late = read_across(&SESSION, 200, b"OLD-ACCOUNT-CONTENT", || {
            sign_out_now(&SESSION);
            sign_in_as(&SESSION, REMOTE_TOKEN_B);
        });
        assert_eq!(late.err().map(|error| error.code), Some("unauthenticated"));
        assert!(SESSION.holds(REMOTE_TOKEN_B), "the new session stays");

        // A late 401 for the old session does not sign the new one out.
        static OTHER: RemoteSession = RemoteSession::new();
        sign_in_as(&OTHER, REMOTE_TOKEN_A);
        let refused = read_across(
            &OTHER,
            401,
            br#"{"error":{"code":"unauthenticated","message":"Session is not valid"}}"#,
            || {
                sign_out_now(&OTHER);
                sign_in_as(&OTHER, REMOTE_TOKEN_B);
            },
        );
        assert_eq!(refused.err().map(|error| error.code), Some("unauthenticated"));
        assert!(OTHER.holds(REMOTE_TOKEN_B), "a stale 401 never ends a newer session");
    }
}
