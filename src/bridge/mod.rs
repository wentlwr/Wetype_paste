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
use std::time::Duration;
use tokio::sync::Notify;
use wx_ime_sdk::Client;

/// 手机把文本发回电脑时调用：写入系统剪贴板。返回 Err 时页面收到写入失败提示。
pub type PhoneSink = Arc<
    dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send + Sync,
>;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BridgeConfig {
    pub enabled: bool,
    pub port: u16,
    pub host: Option<String>,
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
    std::fs::create_dir_all(state_dir)?;
    let raw = serde_json::to_string_pretty(config)?;
    std::fs::write(config_path(state_dir), raw)?;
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
    /// 一次性加入地址：`https://<lan-ip>:<port>/join?token=<token>`。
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
    pub phones: Vec<PhoneView>,
}

#[derive(Clone)]
pub struct BridgeHandle {
    inner: state::Shared,
}

impl BridgeHandle {
    pub fn info(&self) -> BridgeInfo {
        self.inner.info()
    }

    pub async fn rotate_token(&self) -> BridgeInfo {
        self.inner.rotate_token()
    }

    pub fn snapshot(&self) -> BridgeSnapshot {
        self.inner.snapshot(self.inner.is_running())
    }

    pub async fn revoke(&self, id: &str) -> bool {
        self.inner.revoke(id)
    }

    pub fn push_pc_clipboard(&self, text: &str) {
        self.inner.push_pc_clipboard(text);
    }

    pub fn shutdown(&self) {
        self.inner.shutdown();
    }
}

pub async fn start(
    client: Client,
    notify: Arc<Notify>,
    sink: PhoneSink,
    options: BridgeOptions,
) -> Result<BridgeHandle> {
    let bind_host = options
        .host
        .as_deref()
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .unwrap_or("0.0.0.0");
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

    let display_host = match options.host.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
        Some(host) if host != "0.0.0.0" && host != "::" && host != "[::]" => host.to_string(),
        _ => util::detect_lan_ip().to_string(),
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

    let pc_name = resolve_pc_name(&client).await;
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
        notify,
        state::JOIN_TOKEN_TTL,
    );
    let task = tokio::spawn(server::serve(shared.clone(), listener, tls_config));
    shared.set_server_task(task);
    Ok(BridgeHandle { inner: shared })
}

async fn resolve_pc_name(client: &Client) -> String {
    match tokio::time::timeout(Duration::from_millis(800), client.local_device()).await {
        Ok(Ok(device)) => {
            let name = util::sanitize_text(device.name.trim(), 48);
            let name = name.trim();
            if name.is_empty() {
                "电脑".to_string()
            } else {
                name.to_string()
            }
        }
        _ => "电脑".to_string(),
    }
}
