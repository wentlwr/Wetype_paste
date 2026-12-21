//! Daemon control channel shared by CLI and daemon.
//!
//! Transport: a Unix domain socket at `<state>/control.sock` (mode 0600) on
//! Linux and macOS, or a named pipe `\\.\pipe\wetype-paste-<hash>` on Windows.
//! The protocol is one UTF-8 text command per connection terminated by `\n`;
//! the daemon writes its reply and closes the connection.

use anyhow::{bail, Context, Result};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAX_REQUEST_BYTES: usize = 4096;

pub trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}

pub type BoxStream = Box<dyn AsyncStream>;

/// Read one request line (bounded by [`MAX_REQUEST_BYTES`]).
/// Returns an empty string on immediate EOF.
pub async fn read_line(stream: &mut BoxStream) -> Result<String> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        if let Some(position) = buffer.iter().position(|byte| *byte == b'\n') {
            buffer.truncate(position);
            break;
        }
        if buffer.len() > MAX_REQUEST_BYTES {
            bail!("控制命令过长");
        }
        let read = stream.read(&mut chunk).await.context("读取控制命令失败")?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    if buffer.len() > MAX_REQUEST_BYTES {
        bail!("控制命令过长");
    }
    if buffer.last() == Some(&b'\r') {
        buffer.pop();
    }
    String::from_utf8(buffer).context("控制命令不是有效的 UTF-8")
}

pub async fn write_all(stream: &mut BoxStream, data: &[u8]) -> Result<()> {
    stream.write_all(data).await.context("写入控制通道失败")?;
    stream.flush().await.context("刷新控制通道失败")?;
    Ok(())
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tokio::net::{UnixListener, UnixStream};

    pub struct ControlServer {
        listener: UnixListener,
    }

    impl ControlServer {
        pub fn bind(endpoint: &Path) -> Result<Self> {
            if let Some(parent) = endpoint.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("创建目录 {} 失败", parent.display()))?;
            }
            let _ = std::fs::remove_file(endpoint);
            let listener = UnixListener::bind(endpoint)
                .with_context(|| format!("绑定控制 socket {} 失败", endpoint.display()))?;
            std::fs::set_permissions(endpoint, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("设置 {} 权限失败", endpoint.display()))?;
            Ok(Self { listener })
        }

        pub async fn accept(&self) -> Result<BoxStream> {
            let (stream, _) = self.listener.accept().await.context("接受控制连接失败")?;
            let (reader, writer) = tokio::io::split(stream);
            let stream: BoxStream = Box::new(tokio::io::join(reader, writer));
            Ok(stream)
        }
    }

    pub async fn connect(endpoint: &Path, timeout: Duration) -> Result<BoxStream> {
        let deadline = Instant::now() + timeout;
        loop {
            match UnixStream::connect(endpoint).await {
                Ok(stream) => {
                    let (reader, writer) = tokio::io::split(stream);
                    return Ok(Box::new(tokio::io::join(reader, writer)));
                }
                Err(error) if Instant::now() < deadline => {
                    let _ = error;
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    continue;
                }
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("连接控制 socket {} 失败", endpoint.display()));
                }
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};

    fn pipe_name(endpoint: &Path) -> String {
        let normalized = std::path::absolute(endpoint)
            .unwrap_or_else(|_| endpoint.to_path_buf())
            .to_string_lossy()
            .to_lowercase();
        let mut hasher = DefaultHasher::new();
        normalized.hash(&mut hasher);
        format!(r"\\.\pipe\wetype-paste-{:016x}", hasher.finish())
    }

    pub struct ControlServer {
        name: String,
    }

    impl ControlServer {
        pub fn bind(endpoint: &Path) -> Result<Self> {
            if let Some(parent) = endpoint.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("创建目录 {} 失败", parent.display()))?;
            }
            Ok(Self {
                name: pipe_name(endpoint),
            })
        }

        pub async fn accept(&self) -> Result<BoxStream> {
            let server = ServerOptions::new()
                .first_pipe_instance(false)
                .create(&self.name)
                .with_context(|| format!("创建命名管道 {} 失败", self.name))?;
            server.connect().await.context("等待控制客户端连接失败")?;
            pipe_stream(server)
        }
    }

    fn pipe_stream(server: NamedPipeServer) -> Result<BoxStream> {
        let (reader, writer) = tokio::io::split(server);
        Ok(Box::new(tokio::io::join(reader, writer)))
    }

    pub async fn connect(endpoint: &Path, timeout: Duration) -> Result<BoxStream> {
        let name = pipe_name(endpoint);
        let deadline = Instant::now() + timeout;
        loop {
            match ClientOptions::new().open(&name) {
                Ok(client) => {
                    let (reader, writer) = tokio::io::split(client);
                    return Ok(Box::new(tokio::io::join(reader, writer)));
                }
                Err(error) if Instant::now() < deadline => {
                    let _ = error;
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    continue;
                }
                Err(error) => {
                    return Err(error).with_context(|| format!("连接命名管道 {name} 失败"));
                }
            }
        }
    }
}

pub use imp::{connect, ControlServer};

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn line_round_trip_over_control_channel() {
        let dir = std::env::temp_dir().join(format!("wetype-paste-ipc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let endpoint = dir.join("control.sock");
        let server = ControlServer::bind(&endpoint).expect("bind");
        let accept = tokio::spawn(async move {
            let mut stream = server.accept().await.expect("accept");
            let line = read_line(&mut stream).await.expect("read");
            write_all(&mut stream, format!("echo:{line}\n").as_bytes())
                .await
                .expect("write");
        });
        let mut client = connect(&endpoint, Duration::from_millis(500)).await.expect("connect");
        write_all(&mut client, b"status\r\n").await.expect("send");
        let mut reply = Vec::new();
        client.read_to_end(&mut reply).await.expect("read reply");
        assert_eq!(String::from_utf8(reply).unwrap(), "echo:status\n");
        accept.await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn read_line_rejects_oversized_request() {
        let (a, mut b) = tokio::io::duplex(8192);
        let payload = vec![b'x'; MAX_REQUEST_BYTES + 10];
        let writer = tokio::spawn(async move {
            let _ = b.write_all(&payload).await;
        });
        let mut stream: BoxStream = Box::new(a);
        let result = read_line(&mut stream).await;
        assert!(result.is_err(), "{result:?}");
        drop(stream);
        let _ = writer.await;
    }

    #[tokio::test]
    async fn connect_reports_missing_endpoint() {
        let missing = std::env::temp_dir().join(format!(
            "wetype-paste-ipc-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let result = connect(&missing, Duration::from_millis(120)).await;
        assert!(result.is_err());
    }
}
