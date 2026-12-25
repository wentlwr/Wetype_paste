use crate::{Client, Error, Result, SendReceipt, clipboard::cos::MAX_IMAGE_BYTES, error::business};
use std::path::Path;
use wx_ime_protocol::{
    clipboard::{self, CosUrl, ImageReference},
    crypto::ImageKey,
    transport, wire,
};

impl crate::session::Session {
    async fn paired_group(
        &mut self,
        expected: Option<u64>,
        since: Option<u64>,
    ) -> Result<(u64, u64)> {
        let group = match since {
            Some(version) => self.group_with_version(3, Some(version)).await?,
            None => self.group(1).await?,
        }
        .ok_or(Error::NotPaired)?;
        let own = self.store.state.uin;
        if !group.devices.iter().any(|d| d.uin == Some(own))
            || !group
                .devices
                .iter()
                .any(|d| d.uin.is_some_and(|uin| uin != 0 && uin != own))
        {
            return Err(Error::NotPaired);
        }
        let id = group
            .group_id
            .filter(|id| *id > 0)
            .ok_or(Error::Invalid("missing group ID"))?;
        if expected.is_some_and(|expected| expected != id) {
            return Err(Error::NotPaired);
        }
        let version = group
            .clipboard
            .and_then(|m| m.version)
            .or(since)
            .unwrap_or(0);
        Ok((id, version))
    }
}

impl Client {
    async fn before_upload(
        &self,
        expected: Option<u64>,
        still_current: &mut impl FnMut(u64) -> bool,
    ) -> Result<(u64, u64)> {
        let mut session = self.session().await?;
        let known = expected
            .and_then(|group| session.store.state.consumed.get(&group).copied())
            .unwrap_or_default();
        let (group, version) = session.paired_group(expected, Some(known)).await?;
        if !still_current(version) {
            return Err(Error::Canceled);
        }
        Ok((group, version))
    }

    async fn upload(&self, bytes: Vec<u8>) -> Result<CosUrl> {
        let credentials: wire::CosResponse = {
            let mut session = self.session().await?;
            let request = wire::CosRequest {
                upload_biz: Some(6),
                ext: Some(
                    serde_json::json!({"log_fully_custom_path": session.timestamp()?.to_string()})
                        .to_string(),
                ),
                method: Some(3),
            };
            session.api(transport::COS_CREDENTIALS, request).await?
        };
        let limit = credentials
            .size_limit_kib
            .filter(|n| *n > 0)
            .ok_or(Error::Invalid("COS upload limit missing"))?
            .checked_mul(1024)
            .ok_or(Error::Invalid("COS upload limit overflow"))?;
        if bytes.len() as u64 > limit {
            return Err(Error::Invalid("object exceeds server COS limit"));
        }
        let upload = CosUrl::parse(
            credentials
                .upload_url
                .as_deref()
                .ok_or(Error::Invalid("COS upload URL missing"))?,
        )?;
        let download = CosUrl::parse(
            credentials
                .download_url
                .as_deref()
                .ok_or(Error::Invalid("COS download URL missing"))?,
        )?;
        self.inner.cos.put(&upload, bytes).await?;
        Ok(download)
    }
    async fn publish(
        &self,
        expected: Option<u64>,
        since: Option<u64>,
        kind: u32,
        bytes: Vec<u8>,
        still_current: impl FnOnce(u64) -> bool,
    ) -> Result<SendReceipt> {
        let mut session = self.session().await?;
        // Recheck both parties after the potentially slow upload, under the
        // same session lock as publication.
        let (group, version) = session.paired_group(expected, since).await?;
        if !still_current(version) {
            return Err(Error::Canceled);
        }
        let trace_id = uuid::Uuid::new_v4().simple().to_string();
        let msg = wire::ClipboardMsg {
            r#type: Some(kind),
            binary_data: Some(bytes),
            trace_id: Some(trace_id.clone()),
            ..Default::default()
        };
        let request = wire::SendClipboardRequest {
            uin: Some(session.store.state.uin),
            platform: Some(1),
            msg: Some(msg),
            group_id: Some(group),
        };
        let response: wire::SendClipboardResponse =
            match session.api(transport::SEND_CLIPBOARD, request).await {
                Ok(response) => response,
                Err(_) => return Err(Error::OutcomeUnknown),
            };
        business(transport::SEND_CLIPBOARD, response.status)?;
        let version = response
            .version
            .filter(|v| *v > 0)
            .ok_or(Error::OutcomeUnknown)?;
        Ok(SendReceipt {
            group,
            version,
            trace_id,
        })
    }
    pub async fn send_text(&self, text: &str) -> Result<SendReceipt> {
        self.send_text_checked(text, None, |_| true).await
    }
    /// A pending send must never follow the user into a different group.
    pub async fn send_text_to_group(&self, text: &str, group: u64) -> Result<SendReceipt> {
        self.send_text_to_group_if(text, group, |_| true).await
    }
    /// Like `send_image_to_group_if`. Inline text has no upload, so it checks
    /// only once with version 0 and never fetches the group's clipboard body.
    pub async fn send_text_to_group_if(
        &self,
        text: &str,
        group: u64,
        still_current: impl FnMut(u64) -> bool,
    ) -> Result<SendReceipt> {
        self.send_text_checked(text, Some(group), still_current)
            .await
    }
    async fn send_text_checked(
        &self,
        text: &str,
        expected: Option<u64>,
        mut still_current: impl FnMut(u64) -> bool,
    ) -> Result<SendReceipt> {
        if text.is_empty() || text.len() > clipboard::MAX_TEXT_BYTES {
            return Err(Error::Invalid("text must be 1..1048576 UTF-8 bytes"));
        }
        if text.len() <= clipboard::DEFAULT_TEXT_INLINE_BYTES {
            self.publish(
                expected,
                None,
                clipboard::TEXT_INLINE,
                text.as_bytes().to_vec(),
                still_current,
            )
            .await
        } else {
            let (group, version) = self.before_upload(expected, &mut still_current).await?;
            let url = self.upload(text.as_bytes().to_vec()).await?;
            self.publish(
                Some(group),
                Some(version),
                clipboard::TEXT_COS,
                url.expose().as_bytes().to_vec(),
                still_current,
            )
            .await
        }
    }
    /// Send an already encoded image. No transcoding and no host clipboard writes.
    pub async fn send_image(&self, path: impl AsRef<Path>) -> Result<SendReceipt> {
        let path = path.as_ref();
        let bytes = crate::storage::read_limited(path, MAX_IMAGE_BYTES).await?;
        self.send_image_checked(&bytes, None, |_| true).await
    }
    /// Publish an in-memory clipboard image only to the group it was copied in.
    pub async fn send_image_to_group(&self, bytes: &[u8], group: u64) -> Result<SendReceipt> {
        self.send_image_to_group_if(bytes, group, |_| true).await
    }
    /// Check the latest group version before upload and immediately before
    /// publication. Returning false cancels without publishing. The callback
    /// runs under the session lock and must only inspect local state.
    pub async fn send_image_to_group_if(
        &self,
        bytes: &[u8],
        group: u64,
        still_current: impl FnMut(u64) -> bool,
    ) -> Result<SendReceipt> {
        self.send_image_checked(bytes, Some(group), still_current)
            .await
    }
    async fn send_image_checked(
        &self,
        bytes: &[u8],
        expected: Option<u64>,
        mut still_current: impl FnMut(u64) -> bool,
    ) -> Result<SendReceipt> {
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return Err(Error::Invalid("image empty or exceeds client limit"));
        }
        let (group, version) = self.before_upload(expected, &mut still_current).await?;
        let mut key = [0; 16];
        openssl::rand::rand_bytes(&mut key).map_err(wx_ime_protocol::Error::from)?;
        let key = ImageKey::new(key);
        let url = self.upload(key.apply(bytes)?).await?;
        let reference = ImageReference::new(bytes, url, key)?;
        self.publish(
            Some(group),
            Some(version),
            clipboard::IMAGE_COS,
            reference.encode()?,
            still_current,
        )
        .await
    }
}
