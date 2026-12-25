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

#[cfg(target_os = "macos")]
use macos as native;
#[cfg(windows)]
use windows as native;

pub(crate) async fn read(backend: Backend, images: bool) -> Result<Option<Content>> {
    #[cfg(target_os = "linux")]
    {
        linux::read(backend, images).await
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let _ = backend;
        tokio::task::spawn_blocking(move || native::read(images))
            .await
            .context("剪贴板读取任务异常退出")?
    }
}

pub(crate) async fn write(backend: Backend, content: &Content) -> Result<()> {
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
        tokio::task::spawn_blocking(move || match content {
            Content::Text(text) => native::write_text(&text),
            Content::Image(png) => native::write_image(&png),
        })
        .await
        .context("剪贴板写入任务异常退出")?
    }
}

pub async fn read_text(backend: Backend) -> Result<Option<String>> {
    Ok(read(backend, false)
        .await?
        .and_then(|c| c.text().map(str::to_owned)))
}

pub async fn write_text(backend: Backend, text: &str) -> Result<()> {
    write(backend, &Content::Text(Arc::from(text))).await
}
