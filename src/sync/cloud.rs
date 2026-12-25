//! Network operations are polled independently of the local clipboard and IPC.
//! There is at most one outgoing value and one unacknowledged receipt.
use super::*;

struct Retry {
    attempts: u32,
    next: Instant,
}
impl Retry {
    fn now() -> Self {
        Self {
            attempts: 0,
            next: Instant::now(),
        }
    }
    fn later(&mut self) {
        self.attempts = self.attempts.saturating_add(1);
        self.next = Instant::now() + retry_delay(self.attempts);
    }
}
struct PendingSend {
    copy: LocalCopy,
    retry: Retry,
    version: Option<u64>,
}

struct Delivery {
    receipt: ReceivedClipboard,
    binding: Binding,
    revision: u64,
    retry: Retry,
}
struct Cloud<'a> {
    shared: &'a Shared,
    local: watch::Receiver<LocalCopy>,
    pending_send: Option<PendingSend>,
    pending_write: Option<Delivery>,
    pending_ack: Option<(ReceivedId, Retry)>,
    refresh_at: Instant,
    failures: u32,
}

/// Permanent content errors must not prevent later clipboard updates. Storage
/// errors, in contrast, leave the durable receipt unacknowledged for retry.
async fn incoming(content: &ClipboardContent) -> wx_ime_sdk::Result<Option<Content>> {
    match content {
        ClipboardContent::Text(text) => Ok(Some(Content::Text(Arc::from(text.as_str())))),
        ClipboardContent::Image(image) => {
            let Some(bytes) = image.read_available().await? else {
                crate::log_error!("[wetype-paste] 图片缓存丢失或校验失败，已跳过");
                return Ok(None);
            };
            match clipboard::image::prepare(bytes.into()).await {
                Ok(png) => Ok(Some(Content::Image(png))),
                Err(_) => {
                    crate::log_error!("[wetype-paste] 远端图片损坏、格式不支持或超过限制，已跳过");
                    Ok(None)
                }
            }
        }
    }
}

impl Cloud<'_> {
    fn changed(&mut self) {
        let latest = self.local.borrow_and_update().clone();
        self.pending_send = latest.content.is_some().then(|| PendingSend {
            copy: latest,
            retry: Retry::now(),
            version: None,
        });
    }

    async fn refresh_group(&mut self) -> wx_ime_sdk::Result<()> {
        let previous = self.shared.binding();
        let own = self.shared.uin.load(Ordering::Acquire);
        let group = self
            .shared
            .client
            .group()
            .await?
            .filter(|g| {
                g.devices.iter().any(|d| d.uin == own) && g.devices.iter().any(|d| d.uin != own)
            })
            .map_or(0, |g| g.id);
        // A pairing command may have completed while the request was in flight.
        self.shared.binding.send_if_modified(|current| {
            if *current != previous || (current.group == group && current.generation != 0) {
                return false;
            }
            current.transition(group);
            true
        });
        self.refresh_at = Instant::now() + PAIRING_RECHECK_INTERVAL;
        Ok(())
    }

    async fn send(&mut self) -> wx_ime_sdk::Result<()> {
        let Some(PendingSend {
            copy,
            retry,
            version,
        }) = self.pending_send.as_mut()
        else {
            return Ok(());
        };
        let current = || {
            copy.binding == self.shared.binding() && copy.revision == self.local.borrow().revision
        };
        if !current() {
            self.pending_send = None;
            return Ok(());
        }
        if retry.next > Instant::now() {
            return Ok(());
        }
        let Some(content) = copy.content.as_mut() else {
            self.pending_send = None;
            return Ok(());
        };
        let client = &self.shared.client;
        let group = copy.binding.group;
        let still_current = |latest| current() && *version.get_or_insert(latest) == latest;
        let (label, result) = match content {
            Content::Text(text) => (
                "文本",
                client
                    .send_text_to_group_if(text, group, still_current)
                    .await,
            ),
            Content::Image(bytes) => {
                if retry.attempts == 0 {
                    // Keep the original in the local baseline, and reuse the
                    // validated PNG for retries without decoding on every poll.
                    let Ok(png) = clipboard::image::prepare(bytes.clone()).await else {
                        crate::log_error!("[wetype-paste] 图片损坏、格式不支持或超过限制，已跳过");
                        self.pending_send = None;
                        return Ok(());
                    };
                    *bytes = png;
                    if !current() {
                        self.pending_send = None;
                        return Ok(());
                    }
                }
                (
                    "图片",
                    client
                        .send_image_to_group_if(bytes, group, still_current)
                        .await,
                )
            }
        };
        match result {
            Ok(receipt) => {
                crate::log_info!("[wetype-paste] 已发送{label}（版本 {}）", receipt.version);
                self.pending_send = None;
            }
            Err(SdkError::Invalid("object exceeds server COS limit") | SdkError::CosHttp(413)) => {
                self.pending_send = None;
                crate::log_error!("[wetype-paste] {label}超过服务端上传限制，已跳过");
            }
            Err(SdkError::Canceled) => {
                self.pending_send = None;
                self.shared.notify.notify_one();
            }
            Err(SdkError::OutcomeUnknown) => {
                self.pending_send = None;
                crate::log_error!("[wetype-paste] 发送结果未知，未自动重试");
            }
            Err(SdkError::NotPaired) => {
                self.pending_send = None;
                self.shared.invalidate_group();
            }
            Err(error) => {
                retry.later();
                return Err(error);
            }
        }
        Ok(())
    }

    async fn commit(&mut self) -> wx_ime_sdk::Result<()> {
        if let Some((id, retry)) = self.pending_ack.as_mut() {
            if retry.next <= Instant::now() {
                if let Err(e) = self.shared.client.acknowledge(id.clone()).await {
                    retry.later();
                    return Err(e);
                }
                self.pending_ack = None;
            }
        }
        Ok(())
    }

    async fn apply(&mut self) -> wx_ime_sdk::Result<()> {
        let Some(job) = self.pending_write.as_mut() else {
            return Ok(());
        };
        let receipt = &job.receipt;
        let still_current = job.revision == self.local.borrow().revision
            && job.binding == self.shared.binding()
            && receipt.id.group() == job.binding.group;
        if still_current && job.retry.next > Instant::now() {
            return Ok(());
        }
        if still_current {
            // Recheck membership and expiry after potentially slow image decoding.
            if let Some(content) = incoming(&receipt.content).await? {
                if let Some(remaining) = self.shared.client.pending_valid_for(&receipt.id).await? {
                    let guard = Guard {
                        binding: job.binding,
                        revision: job.revision,
                        expires: Instant::now() + remaining.min(Duration::from_secs(86400)),
                    };
                    if let Err(error) = enqueue(&self.shared.writer, content, Some(guard)).await {
                        job.retry.later();
                        crate::log_error!(
                            "[wetype-paste] 写入远端剪贴板内容失败，稍后重试: {error}"
                        );
                        return Ok(());
                    }
                }
            }
        }
        self.pending_ack = Some((receipt.id.clone(), Retry::now()));
        self.pending_write = None;
        self.commit().await
    }

    async fn step(&mut self, poll: bool) -> wx_ime_sdk::Result<()> {
        self.commit().await?;
        if self.local.has_changed().unwrap_or(false) {
            self.changed();
        }
        if self.refresh_at <= Instant::now() {
            self.refresh_group().await?;
        }
        if self.pending_write.is_some() {
            self.apply().await?;
        }
        self.send().await?;
        let binding = self.shared.binding();
        if !poll
            || binding.group == 0
            || self.pending_write.is_some()
            || self.pending_ack.is_some()
            || self.pending_send.is_some()
            || self.local.has_changed().unwrap_or(false)
        {
            return Ok(());
        }
        let LocalCopy {
            revision,
            binding: observed,
            ..
        } = *self.local.borrow();
        if observed != binding {
            return Ok(());
        }
        if let Some(receipt) = self.shared.client.poll_clipboard_once().await? {
            self.pending_write = Some(Delivery {
                receipt,
                binding,
                revision,
                retry: Retry::now(),
            });
            self.apply().await?;
        }
        Ok(())
    }
}

pub(super) async fn run(shared: &Shared, local: watch::Receiver<LocalCopy>, period: Duration) {
    let mut cloud = Cloud {
        shared,
        local,
        pending_send: None,
        pending_write: None,
        pending_ack: None,
        refresh_at: Instant::now(),
        failures: 0,
    };
    let mut ticks = interval(period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let (tx, mut events) = mpsc::channel(8);
    let mut listener = tokio::task::JoinSet::new();
    let mut connect_retry = Retry::now();
    loop {
        if !shared.online.load(Ordering::Acquire) {
            if let Some(delay) = connect_retry.next.checked_duration_since(Instant::now()) {
                tokio::select! { _ = tokio::time::sleep(delay) => {}, _ = shared.notify.notified() => {} }
            }
            match shared.client.reconnect().await {
                Ok(()) => {
                    if let Ok(local) = shared.client.local_device().await {
                        shared.uin.store(local.uin, Ordering::Release);
                    }
                    shared.online.store(true, Ordering::Release);
                    connect_retry = Retry::now();
                    cloud.refresh_at = Instant::now();
                    cloud.failures = 0;
                    listener.spawn(super::notify_loop(shared.client.clone(), tx.clone()));
                    ticks.reset_immediately();
                }
                Err(e) => {
                    connect_retry.later();
                    crate::log_error!("[wetype-paste] 设备组离线，稍后重连: {e}");
                    continue;
                }
            }
        }
        let next_retry = [
            cloud.pending_send.as_ref().map(|job| job.retry.next),
            cloud.pending_write.as_ref().map(|x| x.retry.next),
            cloud.pending_ack.as_ref().map(|x| x.1.next),
        ]
        .into_iter()
        .flatten()
        .min();
        let poll = tokio::select! {
            _ = ticks.tick() => true,
            _ = shared.notify.notified() => {cloud.refresh_at = Instant::now(); true},
            Some(_) = events.recv() => {cloud.refresh_at = Instant::now(); true},
            Ok(()) = cloud.local.changed() => {cloud.changed(); false},
            _ = tokio::time::sleep_until(next_retry.unwrap_or(cloud.refresh_at).into()), if next_retry.is_some() => false,
        };
        match cloud.step(poll).await {
            Ok(()) => {
                if poll && cloud.pending_send.is_none() {
                    cloud.failures = 0;
                }
            }
            Err(e) => {
                cloud.failures = cloud.failures.saturating_add(1);
                crate::log_error!("[wetype-paste] 设备组同步失败: {e}");
                if cloud.failures >= 5 {
                    listener.abort_all();
                    while listener.join_next().await.is_some() {}
                    shared.online.store(false, Ordering::Release);
                    connect_retry.later();
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
}
