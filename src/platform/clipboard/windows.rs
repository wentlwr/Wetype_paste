//! Native Win32 clipboard. Prefer PNG, fall back to a packed bitmap, and
//! normalize CRLF in UTF-16 text. All clipboard handles stay on one thread.
mod bitmap;

use super::text::{decode_utf16_nul, encode_utf16_nul, normalize_crlf_to_lf, normalize_lf_to_crlf};
use super::{image, native_cache, Content, MAX_IMAGE_BYTES, MAX_TEXT_CAPTURE};
use anyhow::{anyhow, bail, Result};
use std::time::Duration;
use windows_sys::core::w;
use windows_sys::Win32::Foundation::{
    GetLastError, GlobalFree, SetLastError, ERROR_SUCCESS, HANDLE, HGLOBAL, HWND,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE};

// Standard Win32 format IDs, exported by windows-sys only with Ole enabled.
const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_DIBV5: u32 = 17;
const OPEN_ATTEMPTS: u32 = 11;
const OPEN_RETRY_DELAY: Duration = Duration::from_millis(20);

/// Decoding stops once it holds more UTF-16 units than can normalize into
/// `MAX_TEXT_CAPTURE` bytes. Each unit yields at least half a byte after
/// `normalize_crlf_to_lf` (a CRLF pair is the only shrinking case, two units
/// to one byte), so `2 * MAX_TEXT_CAPTURE + 1` units is the first length that
/// cannot fit.
const MAX_UTF16_UNITS: usize = 2 * MAX_TEXT_CAPTURE + 1;

// OpenClipboard(NULL) is valid for reads. EmptyClipboard would leave a NULL
// owner and prevent SetClipboardData, so each writer owns a message-only
// window on the same blocking thread until after CloseClipboard.
struct OwnerWindow(HWND);

impl OwnerWindow {
    fn create() -> Result<Self> {
        // SAFETY: a null module name refers to this process's executable.
        let module = unsafe { GetModuleHandleW(std::ptr::null()) };
        if module == 0 {
            bail!(
                "获取剪贴板窗口模块失败：{}",
                std::io::Error::last_os_error()
            );
        }
        // SAFETY: STATIC is a built-in system class. No window procedure,
        // callback data, or application-provided class needs to outlive this call.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                0,
                module,
                std::ptr::null(),
            )
        };
        if hwnd == 0 {
            bail!("创建剪贴板窗口失败：{}", std::io::Error::last_os_error());
        }
        Ok(Self(hwnd))
    }
}

impl Drop for OwnerWindow {
    fn drop(&mut self) {
        // SAFETY: this thread created the window and is its sole owner.
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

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

fn open_clipboard(owner: HWND) -> Result<ClipboardGuard> {
    for attempt in 0..OPEN_ATTEMPTS {
        // SAFETY: owner is either null for reads or a live window belonging
        // to the calling thread. The guard closes the clipboard on every path.
        if unsafe { OpenClipboard(owner) } != 0 {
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

fn png_format() -> Result<u32> {
    // SAFETY: the format name is a static NUL-terminated UTF-16 string.
    let format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    if format == 0 {
        bail!("注册 Windows PNG 剪贴板格式失败");
    }
    Ok(format)
}

fn sequence_number() -> u32 {
    // SAFETY: no pointers are involved. Zero means the number is unavailable.
    unsafe { GetClipboardSequenceNumber() }
}

// Image conversion and retry backoff run without holding the clipboard.
// Leave any intervening local copy intact for the next sync tick.
fn check_sequence(sequence: u32) -> Result<()> {
    if sequence != 0 && sequence_number() != sequence {
        bail!("Windows 剪贴板内容已改变");
    }
    Ok(())
}

fn inspect<T>(
    _guard: &ClipboardGuard,
    format: u32,
    limit: usize,
    read: impl FnOnce(&[u8]) -> T,
) -> Result<T> {
    // SAFETY: the caller holds the clipboard open and requests a global
    // memory format. No pointer or slice can outlive this function.
    let handle = unsafe { GetClipboardData(format) } as HGLOBAL;
    if handle.is_null() {
        bail!("读取剪贴板失败：GetClipboardData 返回空句柄");
    }
    // SAFETY: the clipboard owns the block until the guard is released.
    let ptr = unsafe { GlobalLock(handle) };
    if ptr.is_null() {
        bail!("锁定剪贴板内存失败");
    }
    let _unlock = GlobalLockGuard { handle };
    // SAFETY: the view never exceeds the size of the locked allocation.
    let len = unsafe { GlobalSize(handle) }.min(limit);
    let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) };
    Ok(read(bytes))
}

pub fn read(images: bool) -> Result<(Option<Content>, u32)> {
    let png = png_format()?;
    let clipboard = open_clipboard(0)?;
    let sequence = sequence_number();
    let value = read_open(clipboard, images, png, sequence)?;
    Ok((value, sequence))
}

fn read_open(
    clipboard: ClipboardGuard,
    images: bool,
    png: u32,
    sequence: u32,
) -> Result<Option<Content>> {
    // SAFETY: we hold the clipboard on this thread.
    let available = |format| unsafe { IsClipboardFormatAvailable(format) != 0 };
    if let Some(format) = [png, CF_DIBV5, CF_DIB].into_iter().find(|&f| available(f)) {
        if !images {
            return Ok(None);
        }
        return native_cache::image(sequence.into(), || {
            if format == png {
                return inspect(&clipboard, png, MAX_IMAGE_BYTES, |bytes| {
                    image::png_payload(bytes).map(<[u8]>::to_vec)
                });
            }
            let dib = inspect(&clipboard, format, bitmap::MAX_DIB + 1, |bytes| {
                (bytes.len() <= bitmap::MAX_DIB).then(|| bytes.to_vec())
            })?;
            // Do not block the entire desktop while converting a screenshot.
            drop(clipboard);
            let png = dib.and_then(|bytes| bitmap::to_png(bytes).ok());
            check_sequence(sequence)?;
            Ok(png)
        });
    }
    if !available(CF_UNICODETEXT) {
        return Ok(None);
    }
    inspect(&clipboard, CF_UNICODETEXT, MAX_UTF16_UNITS * 2, |bytes| {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        decode_clipboard_text(&units).map(Content::from)
    })
}

fn prepare_text(text: &str) -> Result<GlobalAllocGuard> {
    if text.len() > MAX_TEXT_CAPTURE {
        bail!(
            "剪贴板文本超过上限（{} 字节，最大 {} 字节）",
            text.len(),
            MAX_TEXT_CAPTURE
        );
    }
    // CF_UNICODETEXT ends at the first NUL. A truncated readback would look
    // like a new local copy to the sync loop, losing the original source.
    if text.contains('\0') {
        bail!("Windows 剪贴板文本不能包含 NUL 字符");
    }

    let normalized = normalize_lf_to_crlf(text);
    let wide = encode_utf16_nul(&normalized);
    // SAFETY: the initialized UTF-16 buffer lives until prepare_bytes returns.
    let bytes = unsafe { std::slice::from_raw_parts(wide.as_ptr().cast(), wide.len() * 2) };
    prepare_bytes(bytes)
}

fn prepare_bytes(bytes: &[u8]) -> Result<GlobalAllocGuard> {
    let byte_len = bytes.len();

    // SAFETY: SetClipboardData requires movable memory. Clear any allocation
    // padding as well, since readers can access the entire GlobalSize block.
    let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, byte_len) };
    if handle.is_null() {
        bail!("为剪贴板分配内存失败（{byte_len} 字节）");
    }
    let allocation = GlobalAllocGuard::new(handle);

    // SAFETY: `handle` is a live movable global block owned by `allocation`.
    let ptr = unsafe { GlobalLock(handle) };
    if ptr.is_null() {
        return Err(anyhow!("锁定剪贴板内存失败"));
    }
    // SAFETY: GlobalLock returned a writable buffer of `byte_len` bytes for
    // this movable block; the lock is released before the handle is handed on.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast(), byte_len);
        // A zero result with ERROR_SUCCESS means the last lock was released.
        SetLastError(ERROR_SUCCESS);
        if GlobalUnlock(handle) != 0 || GetLastError() != ERROR_SUCCESS {
            bail!("解锁剪贴板内存失败");
        }
    }
    Ok(allocation)
}

pub fn write_text(text: &str, sequence: u32) -> Result<()> {
    write([(CF_UNICODETEXT, prepare_text(text)?)], sequence)
}

pub fn write_image(bytes: &[u8], sequence: u32) -> Result<()> {
    let sequence = if sequence == 0 {
        sequence_number()
    } else {
        sequence
    };
    let dib = bitmap::encode(image::decode(bytes)?)?;
    write(
        [
            (png_format()?, prepare_bytes(bytes)?),
            (CF_DIB, prepare_bytes(&dib)?),
        ],
        sequence,
    )
}

// All buffers must be ready before we clear the previous clipboard contents.
fn write<const N: usize>(formats: [(u32, GlobalAllocGuard); N], sequence: u32) -> Result<()> {
    let owner = OwnerWindow::create()?;
    let _clipboard = open_clipboard(owner.0)?;
    check_sequence(sequence)?;
    // SAFETY: this thread holds the clipboard with a non-null owner window.
    if unsafe { EmptyClipboard() } == 0 {
        bail!(
            "清空 Windows 剪贴板失败：{}",
            std::io::Error::last_os_error()
        );
    }

    for (index, (format, mut allocation)) in formats.into_iter().enumerate() {
        // SAFETY: the clipboard is open. On success the system takes ownership
        // of this block. On failure the guard still frees it.
        let stored = unsafe { SetClipboardData(format, allocation.handle as HANDLE) };
        if stored == 0 {
            // PNG is already committed if only the compatibility DIB failed.
            // Reporting a failed write would echo our own PNG to the group.
            if index != 0 {
                break;
            }
            let error = std::io::Error::last_os_error();
            return Err(anyhow::Error::new(error).context(super::ClearedOnWrite(sequence_number())));
        }
        allocation.disarm();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepares_complete_unlocked_memory_without_opening_the_clipboard() {
        use windows_sys::Win32::System::Memory::GlobalFlags;
        const GMEM_LOCKCOUNT: u32 = 0xff; // Low byte of GlobalFlags.
        assert!(prepare_text(&"x".repeat(MAX_TEXT_CAPTURE + 1)).is_err());
        assert!(prepare_text("private\0suffix").is_err());
        let block = prepare_text("第一行\nsecond 😀").unwrap();
        let expected = encode_utf16_nul("第一行\r\nsecond 😀");
        // SAFETY: the guard still owns the complete allocated block.
        unsafe {
            assert_eq!(GlobalFlags(block.handle) & GMEM_LOCKCOUNT, 0);
            assert!(GlobalSize(block.handle) >= expected.len() * 2);
            let data = GlobalLock(block.handle).cast::<u16>();
            assert!(!data.is_null());
            let _unlock = GlobalLockGuard {
                handle: block.handle,
            };
            assert_eq!(std::slice::from_raw_parts(data, expected.len()), expected);
        }
    }

    #[test]
    fn owner_window_has_a_live_handle_and_is_destroyed_on_drop() {
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;
        let owner = OwnerWindow::create().unwrap();
        let hwnd = owner.0;
        // SAFETY: IsWindow accepts any handle, including a destroyed one.
        assert_ne!(unsafe { IsWindow(hwnd) }, 0);
        drop(owner);
        assert_eq!(unsafe { IsWindow(hwnd) }, 0);
    }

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
