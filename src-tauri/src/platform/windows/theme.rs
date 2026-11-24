//! Windows' colours: the accent colour and whether the taskbar is light,
//! both from the user's registry, and a watch for changes to either. Also
//! the registry entry that starts Emendo at login.

use std::{sync::Arc, thread};

use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::Registry::{
            RegCloseKey, RegDeleteKeyValueW, RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW, RegSetKeyValueW, HKEY,
            HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_SZ, RRF_RT_REG_DWORD,
        },
    },
};

const PERSONALIZE: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
const DWM: PCWSTR = w!("Software\\Microsoft\\Windows\\DWM");

fn dword(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    read.is_ok().then_some(value)
}

/// Whether the taskbar is light ("Choose your default Windows mode").
/// Windows 11 starts with a dark one.
pub fn taskbar_is_light() -> bool {
    dword(PERSONALIZE, w!("SystemUsesLightTheme")).is_some_and(|value| value != 0)
}

/// sRGB components (0–1) of a registry colour, stored as 0xAABBGGRR.
fn components(abgr: u32) -> (f64, f64, f64) {
    let channel = |shift: u32| ((abgr >> shift) & 0xff) as f64 / 255.0;
    (channel(0), channel(8), channel(16))
}

/// The accent colour picked in Settings › Personalisation › Colours.
pub fn accent_color() -> Option<(f64, f64, f64)> {
    dword(DWM, w!("AccentColor")).map(components)
}

/// Calls `on_change` when the accent colour or the light/dark mode changes
/// (the web views follow light and dark themselves; the taskbar icon is
/// redrawn by the status loop).
pub fn watch_appearance(on_change: impl Fn() + Send + Sync + 'static) {
    let on_change = Arc::new(on_change);
    for key in [DWM, PERSONALIZE] {
        // A PCWSTR is not Send; the thread gets its own copy.
        let key: Vec<u16> = unsafe { key.as_wide() }.iter().copied().chain([0]).collect();
        let on_change = Arc::clone(&on_change);
        thread::spawn(move || unsafe {
            let mut handle = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), None, KEY_NOTIFY, &mut handle).is_err() {
                log!("[emendo] appearance watch unavailable key={}", String::from_utf16_lossy(&key));
                crate::telemetry::error("adapter", crate::telemetry::class::OTHER, &[("site", serde_json::json!("appearance-watch-unavailable"))]);
                return;
            }
            // Blocks until a value under the key is written.
            while RegNotifyChangeKeyValue(handle, false, REG_NOTIFY_CHANGE_LAST_SET, None, false).is_ok() {
                on_change();
            }
            let _ = RegCloseKey(handle);
        });
    }
    log!("[emendo] appearance watch started");
}

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Emendo");

/// Starts the running executable at login (the user's `Run` key), or no
/// longer. The uninstaller removes the value too.
pub fn set_start_at_login(enabled: bool) -> Result<(), String> {
    unsafe {
        if !enabled {
            let result = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, RUN_VALUE);
            return if result.is_ok() || result == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(format!("{result:?}")) };
        }
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let command: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain([0]).collect();
        let bytes = std::slice::from_raw_parts(command.as_ptr().cast::<u8>(), command.len() * 2);
        let result = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN,
            RUN_VALUE,
            REG_SZ.0,
            Some(bytes.as_ptr().cast()),
            bytes.len() as u32,
        );
        if result.is_ok() { Ok(()) } else { Err(format!("{result:?}")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_colours_are_abgr() {
        // Windows' default blue accent, #0078d4.
        let (r, g, b) = components(0xffd4_7800);
        assert_eq!([r, g, b].map(|c| (c * 255.0).round() as u8), [0x00, 0x78, 0xd4]);
    }
}
