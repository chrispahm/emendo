use std::{
    env, fs, io,
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFileType, FILE_TYPE_PIPE},
        System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
            KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
        },
    },
};

use super::{connection_path, host_manifest, write_atomic, HOST};

// Windows browser variants can share a lookup location. Brave integrations
// also use the Chrome key, so both locations point at the same manifest.
const BROWSERS: [&str; 4] = [
    r"Google\Chrome",
    "Chromium",
    r"Microsoft\Edge",
    r"BraveSoftware\Brave-Browser",
];

fn host_keys() -> [String; 4] {
    BROWSERS.map(|browser| format!(r"Software\{browser}\NativeMessagingHosts\{HOST}"))
}

pub(super) fn register_host() -> io::Result<()> {
    let connection = connection_path()?;
    let hosts = connection.with_file_name("NativeMessagingHosts");
    let path = hosts.join(format!("{HOST}.json"));
    let manifest = host_manifest(&env::current_exe()?)?;
    if fs::read(&path).ok().as_deref() != Some(&manifest) {
        fs::create_dir_all(&hosts)?;
        write_atomic(&path, &manifest)?;
    }

    let value: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let failed = host_keys()
        .iter()
        .filter(|key| set_manifest_path(key, &value).is_err())
        .count();
    if failed > 0 {
        log!("[emendo] docs-host-registration-failed count={failed}");
    }
    Ok(())
}

fn set_manifest_path(key: &str, value: &[u16]) -> windows::core::Result<()> {
    let key: Vec<_> = key.encode_utf16().chain(Some(0)).collect();
    let subkey = PCWSTR(key.as_ptr());
    let default = PCWSTR::null();
    let bytes: Vec<_> = value.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let mut current = vec![0u16; value.len()];
    let mut size = bytes.len() as u32;
    unsafe {
        // Read first so an already correct key can be left alone.
        let result = RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            default,
            RRF_RT_REG_SZ,
            None,
            Some(current.as_mut_ptr().cast()),
            Some(&mut size),
        );
        if result.is_ok() && size as usize == bytes.len() && current == value {
            return Ok(());
        }
        let mut handle = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey,
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut handle,
            None,
        )
        .ok()?;
        let result = RegSetValueExW(handle, default, None, REG_SZ, Some(&bytes)).ok();
        let _ = RegCloseKey(handle);
        result
    }
}

pub(super) fn require_browser_pipes() -> io::Result<()> {
    // With inherited pipes Rust reads and writes bytes directly. A console
    // would apply UTF-8 conversion, and a detached stream can have no handle.
    for handle in [io::stdin().as_raw_handle(), io::stdout().as_raw_handle()] {
        if unsafe { GetFileType(HANDLE(handle)) } != FILE_TYPE_PIPE {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_the_default_value_under_each_browser_host_key() {
        assert_eq!(
            host_keys(),
            [
                r"Software\Google\Chrome\NativeMessagingHosts\org.emendo.docs",
                r"Software\Chromium\NativeMessagingHosts\org.emendo.docs",
                r"Software\Microsoft\Edge\NativeMessagingHosts\org.emendo.docs",
                r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\org.emendo.docs",
            ]
            .map(str::to_owned)
        );
    }
}
