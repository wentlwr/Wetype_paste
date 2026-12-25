//! Piped clipboard commands. Never put clipboard bytes on disk.

use anyhow::{bail, Context, Result};
use std::future::Future;
use std::io;
use std::process::{ExitStatus, Output, Stdio};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStderr, ChildStdout, Command};

const READ_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_STDERR_CAPTURE: usize = 8 * 1024;

async fn read_stdout(stdout: ChildStdout, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    // Probe exactly one extra byte, so data at the limit is still accepted.
    stdout
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() > limit {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

async fn read_stderr(stderr: Option<ChildStderr>) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if let Some(mut stderr) = stderr {
        (&mut stderr)
            .take(MAX_STDERR_CAPTURE as u64)
            .read_to_end(&mut bytes)
            .await?;
        // Keep draining, even after the excerpt fills, or the child may block
        // writing diagnostics before it has finished its other I/O.
        tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await?;
    }
    Ok(bytes)
}

async fn wait_with_pipes<T>(
    child: &mut Child,
    pipes: impl Future<Output = io::Result<T>>,
    timeout: Duration,
) -> io::Result<(ExitStatus, T)> {
    // One deadline covers all pipes and process exit, including an inherited
    // pipe left open by another process. No detached reader tasks survive it.
    let result =
        tokio::time::timeout(timeout, async { tokio::try_join!(child.wait(), pipes) }).await;
    if !matches!(result, Ok(Ok(_))) {
        // A concurrent exit can race the signal. Always reap, even in that case.
        let _ = child.start_kill();
        child.wait().await?;
    }
    result
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, format!("执行超时（{timeout:?}）")))?
}

/// None means that the output exceeded the byte limit. Never use a prefix as
/// clipboard data, even if the child managed to exit before it was stopped.
pub(super) async fn run_capture(
    mut command: Command,
    args: &[&str],
    limit: usize,
) -> Result<Option<Output>> {
    let program = command
        .as_std()
        .get_program()
        .to_string_lossy()
        .into_owned();
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("启动 {program} 失败"))?;
    let stdout = child.stdout.take().context("缺少标准输出管道")?;
    let stderr = child.stderr.take();
    let pipes = async { tokio::try_join!(read_stdout(stdout, limit), read_stderr(stderr)) };
    match wait_with_pipes(&mut child, pipes, READ_TIMEOUT).await {
        Ok((status, (stdout, stderr))) => Ok(Some(Output {
            status,
            stdout,
            stderr,
        })),
        Err(err) if err.kind() == io::ErrorKind::FileTooLarge => Ok(None),
        Err(err) => Err(err).with_context(|| format!("运行 {program} 失败")),
    }
}

pub(super) async fn write_input(
    program: &str,
    args: &[&str],
    bytes: &[u8],
    stderr: Stdio,
) -> Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(stderr)
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("启动 {program} 失败"))?;
    let mut stdin = child.stdin.take().context("缺少标准输入管道")?;
    let stderr = child.stderr.take();
    let write = async move {
        stdin.write_all(bytes).await?;
        stdin.shutdown().await
    };
    let pipes = async { tokio::try_join!(write, read_stderr(stderr)) };
    let (status, ((), stderr)) = wait_with_pipes(&mut child, pipes, WRITE_TIMEOUT)
        .await
        .with_context(|| format!("向 {program} 写入剪贴板失败"))?;
    if !status.success() {
        let detail = String::from_utf8_lossy(&stderr);
        bail!(
            "{program} 写入剪贴板失败（退出状态 {status}）{}",
            detail.trim()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::MAX_TEXT_CAPTURE;
    use super::*;

    #[tokio::test]
    async fn capture_enforces_exact_limit_and_drains_both_pipes() {
        for length in [
            MAX_TEXT_CAPTURE - 1,
            MAX_TEXT_CAPTURE,
            MAX_TEXT_CAPTURE + 1,
            3 * MAX_TEXT_CAPTURE,
        ] {
            let output = run_capture(
                Command::new("/bin/sh"),
                &[
                    "-c",
                    "head -c 262144 /dev/zero >&2; exec head -c \"$1\" /dev/zero",
                    "mock",
                    &length.to_string(),
                ],
                MAX_TEXT_CAPTURE,
            )
            .await
            .unwrap();
            if length > MAX_TEXT_CAPTURE {
                assert!(output.is_none());
            } else {
                let output = output.unwrap();
                assert!(output.status.success());
                assert_eq!(output.stdout.len(), length);
                assert_eq!(output.stderr.len(), MAX_STDERR_CAPTURE);
            }
        }
    }

    #[tokio::test]
    async fn oversized_stdout_and_timeout_both_reap_the_child() {
        for (script, expected) in [
            ("printf 12345; exec sleep 30", io::ErrorKind::FileTooLarge),
            ("exec sleep 30", io::ErrorKind::TimedOut),
        ] {
            let mut child = Command::new("/bin/sh")
                .args(["-c", script])
                .stdout(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let stdout = child.stdout.take().unwrap();
            let err = wait_with_pipes(
                &mut child,
                read_stdout(stdout, 4),
                Duration::from_millis(500),
            )
            .await
            .unwrap_err();
            assert_eq!(err.kind(), expected);
            assert!(child.id().is_none(), "child has not been reaped");
            assert!(!child.try_wait().unwrap().unwrap().success());
        }
    }

    #[tokio::test]
    async fn write_drains_stderr_even_while_stdin_is_full() {
        write_input(
            "/bin/sh",
            &[
                "-c",
                "head -c 262144 /dev/zero >&2; test $(wc -c) -eq 262144",
            ],
            &vec![0xff; 262144],
            Stdio::piped(),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn write_preserves_binary_data_and_trailing_newlines() {
        write_input(
            "/bin/sh",
            &[
                "-c",
                r#"test "$(od -An -tu1 | xargs)" = '137 80 78 71 0 255 10'"#,
            ],
            b"\x89PNG\x00\xff\n",
            Stdio::piped(),
        )
        .await
        .unwrap();
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn stdout_and_stderr_are_anonymous_pipes() {
        let output = run_capture(
            Command::new("/bin/sh"),
            &[
                "-c",
                "test -p /proc/self/fd/1 && test -p /proc/self/fd/2 && printf hello",
            ],
            MAX_TEXT_CAPTURE,
        )
        .await
        .unwrap()
        .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"hello");
    }
}
