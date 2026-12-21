//! macOS clipboard backend built on `/usr/bin/pbpaste` and `/usr/bin/pbcopy`.
//!
//! Text is passed through unchanged (no line-ending normalization). Before
//! pasting, `osascript -e 'clipboard info'` checks that the clipboard offers a
//! text representation; empty or image-only clipboards read as `Ok(None)`.

use super::MAX_TEXT_CAPTURE;
use anyhow::{bail, Context, Result};
use std::process::{Output, Stdio};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const PBPASTE: &str = "/usr/bin/pbpaste";
const PBCOPY: &str = "/usr/bin/pbcopy";
const OSASCRIPT: &str = "/usr/bin/osascript";
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_STDERR_CAPTURE: usize = 8 * 1024;

fn stderr_excerpt(stderr: &[u8]) -> String {
    let end = stderr.len().min(MAX_STDERR_CAPTURE);
    String::from_utf8_lossy(&stderr[..end]).trim().to_string()
}

fn command_error(action: &str, program: &str, output: &Output) -> anyhow::Error {
    let detail = stderr_excerpt(&output.stderr);
    if detail.is_empty() {
        anyhow::anyhow!("{action}（{program} 退出状态 {}）", output.status)
    } else {
        anyhow::anyhow!("{action}（{program}）：{detail}")
    }
}

/// Whether `osascript -e 'clipboard info'` lists a text format.
///
/// Typical entries look like `string, 12`, `«class utf8», 12`, `UTF8 text, 12`,
/// `Unicode text, 12`, or `«class ut16», 24`. Image and file clipboards list
/// only types such as `«class PNGf»` or `TIFF`.
fn clipboard_info_has_text(info: &str) -> bool {
    let lower = info.to_ascii_lowercase();
    ["string", "utf8", "utf-8", "ut16", "utxt", "unicode text"]
        .iter()
        .any(|marker| lower.contains(marker))
}

async fn run_capture(program: &str, args: &[&str], timeout: Duration) -> Result<Output> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = command.output();
    match tokio::time::timeout(timeout, output).await {
        Ok(result) => result.with_context(|| format!("运行 {program} 失败")),
        Err(_) => bail!("{program} 执行超时（{} 秒）", timeout.as_secs()),
    }
}

pub async fn read_text() -> Result<Option<String>> {
    let info = run_capture(OSASCRIPT, &["-e", "clipboard info"], READ_TIMEOUT).await?;
    if !info.status.success() {
        return Err(command_error("检查 macOS 剪贴板格式失败", OSASCRIPT, &info));
    }
    let info = String::from_utf8_lossy(&info.stdout);
    if !clipboard_info_has_text(&info) {
        return Ok(None);
    }

    let output = run_capture(PBPASTE, &["-Prefer", "txt"], READ_TIMEOUT).await?;
    if !output.status.success() {
        return Err(command_error("读取 macOS 剪贴板失败", PBPASTE, &output));
    }
    if output.stdout.is_empty() || output.stdout.len() > MAX_TEXT_CAPTURE {
        return Ok(None);
    }
    let text = String::from_utf8(output.stdout).context("macOS 剪贴板文本不是有效的 UTF-8")?;
    Ok(Some(text))
}

pub async fn write_text(text: &str) -> Result<()> {
    if text.len() > MAX_TEXT_CAPTURE {
        bail!(
            "剪贴板文本超过上限（{} 字节，最大 {} 字节）",
            text.len(),
            MAX_TEXT_CAPTURE
        );
    }

    let mut child = Command::new(PBCOPY)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("启动 /usr/bin/pbcopy 失败")?;

    let mut stdin = child
        .stdin
        .take()
        .context("无法写入 /usr/bin/pbcopy 的标准输入")?;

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
            return Err(error.context("向 /usr/bin/pbcopy 写入剪贴板文本失败"));
        }
        Err(_) => {
            let _ = child.kill().await;
            bail!(
                "/usr/bin/pbcopy 写入剪贴板超时（{} 秒）",
                WRITE_TIMEOUT.as_secs()
            );
        }
    }
    drop(stdin);

    let output = match tokio::time::timeout(WRITE_TIMEOUT, child.wait_with_output()).await {
        Ok(result) => result.context("等待 /usr/bin/pbcopy 退出失败")?,
        Err(_) => bail!(
            "/usr/bin/pbcopy 写入剪贴板超时（{} 秒）",
            WRITE_TIMEOUT.as_secs()
        ),
    };
    if !output.status.success() {
        return Err(command_error("写入 macOS 剪贴板失败", PBCOPY, &output));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_info_detects_text_formats() {
        for info in [
            "string, 5\n",
            "«class utf8», 6, string, 6\n",
            "UTF8 text, 12\n",
            "Unicode text, 4\n",
            "«class ut16», 8\n",
            "«class utxt», 8\n",
        ] {
            assert!(clipboard_info_has_text(info), "expected text for {info:?}");
        }
    }

    #[test]
    fn clipboard_info_ignores_non_text_and_empty_clipboard() {
        for info in [
            "",
            "\n",
            "«class PNGf», 4096\n",
            "TIFF, 1024, «class PDF », 2048\n",
            "«class furl», 40\n",
        ] {
            assert!(!clipboard_info_has_text(info), "expected no text for {info:?}");
        }
    }

    #[test]
    fn stderr_excerpt_is_trimmed_and_capped() {
        assert_eq!(stderr_excerpt(b"  pbcopy: failed\n"), "pbcopy: failed");
        let long = vec![b'x'; MAX_STDERR_CAPTURE + 16];
        assert_eq!(stderr_excerpt(&long).len(), MAX_STDERR_CAPTURE);
    }
}
