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
const FIREFOX_ADDON_ID: &str = "docs@emendo.org";

pub fn is_relay_launch(args: &[std::ffi::OsString]) -> bool {
    // Chromium includes its extension origin and may append a window handle.
    // Firefox passes the absolute host manifest path followed by the add-on ID.
    args.iter()
        .any(|arg| arg.to_string_lossy().starts_with("chrome-extension://"))
        || matches!(args, [manifest, id] if id == FIREFOX_ADDON_ID
            && std::path::Path::new(manifest).is_absolute())
}

#[cfg(any(target_os = "macos", windows))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HostBrowser {
    Chromium,
    Firefox,
}

#[cfg(any(target_os = "macos", windows))]
fn host_manifest(exe: &std::path::Path, browser: HostBrowser) -> serde_json::Result<Vec<u8>> {
    use serde_json::json;
    let (allowlist, extensions) = match browser {
        HostBrowser::Chromium => (
            "allowed_origins",
            json!(["chrome-extension://allcnekmkplkecpfodaledkmclilpaem/"]),
        ),
        HostBrowser::Firefox => ("allowed_extensions", json!([FIREFOX_ADDON_ID])),
    };
    serde_json::to_vec_pretty(&json!({
        "name": HOST,
        "description": "Emendo for Google Docs",
        "path": exe,
        "type": "stdio",
        (allowlist): extensions,
    }))
}

#[cfg(any(windows, all(test, target_os = "macos")))]
fn windows_host_keys() -> [(String, HostBrowser); 5] {
    use HostBrowser::{Chromium, Firefox};
    [
        (r"Google\Chrome", Chromium),
        ("Chromium", Chromium),
        (r"Microsoft\Edge", Chromium),
        (r"BraveSoftware\Brave-Browser", Chromium),
        ("Mozilla", Firefox),
    ]
    .map(|(vendor, browser)| {
        (
            format!(r"Software\{vendor}\NativeMessagingHosts\{HOST}"),
            browser,
        )
    })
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
    fn host_manifests_authorize_only_the_matching_extension() {
        let path = std::path::Path::new(r"C:\Program Files\Emendo\emendo.exe");
        let manifest = |browser| -> serde_json::Value {
            serde_json::from_slice(&host_manifest(path, browser).unwrap()).unwrap()
        };
        let chrome = manifest(HostBrowser::Chromium);
        let firefox = manifest(HostBrowser::Firefox);
        for manifest in [&chrome, &firefox] {
            assert_eq!(manifest["name"], "org.emendo.docs");
            assert_eq!(manifest["description"], "Emendo for Google Docs");
            assert_eq!(manifest["type"], "stdio");
            assert_eq!(manifest["path"], path.to_str().unwrap());
        }
        assert_eq!(
            chrome["allowed_origins"],
            serde_json::json!(["chrome-extension://allcnekmkplkecpfodaledkmclilpaem/"])
        );
        assert!(chrome.get("allowed_extensions").is_none());
        assert_eq!(
            firefox["allowed_extensions"],
            serde_json::json!([FIREFOX_ADDON_ID])
        );
        assert!(firefox.get("allowed_origins").is_none());
    }

    #[test]
    fn recognizes_both_browser_launches() {
        let chrome = "chrome-extension://allcnekmkplkecpfodaledkmclilpaem/";
        assert!(is_relay_launch(&[chrome.into()]));
        assert!(is_relay_launch(&[
            chrome.into(),
            "--parent-window=0".into()
        ]));
        let manifest = std::env::temp_dir()
            .join("org.emendo.docs.json")
            .into_os_string();
        assert!(is_relay_launch(&[
            manifest.clone(),
            FIREFOX_ADDON_ID.into()
        ]));
        assert!(!is_relay_launch(&[
            manifest,
            format!("{FIREFOX_ADDON_ID}.other").into()
        ]));
        assert!(!is_relay_launch(&[FIREFOX_ADDON_ID.into()]));
        assert!(!is_relay_launch(&[
            "org.emendo.docs.json".into(),
            FIREFOX_ADDON_ID.into()
        ]));
        assert!(!is_relay_launch(&[]));
    }

    #[test]
    fn registers_the_default_value_under_each_browser_host_key() {
        use HostBrowser::{Chromium, Firefox};
        assert_eq!(
            windows_host_keys(),
            [
                (
                    r"Software\Google\Chrome\NativeMessagingHosts\org.emendo.docs",
                    Chromium
                ),
                (
                    r"Software\Chromium\NativeMessagingHosts\org.emendo.docs",
                    Chromium
                ),
                (
                    r"Software\Microsoft\Edge\NativeMessagingHosts\org.emendo.docs",
                    Chromium
                ),
                (
                    r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\org.emendo.docs",
                    Chromium
                ),
                (
                    r"Software\Mozilla\NativeMessagingHosts\org.emendo.docs",
                    Firefox
                ),
            ]
            .map(|(key, browser)| (key.to_owned(), browser))
        );
    }
}
