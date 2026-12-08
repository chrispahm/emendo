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

use super::{connection_path, host_manifest, windows_host_keys, write_atomic, HostBrowser, HOST};

pub(super) fn register_host() -> io::Result<()> {
    let connection = connection_path()?;
    let hosts = connection.with_file_name("NativeMessagingHosts");
    let exe = env::current_exe()?;
    let mut failed = 0;
    for (browser, name) in [
        (HostBrowser::Chromium, format!("{HOST}.json")),
        (HostBrowser::Firefox, format!("{HOST}.firefox.json")),
    ] {
        let path = hosts.join(name);
        let manifest = host_manifest(&exe, browser)?;
        if fs::read(&path).ok().as_deref() != Some(&manifest)
            && fs::create_dir_all(&hosts)
                .and_then(|_| write_atomic(&path, &manifest))
                .is_err()
        {
            failed += 1;
            continue;
        }
        let value: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        failed += windows_host_keys()
            .iter()
            .filter(|(key, kind)| *kind == browser && set_manifest_path(key, &value).is_err())
            .count();
    }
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
