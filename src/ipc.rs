//! Daemon control channel shared by CLI and daemon.
//!
//! Transport: a Unix domain socket at `<state>/control.sock` (mode 0600) on
//! Linux and macOS, or a named pipe `\\.\pipe\wetype-paste-<hash>` on Windows.
//! Pairing exchanges multiple newline-delimited UTF-8 messages per connection.

use anyhow::{bail, Context, Result};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

pub const MAX_REQUEST_BYTES: usize = 4096;
// Include room for 32 phones, even with JSON-escaped names and user agents.
pub const MAX_REPLY_BYTES: usize = 64 * 1024;

pub trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}

pub type BoxStream = BufReader<Box<dyn AsyncStream>>;

fn buffered(stream: impl AsyncStream + 'static) -> BoxStream {
    BufReader::new(Box::new(stream))
}

/// Read a bounded request, keeping any remaining lines for the next call.
/// Immediate EOF returns an empty string.
pub async fn read_line(stream: &mut BoxStream) -> Result<String> {
    read_frame(stream, MAX_REQUEST_BYTES, "控制命令").await
}

pub async fn read_reply(stream: &mut BoxStream) -> Result<String> {
    read_frame(stream, MAX_REPLY_BYTES, "控制回复").await
}

async fn read_frame(stream: &mut BoxStream, limit: usize, label: &str) -> Result<String> {
    let mut line = Vec::new();
    loop {
        let bytes = stream
            .fill_buf()
            .await
            .with_context(|| format!("读取{label}失败"))?;
        let newline = bytes.iter().position(|b| *b == b'\n');
        let len = newline.unwrap_or(bytes.len());
        // Allow CRLF even if the CR arrives separately after a full-size line.
        if line.len() + len > limit + 1 {
            bail!("{label}过长");
        }
        line.extend_from_slice(&bytes[..len]);
        if line.len() > limit && !line.ends_with(b"\r") {
            bail!("{label}过长");
        }
        stream.consume(len + usize::from(newline.is_some()));
        if newline.is_some() || len == 0 {
            break;
        }
    }
    if line.ends_with(b"\r") {
        line.pop();
    }
    String::from_utf8(line).with_context(|| format!("{label}不是有效的 UTF-8"))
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
            Ok(buffered(stream))
        }
    }

    pub async fn connect(endpoint: &Path, timeout: Duration) -> Result<BoxStream> {
        let deadline = Instant::now() + timeout;
        loop {
            match UnixStream::connect(endpoint).await {
                Ok(stream) => return Ok(buffered(stream)),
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
    use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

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
            Ok(buffered(server))
        }
    }

    pub async fn connect(endpoint: &Path, timeout: Duration) -> Result<BoxStream> {
        let name = pipe_name(endpoint);
        let deadline = Instant::now() + timeout;
        loop {
            match ClientOptions::new().open(&name) {
                Ok(client) => return Ok(buffered(client)),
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
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn line_round_trip_over_control_channel() {
        let dir = std::env::temp_dir().join(format!("wetype-ipc-{:x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let endpoint = dir.join("control.sock");
        let server = ControlServer::bind(&endpoint).expect("bind");
        let accept = tokio::spawn(async move {
            let mut stream = server.accept().await.expect("accept");
            let line = read_line(&mut stream).await.expect("read");
            write_all(&mut stream, format!("echo:{line}\n").as_bytes())
                .await
                .expect("write");
        });
        let mut client = connect(&endpoint, Duration::from_millis(500))
            .await
            .expect("connect");
        write_all(&mut client, b"status\r\n").await.expect("send");
        let mut reply = Vec::new();
        client.read_to_end(&mut reply).await.expect("read reply");
        assert_eq!(String::from_utf8(reply).unwrap(), "echo:status\n");
        accept.await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn preserves_following_lines_and_handles_partial_eof() {
        let (a, mut b) = tokio::io::duplex(128);
        let mut stream = buffered(a);
        b.write_all(b"first\r\nsecond\nthird").await.unwrap();
        drop(b);
        assert_eq!(read_line(&mut stream).await.unwrap(), "first");
        assert_eq!(read_line(&mut stream).await.unwrap(), "second");
        assert_eq!(read_line(&mut stream).await.unwrap(), "third");
        assert_eq!(read_line(&mut stream).await.unwrap(), "");
    }

    #[tokio::test]
    async fn accepts_split_utf8_and_crlf_at_request_limit() {
        let (a, mut b) = tokio::io::duplex(1);
        let mut stream = buffered(a);
        let expected = "字".repeat(MAX_REQUEST_BYTES / 3) + "x";
        assert_eq!(expected.len(), MAX_REQUEST_BYTES);
        let line = format!("{expected}\r\nyes\n");
        let writer = tokio::spawn(async move { b.write_all(line.as_bytes()).await.unwrap() });
        assert_eq!(read_line(&mut stream).await.unwrap(), expected);
        assert_eq!(read_line(&mut stream).await.unwrap(), "yes");
        writer.await.unwrap();
    }

    #[tokio::test]
    async fn full_phone_list_fits_bounded_replies() {
        let phone = serde_json::json!({
            "id": "a".repeat(32), "name": "中".repeat(24), "ua": "\u{1f}".repeat(200),
            "joined_at": u64::MAX, "last_seen": u64::MAX, "online": true,
        });
        let payload = serde_json::json!({"phones": vec![phone; 32]}).to_string();
        assert!(payload.len() > MAX_REQUEST_BYTES);
        let (a, mut b) = tokio::io::duplex(MAX_REPLY_BYTES + 2);
        let mut stream = buffered(a);
        b.write_all(format!("{payload}\nnext\n").as_bytes())
            .await
            .unwrap();
        assert_eq!(read_reply(&mut stream).await.unwrap(), payload);
        assert_eq!(read_reply(&mut stream).await.unwrap(), "next");
        b.write_all(&vec![b'x'; MAX_REPLY_BYTES + 1]).await.unwrap();
        assert!(read_reply(&mut stream).await.is_err());
    }

    #[tokio::test]
    async fn reply_limit_excludes_crlf_and_invalid_utf8_stays_in_its_frame() {
        let (a, mut b) = tokio::io::duplex(MAX_REPLY_BYTES + 16);
        let mut stream = buffered(a);
        b.write_all(&vec![b'x'; MAX_REPLY_BYTES]).await.unwrap();
        b.write_all(b"\r\n\xff\nready\n").await.unwrap();
        assert_eq!(
            read_reply(&mut stream).await.unwrap().len(),
            MAX_REPLY_BYTES
        );
        assert!(read_reply(&mut stream).await.is_err());
        assert_eq!(read_reply(&mut stream).await.unwrap(), "ready");
    }

    #[tokio::test]
    async fn read_line_rejects_oversized_request() {
        let (a, mut b) = tokio::io::duplex(8192);
        let payload = vec![b'x'; MAX_REQUEST_BYTES + 10];
        let writer = tokio::spawn(async move {
            let _ = b.write_all(&payload).await;
        });
        let mut stream = buffered(a);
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
