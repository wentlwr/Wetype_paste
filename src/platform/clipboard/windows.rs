//! Windows clipboard backend: UTF-16 text via the Win32 clipboard API.
//!
//! Reads normalize CRLF to LF and report `Ok(None)` when the clipboard holds
//! no non-empty text within `MAX_TEXT_CAPTURE` (UTF-8 bytes). Writes convert LF
//! to CRLF and hand NUL-terminated UTF-16LE to the clipboard.

use super::text::{decode_utf16_nul, encode_utf16_nul, normalize_crlf_to_lf, normalize_lf_to_crlf};
use super::MAX_TEXT_CAPTURE;
use anyhow::{anyhow, bail, Result};
use std::time::Duration;
use windows_sys::Win32::Foundation::{GlobalFree, HGLOBAL, HANDLE};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};

/// Win32 `CF_UNICODETEXT`. `windows-sys` only exports it from
/// `Win32::System::Ole`, which this crate does not enable, so the stable
/// format id is repeated here.
const CF_UNICODETEXT: u32 = 13;
const OPEN_ATTEMPTS: u32 = 11;
const OPEN_RETRY_DELAY: Duration = Duration::from_millis(20);

/// Decoding stops once it holds more UTF-16 units than can normalize into
/// `MAX_TEXT_CAPTURE` bytes. Each unit yields at least half a byte after
/// `normalize_crlf_to_lf` (a CRLF pair is the only shrinking case, two units
/// to one byte), so `2 * MAX_TEXT_CAPTURE + 1` units is the first length that
/// cannot fit.
const MAX_UTF16_UNITS: usize = 2 * MAX_TEXT_CAPTURE + 1;

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: created only after this thread opened the clipboard.
        unsafe {
            CloseClipboard();
        }
    }
}

struct GlobalLockGuard {
    handle: HGLOBAL,
}

impl Drop for GlobalLockGuard {
    fn drop(&mut self) {
        // SAFETY: created only after this thread locked `handle`.
        unsafe {
            GlobalUnlock(self.handle);
        }
    }
}

struct GlobalAllocGuard {
    handle: HGLOBAL,
    owned: bool,
}

impl GlobalAllocGuard {
    fn new(handle: HGLOBAL) -> Self {
        Self {
            handle,
            owned: true,
        }
    }

    fn disarm(&mut self) {
        self.owned = false;
    }
}

impl Drop for GlobalAllocGuard {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: owned is true only while the block has not been handed to
            // SetClipboardData; after a successful hand-off the system owns it.
            unsafe {
                GlobalFree(self.handle);
            }
        }
    }
}

fn open_clipboard() -> Result<ClipboardGuard> {
    for attempt in 0..OPEN_ATTEMPTS {
        // SAFETY: a null owner opens the clipboard for the current task; the
        // guard closes it on every path once the call succeeds.
        if unsafe { OpenClipboard(0) } != 0 {
            return Ok(ClipboardGuard);
        }
        if attempt + 1 < OPEN_ATTEMPTS {
            std::thread::sleep(OPEN_RETRY_DELAY);
        }
    }
    Err(anyhow!(
        "打开剪贴板失败：剪贴板可能被其他程序占用（重试 {OPEN_ATTEMPTS} 次，间隔 {OPEN_RETRY_DELAY:?}）"
    ))
}

fn decode_clipboard_text(units: &[u16]) -> Option<String> {
    let text = normalize_crlf_to_lf(&decode_utf16_nul(units));
    if text.is_empty() || text.len() > MAX_TEXT_CAPTURE {
        None
    } else {
        Some(text)
    }
}

pub fn read_text() -> Result<Option<String>> {
    let _clipboard = open_clipboard()?;

    // SAFETY: the clipboard is open on this thread until `_clipboard` drops.
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } == 0 {
        return Ok(None);
    }

    // SAFETY: the clipboard is open and CF_UNICODETEXT is available.
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
    if handle == 0 {
        return Err(anyhow!("读取剪贴板文本失败：GetClipboardData 返回空句柄"));
    }
    let global = handle as HGLOBAL;

    // SAFETY: `global` is a global memory handle held by the open clipboard;
    // the lock is released by `_unlock` before the clipboard is closed.
    let ptr = unsafe { GlobalLock(global) };
    if ptr.is_null() {
        return Err(anyhow!("锁定剪贴板文本内存失败"));
    }
    let _unlock = GlobalLockGuard { handle: global };

    // SAFETY: `global` is locked on this thread.
    let allocated_bytes = unsafe { GlobalSize(global) };
    let byte_limit = MAX_UTF16_UNITS * std::mem::size_of::<u16>();
    let byte_len = allocated_bytes.min(byte_limit);
    if byte_len < std::mem::size_of::<u16>() {
        return Ok(None);
    }

    // SAFETY: GlobalLock returned a pointer valid for `allocated_bytes` bytes
    // until `_unlock` drops, and `byte_len` does not exceed that. `GlobalSize`
    // may cover slack past the string terminator, so decoding stops at the
    // first NUL.
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, byte_len) };
    let units: Vec<u16> = bytes
        .chunks_exact(std::mem::size_of::<u16>())
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();

    Ok(decode_clipboard_text(&units))
}

pub fn write_text(text: &str) -> Result<()> {
    if text.len() > MAX_TEXT_CAPTURE {
        bail!(
            "剪贴板文本超过上限（{} 字节，最大 {} 字节）",
            text.len(),
            MAX_TEXT_CAPTURE
        );
    }

    let normalized = normalize_lf_to_crlf(text);
    let wide = encode_utf16_nul(&normalized);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    let _clipboard = open_clipboard()?;

    // SAFETY: the clipboard is open on this thread and must be emptied before
    // its contents are replaced.
    if unsafe { EmptyClipboard() } == 0 {
        return Err(anyhow!("清空 Windows 剪贴板失败"));
    }

    // SAFETY: GMEM_MOVEABLE is required for handles passed to SetClipboardData.
    let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) };
    if handle.is_null() {
        bail!("为剪贴板文本分配内存失败（{byte_len} 字节）");
    }
    let mut allocation = GlobalAllocGuard::new(handle);

    // SAFETY: `handle` is a live movable global block owned by `allocation`.
    let ptr = unsafe { GlobalLock(handle) };
    if ptr.is_null() {
        return Err(anyhow!("锁定剪贴板文本内存失败"));
    }
    // SAFETY: GlobalLock returned a writable buffer of `byte_len` bytes for
    // this movable block; the lock is released before the handle is handed on.
    unsafe {
        std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr as *mut u8, byte_len);
        GlobalUnlock(handle);
    }

    // SAFETY: the clipboard is open and empty. On success the system owns
    // `handle`; on failure `allocation` frees it.
    let stored = unsafe { SetClipboardData(CF_UNICODETEXT, handle as HANDLE) };
    if stored == 0 {
        bail!("写入剪贴板失败：SetClipboardData 返回空句柄");
    }
    allocation.disarm();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_stops_at_nul_and_normalizes_crlf() {
        let mut units = encode_utf16_nul("第一行\r\nsecond 😀\r\n");
        units.extend_from_slice(&[b'X' as u16, b'Y' as u16]);
        assert_eq!(
            decode_clipboard_text(&units).as_deref(),
            Some("第一行\nsecond 😀\n")
        );
    }

    #[test]
    fn decode_treats_empty_and_oversized_as_no_text() {
        assert_eq!(decode_clipboard_text(&[]), None);
        assert_eq!(decode_clipboard_text(&[0]), None);
        assert_eq!(
            decode_clipboard_text(&[b'\r' as u16, b'\n' as u16, 0]),
            Some("\n".to_string())
        );

        let at_limit = vec![b'a' as u16; MAX_TEXT_CAPTURE];
        assert_eq!(
            decode_clipboard_text(&at_limit).map(|text| text.len()),
            Some(MAX_TEXT_CAPTURE)
        );

        let mut over_limit = at_limit;
        over_limit.push(b'a' as u16);
        assert_eq!(decode_clipboard_text(&over_limit), None);
    }

    #[test]
    fn utf16_unit_cap_keeps_crlf_text_that_normalizes_to_exact_limit() {
        // A CRLF pair is two units and normalizes to one LF byte, so
        // 2 * MAX_TEXT_CAPTURE units can still produce exactly the 2 MiB limit.
        let units: Vec<u16> = [b'\r' as u16, b'\n' as u16]
            .into_iter()
            .cycle()
            .take(2 * MAX_TEXT_CAPTURE)
            .collect();
        assert_eq!(units.len(), MAX_UTF16_UNITS - 1);

        let text = decode_clipboard_text(&units).expect("exactly at the limit");
        assert_eq!(text.len(), MAX_TEXT_CAPTURE);
        assert!(text.bytes().all(|byte| byte == b'\n'));
    }
}
