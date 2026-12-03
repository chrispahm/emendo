use std::{env, fs, path::PathBuf};

fn main() {
    // Optional preset (preset/settings.json, not in git): the settings a fresh
    // install starts with, e.g. an organisation's model and LanguageTool
    // servers. Embedded as an empty string when there is none.
    println!("cargo:rerun-if-changed=preset");
    let preset = fs::read_to_string("preset/settings.json").unwrap_or_default();
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set")).join("preset.json");
    fs::write(out, preset).expect("write the embedded preset");
    commit();
    #[cfg(windows)]
    windows_build();
    #[cfg(not(windows))]
    tauri_build::build()
}

/// The commit the app is built from (`EMENDO_COMMIT`, short hash), shown in
/// the settings next to the version; empty outside a git checkout. Git
/// refuses a checkout another user owns (a network share) unless it is a
/// safe.directory, which the build may not see: then from .git itself.
fn commit() {
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-changed=../.git/refs/heads");
    println!("cargo:rerun-if-changed=../.git/packed-refs");
    let hash = std::process::Command::new("git")
        .args(["-c", "safe.directory=*", "rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|hash| !hash.is_empty())
        .or_else(commit_from_files)
        .unwrap_or_default();
    println!("cargo:rustc-env=EMENDO_COMMIT={hash}");
}

/// HEAD's commit read from ../.git: a detached hash, or the branch's ref
/// file or line in packed-refs.
fn commit_from_files() -> Option<String> {
    let git = std::path::Path::new("../.git");
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    let full = match head.trim().strip_prefix("ref: ") {
        None => head.trim().to_string(),
        Some(name) => std::fs::read_to_string(git.join(name)).ok().map(|hash| hash.trim().to_string()).or_else(|| {
            let packed = std::fs::read_to_string(git.join("packed-refs")).ok()?;
            packed.lines().find_map(|line| line.strip_suffix(name)?.strip_suffix(' ').map(str::to_string))
        })?,
    };
    (full.len() >= 7 && full.chars().all(|c| c.is_ascii_hexdigit())).then(|| full[..7].to_string())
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
