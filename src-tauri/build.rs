use std::{env, fs, path::PathBuf};

fn main() {
    // Optional preset (preset/settings.json, not in git): the settings a fresh
    // install starts with, e.g. an organisation's model and LanguageTool
    // servers. Embedded as an empty string when there is none.
    println!("cargo:rerun-if-changed=preset");
    let preset = fs::read_to_string("preset/settings.json").unwrap_or_default();
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set")).join("preset.json");
    fs::write(out, preset).expect("write the embedded preset");
    tauri_build::build()
}
