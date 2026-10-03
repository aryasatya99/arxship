use crate::drive::DriveService;
use crate::storage::{FileSystemItem, TrashItem};

// Tauri command layer: names, signatures and return values are the
// stable contract with the frontend — keep them identical and delegate
// everything to DriveService.

#[tauri::command]
pub fn initialize_vault() -> Result<String, String> {
    DriveService::local()?.initialize()
}

#[tauri::command]
pub fn list_documents() -> Result<Vec<String>, String> {
    DriveService::local()?.list_documents()
}

#[tauri::command]
pub fn list_directory(relative_path: String) -> Result<Vec<FileSystemItem>, String> {
    DriveService::local()?.list_directory(&relative_path)
}

#[tauri::command]
pub fn create_folder(relative_path: String, name: String) -> Result<String, String> {
    DriveService::local()?.create_folder(&relative_path, &name)
}

#[tauri::command]
pub fn rename_item(relative_path: String, new_name: String) -> Result<String, String> {
    DriveService::local()?.rename(&relative_path, &new_name)
}

#[tauri::command]
pub fn move_item(
    source_relative_path: String,
    destination_relative_path: String,
) -> Result<String, String> {
    DriveService::local()?.move_item(&source_relative_path, &destination_relative_path)
}

#[tauri::command]
pub fn delete_item(relative_path: String) -> Result<String, String> {
    DriveService::local()?.delete_to_trash(&relative_path)
}

#[tauri::command]
pub fn list_trash() -> Result<Vec<TrashItem>, String> {
    DriveService::local()?.list_trash()
}

#[tauri::command]
pub fn restore_item(trash_name: String) -> Result<String, String> {
    DriveService::local()?.restore_from_trash(&trash_name)
}

#[tauri::command]
pub fn search_drive(query: String) -> Result<Vec<FileSystemItem>, String> {
    DriveService::local()?.search(&query)
}

#[tauri::command]
pub fn get_item_metadata(relative_path: String) -> Result<FileSystemItem, String> {
    DriveService::local()?.metadata(&relative_path)
}

#[tauri::command]
pub fn import_document(source_path: String) -> Result<String, String> {
    DriveService::local()?.import_file(&source_path, "")
}

#[tauri::command]
pub fn import_document_to_folder(
    source_path: String,
    destination_relative_path: String,
) -> Result<String, String> {
    DriveService::local()?.import_file(&source_path, &destination_relative_path)
}

#[tauri::command]
pub fn extract_pdf_text(file_name: String) -> Result<String, String> {
    DriveService::local()?.extract_pdf_text(&file_name)
}

#[tauri::command]
pub fn save_extracted_text(file_name: String, text: String) -> Result<String, String> {
    DriveService::local()?.save_extracted_text(&file_name, &text)
}
