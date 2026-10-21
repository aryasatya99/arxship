// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // A document parsing worker never starts the app (see extract_worker.rs).
    if let Some(code) = arxship_lib::extract_worker_main() {
        std::process::exit(code);
    }
    arxship_lib::run()
}
