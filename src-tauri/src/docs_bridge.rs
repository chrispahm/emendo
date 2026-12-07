#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(not(target_os = "macos"))]
pub fn start() {}

#[cfg(not(target_os = "macos"))]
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
#[cfg_attr(windows, allow(dead_code))]
fn connection_path() -> std::io::Result<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    let data = application_support()?;
    #[cfg(windows)]
    let data = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "APPDATA is missing"))?;
    Ok(data.join("org.emendo.app").join("docs-bridge.json"))
}
