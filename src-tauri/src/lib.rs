pub mod cache;
mod commands;
mod drive;
pub mod mount;
mod owner_auth;
mod password_policy;
mod document_text;
mod extract_worker;
mod open_policy;
mod native_session;
mod api_proxy;
mod app_log;
mod ask_stream;
mod remote;
mod storage;
mod watcher;
mod apps;
mod drag_out;
mod office;
mod ots;
mod keychain;
mod provider_keys;
mod seed;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// `Some(exit code)` when this process was started as a document parsing
/// worker (see `extract_worker`); `main` must then exit without starting
/// the app.
pub fn extract_worker_main() -> Option<i32> {
    extract_worker::main_from_args()
}

pub fn run() {
    app_log::install_panic_hook();
    app_log::write("INFO", "app", &format!("started ARXSHIP {} (pid {})", env!("CARGO_PKG_VERSION"), std::process::id()));
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            use tauri::Emitter;
            let handle = app.handle().clone();
            // Settled changes of Drive files edited in other apps: paths and
            // version ids only, for the window to refresh its listing.
            watcher::set_emitter(Box::new(move |changes| {
                let _ = handle.emit("drive-items-changed", changes);
            }));
            // B3: anchoring in Bitcoin, only when the person turned it on.
            commands::start_anchor_scheduler();
            Ok(())
        })
        .manage(commands::PendingNativeDrop::new())
        .manage(commands::backup::BackupTargets::default())
        .on_webview_event(|webview, event| {
            if let tauri::WebviewEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                // B2: the file ARXSHIP is dragging out, dropped back on its
                // own window, is not an import.
                let own = drag_out::is_own_drag(paths);
                webview
                    .state::<commands::PendingNativeDrop>()
                    .store(if own { Vec::new() } else { paths.clone() });
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::initialize_vault,
            commands::backup::vault_backup_status,
            commands::backup::choose_backup_destination,
            commands::backup::start_vault_backup,
            commands::backup::choose_backup_file,
            commands::backup::inspect_backup,
            commands::backup::choose_verify_file,
            commands::backup::verify_backup_file,
            commands::backup::start_vault_restore,
            commands::backup::cancel_vault_operation,
            commands::backup::delete_previous_vault,
            commands::backup::export_backup_identity,
            commands::index_orphans_count,
            commands::index_orphans_cleanup,
            commands::list_documents,
            commands::list_directory,
            commands::create_folder,
            commands::rename_item,
            commands::move_item,
            commands::delete_item,
            commands::list_trash,
            commands::restore_item,
            commands::search_drive,
            commands::collect_rag_sources,
            commands::ask_chat_stream,
            commands::delete_trash_item,
            commands::unextracted_documents,
            commands::ask_cancel,
            app_log::log_window_error,
            commands::ask_action_draft,
            commands::office_draft,
            commands::provider_key_status,
            commands::save_provider_key,
            commands::clear_provider_key,
            commands::ai_budget_status,
            commands::set_ai_budget,
            commands::chain_view,
            commands::verify_chain,
            commands::anchor_status,
            commands::set_anchoring,
            commands::anchor_now,
            commands::export_chain_proof,
            commands::start_drag_out,
            commands::recover_with_phrase,
            commands::recovery_phrase_status,
            commands::begin_recovery_phrase,
            commands::recovery_phrase_quiz,
            commands::confirm_recovery_phrase,
            commands::cancel_recovery_phrase,
            commands::office_fill_draft,
            commands::stage_office_file,
            commands::get_item_metadata,
            commands::open_item,
            commands::import_document,
            commands::import_document_to_folder,
            commands::import_native_drop,
            commands::extract_pdf_text,
            commands::save_extracted_text,
            commands::extract_document_text,
            commands::record_file_version,
            commands::list_file_versions,
            commands::read_file_version,
            commands::item_tags,
            commands::set_item_tag,
            commands::drive_tag_map,
            commands::set_items_tag,
            commands::view_group_by,
            commands::set_view_group_by,
            commands::tagged_drive_items,
            commands::file_version_status,
            commands::open_with_apps,
            commands::list_launch_sets,
            commands::create_launch_set,
            commands::rename_launch_set,
            commands::delete_launch_set,
            commands::add_launch_items,
            commands::remove_launch_items,
            commands::set_launch_item_app,
            commands::share_item,
            commands::open_item_with_app,
            commands::version_retention,
            commands::clean_up_versions,
            commands::set_version_auto_cleanup,
            commands::restore_file_version,
            commands::register_account,
            commands::login,
            commands::rescue_account,
            commands::recover_with_key,
            commands::logout,
            commands::resume_session,
            commands::claim_legacy_principal,
            commands::create_fork,
            commands::list_forks,
            commands::get_fork,
            commands::read_fork_item,
            commands::delete_fork,
            commands::create_agent,
            commands::get_agent,
            commands::drive_workspace_context,
            commands::drive_workspace_activity,
            commands::ensure_drive_workspace,
            commands::create_workspace,
            commands::get_workspace,
            commands::grant_workspace_permission,
            commands::revoke_workspace_permission,
            commands::list_workspace_permissions,
            commands::authorize_workspace_operation,
            commands::read_workspace_item,
            commands::workspace_item_exists,
            commands::write_workspace_file,
            commands::create_workspace_file,
            commands::create_workspace_folder,
            commands::delete_workspace_item,
            commands::rename_workspace_item,
            commands::move_workspace_item,
            commands::review_workspace,
            commands::accept_workspace,
            commands::reject_workspace,
            commands::merge_workspace,
            commands::workspace_merge_preflight,
            commands::workspace_change_diff,
            commands::reopen_workspace,
            commands::close_workspace,
            commands::submit_agent_action,
            commands::accept_agent_action,
            commands::reject_agent_action,
            commands::create_automation,
            commands::run_automation,
            commands::set_automation_enabled,
            commands::drive_automation_state,
            commands::run_due_automations,
            commands::evaluate_change_automations,
            remote::remote_register,
            remote::remote_login,
            remote::remote_logout,
            remote::remote_create_drive,
            remote::remote_list_drives,
            remote::remote_list_directory,
            remote::remote_stat,
            remote::remote_read_file,
            remote::remote_write_file,
            remote::remote_create_folder,
            remote::remote_rename,
            remote::remote_move,
            remote::remote_delete,
            remote::remote_list_versions,
            remote::remote_read_version,
            remote::remote_restore_version
        ])
        .build(tauri::generate_context!())
        .expect("error while building ARXSHIP")
        // `run` exits the process itself; the last event is the place to log.
        .run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                app_log::write("INFO", "app", "stopped");
            }
        });
}
