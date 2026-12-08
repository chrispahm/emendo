#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if emendo_lib::docs_bridge::is_relay_launch(&args) {
        std::process::exit(i32::from(emendo_lib::docs_bridge::relay().is_err()));
    }
    emendo_lib::run()
}
