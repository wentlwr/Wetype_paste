//! Clipboard backends distinguish an empty/unsupported selection (None) from
//! transient read errors. Device-group images take priority over alternate text.
use anyhow::Result;
use std::sync::Arc;
pub(crate) use wx_ime_sdk::MAX_IMAGE_BYTES;

#[cfg(target_os = "linux")]
use anyhow::bail;
#[cfg(any(windows, target_os = "macos"))]
use anyhow::Context;

#[cfg(target_os = "linux")]
mod command;
pub(crate) mod image;
#[cfg(any(windows, target_os = "macos", test))]
mod native_cache;
#[cfg(all(test, not(windows)))]
mod windows {
    mod bitmap;
}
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

/// The previous contents were cleared before the first format failed to write.
/// The sequence is captured while the writer still holds the clipboard.
#[derive(Debug)]
pub(crate) struct ClearedOnWrite(pub u32);

impl std::fmt::Display for ClearedOnWrite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("写入剪贴板失败，剪贴板已清空")
    }
}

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
            Self::MacOs => "macos (NSPasteboard)",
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

/// Share encoded bytes between the baseline and the latest pending send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Content {
    Text(Arc<str>),
    Image(Arc<[u8]>),
}

#[cfg(test)]
impl From<&str> for Content {
    fn from(value: &str) -> Self {
        Self::Text(value.into())
    }
}

impl From<String> for Content {
    fn from(value: String) -> Self {
        Self::Text(value.into())
    }
}

impl Content {
    pub(crate) fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Image(_) => None,
        }
    }
}

/// Zero denotes an unavailable sequence number.
pub(crate) async fn read(backend: Backend, images: bool) -> Result<(Option<Content>, u32)> {
    #[cfg(target_os = "linux")]
    {
        Ok((linux::read(backend, images).await?, 0))
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = backend;
        #[cfg(windows)]
        let capture = move || windows::read(images);
        #[cfg(target_os = "macos")]
        let capture = move || macos::read(images).map(|value| (value, 0));
        tokio::task::spawn_blocking(capture)
            .await
            .context("剪贴板读取任务异常退出")?
    }
}

pub(crate) async fn write(backend: Backend, content: &Content, sequence: u32) -> Result<()> {
    #[cfg(not(windows))]
    let _ = sequence;
    #[cfg(target_os = "linux")]
    {
        match content {
            Content::Text(text) => linux::write_text(backend, text).await,
            Content::Image(png) => linux::write_image(backend, png).await,
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = backend;
        let content = content.clone();
        #[cfg(windows)]
        let store = move || match content {
            Content::Text(text) => windows::write_text(&text, sequence),
            Content::Image(png) => windows::write_image(&png, sequence),
        };
        #[cfg(target_os = "macos")]
        let store = move || match content {
            Content::Text(text) => macos::write_text(&text),
            Content::Image(png) => macos::write_image(&png),
        };
        tokio::task::spawn_blocking(store)
            .await
            .context("剪贴板写入任务异常退出")?
    }
}

pub async fn read_text(backend: Backend) -> Result<Option<String>> {
    let (value, _) = read(backend, false).await?;
    Ok(value.and_then(|c| c.text().map(str::to_owned)))
}

pub async fn write_text(backend: Backend, text: &str) -> Result<()> {
    write(backend, &Content::Text(Arc::from(text)), 0).await
}
