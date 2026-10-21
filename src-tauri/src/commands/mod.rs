use tauri_plugin_dialog::DialogExt;

use crate::drive::DriveService;
use crate::storage::{FileSystemItem, StorageError, TrashItem};

// Tauri command layer. Logical relative paths cross this boundary.
// Rust resolves and confines real filesystem paths.

#[tauri::command]
pub fn initialize_vault() -> Result<String, StorageError> {
    DriveService::local()?.initialize()
}

#[tauri::command]
pub fn list_documents() -> Result<Vec<String>, StorageError> {
    DriveService::local()?.list_documents()
}

#[tauri::command]
pub fn list_directory(
    location: String,
    relative_path: String,
) -> Result<Vec<FileSystemItem>, StorageError> {
    DriveService::local()?.list_directory(&location, &relative_path)
}

#[tauri::command]
pub fn create_folder(
    location: String,
    relative_path: String,
    name: String,
) -> Result<String, StorageError> {
    DriveService::local()?.create_folder(&location, &relative_path, &name)
}

#[tauri::command]
pub fn rename_item(
    location: String,
    relative_path: String,
    new_name: String,
) -> Result<String, StorageError> {
    DriveService::local()?.rename(&location, &relative_path, &new_name)
}

#[tauri::command]
pub fn move_item(
    location: String,
    source_relative_path: String,
    destination_relative_path: String,
) -> Result<String, StorageError> {
    DriveService::local()?.move_item(&location, &source_relative_path, &destination_relative_path)
}

#[tauri::command]
pub fn delete_item(location: String, relative_path: String) -> Result<String, StorageError> {
    DriveService::local()?.delete_to_trash(&location, &relative_path)
}

#[tauri::command]
pub fn list_trash() -> Result<Vec<TrashItem>, StorageError> {
    DriveService::local()?.list_trash()
}

#[tauri::command]
pub fn restore_item(trash_name: String) -> Result<String, StorageError> {
    DriveService::local()?.restore_from_trash(&trash_name)
}

#[tauri::command]
pub fn search_drive(location: String, query: String) -> Result<Vec<FileSystemItem>, StorageError> {
    DriveService::local()?.search(&location, &query)
}

#[tauri::command]
pub fn get_item_metadata(
    location: String,
    relative_path: String,
) -> Result<FileSystemItem, StorageError> {
    DriveService::local()?.metadata(&location, &relative_path)
}

#[tauri::command]
pub fn open_item(
    location: String,
    relative_path: String,
) -> Result<crate::drive::OpenResult, StorageError> {
    DriveService::local()?.open_item(&location, &relative_path)
}

/// Picks files with the native dialog in this process, then copies them
/// into the Drive. The webview never supplies a source path.
#[tauri::command]
pub async fn import_document(app: tauri::AppHandle) -> Result<Vec<String>, StorageError> {
    import_picked_files(app, "drive", "").await
}

#[tauri::command]
pub async fn import_document_to_folder(
    app: tauri::AppHandle,
    location: String,
    destination_relative_path: String,
) -> Result<Vec<String>, StorageError> {
    import_picked_files(app, &location, &destination_relative_path).await
}

#[tauri::command]
pub fn extract_pdf_text(location: String, file_name: String) -> Result<String, StorageError> {
    DriveService::local()?.extract_pdf_text(&location, &file_name)
}

#[tauri::command]
pub fn save_extracted_text(
    location: String,
    file_name: String,
    text: String,
) -> Result<String, StorageError> {
    DriveService::local()?.save_extracted_text(&location, &file_name, &text)
}

async fn import_picked_files(
    app: tauri::AppHandle,
    location: &str,
    destination_relative_path: &str,
) -> Result<Vec<String>, StorageError> {
    let drive = DriveService::local()?;

    if matches!(location, "recents" | "trash") {
        return Err(StorageError::unsupported(
            "Import into ARXSHIP Drive, Documents, or Downloads",
        ));
    }

    if location == "this-mac" && destination_relative_path.trim().is_empty() {
        return Err(StorageError::unsupported(
            "Open Documents, Downloads, or ARXSHIP Vault before importing",
        ));
    }

    // Reject an illegal destination before asking the user to pick files.
    drive.list_directory(location, destination_relative_path)?;

    let picked = app
        .dialog()
        .file()
        .add_filter("Documents", &["pdf", "txt", "docx", "md"])
        .blocking_pick_files();

    let Some(picked) = picked else {
        return Ok(Vec::new());
    };

    let mut imported = Vec::new();

    for file in picked {
        let path = file
            .into_path()
            .map_err(|_| StorageError::invalid_path("Selected item is not a local file"))?;
        let source = path
            .to_str()
            .ok_or_else(|| StorageError::invalid_path("Selected path is not valid Unicode"))?;

        imported.push(drive.import_file(location, source, destination_relative_path)?);
    }

    Ok(imported)
}
