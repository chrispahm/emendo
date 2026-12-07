#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::register_host;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use self::windows::register_host;

#[cfg(any(target_os = "macos", windows))]
mod shared;
#[cfg(any(target_os = "macos", windows))]
use shared::write_atomic;
#[cfg(any(target_os = "macos", windows))]
pub use shared::*;

#[cfg(any(target_os = "macos", windows))]
const HOST: &str = "org.emendo.docs";

#[cfg(any(target_os = "macos", windows))]
fn host_manifest(exe: &std::path::Path) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec_pretty(&serde_json::json!({
        "name": HOST,
        "description": "Emendo for Google Docs",
        "path": exe,
        "type": "stdio",
        "allowed_origins": ["chrome-extension://allcnekmkplkecpfodaledkmclilpaem/"],
    }))
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn start() {}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn relay() -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(target_os = "macos")]
fn application_support() -> std::io::Result<std::path::PathBuf> {
    std::env::var_os("HOME")
        .map(|home| std::path::PathBuf::from(home).join("Library/Application Support"))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "HOME is missing"))
}

// Both sides use Tauri's app-data location, including before Tauri starts.
#[cfg(any(target_os = "macos", windows))]
fn connection_path() -> std::io::Result<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    let data = application_support()?;
    #[cfg(windows)]
    let data = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "APPDATA is missing"))?;
    Ok(data.join("org.emendo.app").join("docs-bridge.json"))
}

#[cfg(all(test, any(target_os = "macos", windows)))]
mod tests {
    use super::*;

    #[test]
    fn host_manifest_uses_the_executable_and_store_extension_origin() {
        let path = std::path::Path::new(r"C:\Program Files\Emendo\emendo.exe");
        let manifest: serde_json::Value =
            serde_json::from_slice(&host_manifest(path).unwrap()).unwrap();
        assert_eq!(manifest["name"], "org.emendo.docs");
        assert_eq!(manifest["type"], "stdio");
        assert_eq!(manifest["path"], path.to_str().unwrap());
        assert_eq!(
            manifest["allowed_origins"],
            serde_json::json!(["chrome-extension://allcnekmkplkecpfodaledkmclilpaem/"])
        );
    }
}
