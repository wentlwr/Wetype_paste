//! The clipboard task serializes local reads, web writes and cloud writes. Network
//! waits stay in a separate future so the LAN bridge and shutdown remain responsive.
mod cloud;
mod local;

use crate::bridge::{self, BridgeHandle, BridgeOptions, BridgeSnapshot};
use crate::ipc::{self, ControlServer};
use crate::platform::clipboard::{self, Backend, Content};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch, Notify};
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
    /// Strictly local operation: no cloud handshake, push connection or polling.
    pub lan_only: bool,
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
    let value: serde_json::Value =
        serde_json::from_str(&raw).with_context(|| format!("解析 {} 失败", identity.display()))?;
    Ok(value
        .get("device_name")
        .and_then(|name| name.as_str())
        .map(str::to_string))
}

pub fn resolve_name(state: &Path, flag: Option<String>) -> Result<String> {
    Ok(stored_device_name(state)?
        .or_else(|| flag.filter(|v| !v.trim().is_empty()))
        .unwrap_or_else(crate::platform::default_device_name))
}

fn retry_delay(attempts: u32) -> Duration {
    const DELAYS: [u64; 6] = [2, 4, 8, 16, 30, 60];
    let index = attempts.saturating_sub(1).min(DELAYS.len() as u32 - 1) as usize;
    Duration::from_secs(DELAYS[index])
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Binding {
    group: u64,
    generation: u64,
}
impl Binding {
    fn transition(&mut self, group: u64) {
        self.group = group;
        self.generation = self.generation.wrapping_add(1);
    }
}

#[derive(Clone, Default)]
struct LocalCopy {
    binding: Binding,
    revision: u64,
    content: Option<Content>,
}
impl LocalCopy {
    fn replace(tx: &watch::Sender<Self>, binding: Binding, content: Option<Content>) {
        tx.send_modify(|copy| {
            copy.binding = binding;
            copy.revision = copy.revision.wrapping_add(1);
            copy.content = content;
        });
    }
}
struct Guard {
    binding: Binding,
    revision: u64,
    expires: Instant,
}
struct WriteRequest {
    content: Content,
    guard: Option<Guard>,
    reply: oneshot::Sender<Result<(), String>>,
}
type Writer = mpsc::Sender<WriteRequest>;
async fn enqueue(writer: &Writer, content: Content, guard: Option<Guard>) -> Result<(), String> {
    let (reply, wait) = oneshot::channel();
    writer
        .send(WriteRequest { content, guard, reply })
        .await
        .map_err(|_| "同步已停止")?;
    wait.await.map_err(|_| "同步已停止")?
}
struct Shared {
    client: Client,
    name: String,
    uin: AtomicU64,
    online: AtomicBool,
    lan_only: bool,
    notify: Notify,
    refresh: mpsc::Sender<oneshot::Sender<()>>,
    binding: watch::Sender<Binding>,
    backend: Backend,
    writer: Writer,
    bridge: tokio::sync::Mutex<Option<BridgeHandle>>,
    state_dir: PathBuf,
    bridge_allowed: bool,
    shutdown: Notify,
}
impl Shared {
    fn binding(&self) -> Binding {
        *self.binding.borrow()
    }
    fn invalidate_group(&self) {
        self.binding.send_modify(|b| b.transition(0));
        self.notify.notify_one();
    }
    fn cloud_error(&self) -> Option<&'static str> {
        if self.lan_only {
            Some("当前为 --lan-only 纯局域网模式，设备组功能已关闭")
        } else if !self.online.load(Ordering::Acquire) {
            self.notify.notify_one();
            Some("设备组服务连接中或暂时离线，请稍后重试")
        } else {
            None
        }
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
    let device = client.local_device().await?;
    let (writer, writes) = mpsc::channel(8);
    let (refresh, refreshes) = mpsc::channel(8);
    let (copies, changes) = watch::channel(LocalCopy::default());
    let shared = Arc::new(Shared {
        client,
        backend,
        name: device.name,
        uin: AtomicU64::new(device.uin),
        state_dir: control
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf(),
        writer,
        lan_only: options.lan_only,
        online: AtomicBool::new(false),
        notify: Notify::new(),
        refresh,
        binding: watch::channel(Binding::default()).0,
        bridge: tokio::sync::Mutex::new(None),
        bridge_allowed: options.bridge,
        shutdown: Notify::new(),
    });
    // Register before advertising readiness, including during bridge startup.
    #[cfg(unix)]
    let mut usr1 = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1())
        .context("注册 SIGUSR1 失败")?;
    spawn_control(&control, shared.clone())?;
    crate::log_info!("[wetype-paste] 控制通道: {}", control.display());
    if options.bridge && bridge::load_config(&shared.state_dir).enabled {
        if let Err(e) = start_phone_bridge(&shared, None).await {
            crate::log_error!("[wetype-paste] 手机桥接启动失败: {e:#}");
        }
    }
    if options.lan_only {
        crate::log_info!("[wetype-paste] 纯局域网模式");
    }
    tokio::select! {
        _ = local::run(&shared, &options, copies, writes, refreshes) => {},
        _ = cloud::run(&shared, changes, options.poll_interval), if !options.lan_only => {},
        _ = async {
            #[cfg(unix)]
            while usr1.recv().await.is_some() {
                shared.notify.notify_one();
            }
            std::future::pending::<()>().await
        } => {},
        _ = shared.shutdown.notified() => {},
        _ = tokio::signal::ctrl_c() => {},
        _ = wait_terminate() => {},
    }
    if let Some(handle) = shared.bridge.lock().await.take() {
        handle.shutdown_and_wait().await;
    }
    #[cfg(unix)]
    let _ = std::fs::remove_file(control);
    Ok(())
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

#[derive(serde::Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct PhoneOptions {
    host: Option<String>,
    port: Option<u16>,
    no_tls: Option<bool>,
    rotate: bool,
    stop: bool,
}

async fn start_phone_bridge(
    shared: &Shared,
    request: Option<PhoneOptions>,
) -> Result<BridgeHandle> {
    if !shared.bridge_allowed {
        bail!("守护进程以 --no-bridge 启动，手机桥接被禁用");
    }
    let mut running = shared.bridge.lock().await;
    let mut config = bridge::load_config(&shared.state_dir);
    let explicit = request.is_some();
    let opts = request.unwrap_or_default();
    if let Some(handle) = running.as_ref().filter(|h| h.snapshot().running) {
        if !handle.matches_listener(opts.host.as_deref(), opts.port, opts.no_tls) {
            bail!("手机桥接已运行，修改协议、地址或端口前请先执行 wetype-paste phone --stop");
        }
        if opts.rotate {
            handle.rotate_token().await;
        }
        return Ok(handle.clone());
    }
    if let Some(host) = opts.host {
        config.host = (!host.is_empty()).then_some(host);
    }
    if let Some(port) = opts.port {
        config.port = port;
    }
    config.enabled = true;
    let settings = BridgeOptions {
        state_dir: shared.state_dir.clone(),
        host: config.host.clone(),
        port: config.port,
        no_tls: opts.no_tls.unwrap_or(false),
        tls_cert: config.tls_cert.clone(),
        tls_key: config.tls_key.clone(),
    };
    let writer = shared.writer.clone();
    let sink: bridge::PhoneSink = Arc::new(move |text| {
        let writer = writer.clone();
        Box::pin(async move { enqueue(&writer, text.into(), None).await })
    });
    let handle = bridge::start_with_refresh(
        shared.name.clone(),
        bridge::Refresh::BeforeReplay(shared.refresh.clone()),
        sink,
        settings,
    )
    .await?;
    if explicit {
        if let Err(error) = bridge::save_config(&shared.state_dir, &config) {
            handle.shutdown_and_wait().await;
            return Err(error).context("保存桥接配置失败");
        }
    }
    crate::log_info!("[wetype-paste] 手机桥接已启动: {}", handle.info().url);
    *running = Some(handle.clone());
    Ok(handle)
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
fn spawn_control(path: &Path, shared: Arc<Shared>) -> Result<()> {
    let server = ControlServer::bind(path)?;
    tokio::spawn(async move {
        loop {
            let Ok(mut stream) = server.accept().await else {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            let shared = shared.clone();
            tokio::spawn(async move {
                let command = match ipc::read_line(&mut stream).await {
                    Ok(line) => line,
                    Err(error) => {
                        let _ =
                            ipc::write_all(&mut stream, format!("err {error}\n").as_bytes()).await;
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
                if command == "shutdown" {
                    shared.shutdown.notify_one();
                }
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
    if let Some(message) = shared.cloud_error() {
        ipc_send_json(
            stream,
            serde_json::json!({"event":"error","message": message}),
        )
        .await;
        return;
    }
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
                shared.invalidate_group();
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
    if matches!(command, "devices" | "sync")
        || command.starts_with("pair ")
        || command.starts_with("unbind ")
    {
        if let Some(message) = shared.cloud_error() {
            return format!("err {message}\n");
        }
    }
    match command {
        "sync" => {
            shared.notify.notify_one();
            "ok\n".to_string()
        }
        "devices" => control_devices(&shared.client).await,
        "status" => control_status(shared).await,
        "shutdown" | "ping" => "ok\n".to_string(),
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
    let opts = if opts_json.is_empty() {
        PhoneOptions::default()
    } else {
        match serde_json::from_str(opts_json) {
            Ok(opts) => opts,
            Err(_) => return "err 桥接配置格式错误\n".to_string(),
        }
    };
    if opts.stop {
        let mut running = shared.bridge.lock().await;
        if let Some(handle) = running.take() {
            handle.shutdown_and_wait().await;
        }
        let mut config = bridge::load_config(&shared.state_dir);
        config.enabled = false;
        if let Err(e) = bridge::save_config(&shared.state_dir, &config) {
            return format!("err 桥接已停止，禁用配置未保存: {e}\n");
        }
        return "ok\n".to_string();
    }
    match start_phone_bridge(shared, Some(opts)).await {
        Ok(handle) => format!("{}\n", serde_json::json!(handle.join_snapshot())),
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
        None => format!(
            "{}\n",
            serde_json::json!({ "running": false, "phones": [] })
        ),
    }
}

async fn control_revoke_phone(shared: &Shared, id: &str) -> String {
    let handle = shared.bridge.lock().await.clone();
    let Some(handle) = handle else {
        return "err 手机桥接未启动\n".to_string();
    };
    match handle.revoke(id).await {
        Ok(true) => "ok\n".to_string(),
        Ok(false) => format!("err 未找到手机 {id}\n"),
        Err(error) => format!("err 当前连接已断开，但吊销未能持久化，请重试: {error:#}\n"),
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
    let online = shared.online.load(Ordering::Acquire);
    let binding = shared.binding();
    let mut status = serde_json::json!({
        "running": true, "online": online, "lan_only": shared.lan_only,
        "local": { "uin": shared.uin.load(Ordering::Acquire), "name": shared.name },
        "paired": binding.group != 0, "checked": binding.generation != 0,
        "bridge": control_bridge_json(shared).await,
    });
    if online && binding.group != 0 {
        if let Ok(Ok(info)) =
            tokio::time::timeout(Duration::from_secs(2), shared.client.inspect_clipboard()).await
        {
            status["clipboard"] = serde_json::json!({
                "has_message": info.has_message, "version": info.version,
                "kind": info.kind, "from_uin": info.from_uin,
                "already_consumed": info.already_consumed, "expired": info.expired,
            });
        }
    }
    format!("{status}\n")
}

async fn control_unbind(shared: &Shared, uin: u64) -> String {
    // Invalidate queued transfers even if the unbind reply is lost.
    shared.invalidate_group();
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
    shared.invalidate_group();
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
            shared.invalidate_group();
            let payload = serde_json::json!({
                "peer": { "uin": peer.uin.unwrap_or(0), "name": peer.name },
            });
            format!("{payload}\n")
        }
        Err(error) => format!("err 配对失败: {error}\n"),
    }
}
