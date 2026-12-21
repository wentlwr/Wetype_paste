//! Linux clipboard backends: Wayland (`wl-clipboard`) and X11 (`xclip`).

use super::{Backend, MAX_TEXT_CAPTURE};
use anyhow::{bail, Context, Result};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const READ_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_STDERR_CAPTURE: usize = 8 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempFile {
    path: PathBuf,
    file: File,
}

impl TempFile {
    fn create(prefix: &str) -> Result<Self> {
        let dir = std::env::temp_dir();
        for _ in 0..16 {
            let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("wetype-paste-{prefix}-{}-{seq}.log", std::process::id()));
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => return Ok(Self { path, file }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(error).with_context(|| format!("创建临时文件 {} 失败", path.display()));
                }
            }
        }
        bail!("无法在 {} 下创建临时文件", dir.display());
    }

    fn read_bounded(&self, limit: usize) -> Result<(Vec<u8>, bool)> {
        let mut file = self.file.try_clone()?;
        file.seek(SeekFrom::Start(0))?;
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 8192];
        let mut truncated = false;
        loop {
            let read = file.read(&mut chunk)?;
            if read == 0 {
                break;
            }
            let remaining = limit.saturating_sub(buffer.len());
            if read > remaining {
                buffer.extend_from_slice(&chunk[..remaining]);
                truncated = true;
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
        }
        Ok((buffer, truncated))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

struct Capture {
    success: bool,
    stdout: Vec<u8>,
    stdout_truncated: bool,
    stderr: Vec<u8>,
}

async fn run_capture(
    program: &str,
    args: &[&str],
    timeout: Duration,
    stdout_limit: usize,
) -> Result<Capture> {
    let stdout_file = TempFile::create("stdout")?;
    let stderr_file = TempFile::create("stderr")?;

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file.file.try_clone()?))
        .stderr(Stdio::from(stderr_file.file.try_clone()?))
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("启动 {program} 失败"))?;

    let status = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(result) => result.with_context(|| format!("等待 {program} 退出失败"))?,
        Err(_) => {
            let _ = child.kill().await;
            bail!("{program} 执行超时（{} 秒）", timeout.as_secs());
        }
    };

    let (stdout, stdout_truncated) = stdout_file.read_bounded(stdout_limit)?;
    let (stderr, _) = stderr_file.read_bounded(MAX_STDERR_CAPTURE)?;

    Ok(Capture {
        success: status.success(),
        stdout,
        stdout_truncated,
        stderr,
    })
}

pub(super) async fn read_wayland_text() -> Result<Option<String>> {
    let types = run_capture("wl-paste", &["--list-types"], READ_TIMEOUT, MAX_STDERR_CAPTURE).await?;
    if !types.success {
        return Err(wl_paste_error(&types.stderr));
    }
    let types = String::from_utf8_lossy(&types.stdout);
    let Some(mime) = pick_wayland_text_mime(&types) else {
        return Ok(None);
    };

    let capture = run_capture(
        "wl-paste",
        &["--no-newline", "--type", &mime],
        READ_TIMEOUT,
        MAX_TEXT_CAPTURE + 1,
    )
    .await?;
    if !capture.success {
        if is_empty_selection(&capture.stderr) || is_type_unavailable(&capture.stderr) {
            return Ok(None);
        }
        return Err(wl_paste_error(&capture.stderr));
    }
    if capture.stdout_truncated {
        return Ok(None);
    }
    Ok(Some(String::from_utf8(capture.stdout).context("Wayland 剪贴板文本不是有效的 UTF-8")?))
}

pub(super) async fn read_x11_text() -> Result<Option<String>> {
    let capture = run_capture(
        "xclip",
        &["-selection", "clipboard", "-o", "-t", "UTF8_STRING"],
        READ_TIMEOUT,
        MAX_TEXT_CAPTURE + 1,
    )
    .await?;
    if !capture.success {
        let stderr = String::from_utf8_lossy(&capture.stderr);
        let lower = stderr.to_lowercase();
        if lower.contains("display") || lower.contains("can't open") || lower.contains("cannot open") {
            bail!("读取 X11 剪贴板失败：{}", stderr.trim());
        }
        return Ok(None);
    }
    if capture.stdout_truncated || capture.stdout.is_empty() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8(capture.stdout).context("X11 剪贴板文本不是有效的 UTF-8")?))
}

fn pick_wayland_text_mime(types: &str) -> Option<String> {
    let offered: Vec<&str> = types
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect();
    for preferred in [
        "text/plain;charset=utf-8",
        "text/plain",
        "UTF8_STRING",
        "TEXT",
    ] {
        if offered.iter().any(|mime| mime.eq_ignore_ascii_case(preferred)) {
            return Some(preferred.to_string());
        }
    }
    offered
        .iter()
        .find(|mime| mime.to_ascii_lowercase().starts_with("text/"))
        .map(|mime| mime.to_string())
}

fn is_empty_selection(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr).contains("Nothing is copied")
}

fn is_type_unavailable(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr).contains("is not available as requested type")
}

fn wl_paste_error(stderr: &[u8]) -> anyhow::Error {
    let text = String::from_utf8_lossy(stderr);
    let detail = text.trim();
    if detail.is_empty() {
        anyhow::anyhow!("读取 Wayland 剪贴板失败：wl-paste 提前退出")
    } else {
        anyhow::anyhow!("读取 Wayland 剪贴板失败：{detail}")
    }
}

pub(super) async fn write_text(backend: Backend, text: &str) -> Result<()> {
    let (program, args): (&str, &[&str]) = match backend {
        Backend::Wayland => ("wl-copy", &["--type", "text/plain"]),
        Backend::X11 => ("xclip", &["-selection", "clipboard", "-i", "-t", "UTF8_STRING"]),
    };

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("启动 {program} 失败"))?;

    let mut stdin = child
        .stdin
        .take()
        .with_context(|| format!("无法写入 {program} 的标准输入"))?;

    let write_result = tokio::time::timeout(WRITE_TIMEOUT, async {
        stdin.write_all(text.as_bytes()).await?;
        stdin.shutdown().await?;
        anyhow::Ok(())
    })
    .await;

    match write_result {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            let _ = child.kill().await;
            return Err(error).with_context(|| format!("向 {program} 写入剪贴板文本失败"));
        }
        Err(_) => {
            let _ = child.kill().await;
            bail!("{program} 写入剪贴板超时（{} 秒）", WRITE_TIMEOUT.as_secs());
        }
    }
    drop(stdin);

    let status = match tokio::time::timeout(WRITE_TIMEOUT, child.wait()).await {
        Ok(result) => result.with_context(|| format!("等待 {program} 退出失败"))?,
        Err(_) => {
            let _ = child.kill().await;
            bail!("{program} 写入剪贴板超时（{} 秒）", WRITE_TIMEOUT.as_secs());
        }
    };
    if !status.success() {
        bail!("{program} 写入剪贴板失败（退出状态 {status}）");
    }
    Ok(())
}
