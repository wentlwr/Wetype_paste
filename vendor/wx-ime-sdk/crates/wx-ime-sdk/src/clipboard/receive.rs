use crate::{
    Client, ClipboardContent, ClipboardInfo, DownloadedImage, Error, Event, Group,
    ReceivedClipboard, ReceivedId, Result, clipboard::cos::MAX_IMAGE_BYTES, storage::private_dir,
};
use std::{io::Write, time::Duration};
use wx_ime_protocol::{
    clipboard::{self, CosUrl, ImageReference},
    crypto::sha256,
    wire::ClipboardMsg,
};

#[derive(Default)]
pub(crate) struct ReceiveState {
    group: Option<Group>,
    emitted: Option<ReceivedId>,
}
fn includes_parties(group: &Group, id: &ReceivedId, own: u64) -> bool {
    group.id == id.group()
        && id.from_uin() != own
        && group.devices.iter().any(|d| d.uin == own)
        && group.devices.iter().any(|d| d.uin == id.from_uin())
}

impl Client {
    /// Invalid or oversized objects cannot be fixed by reconnecting. Keep the
    /// cursor unchanged on transport, local I/O and other transient failures.
    async fn download_image(&self, payload: &[u8]) -> Result<Option<Vec<u8>>> {
        let Ok(reference) = ImageReference::decode(payload) else {
            return Ok(None);
        };
        let cipher = match self.inner.cos.get(&reference.url, MAX_IMAGE_BYTES).await {
            Ok(bytes) => bytes,
            Err(
                Error::Invalid("COS download exceeds limit" | "empty COS object")
                | Error::CosHttp(410 | 413),
            ) => return Ok(None),
            Err(error) => return Err(error),
        };
        match reference.decrypt(&cipher) {
            Ok(plain) => Ok(Some(plain)),
            Err(wx_ime_protocol::Error::Invalid(_)) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Revalidate a delayed receipt immediately before a retry. Transport errors
    /// preserve it. An invalid receipt must be acknowledged without applying it.
    pub async fn pending_is_valid(&self, id: &ReceivedId) -> Result<bool> {
        Ok(self.pending_valid_for(id).await?.is_some())
    }
    /// Remaining lifetime on the server-adjusted clock for a queued write.
    pub async fn pending_valid_for(&self, id: &ReceivedId) -> Result<Option<Duration>> {
        let mut session = self.session().await?;
        let Some(pending) = session.store.state.pending.as_ref().filter(|r| &r.id == id) else {
            return Ok(None);
        };
        let expires = pending.expire_at.saturating_mul(1000);
        if expires <= session.timestamp()? as u64
            || (self.inner.text_only && matches!(pending.content, ClipboardContent::Image(_)))
        {
            return Ok(None);
        }
        // A slow download, failed clipboard write or process restart can leave
        // a valid but obsolete receipt. Never replay it over a newer copy,
        // including a newer message sent by this very device.
        let Some(group) = session.group_with_version(3, Some(id.version())).await? else {
            return Ok(None);
        };
        if group.clipboard.as_ref().and_then(|m| m.version) > Some(id.version())
            || !includes_parties(&Group::try_from(&group)?, id, session.store.state.uin)
        {
            return Ok(None);
        }
        let remaining = expires.saturating_sub(session.timestamp()? as u64);
        Ok((remaining > 0).then(|| Duration::from_millis(remaining)))
    }
    /// Consumer-driven latest-value polling. One unacknowledged receipt at a time.
    /// Cancellation is safe; calling again continues from durable pending state.
    pub async fn next_event(&self) -> Result<Event> {
        let mut receive = self.inner.receive.lock().await;
        loop {
            if let Some(event) = self.poll_step(&mut receive).await? {
                return Ok(event);
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    /// One non-blocking poll of the latest clipboard value. Returns the durable pending
    /// receipt (possibly from an earlier process) or a newer remote value, `None` when
    /// there is nothing new. The receipt must still be acknowledged after it is committed.
    pub async fn poll_clipboard_once(&self) -> Result<Option<ReceivedClipboard>> {
        let mut receive = self.inner.receive.lock().await;
        loop {
            match self.poll_step(&mut receive).await? {
                Some(Event::ClipboardReceived(received)) => return Ok(Some(received)),
                Some(Event::GroupChanged(_)) => {}
                None => return Ok(None),
            }
        }
    }
    /// Read-only view of the server's latest clipboard value and why it would or would not be
    /// delivered. For diagnostics; it never changes receive state.
    pub async fn inspect_clipboard(&self) -> Result<ClipboardInfo> {
        let mut session = self.session().await?;
        let own = session.store.state.uin;
        let now_ms = session.timestamp()?;
        // This diagnostic has no verified group yet. A different group's
        // higher cursor would suppress the message we want to inspect.
        let wire_group = session.group(3).await?.ok_or(Error::NotPaired)?;
        let group_id = wire_group.group_id.unwrap_or(0);
        let consumed = session
            .store
            .state
            .consumed
            .get(&group_id)
            .copied()
            .unwrap_or(0);
        let message = wire_group.clipboard.as_ref();
        let expire_at = message.and_then(|m| m.expire_at).unwrap_or(0);
        let from_uin = message.and_then(|m| m.from_uin).unwrap_or(0);
        let version = message.and_then(|m| m.version).unwrap_or(0);
        Ok(ClipboardInfo {
            has_message: message.is_some(),
            version,
            from_uin,
            kind: message.and_then(|m| m.r#type).unwrap_or(0),
            expire_at,
            now_ms,
            consumed,
            from_self: from_uin == own,
            expired: expire_at.saturating_mul(1000) <= now_ms as u64,
            already_consumed: version <= consumed,
        })
    }
    async fn poll_step(&self, receive: &mut ReceiveState) -> Result<Option<Event>> {
        let mut session = self.session().await?;
        if let Some(pending) = session.store.state.pending.clone() {
            if receive.emitted.as_ref() != Some(&pending.id) {
                drop(session);
                if !self.pending_is_valid(&pending.id).await? {
                    self.acknowledge(pending.id).await?;
                    return Ok(None);
                }
                if let ClipboardContent::Image(image) = &pending.content
                    && image.read_available().await?.is_none()
                {
                    self.acknowledge(pending.id).await?;
                    return Ok(None);
                }
                receive.emitted = Some(pending.id.clone());
                return Ok(Some(Event::ClipboardReceived(pending)));
            }
            return Ok(None);
        }
        // Versions are scoped to a group. Do not hide updates in a new group
        // behind the (possibly much higher) cursor of a previous one.
        let known = receive
            .group
            .as_ref()
            .and_then(|g| session.store.state.consumed.get(&g.id))
            .copied()
            .unwrap_or_default();
        let Some(wire_group) = session.group_with_version(3, Some(known)).await? else {
            return Ok(None);
        };
        let group = Group::try_from(&wire_group)?;
        if receive.group.as_ref() != Some(&group) {
            receive.group = Some(group.clone());
            return Ok(Some(Event::GroupChanged(group)));
        }
        let Some(message) = wire_group.clipboard else {
            return Ok(None);
        };
        let Some(receipt) = self.receive_message(session, &group, message).await? else {
            return Ok(None);
        };
        receive.emitted = Some(receipt.id.clone());
        Ok(Some(Event::ClipboardReceived(receipt)))
    }

    async fn receive_message(
        &self,
        mut session: tokio::sync::MutexGuard<'_, crate::session::Session>,
        group: &Group,
        message: ClipboardMsg,
    ) -> Result<Option<ReceivedClipboard>> {
        let own = session.store.state.uin;
        if !group.devices.iter().any(|d| d.uin == own) {
            return Err(Error::Invalid("clipboard group missing local member"));
        }
        let cursor = session
            .store
            .state
            .consumed
            .get(&group.id)
            .copied()
            .unwrap_or(0);
        let time_ms = session.timestamp()?;
        let cache_dir = session.store.directory.join("cache");
        let version = message.version.unwrap_or(0);
        let from_uin = message.from_uin.unwrap_or(0);
        let expiry = message.expire_at.unwrap_or(0);
        if version <= cursor
            || from_uin == 0
            || from_uin == own
            || expiry.saturating_mul(1000) <= time_ms as u64
        {
            return Ok(None);
        }
        let source = group
            .devices
            .iter()
            .find(|d| d.uin == from_uin)
            .cloned()
            .ok_or(Error::Invalid("clipboard source is not a group member"))?;
        if message.r#type == Some(clipboard::IMAGE_COS)
            && (self.inner.text_only
                || message.trace_id.as_ref().is_none_or(String::is_empty)
                || message.binary_data.is_none())
        {
            session.store.advance_cursor(group.id, version)?;
            return Ok(None);
        }
        drop(session);
        let id = ReceivedId {
            group: group.id,
            version,
            from_uin,
            trace_id: message
                .trace_id
                .filter(|s| !s.is_empty())
                .ok_or(Error::Invalid("clipboard trace ID missing"))?,
        };
        let bytes = message
            .binary_data
            .ok_or(Error::Invalid("clipboard binary payload missing"))?;
        let content = match message.r#type {
            Some(clipboard::TEXT_INLINE) => {
                if bytes.len() > clipboard::MAX_TEXT_BYTES {
                    return Err(Error::Invalid("received text exceeds limit"));
                }
                ClipboardContent::Text(
                    String::from_utf8(bytes).map_err(|_| Error::Invalid("text UTF-8"))?,
                )
            }
            Some(clipboard::TEXT_COS) => {
                let url = CosUrl::parse(
                    std::str::from_utf8(&bytes).map_err(|_| Error::Invalid("text URL UTF-8"))?,
                )?;
                let bytes = self.inner.cos.get(&url, clipboard::MAX_TEXT_BYTES).await?;
                ClipboardContent::Text(
                    String::from_utf8(bytes).map_err(|_| Error::Invalid("text UTF-8"))?,
                )
            }
            Some(clipboard::IMAGE_COS) => {
                let Some(plain) = self.download_image(&bytes).await? else {
                    self.session()
                        .await?
                        .store
                        .advance_cursor(group.id, version)?;
                    return Ok(None);
                };
                let digest = sha256(&plain);
                private_dir(&cache_dir)?;
                let path = cache_dir.join(format!("{}-{}-{}.image", group.id, version, digest));
                let mut temp = tempfile::NamedTempFile::new_in(&cache_dir)?;
                temp.write_all(&plain)?;
                temp.as_file().sync_all()?;
                // A failed earlier save can leave an orphan. Replace it atomically
                // with the verified bytes without reading an unbounded old file.
                temp.persist(&path)
                    .map_err(|error| Error::Io(error.error))?;
                #[cfg(unix)]
                std::fs::File::open(&cache_dir)?.sync_all()?;
                ClipboardContent::Image(DownloadedImage {
                    path,
                    bytes: plain.len(),
                    sha256: digest,
                })
            }
            _ => return Err(Error::Invalid("unsupported clipboard message type")),
        };
        let pending = ReceivedClipboard {
            id,
            source,
            content,
            expire_at: expiry,
        };
        let mut session = self.session().await?;
        // A download can outlive the server's original expiry.
        if expiry.saturating_mul(1000) <= session.timestamp()? as u64 {
            session.store.advance_cursor(group.id, version)?;
            let _ = session.store.clean_cache();
            return Ok(None);
        }
        session.store.state.pending = Some(pending.clone());
        if let Err(error) = session.store.save() {
            session.store.state.pending = None;
            return Err(error);
        }
        Ok(Some(pending))
    }
    /// Commit the per-group cursor only after the host has committed the receipt.
    pub async fn acknowledge(&self, id: ReceivedId) -> Result<()> {
        let mut session = self.session().await?;
        let pending = session
            .store
            .state
            .pending
            .take()
            .ok_or(Error::Invalid("no pending receipt"))?;
        if pending.id != id {
            session.store.state.pending = Some(pending);
            return Err(Error::Invalid(
                "acknowledgment does not match pending receipt",
            ));
        }
        if let Err(error) = session.store.advance_cursor(id.group, id.version) {
            session.store.state.pending = Some(pending);
            return Err(error);
        }
        // Acknowledgment is already durable. Cleanup failure must not turn a
        // committed receipt into an apparent failure; open() retries collection.
        let _ = session.store.clean_cache();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientOptions, Device};
    fn device(uin: u64) -> Device {
        Device {
            uin,
            name: "dummy".into(),
            platform: 1,
            supports_file_transfer: false,
        }
    }
    fn receipt() -> ReceivedClipboard {
        ReceivedClipboard {
            id: ReceivedId {
                group: 7,
                version: 4,
                from_uin: 2,
                trace_id: "test".into(),
            },
            source: device(2),
            content: ClipboardContent::Text("expired".into()),
            expire_at: 1,
        }
    }
    #[test]
    fn must_still_share_the_original_group() {
        let id = receipt().id;
        let mut group = Group {
            id: 7,
            devices: vec![device(1), device(2)],
        };
        assert!(includes_parties(&group, &id, 1));
        assert!(!includes_parties(&group, &id, 3));
        group.id = 8;
        assert!(!includes_parties(&group, &id, 1));
        group.id = 7;
        group.devices.pop();
        assert!(!includes_parties(&group, &id, 1));
    }
    #[tokio::test]
    async fn expired_receipt_on_disk_is_consumed_without_network_or_clipboard() {
        let dir = tempfile::tempdir().unwrap();
        let options = ClientOptions::new(dir.path(), "local").text_only();
        {
            let c = Client::open_local(options.clone()).unwrap();
            let mut session = c.session().await.unwrap();
            session.store.state.pending = Some(receipt());
            session.store.save().unwrap();
        }
        let c = Client::open_local(options.clone()).unwrap();
        assert!(c.poll_clipboard_once().await.unwrap().is_none());
        drop(c);
        let restarted = Client::open_local(options).unwrap();
        let session = restarted.session().await.unwrap();
        assert!(session.store.state.pending.is_none());
        assert_eq!(session.store.state.consumed.get(&7), Some(&4));
    }

    #[tokio::test]
    async fn text_only_skips_images_before_decoding_and_accepts_next_text() {
        let dir = tempfile::tempdir().unwrap();
        let options = ClientOptions::new(dir.path(), "local").text_only();
        let group = Group {
            id: 7,
            devices: vec![device(1), device(2)],
        };
        let c = Client::open_local(options.clone()).unwrap();
        c.session().await.unwrap().store.state.uin = 1;
        // No image payload or object URL. Any attempt to decode/download fails.
        let image = ClipboardMsg {
            version: Some(11),
            from_uin: Some(2),
            expire_at: Some(u64::MAX),
            r#type: Some(clipboard::IMAGE_COS),
            ..Default::default()
        };
        assert!(
            c.receive_message(c.session().await.unwrap(), &group, image.clone())
                .await
                .unwrap()
                .is_none()
        );
        drop(c);
        assert!(!dir.path().join("cache").exists());
        let c = Client::open_local(options).unwrap();
        assert_eq!(
            c.session().await.unwrap().store.state.consumed.get(&7),
            Some(&11)
        );
        let text = ClipboardMsg {
            version: Some(12),
            r#type: Some(clipboard::TEXT_INLINE),
            binary_data: Some(b"next".to_vec()),
            trace_id: Some("test".into()),
            ..image
        };
        let next = c
            .receive_message(c.session().await.unwrap(), &group, text)
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(next.content, ClipboardContent::Text(s) if s == "next"));
        c.acknowledge(next.id).await.unwrap();
        assert_eq!(
            c.session().await.unwrap().store.state.consumed.get(&7),
            Some(&12)
        );
    }
}
