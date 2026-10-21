mod commands;
mod drive;
mod storage;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::initialize_vault,
            commands::list_documents,
            commands::list_directory,
            commands::create_folder,
            commands::rename_item,
            commands::move_item,
            commands::delete_item,
            commands::list_trash,
            commands::restore_item,
            commands::search_drive,
            commands::get_item_metadata,
            commands::open_item,
            commands::import_document,
            commands::import_document_to_folder,
            commands::extract_pdf_text,
            commands::save_extracted_text
        ])
        .run(tauri::generate_context!())
        .expect("error while running ARXSHIP");
}
