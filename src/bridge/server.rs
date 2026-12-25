use super::state::{JoinError, PhoneRecord, Shared, MAX_TEXT_BYTES};
use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use rustls::ServerConfig;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;

const INDEX_HTML: &str = include_str!("assets/index.html");
const APP_JS: &str = include_str!("assets/app.js");
const APP_CSS: &str = include_str!("assets/app.css");

const WS_MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TLS_HANDSHAKES: usize = 32;
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_JOIN_BODY_BYTES: usize = 4096;

pub(crate) fn router(shared: Shared) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/join", get(index))
        .route("/app.js", get(app_js))
        .route("/app.css", get(app_css))
        .route("/health", get(health))
        .route("/api/join", post(api_join))
        .route("/ws", get(ws_handler))
        .with_state(shared)
}

pub(crate) async fn serve(shared: Shared, listener: TcpListener, tls: Option<Arc<ServerConfig>>) {
    let router = router(shared.clone());
    let mut shutdown_rx = shared.subscribe_shutdown();
    let worker = shared.clone();
    let shutdown = async move {
        tokio::select! {
            _ = wait_shutdown(&mut shutdown_rx) => (),
            _ = worker.retry_revocations() => (),
        }
    };
    let result = match tls {
        Some(config) => {
            let listener = TlsListener {
                inner: listener,
                acceptor: TlsAcceptor::from(config),
                handshakes: JoinSet::new(),
            };
            axum::serve(listener, router)
                .with_graceful_shutdown(shutdown)
                .await
        }
        None => {
            axum::serve(listener, router)
                .with_graceful_shutdown(shutdown)
                .await
        }
    };
    if let Err(error) = result {
        crate::log_error!("[wetype-paste] 手机桥接服务异常退出: {error}");
    }
    shared.mark_stopped();
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    loop {
        let stopped = *rx.borrow();
        if stopped {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

// ── 静态资源与基础接口 ──────────────────────────────────────────────────

fn static_response(content_type: &'static str, body: &'static str) -> Response {
    let mut response = Response::new(Body::from(body));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

fn json_response(status: StatusCode, value: &Value) -> Response {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    response
}

fn json_error(status: StatusCode, code: &str, message: &str) -> Response {
    json_response(
        status,
        &json!({"ok": false, "error": code, "message": message}),
    )
}

async fn index() -> Response {
    static_response("text/html; charset=utf-8", INDEX_HTML)
}

async fn app_js() -> Response {
    static_response("application/javascript; charset=utf-8", APP_JS)
}

async fn app_css() -> Response {
    static_response("text/css; charset=utf-8", APP_CSS)
}

async fn health() -> Response {
    json_response(
        StatusCode::OK,
        &json!({
            "ok": true,
            "app": "wetype-paste",
            "version": env!("CARGO_PKG_VERSION"),
        }),
    )
}

#[derive(Deserialize)]
struct JoinRequest {
    #[serde(default)]
    token: String,
    #[serde(default)]
    name: Option<String>,
}

async fn api_join(State(shared): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    if body.len() > MAX_JOIN_BODY_BYTES {
        return json_error(StatusCode::PAYLOAD_TOO_LARGE, "bad_request", "请求内容过大");
    }
    let Ok(request) = serde_json::from_slice::<JoinRequest>(&body) else {
        return json_error(StatusCode::BAD_REQUEST, "bad_request", "请求格式错误");
    };
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    match shared.try_join(&request.token, request.name.as_deref(), user_agent) {
        Ok((record, token)) => json_response(
            StatusCode::OK,
            &json!({
                "phone_id": record.id,
                "token": token,
                "pc_name": shared.pc_name(),
                "ws": "/ws",
            }),
        ),
        Err(JoinError::Invalid) => json_error(
            StatusCode::UNAUTHORIZED,
            "invalid_token",
            "加入链接无效或已使用",
        ),
        Err(JoinError::Expired) => json_error(StatusCode::GONE, "token_expired", "加入链接已过期"),
        Err(JoinError::TooMany) => json_error(
            StatusCode::CONFLICT,
            "too_many_phones",
            "已达到手机数量上限",
        ),
        Err(JoinError::Internal(error)) => {
            crate::log_error!("[wetype-paste] 保存手机列表失败: {error}");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "保存手机列表失败",
            )
        }
    }
}

// ── WebSocket ───────────────────────────────────────────────────────────

async fn ws_handler(ws: WebSocketUpgrade, State(shared): State<Shared>) -> Response {
    ws.max_message_size(WS_MAX_MESSAGE_BYTES)
        .max_frame_size(WS_MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| handle_socket(socket, shared))
}

async fn send_json(socket: &mut WebSocket, value: &Value) -> Result<(), ()> {
    send_text(socket, &value.to_string()).await
}

async fn send_text(socket: &mut WebSocket, text: &str) -> Result<(), ()> {
    tokio::time::timeout(WRITE_TIMEOUT, socket.send(Message::Text(text.into())))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
}

async fn close_socket(socket: &mut WebSocket) {
    let _ = tokio::time::timeout(WRITE_TIMEOUT, socket.send(Message::Close(None))).await;
}

async fn send_unauthorized(socket: &mut WebSocket) {
    let _ = send_json(socket, &json!({"type": "error", "message": "unauthorized"})).await;
    close_socket(socket).await;
}

async fn authenticate(socket: &mut WebSocket, shared: &Shared) -> Option<PhoneRecord> {
    // 长期设备凭证仅从首条 hello 消息读取，绝不从请求地址取值。
    let deadline = tokio::time::Instant::now() + AUTH_TIMEOUT;
    loop {
        let frame = match tokio::time::timeout_at(deadline, socket.recv()).await {
            Ok(Some(Ok(frame))) => frame,
            _ => return None,
        };
        match frame {
            Message::Text(text) if text.len() <= MAX_JOIN_BODY_BYTES => {
                let value: Value = serde_json::from_str(text.as_str()).ok()?;
                if value.get("type").and_then(Value::as_str) != Some("hello") {
                    return None;
                }
                let token = value.get("token").and_then(Value::as_str)?;
                return shared.find_phone_by_token(token);
            }
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => return None,
        }
    }
}

async fn handle_socket(mut socket: WebSocket, shared: Shared) {
    let Some(phone) = authenticate(&mut socket, &shared).await else {
        send_unauthorized(&mut socket).await;
        return;
    };
    let Some(mut revoked) = shared.mark_online(&phone) else {
        send_unauthorized(&mut socket).await;
        return;
    };
    let mut shutdown = shared.subscribe_shutdown();
    let mut writing_clip = false;
    // 取消整个会话，包括正在等待的剪贴板写入与出站帧。撤销不能被剪贴板更新挤掉。
    let was_revoked = tokio::select! {
        biased;
        _ = wait_shutdown(&mut revoked) => true,
        _ = wait_shutdown(&mut shutdown) => false,
        _ = run_authenticated(&mut socket, &shared, &phone, &mut writing_clip) => false,
    };
    // 取消写入时直接丢弃 socket，避免关闭帧将未写完的剪贴板数据一并刷出。
    if !writing_clip {
        if was_revoked || *revoked.borrow() {
            let _ = send_json(&mut socket, &json!({"type": "error", "message": "revoked"})).await;
        }
        close_socket(&mut socket).await;
    }
    shared.mark_offline(&phone.id, revoked);
}

async fn run_authenticated(
    socket: &mut WebSocket,
    shared: &Shared,
    phone: &PhoneRecord,
    writing_clip: &mut bool,
) {
    let welcome = json!({
        "type": "welcome",
        "phone_id": phone.id,
        "pc_name": shared.pc_name(),
    });
    if !shared.phone_exists(&phone.id) || send_json(socket, &welcome).await.is_err() {
        return;
    }
    let mut clips = shared.subscribe_clip();
    if !matches!(
        tokio::time::timeout(Duration::from_secs(15), shared.refresh_before_replay()).await,
        Ok(true)
    ) {
        return;
    }
    // 首次连接和重连均发送当前值或清空指令。更新与首次回放共享同一条发送路径。
    clips.mark_changed();
    loop {
        tokio::select! {
            changed = clips.changed() => {
                if changed.is_err() {
                    break;
                }
                let clip = clips.borrow_and_update().clone();
                if !shared.phone_exists(&phone.id) {
                    break;
                }
                if clips.has_changed().unwrap_or(false) {
                    continue;
                }
                let payload = clip.as_ref().map_or(r#"{"type":"clear"}"#, |clip| clip.payload.as_str());
                *writing_clip = true;
                if send_text(socket, payload).await.is_err() {
                    break;
                }
                *writing_clip = false;
            }
            incoming = socket.recv() => {
                let Some(Ok(frame)) = incoming else { break; };
                match frame {
                    Message::Text(text) => {
                        if handle_client_text(socket, shared, &phone.id, text.as_str()).await == Flow::Close {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    Message::Binary(_) => {
                        if send_json(socket, &json!({"type": "error", "message": "仅支持文本消息"})).await.is_err() {
                            break;
                        }
                    }
                    Message::Ping(_) | Message::Pong(_) => {}
                }
            }
        }
    }
}

#[derive(PartialEq, Eq)]
enum Flow {
    Continue,
    Close,
}

async fn ack(socket: &mut WebSocket, id: &str, ok: bool, error: Option<&str>) -> Flow {
    let mut value = json!({"type": "ack", "id": id, "ok": ok});
    if let Some(error) = error {
        value["error"] = json!(error);
    }
    if send_json(socket, &value).await.is_ok() {
        Flow::Continue
    } else {
        Flow::Close
    }
}

async fn handle_client_text(
    socket: &mut WebSocket,
    shared: &Shared,
    phone_id: &str,
    raw: &str,
) -> Flow {
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        let _ = send_json(socket, &json!({"type": "error", "message": "消息格式错误"})).await;
        return Flow::Continue;
    };
    match value.get("type").and_then(Value::as_str).unwrap_or("") {
        "send" => {
            let id = value.get("id").and_then(Value::as_str).unwrap_or("");
            let Some(text) = value.get("text").and_then(Value::as_str) else {
                return ack(socket, id, false, Some("缺少文本内容")).await;
            };
            if text.is_empty() {
                return ack(socket, id, false, Some("文本不能为空")).await;
            }
            if text.len() > MAX_TEXT_BYTES {
                return ack(socket, id, false, Some("文本超过 2 MiB 限制")).await;
            }
            if !shared.phone_exists(phone_id) {
                return Flow::Close;
            }
            match shared.deliver_to_pc(text.to_owned()).await {
                Ok(()) => ack(socket, id, true, None).await,
                Err(error) => {
                    let error = error.trim();
                    let message = if error.is_empty() {
                        "写入电脑剪贴板失败".to_string()
                    } else {
                        format!(
                            "写入电脑剪贴板失败：{}",
                            super::util::sanitize_text(error, 200)
                        )
                    };
                    ack(socket, id, false, Some(&message)).await
                }
            }
        }
        "ping" => {
            let _ = send_json(socket, &json!({"type": "pong"})).await;
            Flow::Continue
        }
        "hello" => Flow::Continue,
        _ => {
            let _ = send_json(socket, &json!({"type": "error", "message": "未知消息类型"})).await;
            Flow::Continue
        }
    }
}

// ── TLS 监听适配 ────────────────────────────────────────────────────────

struct TlsListener {
    inner: TcpListener,
    acceptor: TlsAcceptor,
    handshakes: JoinSet<Option<(TlsStream<TcpStream>, SocketAddr)>>,
}

impl axum::serve::Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            tokio::select! {
                completed = self.handshakes.join_next(), if !self.handshakes.is_empty() => {
                    if let Some(Ok(Some(pair))) = completed {
                        return pair;
                    }
                }
                accepted = self.inner.accept(), if self.handshakes.len() < MAX_TLS_HANDSHAKES => {
                    let (stream, addr) = match accepted {
                        Ok(pair) => pair,
                        Err(error) => {
                            crate::log_error!("[wetype-paste] 手机桥接 accept 失败: {error}");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            continue;
                        }
                    };
                    let acceptor = self.acceptor.clone();
                    self.handshakes.spawn(async move {
                        let stream = tokio::time::timeout(TLS_HANDSHAKE_TIMEOUT, acceptor.accept(stream))
                            .await.ok()?.ok()?;
                        Some((stream, addr))
                    });
                }
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.inner.local_addr()
    }
}
