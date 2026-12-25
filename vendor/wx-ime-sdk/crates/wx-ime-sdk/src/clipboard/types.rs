use crate::{Device, Group};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Stable receipt identity; acknowledge only after committing content in the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceivedId {
    pub(crate) group: u64,
    pub(crate) version: u64,
    pub(crate) from_uin: u64,
    pub(crate) trace_id: String,
}
impl ReceivedId {
    pub fn group(&self) -> u64 {
        self.group
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    pub fn from_uin(&self) -> u64 {
        self.from_uin
    }
    pub fn trace_id(&self) -> &str {
        &self.trace_id
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadedImage {
    pub path: PathBuf,
    pub bytes: usize,
    pub sha256: String,
}
impl DownloadedImage {
    /// Read the bounded, verified payload before acknowledging the receipt.
    /// Acknowledgement removes the SDK cache file.
    pub async fn read_verified(&self) -> crate::Result<Vec<u8>> {
        let bytes = crate::storage::read_limited(&self.path, crate::MAX_IMAGE_BYTES).await?;
        if bytes.is_empty()
            || bytes.len() != self.bytes
            || wx_ime_protocol::crypto::sha256(&bytes) != self.sha256
        {
            return Err(crate::Error::Invalid("pending image cache integrity"));
        }
        Ok(bytes)
    }

    /// A missing or corrupt cache entry cannot be applied on retry. Other
    /// filesystem failures may be transient and must not cause an early ACK.
    pub async fn read_available(&self) -> crate::Result<Option<Vec<u8>>> {
        match self.read_verified().await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(crate::Error::Invalid(_)) => Ok(None),
            Err(crate::Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub enum ClipboardContent {
    Text(String),
    Image(DownloadedImage),
}
impl std::fmt::Debug for ClipboardContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(value) => f.debug_struct("Text").field("bytes", &value.len()).finish(),
            Self::Image(image) => image.fmt(f),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReceivedClipboard {
    pub id: ReceivedId,
    pub source: Device,
    pub content: ClipboardContent,
    pub expire_at: u64,
}
#[derive(Debug, Clone)]
pub enum Event {
    GroupChanged(Group),
    ClipboardReceived(ReceivedClipboard),
}
/// Server acceptance, not evidence of destination clipboard delivery.
#[derive(Debug, Clone, Serialize)]
pub struct SendReceipt {
    pub group: u64,
    pub version: u64,
    pub trace_id: String,
}

/// Metadata of the server's latest clipboard value and the reasons it may be skipped.
#[derive(Debug, Clone, Serialize)]
pub struct ClipboardInfo {
    pub has_message: bool,
    pub version: u64,
    pub from_uin: u64,
    pub kind: u32,
    pub expire_at: u64,
    pub now_ms: i64,
    pub consumed: u64,
    pub from_self: bool,
    pub expired: bool,
    pub already_consumed: bool,
}
