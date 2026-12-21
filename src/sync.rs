//! 剪贴板同步主循环。
//!
//! 服务端不推送剪贴板内容（WebSocket 只推绑定类事件），所以手机复制后由本机
//! 定时拉取。拉取请求带本地已有版本号，没有新内容时响应很小；默认每秒拉一次。
//!
//! 可靠性要点：
//! - 远端文本只有在成功写入本机剪贴板后才 `acknowledge`；写失败会保留并重试。
//! - 本机复制在服务端暂时不可达时进入待发送队列，按指数退避重试；发送结果未知
//!   （`OutcomeUnknown`）不自动重试，避免重复发送。
//! - 本机在拉取期间出现新的复制动作时，以本机内容为准，丢弃并确认旧的远端消息，
//!   避免覆盖用户刚复制的内容。
//! - 用最近一次同步/写入的文本做回声抑制，远端写入不会被当成新的本机复制再发回去。

use crate::bridge::{self, BridgeHandle, BridgeOptions, BridgeSnapshot};
use crate::ipc::{self, ControlServer};
use crate::platform::clipboard::{self, Backend};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Notify};
use tokio::time::{interval, MissedTickBehavior};
use wx_ime_sdk::{
    Client, ClipboardContent, Error as SdkError, NotifyEvent, PairingCode, ReceivedClipboard,
    ReceivedId,
};

/// 微信输入法文本剪贴板的协议上限（UTF-8 字节）。超过 256 KiB 时 SDK 自动走 COS。
const MAX_TEXT_BYTES: usize = 1024 * 1024;
const PAIRING_RECHECK_INTERVAL: Duration = Duration::from_secs(30);

pub struct SyncOptions {
    /// 本地剪贴板轮询间隔。
    pub local_interval: Duration,
    /// 远端剪贴板轮询间隔。
    pub poll_interval: Duration,
    /// 启动时把当前剪贴板内容发送一次。
    pub send_current: bool,
    /// 启动局域网手机网页桥接（模式 B）。
    pub bridge: bool,
}

pub fn control_socket_path(state: &Path) -> PathBuf {
    state.join("control.sock")
}

/// 读取已保存身份里的设备名（用于重新打开身份时保持一致）。
pub fn stored_device_name(state: &Path) -> Result<Option<String>> {
    let identity = state.join("identity.json");
    if !identity.is_file() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&identity)
        .with_context(|| format!("读取 {} 失败", identity.display()))?;
    let value: serde_json::Value = serde_json::from_str(&raw)
        .with_context(|| format!("解析 {} 失败", identity.display()))?;
    Ok(value
        .get("device_name")
        .and_then(|name| name.as_str())
        .map(str::to_string))
}

#[derive(Clone)]
struct Shared {
    client: Client,
    notify: Arc<Notify>,
    paired: Arc<AtomicBool>,
    backend: Backend,
    bridge: Arc<tokio::sync::Mutex<Option<BridgeHandle>>>,
    state_dir: PathBuf,
    bridge_allowed: Arc<AtomicBool>,
    shutdown: Arc<Notify>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalChange {
    None,
    Text,
    Empty,
    ReadError,
}

#[derive(Debug, PartialEq, Eq)]
enum Outgoing {
    Send,
    Empty,
    TooLarge,
}

fn classify_outgoing(text: &str) -> Outgoing {
    if text.is_empty() {
        Outgoing::Empty
    } else if text.len() > MAX_TEXT_BYTES {
        Outgoing::TooLarge
    } else {
        Outgoing::Send
    }
}

fn retry_delay(attempts: u32) -> Duration {
    const DELAYS: [u64; 6] = [2, 4, 8, 16, 30, 60];
    let index = attempts.saturating_sub(1).min(DELAYS.len() as u32 - 1) as usize;
    Duration::from_secs(DELAYS[index])
}

struct PendingSend {
    text: String,
    attempts: u32,
    next_at: Instant,
}

struct PendingAck {
    id: ReceivedId,
    attempts: u32,
    next_at: Instant,
}

struct SyncState {
    last_known: Option<String>,
    baseline_pending: bool,
    pending_send: Option<PendingSend>,
    pending_remote: Option<ReceivedClipboard>,
    pending_ack: Option<PendingAck>,
    remote_failures: u32,
    remote_write_failures: u32,
    remote_write_next_at: Instant,
    last_read_error: Option<Instant>,
    paired_checked_at: Option<Instant>,
}

impl SyncState {
    fn new(last_known: Option<String>) -> Self {
        Self {
            last_known,
            baseline_pending: false,
            pending_send: None,
            pending_remote: None,
            pending_ack: None,
            remote_failures: 0,
            remote_write_failures: 0,
            remote_write_next_at: Instant::now(),
            last_read_error: None,
            paired_checked_at: None,
        }
    }

    fn queue_local(&mut self, text: &str) {
        match classify_outgoing(text) {
            Outgoing::Send => {
                self.pending_send = Some(PendingSend {
                    text: text.to_string(),
                    attempts: 0,
                    next_at: Instant::now(),
                });
            }
            Outgoing::Empty => {
                self.pending_send = None;
            }
            Outgoing::TooLarge => {
                crate::log_error!(
                    "[wetype-paste] 剪贴板文本 {} 字节，超过协议上限 {} 字节，已跳过发送",
                    text.len(),
                    MAX_TEXT_BYTES
                );
                self.pending_send = None;
            }
        }
    }

    /// 读取本机剪贴板并通过 `last_known` 识别变化。只更新状态，不发起网络请求。
    async fn observe_local(&mut self, backend: Backend, paired: bool) -> LocalChange {
        match clipboard::read_text(backend).await {
            Ok(Some(text)) => {
                self.last_read_error = None;
                if self.baseline_pending {
                    self.baseline_pending = false;
                    self.last_known = Some(text);
                    return LocalChange::None;
                }
                if self.last_known.as_ref() == Some(&text) {
                    return LocalChange::None;
                }
                self.last_known = Some(text.clone());
                if paired {
                    self.queue_local(&text);
                } else {
                    self.pending_send = None;
                }
                LocalChange::Text
            }
            Ok(None) => {
                self.last_read_error = None;
                if self.baseline_pending {
                    self.baseline_pending = false;
                    return LocalChange::None;
                }
                if self.last_known.is_some() {
                    self.last_known = None;
                    self.pending_send = None;
                    LocalChange::Empty
                } else {
                    LocalChange::None
                }
            }
            Err(error) => {
                let now = Instant::now();
                if self
                    .last_read_error
                    .map_or(true, |last| now.duration_since(last) >= Duration::from_secs(30))
                {
                    crate::log_error!("[wetype-paste] 读取剪贴板失败: {error:#}");
                    self.last_read_error = Some(now);
                }
                LocalChange::ReadError
            }
        }
    }

    /// 本机出现新的复制动作时，旧的待写入远端消息作废：把它转为待确认，
    /// 让服务端游标前进，避免下次重启又收到旧内容。
    fn supersede_pending_remote(&mut self) {
        let Some(received) = self.pending_remote.take() else {
            return;
        };
        if self.pending_ack.is_some() {
            crate::log_error!(
                "[wetype-paste] 内部状态异常：已有待确认消息，丢弃远端版本 {}",
                received.id.version()
            );
            return;
        }
        self.pending_ack = Some(PendingAck {
            id: received.id,
            attempts: 0,
            next_at: Instant::now(),
        });
    }
}

pub async fn run(
    client: Client,
    backend: Backend,
    options: SyncOptions,
    control: PathBuf,
) -> Result<()> {
    if options.local_interval.is_zero() || options.poll_interval.is_zero() {
        bail!("轮询间隔必须大于 0");
    }
    let notify = Arc::new(Notify::new());
    let initial_check = check_paired(&client).await;
    let initial_paired = initial_check.unwrap_or(false);
    let paired = Arc::new(AtomicBool::new(initial_paired));
    let state_dir = control
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let shared = Shared {
        client: client.clone(),
        notify: notify.clone(),
        paired: paired.clone(),
        backend,
        bridge: Arc::new(tokio::sync::Mutex::new(None)),
        state_dir: state_dir.clone(),
        bridge_allowed: Arc::new(AtomicBool::new(options.bridge)),
        shutdown: Arc::new(Notify::new()),
    };
    spawn_control(&control, shared.clone())?;
    crate::log_info!(
        "[wetype-paste] 控制通道: {}（wetype-paste sync-now 立即同步）",
        control.display()
    );

    if options.bridge && bridge::load_config(&state_dir).enabled {
        if let Err(error) = start_phone_bridge(&shared).await {
            crate::log_error!("手机桥接启动失败: {error:#}");
        }
    }

    let silent_usr1 = wait_usr1();
    tokio::pin!(silent_usr1);
    let silent_term = wait_terminate();
    tokio::pin!(silent_term);

    let (initial, initial_read_failed) = match clipboard::read_text(backend).await {
        Ok(text) => (text, false),
        Err(error) => {
            crate::log_error!("[wetype-paste] 初始读取剪贴板失败: {error:#}");
            (None, true)
        }
    };
    let mut state = SyncState::new(initial);
    state.baseline_pending = initial_read_failed;
    if initial_check.is_some() {
        state.paired_checked_at = Some(Instant::now());
    }
    if initial_paired {
        crate::log_info!("[wetype-paste] 已配对，开始监听剪贴板。");
    } else {
        crate::log_info!(
            "[wetype-paste] 尚未配对：手机显示配对码时运行 `wetype-paste pair CODE`；\
             或运行 `wetype-paste code` 由本机出码并在手机微信输入法中输入。"
        );
    }
    if options.send_current {
        if let Some(text) = state.last_known.clone() {
            state.queue_local(&text);
        }
    }
    if state.pending_send.is_some() && shared.paired.load(Ordering::Acquire) {
        attempt_pending_send(&mut state, &shared).await;
    }

    let mut local_tick = interval(options.local_interval);
    local_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut poll_tick = interval(options.poll_interval);
    poll_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    crate::log_info!(
        "[wetype-paste] 本地轮询 {} ms，远端轮询 {} 秒",
        options.local_interval.as_millis(),
        options.poll_interval.as_secs()
    );

    // 推送通道只用于更早发现绑定/解绑类事件；剪贴板仍由本机主动拉取。
    let (push_tx, mut push_rx) = mpsc::channel::<u32>(8);
    tokio::spawn(notify_loop(client.clone(), push_tx));

    loop {
        tokio::select! {
            _ = local_tick.tick() => {
                maintain(&mut state, &shared, backend).await;
            }
            _ = poll_tick.tick() => {
                poll_remote_step(&mut state, &shared, backend).await;
            }
            _ = notify.notified() => {
                crate::log_info!("[wetype-paste] 手动触发同步");
                poll_remote_step(&mut state, &shared, backend).await;
            }
            _ = &mut silent_usr1 => {
                crate::log_info!("[wetype-paste] 收到 SIGUSR1，立即同步");
                poll_remote_step(&mut state, &shared, backend).await;
            }
            Some(event_type) = push_rx.recv() => {
                crate::log_info!("[wetype-paste] 服务端推送 event_type={event_type}，立即检查配对并拉取剪贴板");
                state.paired_checked_at = None;
                poll_remote_step(&mut state, &shared, backend).await;
            }
            _ = shared.shutdown.notified() => {
                crate::log_info!("[wetype-paste] 收到停止指令");
                break;
            }
            _ = tokio::signal::ctrl_c() => {
                crate::log_info!("[wetype-paste] 收到退出信号");
                break;
            }
            _ = &mut silent_term => {
                crate::log_info!("[wetype-paste] 收到退出信号");
                break;
            }
        }
    }
    if let Some(handle) = shared.bridge.lock().await.take() {
        handle.shutdown();
    }
    #[cfg(unix)]
    let _ = std::fs::remove_file(control);
    #[cfg(not(unix))]
    let _ = control;
    Ok(())
}

#[cfg(unix)]
async fn wait_usr1() {
    use tokio::signal::unix::{signal, SignalKind};
    match signal(SignalKind::user_defined1()) {
        Ok(mut stream) => {
            stream.recv().await;
        }
        Err(_) => std::future::pending::<()>().await,
    }
}

#[cfg(not(unix))]
async fn wait_usr1() {
    std::future::pending::<()>().await
}

#[cfg(unix)]
async fn wait_terminate() {
    use tokio::signal::unix::{signal, SignalKind};
    match signal(SignalKind::terminate()) {
        Ok(mut stream) => {
            stream.recv().await;
        }
        Err(_) => std::future::pending::<()>().await,
    }
}

#[cfg(not(unix))]
async fn wait_terminate() {
    std::future::pending::<()>().await
}

/// 处理待发送、待确认和待写入的远端消息，不主动拉取新内容。
/// 返回本次是否观察到本机剪贴板出现新的变化。
async fn maintain(state: &mut SyncState, shared: &Shared, backend: Backend) -> LocalChange {
    let paired = shared.paired.load(Ordering::Acquire);
    let change = state.observe_local(backend, paired).await;
    if matches!(change, LocalChange::Text | LocalChange::Empty) {
        state.supersede_pending_remote();
    }
    if change == LocalChange::Text {
        push_to_phone(shared, state.last_known.as_deref()).await;
    }
    retry_pending_ack(state, &shared.client).await;
    if state.pending_remote.is_some() {
        retry_pending_remote(state, shared, backend).await;
    }
    if state.pending_remote.is_none() {
        attempt_pending_send(state, shared).await;
    }
    change
}

async fn push_to_phone(shared: &Shared, text: Option<&str>) {
    let Some(text) = text else {
        return;
    };
    let handle = shared.bridge.lock().await.clone();
    if let Some(handle) = handle {
        handle.push_pc_clipboard(text);
    }
}

/// 启动（或复用）局域网手机桥接，并打印可扫码的加入地址。
async fn start_phone_bridge(shared: &Shared) -> Result<BridgeHandle> {
    let mut guard = shared.bridge.lock().await;
    if let Some(handle) = guard.as_ref() {
        return Ok(handle.clone());
    }
    let backend = shared.backend;
    let notify = shared.notify.clone();
    let sink: bridge::PhoneSink = Arc::new(move |text: String| {
        let notify = notify.clone();
        Box::pin(async move {
            clipboard::write_text(backend, &text)
                .await
                .map_err(|error| format!("{error:#}"))?;
            notify.notify_one();
            Ok(())
        })
    });
    let handle = bridge::start(
        shared.client.clone(),
        shared.notify.clone(),
        sink,
        BridgeOptions::for_state(&shared.state_dir),
    )
    .await?;
    let info = handle.info();
    crate::log_info!(
        "[wetype-paste] 手机桥接已启动: {}（手机需在同一局域网；自签名证书首次访问需手动信任）",
        info.join_url
    );
    if !info.qr.is_empty() {
        crate::log_info!("[wetype-paste] 扫描二维码在手机浏览器打开（或手动输入上面的地址）:\n{}", info.qr);
    }
    if let Ok(Some(text)) = clipboard::read_text(shared.backend).await {
        handle.push_pc_clipboard(&text);
    }
    *guard = Some(handle.clone());
    Ok(handle)
}

async fn retry_pending_ack(state: &mut SyncState, client: &Client) {
    let Some(pending) = state.pending_ack.as_ref() else {
        return;
    };
    if Instant::now() < pending.next_at {
        return;
    }
    let id = pending.id.clone();
    match client.acknowledge(id).await {
        Ok(()) => {
            if let Some(pending) = state.pending_ack.take() {
                if pending.attempts > 0 {
                    crate::log_info!(
                        "[wetype-paste] 已确认剪贴板版本 {}",
                        pending.id.version()
                    );
                }
            }
        }
        Err(error) => {
            let attempts = match state.pending_ack.as_mut() {
                Some(pending) => {
                    pending.attempts += 1;
                    pending.next_at = Instant::now() + retry_delay(pending.attempts);
                    pending.attempts
                }
                None => return,
            };
            if attempts <= 2 || attempts % 10 == 0 {
                crate::log_error!(
                    "[wetype-paste] 确认接收失败（第 {attempts} 次，稍后重试）: {error:#}"
                );
            }
        }
    }
}

async fn retry_pending_remote(state: &mut SyncState, shared: &Shared, backend: Backend) {
    let Some(received) = state.pending_remote.clone() else {
        return;
    };
    let change = state.observe_local(backend, true).await;
    if change == LocalChange::ReadError {
        // 无法确认本机剪贴板现状时不要贸然覆盖，保留消息下一轮再试。
        return;
    }
    if matches!(change, LocalChange::Text | LocalChange::Empty) {
        if let ClipboardContent::Text(text) = &received.content {
            if state.last_known.as_ref() == Some(text) {
                state.pending_remote = None;
                state.pending_send = None;
                state.remote_write_failures = 0;
                state.remote_write_next_at = Instant::now();
                state.pending_ack = Some(PendingAck {
                    id: received.id,
                    attempts: 0,
                    next_at: Instant::now(),
                });
                retry_pending_ack(state, &shared.client).await;
                return;
            }
        }
        state.supersede_pending_remote();
        return;
    }
    if Instant::now() < state.remote_write_next_at {
        return;
    }

    match received.content.clone() {
        ClipboardContent::Text(text) => {
            if state.last_known.as_ref() == Some(&text) {
                state.pending_remote = None;
                state.pending_send = None;
                state.remote_write_failures = 0;
                state.remote_write_next_at = Instant::now();
                state.pending_ack = Some(PendingAck {
                    id: received.id,
                    attempts: 0,
                    next_at: Instant::now(),
                });
                crate::log_info!(
                    "[wetype-paste] 收到来自 {} 的文本（与本地剪贴板相同）",
                    received.source.name
                );
                retry_pending_ack(state, &shared.client).await;
                return;
            }
            match clipboard::write_text(backend, &text).await {
                Ok(()) => {
                    state.remote_write_failures = 0;
                    state.remote_write_next_at = Instant::now();
                    state.last_known = Some(text.clone());
                    state.pending_send = None;
                    state.pending_remote = None;
                    state.pending_ack = Some(PendingAck {
                        id: received.id,
                        attempts: 0,
                        next_at: Instant::now(),
                    });
                    crate::log_info!(
                        "[wetype-paste] 已接收来自 {} 的文本（{} 字符）",
                        received.source.name,
                        text.chars().count()
                    );
                    retry_pending_ack(state, &shared.client).await;
                }
                Err(error) => {
                    state.remote_write_failures += 1;
                    let attempts = state.remote_write_failures;
                    state.remote_write_next_at = Instant::now() + retry_delay(attempts);
                    if attempts <= 2 || attempts % 10 == 0 {
                        crate::log_error!(
                            "[wetype-paste] 写入剪贴板失败（第 {attempts} 次，稍后重试，未确认消息）: {error:#}"
                        );
                    }
                }
            }
        }
        ClipboardContent::Image(image) => {
            crate::log_info!(
                "[wetype-paste] 收到图片 {} 字节，当前版本仅同步文本，已跳过",
                image.bytes
            );
            state.pending_remote = None;
            state.remote_write_failures = 0;
            state.remote_write_next_at = Instant::now();
            state.pending_ack = Some(PendingAck {
                id: received.id,
                attempts: 0,
                next_at: Instant::now(),
            });
            retry_pending_ack(state, &shared.client).await;
        }
    }
}

async fn attempt_pending_send(state: &mut SyncState, shared: &Shared) {
    let Some(pending) = state.pending_send.as_ref() else {
        return;
    };
    if !shared.paired.load(Ordering::Acquire) {
        return;
    }
    if Instant::now() < pending.next_at {
        return;
    }
    let text = pending.text.clone();
    match shared.client.send_text(&text).await {
        Ok(receipt) => {
            state.pending_send = None;
            crate::log_info!(
                "[wetype-paste] 已发送 {} 字符（group {} version {}）",
                text.chars().count(),
                receipt.group,
                receipt.version
            );
        }
        Err(SdkError::OutcomeUnknown) => {
            state.pending_send = None;
            crate::log_error!(
                "[wetype-paste] 发送结果未知，按协议约定不自动重试；如手机未收到，请在电脑上重新复制一次"
            );
        }
        Err(error) => {
            if matches!(&error, SdkError::NotPaired) {
                shared.paired.store(false, Ordering::Release);
            }
            let Some(pending) = state.pending_send.as_mut() else {
                return;
            };
            pending.attempts += 1;
            let attempts = pending.attempts;
            pending.next_at = Instant::now() + retry_delay(attempts);
            if matches!(&error, SdkError::NotPaired) {
                // 恢复配对后应立即重试，而不是等待上一轮退避。
                pending.next_at = Instant::now();
            }
            if attempts <= 2 || attempts % 10 == 0 {
                crate::log_error!(
                    "[wetype-paste] 发送剪贴板失败（第 {attempts} 次，稍后重试）: {error:#}"
                );
            }
        }
    }
}

async fn poll_remote_step(state: &mut SyncState, shared: &Shared, backend: Backend) {
    let changed = maintain(state, shared, backend).await;
    if state.pending_remote.is_some() || state.pending_ack.is_some() {
        return;
    }
    if matches!(changed, LocalChange::Text | LocalChange::Empty) {
        // 本机刚发生新的复制动作，这一轮先不应用远端内容，避免覆盖。
        return;
    }
    if changed == LocalChange::ReadError {
        // 读不到本机剪贴板时先不拉取，避免拿到消息后无法安全落盘。
        return;
    }
    refresh_pairing(state, shared).await;
    if !shared.paired.load(Ordering::Acquire) {
        return;
    }
    match shared.client.poll_clipboard_once().await {
        Ok(Some(received)) => {
            state.remote_failures = 0;
            // 拉取期间用户可能刚复制了新内容：应用前再确认一次，避免覆盖。
            let change = state.observe_local(backend, true).await;
            if matches!(change, LocalChange::Text | LocalChange::Empty) {
                if let ClipboardContent::Text(text) = &received.content {
                    if state.last_known.as_ref() == Some(text) {
                        state.pending_send = None;
                    }
                }
                state.pending_ack = Some(PendingAck {
                    id: received.id,
                    attempts: 0,
                    next_at: Instant::now(),
                });
                retry_pending_ack(state, &shared.client).await;
                attempt_pending_send(state, shared).await;
                return;
            }
            state.remote_write_failures = 0;
            state.remote_write_next_at = Instant::now();
            state.pending_remote = Some(received);
            retry_pending_remote(state, shared, backend).await;
            if state.pending_remote.is_none() {
                attempt_pending_send(state, shared).await;
            }
        }
        Ok(None) => {
            state.remote_failures = 0;
        }
        Err(error) => {
            state.remote_failures += 1;
            let failures = state.remote_failures;
            if failures <= 2 || failures % 10 == 0 {
                crate::log_error!("[wetype-paste] 拉取远端剪贴板失败（第 {failures} 次）: {error:#}");
            }
            if matches!(&error, SdkError::NotPaired) {
                shared.paired.store(false, Ordering::Release);
            }
            if failures % 5 == 0 {
                crate::log_error!("[wetype-paste] 重新建立会话");
                if let Err(error) = shared.client.reconnect().await {
                    crate::log_error!("[wetype-paste] 会话重建失败: {error:#}");
                }
            }
        }
    }
}

/// 设备组存在且至少包含另一台设备才算已配对。
async fn check_paired(client: &Client) -> Option<bool> {
    let local = match client.local_device().await {
        Ok(local) => local,
        Err(error) => {
            crate::log_error!("[wetype-paste] 查询本机失败: {error:#}");
            return None;
        }
    };
    match client.devices().await {
        Ok(devices) => Some(devices.iter().any(|device| device.uin != local.uin)),
        Err(error) => {
            crate::log_error!("[wetype-paste] 查询设备组失败: {error:#}");
            None
        }
    }
}

async fn refresh_pairing(state: &mut SyncState, shared: &Shared) {
    let due = state
        .paired_checked_at
        .map_or(true, |checked| checked.elapsed() >= PAIRING_RECHECK_INTERVAL);
    if !due {
        return;
    }
    state.paired_checked_at = Some(Instant::now());
    let before = shared.paired.load(Ordering::Acquire);
    if let Some(paired) = check_paired(&shared.client).await {
        shared.paired.store(paired, Ordering::Release);
        if paired {
            if !before {
                crate::log_info!("[wetype-paste] 检测到已配对，开始同步剪贴板。");
                if let Some(pending) = state.pending_send.as_mut() {
                    pending.next_at = Instant::now();
                }
            }
        } else {
            state.pending_send = None;
            state.pending_remote = None;
            state.pending_ack = None;
            if before {
                crate::log_info!("[wetype-paste] 检测到设备组已解绑。");
            }
        }
    }
}

async fn notify_loop(client: Client, events: mpsc::Sender<u32>) {
    let mut backoff = Duration::from_secs(5);
    loop {
        match client.open_notify_channel().await {
            Ok(mut channel) => {
                crate::log_info!("[wetype-paste] 推送通道已连接");
                backoff = Duration::from_secs(5);
                loop {
                    match channel.next_event().await {
                        Ok(NotifyEvent::Push { event_type, .. }) => {
                            if events.send(event_type).await.is_err() {
                                return;
                            }
                        }
                        Ok(NotifyEvent::Idle) => {}
                        Ok(NotifyEvent::Closed) => {
                            crate::log_info!("[wetype-paste] 推送通道关闭，准备重连");
                            break;
                        }
                        Err(error) => {
                            crate::log_error!("[wetype-paste] 推送通道错误: {error:#}");
                            break;
                        }
                    }
                }
            }
            Err(error) => {
                crate::log_error!("[wetype-paste] 推送通道连接失败: {error:#}");
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(120));
    }
}

/// 控制通道支持 `sync`、`devices`、`status`、`unbind <uin>`、`pair <code>`、
/// `phone [json]`、`phones [revoke <id>]`、`shutdown`，以及流式的 `code [yes]`。
fn spawn_control(path: &Path, shared: Shared) -> Result<()> {
    let server = ControlServer::bind(path)?;
    tokio::spawn(async move {
        loop {
            let Ok(mut stream) = server.accept().await else {
                continue;
            };
            let shared = shared.clone();
            tokio::spawn(async move {
                let command = match ipc::read_line(&mut stream).await {
                    Ok(line) => line,
                    Err(error) => {
                        let _ = ipc::write_all(&mut stream, format!("err {error}\n").as_bytes()).await;
                        return;
                    }
                };
                let command = command.trim();
                if command == "code" || command.starts_with("code ") {
                    let auto_yes = command.trim_start_matches("code").trim() == "yes";
                    control_code(&mut stream, &shared, auto_yes).await;
                    return;
                }
                let reply = handle_control(command, &shared).await;
                let _ = ipc::write_all(&mut stream, reply.as_bytes()).await;
            });
        }
    });
    Ok(())
}

async fn ipc_send_json(stream: &mut ipc::BoxStream, value: serde_json::Value) {
    let line = format!("{value}\n");
    let _ = ipc::write_all(stream, line.as_bytes()).await;
}

/// `wetype-paste code` 经控制通道出码：把配对码和确认请求逐行发给 CLI。
async fn control_code(stream: &mut ipc::BoxStream, shared: &Shared, auto_yes: bool) {
    use wx_ime_sdk::PairingUpdate;
    let mut session = match shared.client.request_pairing_code().await {
        Ok(session) => session,
        Err(error) => {
            ipc_send_json(
                stream,
                serde_json::json!({ "event": "error", "message": format!("生成配对码失败: {error:#}") }),
            )
            .await;
            return;
        }
    };
    let code = session
        .code()
        .map(|code| code.expose().to_string())
        .unwrap_or_default();
    ipc_send_json(stream, serde_json::json!({ "event": "code", "code": code })).await;
    loop {
        match session.next_update().await {
            Ok(PairingUpdate::AwaitingPeer) => {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Ok(PairingUpdate::Paired { peer, .. }) => {
                shared.paired.store(true, Ordering::Release);
                shared.notify.notify_one();
                ipc_send_json(
                    stream,
                    serde_json::json!({
                        "event": "paired",
                        "peer": { "uin": peer.uin.unwrap_or(0), "name": peer.name, "platform": peer.platform },
                    }),
                )
                .await;
                return;
            }
            Ok(PairingUpdate::ConfirmationRequired {
                peer_name,
                peer_platform,
            }) => {
                if !auto_yes {
                    ipc_send_json(
                        stream,
                        serde_json::json!({
                            "event": "confirm",
                            "peer_name": peer_name,
                            "peer_platform": peer_platform,
                        }),
                    )
                    .await;
                    let reply = match ipc::read_line(stream).await {
                        Ok(line) => line,
                        Err(_) => {
                            let _ = session.cancel().await;
                            return;
                        }
                    };
                    if reply.trim() != "yes" {
                        let _ = session.cancel().await;
                        ipc_send_json(stream, serde_json::json!({ "event": "cancelled" })).await;
                        return;
                    }
                }
                if let Err(error) = session.confirm().await {
                    ipc_send_json(
                        stream,
                        serde_json::json!({ "event": "error", "message": format!("确认配对失败: {error:#}") }),
                    )
                    .await;
                    return;
                }
            }
            Ok(PairingUpdate::Expired) => {
                ipc_send_json(stream, serde_json::json!({ "event": "expired" })).await;
                return;
            }
            Ok(PairingUpdate::CodeUnavailable) => {
                ipc_send_json(stream, serde_json::json!({ "event": "code_unavailable" })).await;
                return;
            }
            Ok(PairingUpdate::Cancelled) => {
                ipc_send_json(stream, serde_json::json!({ "event": "cancelled" })).await;
                return;
            }
            Err(error) => {
                ipc_send_json(
                    stream,
                    serde_json::json!({ "event": "error", "message": format!("配对失败: {error:#}") }),
                )
                .await;
                return;
            }
        }
    }
}

async fn handle_control(command: &str, shared: &Shared) -> String {
    match command {
        "sync" => {
            shared.notify.notify_one();
            "ok\n".to_string()
        }
        "devices" => control_devices(&shared.client).await,
        "status" => control_status(shared).await,
        "shutdown" => {
            shared.shutdown.notify_one();
            "ok\n".to_string()
        }
        "phones" => control_phones(shared).await,
        other => {
            if let Some(value) = other.strip_prefix("unbind ") {
                match value.trim().parse::<u64>() {
                    Ok(uin) => control_unbind(shared, uin).await,
                    Err(_) => "err --peer 需要是数字 Uin\n".to_string(),
                }
            } else if let Some(code) = other.strip_prefix("pair ") {
                control_pair(shared, code.trim()).await
            } else if other == "phone" || other.starts_with("phone ") {
                let opts = other.trim_start_matches("phone").trim();
                control_phone(shared, opts).await
            } else if let Some(id) = other.strip_prefix("phones revoke ") {
                control_revoke_phone(shared, id.trim()).await
            } else {
                "err 未知命令\n".to_string()
            }
        }
    }
}

async fn bridge_snapshot(shared: &Shared) -> Option<BridgeSnapshot> {
    let handle = shared.bridge.lock().await.clone();
    handle.map(|handle| handle.snapshot())
}

async fn control_phone(shared: &Shared, opts_json: &str) -> String {
    let mut config = bridge::load_config(&shared.state_dir);
    let opts: serde_json::Value = if opts_json.is_empty() {
        serde_json::Value::Null
    } else {
        match serde_json::from_str(opts_json) {
            Ok(value) => value,
            Err(_) => serde_json::Value::Null,
        }
    };
    if let Some(no_tls) = opts.get("no_tls").and_then(|value| value.as_bool()) {
        config.no_tls = no_tls;
    }
    if let Some(host) = opts.get("host").and_then(|value| value.as_str()) {
        config.host = if host.is_empty() {
            None
        } else {
            Some(host.to_string())
        };
    }
    if let Some(port) = opts.get("port").and_then(|value| value.as_u64()) {
        if port <= u16::MAX as u64 {
            config.port = port as u16;
        }
    }
    let rotate = opts
        .get("rotate")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let existing = shared.bridge.lock().await.clone();
    if let Some(handle) = existing {
        if rotate {
            handle.rotate_token().await;
        }
        let snapshot = handle.snapshot();
        return format!("{}\n", serde_json::to_value(&snapshot).unwrap_or_default());
    }
    if !shared.bridge_allowed.load(Ordering::Acquire) {
        return "err 守护进程以 --no-bridge 启动，手机桥接被禁用；去掉该参数后重启服务\n".to_string();
    }
    config.enabled = true;
    if let Err(error) = bridge::save_config(&shared.state_dir, &config) {
        return format!("err 保存桥接配置失败: {error:#}\n");
    }
    match start_phone_bridge(shared).await {
        Ok(handle) => {
            let snapshot = handle.snapshot();
            format!("{}\n", serde_json::to_value(&snapshot).unwrap_or_default())
        }
        Err(error) => format!("err 启动手机桥接失败: {error:#}\n"),
    }
}

async fn control_phones(shared: &Shared) -> String {
    let handle = shared.bridge.lock().await.clone();
    match handle {
        Some(handle) => {
            let snapshot = handle.snapshot();
            format!(
                "{}\n",
                serde_json::json!({ "running": true, "url": snapshot.url, "phones": snapshot.phones })
            )
        }
        None => format!("{}\n", serde_json::json!({ "running": false, "phones": [] })),
    }
}

async fn control_revoke_phone(shared: &Shared, id: &str) -> String {
    let handle = shared.bridge.lock().await.clone();
    let Some(handle) = handle else {
        return "err 手机桥接未启动\n".to_string();
    };
    if handle.revoke(id).await {
        "ok\n".to_string()
    } else {
        format!("err 未找到手机 {id}\n")
    }
}

async fn control_devices(client: &Client) -> String {
    let (local, devices) = match (client.local_device().await, client.devices().await) {
        (Ok(local), Ok(devices)) => (local, devices),
        (Err(error), _) | (_, Err(error)) => return format!("err 查询设备失败: {error}\n"),
    };
    let peers: Vec<serde_json::Value> = devices
        .iter()
        .filter(|device| device.uin != local.uin)
        .map(|device| {
            serde_json::json!({
                "uin": device.uin,
                "name": device.name,
                "platform": device.platform,
                "supports_file_transfer": device.supports_file_transfer,
            })
        })
        .collect();
    let payload = serde_json::json!({
        "local": { "uin": local.uin, "name": local.name },
        "devices": peers,
    });
    format!("{payload}\n")
}

async fn control_bridge_json(shared: &Shared) -> serde_json::Value {
    match bridge_snapshot(shared).await {
        Some(snapshot) => serde_json::json!({
            "running": true,
            "url": snapshot.url,
            "tls": snapshot.tls,
            "phones": snapshot.phones.len(),
        }),
        None => serde_json::json!({ "running": false, "phones": 0 }),
    }
}

async fn control_status(shared: &Shared) -> String {
    let client = &shared.client;
    let local = match client.local_device().await {
        Ok(local) => local,
        Err(error) => return format!("err 查询本机失败: {error}\n"),
    };
    let paired = match check_paired(client).await {
        Some(paired) => {
            shared.paired.store(paired, Ordering::Release);
            paired
        }
        None => shared.paired.load(Ordering::Acquire),
    };
    let bridge = control_bridge_json(shared).await;
    if !paired {
        let payload = serde_json::json!({
            "local": { "uin": local.uin, "name": local.name },
            "paired": false,
            "bridge": bridge,
        });
        return format!("{payload}\n");
    }
    let info = match client.inspect_clipboard().await {
        Ok(info) => info,
        Err(SdkError::NotPaired) => {
            let payload = serde_json::json!({
                "local": { "uin": local.uin, "name": local.name },
                "paired": false,
                "bridge": bridge,
            });
            return format!("{payload}\n");
        }
        Err(error) => return format!("err 查询剪贴板状态失败: {error}\n"),
    };
    let payload = serde_json::json!({
        "local": { "uin": local.uin, "name": local.name },
        "paired": true,
        "bridge": bridge,
        "clipboard": {
            "has_message": info.has_message,
            "version": info.version,
            "kind": info.kind,
            "from_uin": info.from_uin,
            "already_consumed": info.already_consumed,
            "expired": info.expired,
        },
    });
    format!("{payload}\n")
}

async fn control_unbind(shared: &Shared, uin: u64) -> String {
    if let Err(error) = shared.client.unbind(uin).await {
        return format!("err 解绑失败: {error}\n");
    }
    match shared.client.devices().await {
        Ok(devices) if devices.iter().any(|device| device.uin == uin) => {
            return format!("err 服务端仍返回 Uin {uin}，解绑未生效\n");
        }
        Ok(_) => {}
        Err(error) => return format!("err 解绑后复核失败: {error}\n"),
    }
    if let Some(paired) = check_paired(&shared.client).await {
        shared.paired.store(paired, Ordering::Release);
    }
    shared.notify.notify_one();
    "ok\n".to_string()
}

/// 让常驻进程替 CLI 加入配对码：六位码由手机微信输入法显示，对方确认后返回结果。
async fn control_pair(shared: &Shared, code: &str) -> String {
    let code = match PairingCode::parse(code.to_string()) {
        Ok(code) => code,
        Err(_) => return "err 配对码必须是六位数字\n".to_string(),
    };
    let mut session = match shared.client.join(code).await {
        Ok(session) => session,
        Err(error) => return format!("err 提交配对码失败: {error}\n"),
    };
    match session.wait().await {
        Ok((_, peer)) => {
            shared.paired.store(true, Ordering::Release);
            shared.notify.notify_one();
            let payload = serde_json::json!({
                "peer": { "uin": peer.uin.unwrap_or(0), "name": peer.name },
            });
            format!("{payload}\n")
        }
        Err(error) => format!("err 配对失败: {error}\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outgoing_text_limits() {
        assert_eq!(classify_outgoing(""), Outgoing::Empty);
        assert_eq!(classify_outgoing("hello"), Outgoing::Send);
        assert_eq!(classify_outgoing(&"x".repeat(MAX_TEXT_BYTES)), Outgoing::Send);
        assert_eq!(
            classify_outgoing(&"x".repeat(MAX_TEXT_BYTES + 1)),
            Outgoing::TooLarge
        );
    }

    #[test]
    fn retry_backoff_is_bounded() {
        assert_eq!(retry_delay(1), Duration::from_secs(2));
        assert_eq!(retry_delay(2), Duration::from_secs(4));
        assert_eq!(retry_delay(3), Duration::from_secs(8));
        assert_eq!(retry_delay(4), Duration::from_secs(16));
        assert_eq!(retry_delay(5), Duration::from_secs(30));
        assert_eq!(retry_delay(6), Duration::from_secs(60));
        assert_eq!(retry_delay(100), Duration::from_secs(60));
    }

    #[test]
    fn queue_local_replaces_and_clears_pending() {
        let mut state = SyncState::new(None);
        state.queue_local("first");
        assert_eq!(state.pending_send.as_ref().unwrap().text, "first");
        state.queue_local("second");
        let pending = state.pending_send.as_ref().unwrap();
        assert_eq!(pending.text, "second");
        assert_eq!(pending.attempts, 0);

        state.queue_local("");
        assert!(state.pending_send.is_none());

        state.queue_local("small");
        let too_large = "x".repeat(MAX_TEXT_BYTES + 1);
        state.queue_local(&too_large);
        assert!(state.pending_send.is_none());
    }
}
