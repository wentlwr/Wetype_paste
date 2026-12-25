use super::state::{self, JoinError, Shared, MAX_PHONES, MAX_TEXT_BYTES};
use super::util;
use super::{BridgeConfig, BridgeInfo, BridgeOptions, PhoneSink};
use rustls::pki_types::ServerName;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;

// ── 测试夹具 ────────────────────────────────────────────────────────────

fn noop_sink() -> PhoneSink {
    Arc::new(|_text: String| Box::pin(async { Ok(()) }))
}

fn recording_sink(log: Arc<Mutex<Vec<String>>>) -> PhoneSink {
    Arc::new(move |text: String| {
        let log = log.clone();
        Box::pin(async move {
            log.lock().unwrap_or_else(|e| e.into_inner()).push(text);
            Ok(())
        })
    })
}

fn make_shared(dir: &Path, ttl: Duration, sink: PhoneSink) -> Shared {
    let info = BridgeInfo {
        url: "https://192.168.1.10:17321/".to_string(),
        join_url: String::new(),
        qr: String::new(),
        host: "192.168.1.10".to_string(),
        port: 17321,
        tls: true,
        token_expires_in: 0,
    };
    Shared::new(
        dir.to_path_buf(),
        info,
        "测试电脑".to_string(),
        sink,
        super::Refresh::Notify(Arc::new(Notify::new())),
        ttl,
    )
    .unwrap()
}

fn join_token_of(info: &BridgeInfo) -> String {
    info.join_url
        .rsplit_once("token=")
        .map(|(_, token)| token.to_string())
        .unwrap_or_default()
}

fn phones_json_path(dir: &Path) -> PathBuf {
    dir.join("bridge").join("phones.json")
}

// ── 令牌与二维码 ────────────────────────────────────────────────────────

#[test]
fn random_tokens_are_url_safe_hex_and_unique() {
    let a = util::random_hex(16);
    let b = util::random_hex(16);
    assert_eq!(a.len(), 32);
    assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(a, b);

    let long = util::random_hex(32);
    assert_eq!(long.len(), 64);
    let hash = util::sha256_hex(long.as_bytes());
    assert_eq!(hash.len(), 64);
    assert_ne!(hash, long);
    assert!(util::ct_eq(hash.as_bytes(), hash.as_bytes()));
    assert!(!util::ct_eq(hash.as_bytes(), long.as_bytes()));
}

#[test]
fn qr_renders_join_url() {
    let url = "https://192.168.1.10:17321/join#token=0123456789abcdef0123456789abcdef";
    let qr = util::render_qr(url);
    assert!(!qr.is_empty());
    assert!(qr.contains('\u{2580}') || qr.contains('\u{2584}') || qr.contains('\u{2588}'));
    assert!(qr.lines().count() > 5);
}

#[test]
fn join_token_is_one_time_and_long_token_authenticates() {
    let dir = TempDir::new().unwrap();
    let shared = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    let info = shared.rotate_token();
    assert!(info
        .join_url
        .starts_with("https://192.168.1.10:17321/join#token="));
    assert!(!info.qr.is_empty());
    assert!(info.token_expires_in > 0 && info.token_expires_in <= 300);

    let original = join_token_of(&info);
    assert_eq!(original.len(), 32);

    // 失败的兑换尝试同样会消耗一次性令牌，防暴力尝试
    assert!(matches!(
        shared.try_join("wrong", None, "ua"),
        Err(JoinError::Invalid)
    ));
    assert!(matches!(
        shared.try_join(&original, None, "ua"),
        Err(JoinError::Invalid)
    ));

    // rotate 后旧令牌立即失效
    let rotated = shared.rotate_token();
    let rotated_token = join_token_of(&rotated);
    assert_ne!(rotated_token, original);
    assert!(matches!(
        shared.try_join(&original, None, "ua"),
        Err(JoinError::Invalid)
    ));

    // 上一次失败已消耗 rotated 令牌；重新生成后加入成功
    let fresh = join_token_of(&shared.rotate_token());
    assert_ne!(fresh, rotated_token);
    let (record, long_token) = shared
        .try_join(&fresh, Some("  我的手机  "), "Mozilla/5.0 Test")
        .expect("一次性令牌兑换成功");
    assert!(record.id.starts_with("p_"));
    assert_eq!(record.id.len(), 10);
    assert_eq!(record.name, "我的手机");
    assert_eq!(record.ua, "Mozilla/5.0 Test");
    assert_eq!(long_token.len(), 64);
    assert_ne!(record.token_hash, long_token);
    assert_eq!(record.token_hash, util::sha256_hex(long_token.as_bytes()));

    // 同一个一次性令牌不能再兑换
    assert!(matches!(
        shared.try_join(&fresh, None, ""),
        Err(JoinError::Invalid)
    ));

    // 长期令牌按哈希校验
    assert_eq!(
        shared.find_phone_by_token(&long_token).map(|p| p.id),
        Some(record.id.clone())
    );
    assert!(shared.find_phone_by_token("").is_none());
    assert!(shared.find_phone_by_token(&"0".repeat(64)).is_none());

    // phones.json 只保存哈希，不保存长期令牌明文
    let saved = std::fs::read_to_string(phones_json_path(dir.path())).unwrap();
    assert!(saved.contains(&record.token_hash));
    assert!(!saved.contains(&long_token));

    // 名字缺省时自动生成
    let fresh2 = join_token_of(&shared.rotate_token());
    let (record2, _) = shared.try_join(&fresh2, None, "").expect("匿名手机加入");
    assert_eq!(record2.name, "手机");
}

#[tokio::test]
async fn join_token_expires_after_ttl() {
    let dir = TempDir::new().unwrap();
    let shared = make_shared(dir.path(), Duration::from_millis(40), noop_sink());
    let token = join_token_of(&shared.rotate_token());
    tokio::time::sleep(Duration::from_millis(90)).await;

    assert_eq!(shared.info().token_expires_in, 0);
    assert!(matches!(
        shared.try_join(&token, None, "ua"),
        Err(JoinError::Expired)
    ));
    // 过期令牌同样只能尝试一次
    assert!(matches!(
        shared.try_join(&token, None, "ua"),
        Err(JoinError::Invalid)
    ));

    let refreshed = shared.rotate_token();
    assert!(refreshed.token_expires_in >= 1);
    assert!(shared
        .try_join(&join_token_of(&refreshed), None, "ua")
        .is_ok());
}

// ── 配置 ────────────────────────────────────────────────────────────────

#[test]
fn config_roundtrip_and_defaults() {
    let dir = TempDir::new().unwrap();
    assert_eq!(
        super::config_path(dir.path()),
        dir.path().join("bridge.json")
    );

    let default = super::load_config(dir.path());
    assert!(!default.enabled);
    assert_eq!(default.port, 17321);
    assert!(default.host.is_none());
    assert!(!default.no_tls);
    assert!(default.tls_cert.is_none());
    assert!(default.tls_key.is_none());

    let config = BridgeConfig {
        enabled: true,
        port: 0,
        host: Some("192.168.1.5".to_string()),
        no_tls: true,
        tls_cert: Some(PathBuf::from("bridge/tls/cert.pem")),
        tls_key: Some(PathBuf::from("bridge/tls/key.pem")),
    };
    super::save_config(dir.path(), &config).expect("保存配置");
    let loaded = super::load_config(dir.path());
    assert!(loaded.enabled);
    assert_eq!(loaded.port, 0);
    assert_eq!(loaded.host.as_deref(), Some("192.168.1.5"));
    assert!(!loaded.no_tls);
    assert_eq!(
        loaded.tls_cert.as_deref(),
        Some(Path::new("bridge/tls/cert.pem"))
    );
    assert_eq!(
        loaded.tls_key.as_deref(),
        Some(Path::new("bridge/tls/key.pem"))
    );

    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path().join("bridge.json")).unwrap())
            .unwrap();
    for key in ["enabled", "port", "host", "no_tls", "tls_cert", "tls_key"] {
        assert!(raw.get(key).is_some(), "bridge.json 缺少字段 {key}");
    }

    assert_eq!(raw["no_tls"], false);
    // 旧版本持久化的 HTTP 选项在升级后也不能生效。
    std::fs::write(
        super::config_path(dir.path()),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    let options = BridgeOptions::for_state(dir.path());
    assert_eq!(options.port, 0);
    assert_eq!(options.host.as_deref(), Some("192.168.1.5"));
    assert!(!options.no_tls);
    assert_eq!(options.state_dir, dir.path());
}

#[tokio::test]
async fn running_listener_is_compared_with_live_settings_not_changed_config() {
    let dir = TempDir::new().unwrap();
    let mut options = BridgeOptions::for_state(dir.path());
    options.host = Some("127.0.0.1".into());
    options.port = 0;
    options.no_tls = true;
    let handle = super::start("电脑".into(), Arc::new(Notify::new()), noop_sink(), options)
        .await
        .unwrap();
    let current = handle.info().port;
    let changed = BridgeConfig {
        host: Some("0.0.0.0".into()),
        port: if current == 17321 { 17322 } else { 17321 },
        ..BridgeConfig::default()
    };
    super::save_config(dir.path(), &changed).unwrap();
    assert!(handle.matches_listener(None, None, None));
    assert!(handle.matches_listener(Some(" 127.0.0.1 "), Some(0), Some(true)));
    assert!(handle.matches_listener(None, Some(current), None));
    assert!(!handle.matches_listener(changed.host.as_deref(), None, None));
    assert!(!handle.matches_listener(None, Some(changed.port), None));
    assert!(!handle.matches_listener(None, None, Some(false)));
    handle.shutdown_and_wait().await;
    // phone --stop 返回时，紧接着的 phone 命令应可在相同端口恢复 HTTPS。
    let mut options = BridgeOptions::for_state(dir.path());
    options.host = Some("127.0.0.1".into());
    options.port = current;
    let restarted = super::start("电脑".into(), Arc::new(Notify::new()), noop_sink(), options)
        .await
        .unwrap();
    assert!(restarted.matches_listener(Some("127.0.0.1"), Some(current), Some(false)));
    restarted.shutdown_and_wait().await;
}

// ── 手机管理 ────────────────────────────────────────────────────────────

#[test]
fn phone_limit_rejects_new_devices() {
    let dir = TempDir::new().unwrap();
    let shared = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    let name = "测".repeat(24);
    let user_agent = "\"\\".repeat(100);
    for _ in 0..MAX_PHONES {
        let token = join_token_of(&shared.rotate_token());
        let (record, _) = shared
            .try_join(&token, Some(&name), &user_agent)
            .expect("未达上限时应可加入");
        assert!(record.id.starts_with("p_"));
        assert_eq!(record.name, name);
        assert_eq!(record.ua, user_agent);
    }

    // CLI 还要能读取包含二维码、32 个最长中文名和转义 UA 的完整回复。
    let response = serde_json::to_vec(&shared.join_snapshot()).unwrap();
    assert!(response.len() > crate::ipc::MAX_REQUEST_BYTES);
    assert!(response.len() <= crate::ipc::MAX_REPLY_BYTES);

    let token = join_token_of(&shared.rotate_token());
    assert!(matches!(
        shared.try_join(&token, Some("多余"), ""),
        Err(JoinError::TooMany)
    ));
    assert_eq!(shared.snapshot(true).phones.len(), MAX_PHONES);

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(phones_json_path(dir.path())).unwrap())
            .unwrap();
    assert_eq!(saved.as_array().map(|items| items.len()), Some(MAX_PHONES));
}

#[test]
fn phones_persist_and_revoke_removes_device() {
    let dir = TempDir::new().unwrap();
    let shared = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    let token = join_token_of(&shared.rotate_token());
    let (record, long_token) = shared
        .try_join(&token, Some("小米"), "UA/1.0")
        .expect("加入成功");

    let conn_id = shared.mark_online(&record).expect("登记在线");
    let snap = shared.snapshot(shared.is_running());
    assert!(snap.running);
    assert_eq!(snap.phones.len(), 1);
    assert_eq!(snap.phones[0].id, record.id);
    assert_eq!(snap.phones[0].name, "小米");
    assert!(snap.phones[0].online);
    assert!(snap.phones[0].last_seen >= record.joined_at);

    shared.mark_offline(&record.id, conn_id);
    let snap = shared.snapshot(shared.is_running());
    assert!(!snap.phones[0].online);

    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(phones_json_path(dir.path())).unwrap())
            .unwrap();
    let list = saved.as_array().expect("phones.json 为数组");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["id"], record.id);
    assert_eq!(list[0]["name"], "小米");
    assert_eq!(list[0]["token_hash"], record.token_hash);
    assert!(list[0].get("token").is_none());
    assert!(list[0].get("online").is_none());

    // 重新加载 phones.json 后长期令牌仍能命中
    let reloaded = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    assert_eq!(
        reloaded.find_phone_by_token(&long_token).map(|p| p.id),
        Some(record.id.clone())
    );
    assert!(reloaded.find_phone_by_token("bad").is_none());

    assert!(reloaded.revoke(&record.id).unwrap());
    assert!(!reloaded.revoke(&record.id).unwrap());
    assert!(reloaded.find_phone_by_token(&long_token).is_none());
    assert!(reloaded.snapshot(true).phones.is_empty());
    let after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(phones_json_path(dir.path())).unwrap())
            .unwrap();
    assert_eq!(after.as_array().map(|items| items.len()), Some(0));
}

#[tokio::test]
async fn phone_sink_receives_text_and_errors_propagate() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let dir = TempDir::new().unwrap();
    let shared = make_shared(
        dir.path(),
        Duration::from_secs(300),
        recording_sink(log.clone()),
    );
    shared
        .deliver_to_pc("来自手机".to_string())
        .await
        .expect("sink 成功");
    assert_eq!(&*log.lock().unwrap(), &["来自手机".to_string()]);

    let dir2 = TempDir::new().unwrap();
    let failing: PhoneSink =
        Arc::new(|_text: String| Box::pin(async { Err("剪贴板不可用".to_string()) }));
    let shared2 = make_shared(dir2.path(), Duration::from_secs(300), failing);
    let error = shared2
        .deliver_to_pc("x".to_string())
        .await
        .expect_err("sink 失败应向上传递");
    assert_eq!(error, "剪贴板不可用");
}

// ── 剪贴板缓存与广播 ────────────────────────────────────────────────────

#[test]
fn clipboard_updates_cache_and_broadcasts_with_dedupe() {
    let dir = TempDir::new().unwrap();
    let shared = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    let mut rx = shared.subscribe_clip();
    assert!(rx.borrow().is_none());
    shared.push_pc_clipboard("第一段文字");
    assert!(rx.has_changed().unwrap());
    let current = rx.borrow_and_update().clone().unwrap();
    let value: serde_json::Value = serde_json::from_str(&current.payload).unwrap();
    assert_eq!(value["type"], "clip");
    assert_eq!(value["text"], "第一段文字");
    assert_eq!(value["origin"], "pc");
    assert!(value["id"].as_str().unwrap().starts_with("c_"));
    assert!(value["ts"].as_u64().unwrap() > 0);

    shared.push_pc_clipboard("第一段文字");
    assert!(!rx.has_changed().unwrap());
    assert_eq!(shared.debug_cached_clip().as_deref(), Some("第一段文字"));

    // 空内容和超限内容都清空缓存，重复清空不再广播。
    for invalid in [String::new(), "a".repeat(MAX_TEXT_BYTES + 1)] {
        shared.push_pc_clipboard("即将失效");
        rx.borrow_and_update();
        shared.push_pc_clipboard(&invalid);
        assert!(rx.has_changed().unwrap());
        assert!(rx.borrow_and_update().is_none());
        assert!(shared.subscribe_clip().borrow().is_none());
        shared.clear_pc_clipboard();
        assert!(!rx.has_changed().unwrap());
    }
    // 手机消息的来源和序号在电脑回读、其他手机重连时保持不变。
    shared.push_pc_clipboard("手机发来的");
    shared.push_phone_clipboard("手机发来的");
    let current = rx.borrow_and_update().clone().unwrap();
    let value: serde_json::Value = serde_json::from_str(&current.payload).unwrap();
    assert_eq!(value["origin"], "phone");
    assert_eq!(value["text"], "手机发来的");
    shared.push_pc_clipboard("手机发来的");
    assert!(!rx.has_changed().unwrap());
    assert_eq!(
        shared.subscribe_clip().borrow().as_ref().unwrap().payload,
        current.payload
    );
}

#[test]
fn shutdown_marks_snapshot_not_running() {
    let dir = TempDir::new().unwrap();
    let shared = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    assert!(shared.snapshot(shared.is_running()).running);
    shared.shutdown();
    assert!(!shared.snapshot(shared.is_running()).running);
    // 重复关闭保持幂等
    shared.shutdown();
    assert!(!shared.is_running());
}

// ── HTTP 接口 ───────────────────────────────────────────────────────────

async fn http(addr: SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(addr).await.expect("连接测试服务");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("写入请求");
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.expect("读取响应");
    String::from_utf8_lossy(&response).into_owned()
}

async fn http_get(addr: SocketAddr, path: &str) -> String {
    http(
        addr,
        &format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"),
    )
    .await
}

async fn http_post_json(addr: SocketAddr, path: &str, body: &str) -> String {
    http(
        addr,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    )
    .await
}

fn body_of(response: &str) -> &str {
    response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or("")
}

#[tokio::test]
async fn http_endpoints_serve_app_health_and_join() {
    let dir = TempDir::new().unwrap();
    let shared = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(super::server::serve(shared.clone(), listener, None));

    let health = http_get(addr, "/health").await;
    assert!(health.starts_with("HTTP/1.1 200 OK"), "{health}");
    assert!(health.contains("application/json"));
    let health_body: serde_json::Value = serde_json::from_str(body_of(&health)).unwrap();
    assert_eq!(health_body["ok"], true);
    assert_eq!(health_body["app"], "wetype-paste");
    assert!(health_body["version"].is_string());
    assert!(health_body.get("token").is_none());

    let index = http_get(addr, "/").await;
    assert!(index.starts_with("HTTP/1.1 200 OK"), "{index}");
    assert!(index.contains("text/html; charset=utf-8"));
    assert!(index.contains("微粘贴"));
    assert!(index.contains("/app.js"));

    let join_page = http_get(addr, "/join").await;
    assert!(join_page.starts_with("HTTP/1.1 200 OK"), "{join_page}");
    assert!(join_page.contains("text/html; charset=utf-8"));

    let js = http_get(addr, "/app.js").await;
    assert!(js.starts_with("HTTP/1.1 200 OK"), "{js}");
    assert!(js.contains("application/javascript; charset=utf-8"));
    assert!(js.contains("wetype_phone_token"));
    assert!(!js.contains("/ws?"));
    assert!(js.contains("type: 'hello'"));
    assert!(join_page
        .to_lowercase()
        .contains("referrer-policy: no-referrer"));

    let css = http_get(addr, "/app.css").await;
    assert!(css.starts_with("HTTP/1.1 200 OK"), "{css}");
    assert!(css.contains("text/css; charset=utf-8"));
    assert!(css.contains("--brand"));

    // 无效的一次性令牌 → 401
    let bad = http_post_json(addr, "/api/join", r#"{"token":"nope","name":"手机"}"#).await;
    assert!(bad.starts_with("HTTP/1.1 401"), "{bad}");
    let bad_body: serde_json::Value = serde_json::from_str(body_of(&bad)).unwrap();
    assert_eq!(bad_body["ok"], false);
    assert_eq!(bad_body["error"], "invalid_token");

    // 重新生成后正常加入 → 200 + 长期令牌
    let fresh = shared.rotate_token();
    let token = join_token_of(&fresh);
    let request = serde_json::json!({"token": token, "name": "测试手机"}).to_string();
    let ok = http_post_json(addr, "/api/join", &request).await;
    assert!(ok.starts_with("HTTP/1.1 200 OK"), "{ok}");
    assert!(ok.contains("application/json"));
    assert!(ok.to_lowercase().contains("cache-control: no-store"));
    let ok_body: serde_json::Value = serde_json::from_str(body_of(&ok)).unwrap();
    let phone_id = ok_body["phone_id"].as_str().expect("phone_id");
    let long_token = ok_body["token"].as_str().expect("长期 token");
    assert!(phone_id.starts_with("p_"));
    assert_eq!(long_token.len(), 64);
    assert_eq!(ok_body["pc_name"], "测试电脑");
    assert_eq!(ok_body["ws"], "/ws");
    assert!(shared.find_phone_by_token(long_token).is_some());

    // 同一个一次性令牌不能重复使用
    let replay = http_post_json(addr, "/api/join", &request).await;
    assert!(replay.starts_with("HTTP/1.1 401"), "{replay}");

    // 非法 JSON → 400
    let malformed = http_post_json(addr, "/api/join", "not json").await;
    assert!(malformed.starts_with("HTTP/1.1 400"), "{malformed}");

    shared.shutdown();
    let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
    assert!(!shared.snapshot(shared.is_running()).running);
}

#[tokio::test]
async fn http_join_maps_expired_token_to_410() {
    let dir = TempDir::new().unwrap();
    let shared = make_shared(dir.path(), Duration::from_millis(40), noop_sink());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(super::server::serve(shared.clone(), listener, None));

    let token = join_token_of(&shared.rotate_token());
    tokio::time::sleep(Duration::from_millis(90)).await;
    let request = serde_json::json!({"token": token}).to_string();
    let response = http_post_json(addr, "/api/join", &request).await;
    assert!(response.starts_with("HTTP/1.1 410"), "{response}");
    let body: serde_json::Value = serde_json::from_str(body_of(&response)).unwrap();
    assert_eq!(body["error"], "token_expired");

    shared.shutdown();
    let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
}

// ── WebSocket ───────────────────────────────────────────────────────────

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// 极简 WebSocket 客户端：只用 TCP 原始帧验证服务端协议，不依赖额外 crate。
struct WsTestClient {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl WsTestClient {
    async fn authenticate(addr: SocketAddr, token: &str) -> Self {
        let mut ws = Self::connect(addr, "/ws").await;
        ws.send_text(&serde_json::json!({"type":"hello", "token":token}).to_string())
            .await;
        ws
    }

    async fn connect(addr: SocketAddr, path: &str) -> Self {
        let mut stream = TcpStream::connect(addr).await.expect("连接 WS 测试服务");
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .await
            .expect("写入 WS 握手请求");
        let mut buf = Vec::new();
        loop {
            let mut chunk = [0u8; 1024];
            let read = stream.read(&mut chunk).await.expect("读取 WS 握手响应");
            assert!(read > 0, "WS 握手期间连接关闭");
            buf.extend_from_slice(&chunk[..read]);
            if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
                assert!(head.starts_with("HTTP/1.1 101"), "WS 握手失败: {head}");
                let rest = buf[pos + 4..].to_vec();
                return Self { stream, buf: rest };
            }
        }
    }

    async fn send_frame(&mut self, opcode: u8, payload: &[u8]) {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | len as u8);
        } else if len <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask = [0x12u8, 0x34, 0x56, 0x78];
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.stream.write_all(&frame).await.expect("写入 WS 帧");
    }

    async fn send_text(&mut self, text: &str) {
        self.send_frame(0x1, text.as_bytes()).await;
    }

    async fn read_exact_bytes(&mut self, n: usize) -> Vec<u8> {
        while self.buf.len() < n {
            let mut chunk = [0u8; 4096];
            let read = self.stream.read(&mut chunk).await.expect("读取 WS 数据");
            assert!(read > 0, "WS 连接提前关闭");
            self.buf.extend_from_slice(&chunk[..read]);
        }
        self.buf.drain(..n).collect()
    }

    /// 返回 (opcode, payload)；服务端帧不带掩码。
    async fn read_frame(&mut self) -> (u8, Vec<u8>) {
        let head = self.read_exact_bytes(2).await;
        let opcode = head[0] & 0x0f;
        let masked = head[1] & 0x80 != 0;
        let mut len = (head[1] & 0x7f) as usize;
        if len == 126 {
            let ext = self.read_exact_bytes(2).await;
            len = u16::from_be_bytes([ext[0], ext[1]]) as usize;
        } else if len == 127 {
            let ext = self.read_exact_bytes(8).await;
            len = u64::from_be_bytes(ext.try_into().expect("8 字节长度")) as usize;
        }
        let mask = if masked {
            Some(self.read_exact_bytes(4).await)
        } else {
            None
        };
        let mut payload = self.read_exact_bytes(len).await;
        if let Some(mask) = mask {
            for (i, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[i % 4];
            }
        }
        (opcode, payload)
    }

    /// 读取下一条文本消息并解析 JSON；收到 Close 时返回 {"type":"__close"}。
    async fn read_json(&mut self) -> serde_json::Value {
        loop {
            let (opcode, payload) = tokio::time::timeout(Duration::from_secs(5), self.read_frame())
                .await
                .expect("等待 WS 帧超时");
            match opcode {
                0x1 => {
                    let value: serde_json::Value =
                        serde_json::from_slice(&payload).expect("WS 文本帧应为 JSON");
                    return value;
                }
                0x9 => self.send_frame(0xA, &payload).await,
                0x8 => return serde_json::json!({"type": "__close"}),
                _ => continue,
            }
        }
    }
}

#[tokio::test]
async fn websocket_send_ack_broadcast_and_revoke() {
    let (tx, mut writes) = tokio::sync::mpsc::channel(1);
    let sink: PhoneSink = Arc::new(move |text| {
        let tx = tx.clone();
        Box::pin(async move {
            let (reply, result) = tokio::sync::oneshot::channel();
            tx.send((text, reply)).await.unwrap();
            result.await.unwrap()
        })
    });
    let dir = TempDir::new().unwrap();
    let shared = make_shared(dir.path(), Duration::from_secs(300), sink);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(super::server::serve(shared.clone(), listener, None));

    // 通过 HTTP 加入拿到长期令牌
    let token = join_token_of(&shared.rotate_token());
    let request = serde_json::json!({"token": token, "name": "测试手机"}).to_string();
    let joined = http_post_json(addr, "/api/join", &request).await;
    let joined_body: serde_json::Value = serde_json::from_str(body_of(&joined)).unwrap();
    let phone_id = joined_body["phone_id"].as_str().unwrap().to_string();
    let long_token = joined_body["token"].as_str().unwrap().to_string();

    // 即使查询串带有效凭证也不能跳过首帧校验。
    let mut intruder = WsTestClient::connect(addr, &format!("/ws?token={long_token}")).await;
    intruder
        .send_text(r#"{"type":"hello","token":"bad"}"#)
        .await;
    let denied = intruder.read_json().await;
    assert_eq!(denied["type"], "error");
    assert_eq!(denied["message"], "unauthorized");
    let denied_close = intruder.read_json().await;
    assert_eq!(denied_close["type"], "__close");

    // 正确令牌：welcome，状态记为在线
    let mut phone = WsTestClient::authenticate(addr, &long_token).await;
    let welcome = phone.read_json().await;
    assert_eq!(welcome["type"], "welcome");
    assert_eq!(welcome["phone_id"], phone_id.as_str());
    assert_eq!(welcome["pc_name"], "测试电脑");
    assert!(shared.snapshot(true).phones[0].online);
    assert_eq!(phone.read_json().await["type"], "clear");

    // 手机→电脑：sink 收到文本，收到 ack 与 origin=phone 的 clip 广播
    phone
        .send_text(r#"{"type":"send","id":"m_1","text":"来自手机"}"#)
        .await;
    let (text, reply) = tokio::time::timeout(Duration::from_secs(3), writes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(text, "来自手机");
    shared.push_phone_clipboard(&text);
    reply.send(Ok(())).unwrap();
    let mut saw_ack = false;
    let mut saw_phone_clip = false;
    for _ in 0..4 {
        let message = phone.read_json().await;
        match message["type"].as_str() {
            Some("ack") => {
                assert_eq!(message["id"], "m_1");
                assert_eq!(message["ok"], true);
                saw_ack = true;
            }
            Some("clip") => {
                assert_eq!(message["text"], "来自手机");
                assert_eq!(message["origin"], "phone");
                assert!(message["id"].as_str().unwrap().starts_with("c_"));
                saw_phone_clip = true;
            }
            other => panic!("意外的消息类型: {other:?} {message}"),
        }
        if saw_ack && saw_phone_clip {
            break;
        }
    }
    assert!(saw_ack && saw_phone_clip, "应同时收到 ack 与手机 clip 广播");
    assert_eq!(shared.debug_cached_clip().as_deref(), Some("来自手机"));
    shared.push_pc_clipboard("来自手机");

    // 空文本被拒绝，且不再写入 sink
    phone
        .send_text(r#"{"type":"send","id":"m_2","text":""}"#)
        .await;
    let rejected = phone.read_json().await;
    assert_eq!(rejected["type"], "ack");
    assert_eq!(rejected["id"], "m_2");
    assert_eq!(rejected["ok"], false);
    assert!(writes.try_recv().is_err());

    // ping / pong
    phone.send_text(r#"{"type":"ping"}"#).await;
    let pong = phone.read_json().await;
    assert_eq!(pong["type"], "pong");

    // 电脑剪贴板变化广播给在线手机
    shared.push_pc_clipboard("来自电脑");
    let clip = phone.read_json().await;
    assert_eq!(clip["type"], "clip");
    assert_eq!(clip["text"], "来自电脑");
    assert_eq!(clip["origin"], "pc");

    // 新手机连接后立刻回放最新 PC 剪贴板
    let token2 = join_token_of(&shared.rotate_token());
    let request2 = serde_json::json!({"token": token2, "name": "第二台"}).to_string();
    let joined2 = http_post_json(addr, "/api/join", &request2).await;
    let joined2_body: serde_json::Value = serde_json::from_str(body_of(&joined2)).unwrap();
    let long2 = joined2_body["token"].as_str().unwrap().to_string();
    let mut phone2 = WsTestClient::authenticate(addr, &long2).await;
    let welcome2 = phone2.read_json().await;
    assert_eq!(welcome2["type"], "welcome");
    let replay = phone2.read_json().await;
    assert_eq!(replay["type"], "clip");
    assert_eq!(replay["text"], "来自电脑");
    assert_eq!(replay["origin"], "pc");

    // 两台手机立即清空，重连的手机也不会收到清空前的旧文字。
    shared.clear_pc_clipboard();
    assert_eq!(phone.read_json().await["type"], "clear");
    assert_eq!(phone2.read_json().await["type"], "clear");
    let mut another_tab = WsTestClient::authenticate(addr, &long_token).await;
    assert_eq!(another_tab.read_json().await["type"], "welcome");
    assert_eq!(another_tab.read_json().await["type"], "clear");
    // 让一台手机阻塞在待写入队列，随后撤销该手机并制造大量剪贴板更新。
    phone
        .send_text(r#"{"type":"send","id":"m_3","text":"将被取消"}"#)
        .await;
    let (_, mut pending) = tokio::time::timeout(Duration::from_secs(3), writes.recv())
        .await
        .unwrap()
        .unwrap();
    // 吊销：在线连接收到 revoked 并断开，手机列表移除该设备
    assert!(shared.revoke(&phone_id).unwrap());
    for n in 0..512 {
        shared.push_pc_clipboard(&format!("已撤销后 {n}"));
    }
    assert_eq!(another_tab.read_json().await["message"], "revoked");
    assert_eq!(another_tab.read_json().await["type"], "__close");
    tokio::time::timeout(Duration::from_secs(3), pending.closed())
        .await
        .unwrap();
    let revoked = phone.read_json().await;
    assert_eq!(revoked["type"], "error");
    assert_eq!(revoked["message"], "revoked");
    let closed = phone.read_json().await;
    assert_eq!(closed["type"], "__close");
    assert!(!shared
        .snapshot(true)
        .phones
        .iter()
        .any(|p| p.id == phone_id));

    // 第二台手机仍在列表中且在线
    let snap = shared.snapshot(true);
    let second = snap
        .phones
        .iter()
        .find(|p| p.id == joined2_body["phone_id"].as_str().unwrap())
        .expect("第二台手机仍在列表");
    // 吊销会立即更新在线表，第二台手机不受影响
    assert!(second.online);
    assert_eq!(phone2.read_json().await["text"], "已撤销后 511");
    let mut denied = WsTestClient::authenticate(addr, &long_token).await;
    assert_eq!(denied.read_json().await["message"], "unauthorized");

    shared.shutdown();
    let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
}

// ── TLS ─────────────────────────────────────────────────────────────────

#[test]
fn tls_self_signed_cert_is_generated_and_repaired() {
    let dir = TempDir::new().unwrap();
    let config = super::tls::server_config(dir.path(), None, None, Some("192.168.1.10"))
        .expect("生成自签 TLS 配置");
    drop(config);
    let cert_path = dir.path().join("bridge").join("tls").join("cert.pem");
    let key_path = dir.path().join("bridge").join("tls").join("key.pem");
    let cert_pem = std::fs::read_to_string(&cert_path).unwrap();
    assert!(cert_pem.contains("BEGIN CERTIFICATE"));
    assert!(std::fs::read_to_string(&key_path)
        .unwrap()
        .contains("PRIVATE KEY"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&key_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // 已有可用证书：原样复用
    super::tls::server_config(dir.path(), None, None, Some("192.168.1.10")).unwrap();
    assert_eq!(std::fs::read_to_string(&cert_path).unwrap(), cert_pem);

    // 证书损坏：重新生成可用证书
    std::fs::write(&cert_path, "not a pem").unwrap();
    super::tls::server_config(dir.path(), None, None, Some("192.168.1.10")).unwrap();
    assert!(std::fs::read_to_string(&cert_path)
        .unwrap()
        .contains("BEGIN CERTIFICATE"));

    // 自定义证书与私钥成对给出时直接加载
    super::tls::server_config(dir.path(), Some(&cert_path), Some(&key_path), None)
        .expect("加载自定义证书");

    // 证书与另一份私钥不匹配 → 报错
    let other = TempDir::new().unwrap();
    super::tls::server_config(other.path(), None, None, Some("192.168.1.10")).unwrap();
    let other_cert = other.path().join("bridge").join("tls").join("cert.pem");
    let other_key = other.path().join("bridge").join("tls").join("key.pem");
    assert!(
        super::tls::server_config(dir.path(), Some(&cert_path), Some(&other_key), None).is_err()
    );
    assert!(super::tls::server_config(
        dir.path(),
        Some(&other_cert),
        Some(Path::new("missing-key.pem")),
        None
    )
    .is_err());
}

#[tokio::test]
async fn slow_handshake_does_not_block_verified_tls_health_check() {
    let dir = TempDir::new().unwrap();
    let shared = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    let config =
        super::tls::server_config(dir.path(), None, None, Some("localhost")).expect("TLS 配置");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(super::server::serve(shared.clone(), listener, Some(config)));

    // 先连接但不发送握手数据，随后发起正常连接。后者应在前者 10 秒超时前完成。
    let _slow = TcpStream::connect(addr).await.unwrap();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(tls_test_client_config(dir.path())));
    let started = std::time::Instant::now();
    let stream = TcpStream::connect(addr).await.unwrap();
    let server_name = ServerName::try_from("localhost".to_string()).unwrap();
    let mut tls = tokio::time::timeout(
        Duration::from_secs(5),
        connector.connect(server_name, stream),
    )
    .await
    .expect("TLS 握手未超时")
    .expect("TLS 握手成功");
    eprintln!(
        "慢连接仍在等待时，正常 TLS 握手耗时 {:?}",
        started.elapsed()
    );

    tls.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = Vec::new();
    tls.read_to_end(&mut response).await.unwrap();
    let text = String::from_utf8_lossy(&response);
    assert!(text.starts_with("HTTP/1.1 200 OK"), "响应异常: {text}");
    assert!(text.contains("\"app\":\"wetype-paste\""));
    drop(tls);

    shared.shutdown();
    let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
}

/// 只信任临时目录中为这次测试生成的自签证书。
fn tls_test_client_config(dir: &Path) -> rustls::ClientConfig {
    use rustls::pki_types::{pem::PemObject, CertificateDer};
    let cert = CertificateDer::from_pem_file(dir.join("bridge/tls/cert.pem")).unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert).unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth()
}

#[test]
fn state_constants_match_contract() {
    assert_eq!(MAX_PHONES, 32);
    assert_eq!(MAX_TEXT_BYTES, 2 * 1024 * 1024);
    assert_eq!(state::JOIN_TOKEN_TTL, Duration::from_secs(300));
}

#[tokio::test]
async fn join_snapshot_refreshes_only_explicitly_and_only_when_needed() {
    let dir = TempDir::new().unwrap();
    let shared = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    let handle = super::BridgeHandle {
        inner: shared.clone(),
        bind_host: "192.168.1.10".into(),
        requested_port: 17321,
    };
    assert!(handle.info().join_url.is_empty());
    let original = handle.join_snapshot();
    assert_eq!(original.token_expires_in, 300);
    assert!(!original.qr.is_empty());
    assert!(original
        .join_url
        .starts_with(&format!("{}join#token=", original.url)));
    assert_eq!(handle.join_snapshot().join_url, original.join_url);
    assert!(handle.info().qr.is_empty());
    let snapshot = handle.snapshot();
    assert!(snapshot.join_url.is_empty() && snapshot.qr.is_empty());
    assert!(!serde_json::to_string(&snapshot)
        .unwrap()
        .contains("#token="));

    assert!(matches!(
        shared.try_join("wrong", None, ""),
        Err(JoinError::Invalid)
    ));
    let fresh = handle.join_snapshot();
    assert_ne!(fresh.join_url, original.join_url);
    let token = fresh.join_url.split_once("#token=").unwrap().1;
    shared.try_join(token, None, "").unwrap();
    let next = handle.join_snapshot();
    assert_ne!(fresh.join_url, next.join_url);
    assert_ne!(handle.rotate_token().await.join_url, next.join_url);
    handle.shutdown();
    assert!(handle.join_snapshot().join_url.is_empty());

    let short = make_shared(dir.path(), Duration::from_millis(50), noop_sink());
    let before = short.join_snapshot();
    assert_eq!(before.token_expires_in, 1);
    tokio::time::sleep(Duration::from_millis(90)).await;
    let after = short.join_snapshot();
    assert_ne!(after.join_url, before.join_url);
    assert_eq!(after.token_expires_in, 1);
    short
        .try_join(after.join_url.split_once("#token=").unwrap().1, None, "")
        .unwrap();
}

#[tokio::test]
async fn revoke_failure_disconnects_now_and_retries_latest_list() {
    let dir = TempDir::new().unwrap();
    let mut options = BridgeOptions::for_state(dir.path());
    options.host = Some("127.0.0.1".into());
    options.port = 0;
    options.no_tls = true;
    let handle = super::start("电脑".into(), Arc::new(Notify::new()), noop_sink(), options)
        .await
        .unwrap();
    let shared = &handle.inner;
    let join = join_token_of(&handle.rotate_token().await);
    let (first, token) = shared.try_join(&join, None, "").unwrap();
    let join = join_token_of(&handle.rotate_token().await);
    let (_, other) = shared.try_join(&join, None, "").unwrap();
    let revoked = shared.mark_online(&first).unwrap();
    let path = phones_json_path(dir.path());
    let previous = std::fs::read(&path).unwrap();

    // 用普通文件阻塞父目录，模拟无法创建临时文件。即使以 root 运行也会失败。
    let folder = dir.path().join("bridge");
    let backup = dir.path().join("backup");
    std::fs::rename(&folder, &backup).unwrap();
    std::fs::write(&folder, b"unavailable").unwrap();
    let err = handle.revoke(&first.id).await.unwrap_err();
    assert!(err.to_string().contains("重启可能恢复授权"));
    assert!(*revoked.borrow());
    assert!(shared.find_phone_by_token(&token).is_none());
    assert!(shared.mark_online(&first).is_none());
    assert!(handle.revoke(&first.id).await.is_err());
    let failed_join = join_token_of(&handle.rotate_token().await);
    assert!(matches!(
        shared.try_join(&failed_join, None, ""),
        Err(JoinError::Internal(_))
    ));
    assert_eq!(handle.snapshot().phones.len(), 1);
    assert_eq!(previous, std::fs::read(backup.join("phones.json")).unwrap());

    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(backup, folder).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while std::fs::read(&path).unwrap() == previous {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("恢复写权限后应自动重试撤销");
    handle.shutdown();
    let reloaded = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    assert!(reloaded.find_phone_by_token(&token).is_none());
    assert!(reloaded.find_phone_by_token(&other).is_some());
    assert_eq!(reloaded.snapshot(true).phones.len(), 1);
}

#[test]
fn private_replace_keeps_old_readers_and_cleans_up_failed_commits() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("phones.json");
    util::write_private(&file, b"old").unwrap();
    let mut previous = std::fs::File::open(&file).unwrap();
    let replaced = util::write_private(&file, b"new");
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut previous, &mut buf).unwrap();
    assert_eq!(buf, b"old");
    drop(previous);

    // MoveFileExW 可能拒绝替换仍有读句柄的目标。失败必须保留旧文件，
    // 清理临时文件，并允许在读句柄关闭后重新提交。
    #[cfg(windows)]
    let replaced = match replaced {
        Err(error) if matches!(error.raw_os_error(), Some(5 | 32)) => {
            assert_eq!(std::fs::read(&file).unwrap(), b"old");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
            util::write_private(&file, b"new")
        }
        other => other,
    };
    replaced.unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"new");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let target = dir.path().join("directory");
    std::fs::create_dir(&target).unwrap();
    assert!(util::write_private(&target, b"not committed").is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    assert!(target.is_dir());
}

#[tokio::test]
async fn malformed_phone_records_do_not_get_overwritten() {
    let dir = TempDir::new().unwrap();
    let path = phones_json_path(dir.path());
    util::write_private(&path, b"[").unwrap();
    let mut options = BridgeOptions::for_state(dir.path());
    options.host = Some("127.0.0.1".into());
    options.no_tls = true;
    options.port = 0;
    assert!(
        super::start("test".into(), Arc::new(Notify::new()), noop_sink(), options)
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"[");
}

#[test]
fn late_disconnect_does_not_restore_a_newer_revocation() {
    let dir = TempDir::new().unwrap();
    let old = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    let (phone, token) = old
        .try_join(&join_token_of(&old.rotate_token()), None, "")
        .unwrap();
    let session = old.mark_online(&phone).unwrap();
    old.shutdown();
    let current = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    assert!(current.revoke(&phone.id).unwrap());
    old.mark_offline(&phone.id, session);
    let reload = make_shared(dir.path(), Duration::from_secs(300), noop_sink());
    assert!(reload.find_phone_by_token(&token).is_none());
}
