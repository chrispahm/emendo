//! The clipboard for pasting a rewrite in one step (`replace`): what it held
//! is saved before and put back after, and the rewrite is marked so that
//! clipboard history, the cloud clipboard and clipboard managers leave it
//! out.

use std::{thread, time::Duration};

use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, OpenClipboard,
                RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
            Ole::CF_UNICODETEXT,
        },
    },
};

use super::to_wide;

/// What the clipboard held: each format's bytes.
pub struct Saved(Vec<(u32, Vec<u8>)>);

/// Formats whose data is a GDI handle, not memory: not copied (Windows
/// makes CF_BITMAP from CF_DIB again).
fn is_handle_format(format: u32) -> bool {
    matches!(format, 2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8E) || (0x300..=0x3FF).contains(&format)
}

/// Opens the clipboard, which another app can hold for a moment.
fn open() -> bool {
    (0..10).any(|attempt| {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(20));
        }
        unsafe { OpenClipboard(None) }.is_ok()
    })
}

fn copy_out(handle: HANDLE) -> Option<Vec<u8>> {
    let memory = HGLOBAL(handle.0);
    unsafe {
        let size = GlobalSize(memory);
        let source = GlobalLock(memory) as *const u8;
        if source.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(source, size).to_vec();
        let _ = GlobalUnlock(memory);
        Some(bytes)
    }
}

/// Puts `bytes` on the (open, emptied) clipboard as `format`.
fn put(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) else {
            return false;
        };
        let target = GlobalLock(memory) as *mut u8;
        if target.is_null() {
            let _ = GlobalFree(Some(memory));
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
        let _ = GlobalUnlock(memory);
        // The clipboard owns the memory once this succeeds.
        if SetClipboardData(format, Some(HANDLE(memory.0))).is_err() {
            let _ = GlobalFree(Some(memory));
            return false;
        }
        true
    }
}

fn registered(name: &str) -> u32 {
    let wide = to_wide(name);
    unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) }
}

/// What the clipboard holds now, or None when it cannot be opened.
pub fn save() -> Option<Saved> {
    if !open() {
        return None;
    }
    let mut formats = Vec::new();
    let mut format = 0;
    loop {
        format = unsafe { EnumClipboardFormats(format) };
        if format == 0 {
            break;
        }
        if is_handle_format(format) {
            continue;
        }
        if let Some(bytes) = unsafe { GetClipboardData(format) }.ok().and_then(copy_out) {
            formats.push((format, bytes));
        }
    }
    let _ = unsafe { CloseClipboard() };
    Some(Saved(formats))
}

/// Puts `text` on the clipboard (with Windows line breaks, which Word and
/// Outlook paste as paragraphs), kept out of history and the cloud.
pub fn put_text(text: &str) -> bool {
    let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
    let units = to_wide(&text);
    let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    if !open() {
        return false;
    }
    let zero = 0u32.to_le_bytes();
    let done = unsafe { EmptyClipboard() }.is_ok()
        && put(CF_UNICODETEXT.0 as u32, &bytes)
        && put(registered("ExcludeClipboardContentFromMonitorProcessing"), &zero)
        && put(registered("CanIncludeInClipboardHistory"), &zero)
        && put(registered("CanUploadToCloudClipboard"), &zero);
    let _ = unsafe { CloseClipboard() };
    done
}

/// Puts back what `save` found (an empty clipboard stays empty).
pub fn restore(saved: Saved) {
    if !open() {
        log!("[emendo] clipboard-not-restored");
        return;
    }
    let _ = unsafe { EmptyClipboard() };
    for (format, bytes) in &saved.0 {
        put(*format, bytes);
    }
    let _ = unsafe { CloseClipboard() };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gdi_formats_are_not_copied() {
        assert!(is_handle_format(2) && is_handle_format(14) && is_handle_format(0x300));
        assert!(!is_handle_format(CF_UNICODETEXT.0 as u32) && !is_handle_format(8) && !is_handle_format(0xC0FF));
    }
}
