fn main() {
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
