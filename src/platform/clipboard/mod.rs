//! Clipboard backend abstraction.
//!
//! `read_text` returns `Ok(None)` when the clipboard intentionally carries no
//! synchronizable text (empty, image-only, or larger than 2 MiB). Transient
//! failures are `Err`, so sync callers keep pending remote content instead of
//! treating a failed read as an empty clipboard.
//!
//! Backends normalize line endings: Windows reads CRLF as LF and writes LF as
//! CRLF. Linux and macOS pass text through unchanged.

use anyhow::Result;

#[cfg(target_os = "linux")]
use anyhow::bail;
#[cfg(target_os = "windows")]
use anyhow::Context;

mod text;
pub use text::{normalize_crlf_to_lf, normalize_lf_to_crlf};

#[cfg(any(target_os = "windows", test))]
pub use text::{decode_utf16_nul, encode_utf16_nul};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// Upper bound for a clipboard text capture, in bytes.
pub const MAX_TEXT_CAPTURE: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    #[cfg(target_os = "linux")]
    Wayland,
    #[cfg(target_os = "linux")]
    X11,
    #[cfg(windows)]
    Windows,
    #[cfg(target_os = "macos")]
    MacOs,
}

impl Backend {
    pub fn detect() -> Result<Self> {
        #[cfg(target_os = "linux")]
        {
            let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
            if wayland && which("wl-paste") && which("wl-copy") {
                return Ok(Self::Wayland);
            }
            let x11 = std::env::var_os("DISPLAY").is_some();
            if x11 && which("xclip") {
                return Ok(Self::X11);
            }
            if wayland {
                bail!("需要 wl-clipboard（Wayland 需同时提供 wl-paste 与 wl-copy），请安装 wl-clipboard");
            }
            if x11 {
                bail!("需要 xclip（X11），请安装 xclip");
            }
            bail!("未检测到可用的剪贴板环境（既没有 WAYLAND_DISPLAY 也没有 DISPLAY）");
        }
        #[cfg(windows)]
        {
            Ok(Self::Windows)
        }
        #[cfg(target_os = "macos")]
        {
            Ok(Self::MacOs)
        }
    }

    pub fn describe(&self) -> &'static str {
        match self {
            #[cfg(target_os = "linux")]
            Self::Wayland => "wayland (wl-clipboard)",
            #[cfg(target_os = "linux")]
            Self::X11 => "x11 (xclip)",
            #[cfg(windows)]
            Self::Windows => "windows (Win32 clipboard)",
            #[cfg(target_os = "macos")]
            Self::MacOs => "macos (pbcopy/pbpaste)",
        }
    }
}

#[cfg(target_os = "linux")]
fn which(binary: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| dir.join(binary).is_file())
}

pub async fn read_text(backend: Backend) -> Result<Option<String>> {
    #[cfg(target_os = "linux")]
    {
        match backend {
            Backend::Wayland => linux::read_wayland_text().await,
            Backend::X11 => linux::read_x11_text().await,
        }
    }
    #[cfg(windows)]
    {
        let _ = backend;
        tokio::task::spawn_blocking(windows::read_text)
            .await
            .context("剪贴板读取任务异常退出")?
    }
    #[cfg(target_os = "macos")]
    {
        let _ = backend;
        macos::read_text().await
    }
}

pub async fn write_text(backend: Backend, text: &str) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        linux::write_text(backend, text).await
    }
    #[cfg(windows)]
    {
        let _ = backend;
        let text = text.to_string();
        tokio::task::spawn_blocking(move || windows::write_text(&text))
            .await
            .context("剪贴板写入任务异常退出")?
    }
    #[cfg(target_os = "macos")]
    {
        let _ = backend;
        macos::write_text(text).await
    }
}
