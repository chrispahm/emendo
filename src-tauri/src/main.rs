#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args_os().any(|arg| arg.to_string_lossy().starts_with("chrome-extension://")) {
        std::process::exit(i32::from(emendo_lib::docs_bridge::relay().is_err()));
    }
    emendo_lib::run()
}
