use std::{env, fs, path::PathBuf};

fn main() {
    // Optional preset (preset/settings.json, not in git): the settings a fresh
    // install starts with, e.g. an organisation's model and LanguageTool
    // servers. Embedded as an empty string when there is none.
    println!("cargo:rerun-if-changed=preset");
    let preset = fs::read_to_string("preset/settings.json").unwrap_or_default();
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set")).join("preset.json");
    fs::write(out, preset).expect("write the embedded preset");
    #[cfg(windows)]
    windows_build();
    #[cfg(not(windows))]
    tauri_build::build()
}

/// tauri-build links its application manifest into the app binary only, so
/// `cargo test` binaries start without Common Controls v6 and fail with
/// STATUS_ENTRYPOINT_NOT_FOUND (`TaskDialogIndirect`). Emendo embeds the same
/// manifest itself, into every binary.
#[cfg(windows)]
fn windows_build() {
    let windows = tauri_build::WindowsAttributes::new_without_app_manifest();
    if let Err(error) = tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows)) {
        panic!("tauri-build failed: {error:#}");
    }
    println!("cargo:rerun-if-changed=windows/app.manifest");
    if let Err(error) =
        embed_resource::compile_for_everything("windows/app-manifest.rc", embed_resource::NONE).manifest_required()
    {
        panic!("embedding the application manifest failed: {error}");
    }
}
