//! 模式 B：局域网手机网页桥接。
//!
//! 手机浏览器通过局域网访问电脑上的单页应用（默认自签 HTTPS），
//! 实时收发当前剪贴板文本。无需手机端安装微信输入法。

mod server;
mod state;
mod tls;
mod util;

#[cfg(test)]
mod tests;

use anyhow::{Context, Result};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, Notify};

pub(crate) enum Refresh {
    Notify(Arc<Notify>),
    BeforeReplay(mpsc::Sender<oneshot::Sender<()>>),
}

/// 手机把文本发回电脑时调用：写入系统剪贴板。返回 Err 时页面收到写入失败提示。
pub type PhoneSink =
    Arc<dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send + Sync>;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BridgeConfig {
    pub enabled: bool,
    pub port: u16,
    pub host: Option<String>,
    /// 明文调试仅对当前进程有效，同时忽略旧配置中的 no_tls。
    #[serde(skip_deserializing)]
    pub no_tls: bool,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
}

impl Default for BridgeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 17321,
            host: None,
            no_tls: false,
            tls_cert: None,
            tls_key: None,
        }
    }
}

pub fn config_path(state_dir: &Path) -> PathBuf {
    state_dir.join("bridge.json")
}

pub fn load_config(state_dir: &Path) -> BridgeConfig {
    std::fs::read_to_string(config_path(state_dir))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_config(state_dir: &Path, config: &BridgeConfig) -> Result<()> {
    let mut persisted = config.clone();
    persisted.no_tls = false;
    let raw = serde_json::to_vec_pretty(&persisted)?;
    util::write_private(&config_path(state_dir), &raw)?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct BridgeOptions {
    pub state_dir: PathBuf,
    pub host: Option<String>,
    pub port: u16,
    pub no_tls: bool,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
}

impl BridgeOptions {
    pub fn for_state(state_dir: &Path) -> Self {
        let config = load_config(state_dir);
        Self {
            state_dir: state_dir.to_path_buf(),
            host: config.host,
            port: config.port,
            no_tls: config.no_tls,
            tls_cert: config.tls_cert,
            tls_key: config.tls_key,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BridgeInfo {
    /// 页面地址：`https://<lan-ip>:<port>/`（不含一次性 token）。
    pub url: String,
    /// 一次性加入地址：`https://<lan-ip>:<port>/join#token=<token>`。
    pub join_url: String,
    /// 加入地址的终端二维码（ANSI 块字符），生成失败时为空串。
    pub qr: String,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub token_expires_in: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PhoneView {
    pub id: String,
    pub name: String,
    pub ua: String,
    pub joined_at: u64,
    pub last_seen: u64,
    pub online: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BridgeSnapshot {
    pub running: bool,
    pub url: String,
    pub join_url: String,
    pub qr: String,
    pub tls: bool,
    pub token_expires_in: u64,
    pub phones: Vec<PhoneView>,
}

#[derive(Clone)]
pub struct BridgeHandle {
    inner: state::Shared,
    // 显示地址可能是探测出的局域网地址，配置文件也可能在启动后被修改。
    bind_host: Arc<str>,
    requested_port: u16,
}

impl BridgeHandle {
    pub(crate) fn matches_listener(
        &self,
        host: Option<&str>,
        port: Option<u16>,
        no_tls: Option<bool>,
    ) -> bool {
        let info = self.info();
        host.is_none_or(|h| self.bind_host.eq_ignore_ascii_case(normalize_bind_host(h)))
            && port.is_none_or(|p| p == self.requested_port || p == info.port)
            && no_tls.is_none_or(|plain| plain != info.tls)
    }

    pub fn info(&self) -> BridgeInfo {
        self.inner.info()
    }

    pub async fn rotate_token(&self) -> BridgeInfo {
        self.inner.rotate_token()
    }

    pub fn snapshot(&self) -> BridgeSnapshot {
        self.inner.snapshot(self.inner.is_running())
    }

    /// 只有用户主动请求加入链接时才签发一次性令牌。
    pub fn join_snapshot(&self) -> BridgeSnapshot {
        self.inner.join_snapshot()
    }

    pub async fn revoke(&self, id: &str) -> Result<bool> {
        let shared = self.inner.clone();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || shared.revoke(&id)).await?
    }

    pub fn push_pc_clipboard(&self, text: &str) {
        self.inner.push_pc_clipboard(text);
    }

    pub fn clear_pc_clipboard(&self) {
        self.inner.clear_pc_clipboard();
    }

    pub(crate) fn has_subscribers(&self) -> bool {
        self.inner.has_subscribers()
    }

    /// 由剪贴板写入者在写成功后按提交顺序调用，避免过期回执覆盖后来的复制或清空。
    pub fn push_phone_clipboard(&self, text: &str) {
        self.inner.push_phone_clipboard(text);
    }

    pub fn shutdown(&self) {
        self.inner.shutdown();
    }

    /// 等待监听器实际释放端口，保证下一条 phone 命令可以立即重新绑定。
    pub async fn shutdown_and_wait(&self) {
        if let Some(task) = self.inner.shutdown() {
            let _ = task.await;
        }
    }
}

fn normalize_bind_host(host: &str) -> &str {
    match host.trim() {
        "" => "0.0.0.0",
        h if h.starts_with('[') && h.ends_with(']') => &h[1..h.len() - 1],
        h => h,
    }
}

pub async fn start(
    pc_name: String,
    notify: Arc<Notify>,
    sink: PhoneSink,
    options: BridgeOptions,
) -> Result<BridgeHandle> {
    start_with_refresh(pc_name, Refresh::Notify(notify), sink, options).await
}

pub(crate) async fn start_with_refresh(
    pc_name: String,
    refresh: Refresh,
    sink: PhoneSink,
    options: BridgeOptions,
) -> Result<BridgeHandle> {
    let bind_host = normalize_bind_host(options.host.as_deref().unwrap_or_default());
    // 先绑端口再启动后台服务：端口被占用时立刻返回清晰错误
    let listener = tokio::net::TcpListener::bind((bind_host, options.port))
        .await
        .with_context(|| {
            format!(
                "手机桥接无法监听 {bind_host}:{}（端口可能已被占用）",
                options.port
            )
        })?;
    let port = listener
        .local_addr()
        .context("手机桥接获取监听地址失败")?
        .port();

    let display_host = match bind_host {
        "0.0.0.0" | "::" => util::detect_lan_ip().to_string(),
        host => host.to_string(),
    };
    let scheme = if options.no_tls { "http" } else { "https" };
    let url_host = if display_host.contains(':') && !display_host.starts_with('[') {
        format!("[{display_host}]")
    } else {
        display_host.clone()
    };
    let url = format!("{scheme}://{url_host}:{port}/");

    let tls_config = if options.no_tls {
        None
    } else {
        Some(tls::server_config(
            &options.state_dir,
            options.tls_cert.as_deref(),
            options.tls_key.as_deref(),
            Some(&display_host),
        )?)
    };

    let name = util::sanitize_text(pc_name.trim(), 48);
    let pc_name = if name.trim().is_empty() {
        "电脑".to_owned()
    } else {
        name.trim().to_owned()
    };
    let info = BridgeInfo {
        url,
        join_url: String::new(),
        qr: String::new(),
        host: display_host,
        port,
        tls: !options.no_tls,
        token_expires_in: 0,
    };
    let shared = state::Shared::new(
        options.state_dir,
        info,
        pc_name,
        sink,
        refresh,
        state::JOIN_TOKEN_TTL,
    )?;
    let task = tokio::spawn(server::serve(shared.clone(), listener, tls_config));
    shared.set_server_task(task);
    Ok(BridgeHandle {
        inner: shared,
        bind_host: Arc::from(bind_host),
        requested_port: options.port,
    })
}
