use jni::objects::{JClass, JString};
use jni::sys::{jlong, jstring};
use jni::JNIEnv;
use serde_json::{json, Value};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;
use std::sync::Mutex;
use std::time::Duration;
use tokio::runtime::{Builder, Runtime};
use wx_ime_sdk::{
    Client, ClientOptions, ClipboardContent, Device, Error, Group, PairingCode, PairingPeer,
    PairingSession, PairingUpdate, ReceivedId,
};

const MAX_INLINE_BYTES: usize = 256 * 1024;

struct State {
    client: Client,
    own_uin: u64,
    pairing: Option<PairingSession>,
    pending: Option<ReceivedId>,
    pending_reply: Option<String>,
}

struct Node {
    rt: Runtime,
    state: Mutex<State>,
}

impl Node {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn error_kind(error: &Error) -> &'static str {
    match error {
        Error::OutcomeUnknown => "outcome_unknown",
        Error::NotPaired => "not_paired",
        Error::Business { .. } => "business",
        Error::ConfirmationRequired => "confirmation_required",
        Error::PairingInUse => "pairing_in_use",
        Error::CodeUnavailable => "code_unavailable",
        Error::Timeout(_) => "timeout",
        Error::Transport => "transport",
        Error::Http(_) => "http",
        Error::Closed => "closed",
        _ => "error",
    }
}

fn error_json(error: &Error) -> String {
    json!({
        "ok": false,
        "kind": error_kind(error),
        "message": error.to_string(),
    })
    .to_string()
}

fn closed_json() -> String {
    json!({"ok": false, "kind": "closed", "message": "native core is not open"}).to_string()
}

fn device_json(device: &Device, own_uin: u64) -> Value {
    json!({
        "uin": device.uin.to_string(),
        "name": device.name,
        "platform": device.platform,
        "supports_file_transfer": device.supports_file_transfer,
        "self": device.uin == own_uin,
    })
}

fn group_json(group: &Group, own_uin: u64) -> Value {
    json!({
        "id": group.id.to_string(),
        "devices": group.devices.iter().map(|device| device_json(device, own_uin)).collect::<Vec<_>>(),
    })
}

fn peer_json(peer: &PairingPeer, _own_uin: u64) -> Value {
    json!({
        "name": peer.name,
        "platform": peer.platform,
        "uin": peer.uin.map(|uin| uin.to_string()),
    })
}

fn read_java_string(env: &mut JNIEnv, value: &JString) -> Result<String, jni::errors::Error> {
    env.get_string(value).map(Into::into)
}

fn throw_runtime(env: &mut JNIEnv, message: &str) {
    let _ = env.throw_new("java/lang/RuntimeException", message);
}

fn json_to_jstring(env: &mut JNIEnv, output: String) -> jstring {
    match env.new_string(output) {
        Ok(value) => value.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

fn run_json<F>(env: &mut JNIEnv, action: F) -> jstring
where
    F: FnOnce() -> String,
{
    let output = match catch_unwind(AssertUnwindSafe(action)) {
        Ok(output) => output,
        Err(_) => json!({
            "ok": false,
            "kind": "internal_panic",
            "message": "native core encountered an internal error",
        })
        .to_string(),
    };
    json_to_jstring(env, output)
}

unsafe fn node_from_handle<'a>(handle: jlong) -> Option<&'a Node> {
    if handle == 0 {
        None
    } else {
        Some(&*(handle as *const c_void as *const Node))
    }
}

fn open_node(state_dir: &str, device_name: &str) -> Result<Node, String> {
    if state_dir.trim().is_empty() {
        return Err("state directory is empty".into());
    }
    if device_name.trim().is_empty() || device_name.chars().count() > 64 {
        return Err("device name must contain 1 to 64 characters".into());
    }
    let state_path = Path::new(state_dir);
    std::fs::create_dir_all(state_path).map_err(|error| format!("create state directory: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(state_path, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("set state directory permissions: {error}"))?;
    }

    let rt = Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("wetype-core")
        .enable_all()
        .build()
        .map_err(|error| format!("create async runtime: {error}"))?;

    let opened = rt.block_on(async {
        let client = Client::open(ClientOptions::new(state_path, device_name)).await?;
        let local = client.local_device().await?;
        Ok::<_, Error>((client, local))
    });
    match opened {
        Ok((client, local)) => Ok(Node {
            rt,
            state: Mutex::new(State {
                client,
                own_uin: local.uin,
                pairing: None,
                pending: None,
                pending_reply: None,
            }),
        }),
        Err(error) => {
            rt.shutdown_timeout(Duration::from_secs(2));
            Err(error.to_string())
        }
    }
}

fn status_json(node: &Node) -> String {
    let client = node.lock().client.clone();
    let result = node.rt.block_on(async {
        let local = client.local_device().await?;
        let devices = client.devices().await?;
        Ok::<_, Error>((local, devices))
    });
    match result {
        Ok((local, devices)) => {
            let paired = devices.iter().any(|device| device.uin != local.uin);
            let own = local.uin;
            json!({
                "ok": true,
                "local": {"uin": local.uin.to_string(), "name": local.name},
                "paired": paired,
                "devices": devices.iter().map(|device| device_json(device, own)).collect::<Vec<_>>(),
            })
            .to_string()
        }
        Err(error) => error_json(&error),
    }
}

fn request_code_json(node: &Node) -> String {
    let client = node.lock().client.clone();
    if node.lock().pairing.is_some() {
        return json!({"ok": false, "kind": "pairing_in_use", "message": "another pairing session is active"}).to_string();
    }
    match node.rt.block_on(client.request_pairing_code()) {
        Ok(session) => {
            let code = session.code().map(PairingCode::expose).unwrap_or_default().to_string();
            node.lock().pairing = Some(session);
            json!({"ok": true, "code": code}).to_string()
        }
        Err(error) => error_json(&error),
    }
}

fn join_code_json(node: &Node, code: &str) -> String {
    let client = node.lock().client.clone();
    if node.lock().pairing.is_some() {
        return json!({"ok": false, "kind": "pairing_in_use", "message": "another pairing session is active"}).to_string();
    }
    let code = match PairingCode::parse(code) {
        Ok(code) => code,
        Err(error) => {
            return json!({"ok": false, "kind": "invalid_code", "message": error.to_string()}).to_string()
        }
    };
    match node.rt.block_on(client.join(code)) {
        Ok(session) => {
            node.lock().pairing = Some(session);
            json!({"ok": true, "state": "join_pending"}).to_string()
        }
        Err(error) => error_json(&error),
    }
}

fn poll_pairing_json(node: &Node) -> String {
    let mut session = match node.lock().pairing.take() {
        Some(session) => session,
        None => return json!({"ok": true, "state": "idle"}).to_string(),
    };
    let update = node.rt.block_on(session.next_update());
    let own_uin = node.lock().own_uin;
    match update {
        Ok(PairingUpdate::AwaitingPeer) => {
            node.lock().pairing = Some(session);
            json!({"ok": true, "state": "awaiting_peer"}).to_string()
        }
        Ok(PairingUpdate::ConfirmationRequired { peer_name, peer_platform }) => {
            node.lock().pairing = Some(session);
            json!({
                "ok": true,
                "state": "confirmation_required",
                "peer_name": peer_name,
                "peer_platform": peer_platform,
            })
            .to_string()
        }
        Ok(PairingUpdate::Paired { group, peer }) => {
            let out = json!({
                "ok": true,
                "state": "paired",
                "peer": peer_json(&peer, own_uin),
                "group": group_json(&group, own_uin),
            })
            .to_string();
            drop(session);
            out
        }
        Ok(PairingUpdate::Expired) => json!({"ok": true, "state": "expired"}).to_string(),
        Ok(PairingUpdate::Cancelled) => json!({"ok": true, "state": "cancelled"}).to_string(),
        Ok(PairingUpdate::CodeUnavailable) => {
            json!({"ok": true, "state": "code_unavailable"}).to_string()
        }
        Err(error) => {
            node.lock().pairing = Some(session);
            error_json(&error)
        }
    }
}

fn confirm_pairing_json(node: &Node) -> String {
    let mut session = match node.lock().pairing.take() {
        Some(session) => session,
        None => return json!({"ok": false, "kind": "no_pairing", "message": "no pairing session is active"}).to_string(),
    };
    match node.rt.block_on(session.confirm()) {
        Ok((group, peer)) => {
            let own_uin = node.lock().own_uin;
            json!({
                "ok": true,
                "state": "paired",
                "peer": peer_json(&peer, own_uin),
                "group": group_json(&group, own_uin),
            })
            .to_string()
        }
        Err(error) => {
            node.lock().pairing = Some(session);
            error_json(&error)
        }
    }
}

fn cancel_pairing_json(node: &Node) -> String {
    let session = node.lock().pairing.take();
    match session {
        Some(mut session) => match node.rt.block_on(session.cancel()) {
            Ok(()) => json!({"ok": true, "state": "cancelled"}).to_string(),
            Err(error) => error_json(&error),
        },
        None => json!({"ok": true, "state": "idle"}).to_string(),
    }
}

fn unpair_json(node: &Node) -> String {
    let client = node.lock().client.clone();
    let own_uin = node.lock().own_uin;
    let result = node.rt.block_on(async {
        let devices = client.devices().await?;
        let mut first_error: Option<Error> = None;
        let mut attempted = 0usize;
        for device in devices.iter().filter(|device| device.uin != own_uin) {
            attempted += 1;
            if let Err(error) = client.unbind(device.uin).await {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
        let remaining_devices = client.devices().await?;
        let peers_left = remaining_devices.iter().filter(|device| device.uin != own_uin).count();
        Ok::<_, Error>((attempted, peers_left, first_error))
    });
    match result {
        Ok((attempted, peers_left, first_error)) => {
            if peers_left == 0 {
                json!({"ok": true, "attempted": attempted, "peers_left": 0}).to_string()
            } else if let Some(error) = first_error {
                error_json(&error)
            } else {
                json!({"ok": false, "kind": "unpair_incomplete", "message": format!("{peers_left} peer device(s) remain paired")}).to_string()
            }
        }
        Err(error) => error_json(&error),
    }
}

fn send_text_json(node: &Node, text: &str) -> String {
    if text.is_empty() {
        return json!({"ok": false, "kind": "empty", "message": "text is empty"}).to_string();
    }
    let bytes = text.len();
    if bytes > MAX_INLINE_BYTES {
        return json!({"ok": false, "kind": "too_large", "message": "text exceeds the inline text limit", "bytes": bytes}).to_string();
    }
    let client = node.lock().client.clone();
    match node.rt.block_on(client.send_text(text)) {
        Ok(receipt) => json!({
            "ok": true,
            "version": receipt.version.to_string(),
            "bytes": bytes,
        })
        .to_string(),
        Err(error) => error_json(&error),
    }
}

fn poll_remote_json(node: &Node) -> String {
    if let Some(reply) = node.lock().pending_reply.clone() {
        return reply;
    }
    let client = node.lock().client.clone();
    match node.rt.block_on(client.poll_clipboard_once()) {
        Ok(Some(received)) => {
            let id = received.id.clone();
            let version = received.id.version().to_string();
            let from_uin = received.source.uin.to_string();
            let from_name = received.source.name;
            let reply = match received.content {
                ClipboardContent::Text(text) => {
                    let bytes = text.len();
                    if bytes > MAX_INLINE_BYTES {
                        json!({
                            "ok": true,
                            "kind": "too_large",
                            "bytes": bytes,
                            "version": version,
                            "from_uin": from_uin,
                            "from_name": from_name,
                        })
                        .to_string()
                    } else {
                        json!({
                            "ok": true,
                            "kind": "text",
                            "text": text,
                            "bytes": bytes,
                            "version": version,
                            "from_uin": from_uin,
                            "from_name": from_name,
                        })
                        .to_string()
                    }
                }
                ClipboardContent::Image(image) => json!({
                    "ok": true,
                    "kind": "unsupported",
                    "media": "image",
                    "bytes": image.bytes,
                    "version": version,
                    "from_uin": from_uin,
                    "from_name": from_name,
                })
                .to_string(),
            };
            let mut state = node.lock();
            state.pending = Some(id);
            state.pending_reply = Some(reply.clone());
            reply
        }
        Ok(None) => json!({"ok": true, "kind": "none"}).to_string(),
        Err(error) => error_json(&error),
    }
}

fn ack_json(node: &Node) -> String {
    let pending = node.lock().pending.take();
    let Some(id) = pending else {
        node.lock().pending_reply = None;
        return json!({"ok": true, "acked": false}).to_string();
    };
    let client = node.lock().client.clone();
    match node.rt.block_on(client.acknowledge(id.clone())) {
        Ok(()) => {
            node.lock().pending_reply = None;
            json!({"ok": true, "acked": true, "version": id.version().to_string()}).to_string()
        }
        Err(error) => {
            let mut state = node.lock();
            if state.pending.is_none() {
                state.pending = Some(id);
            }
            error_json(&error)
        }
    }
}

fn reconnect_json(node: &Node) -> String {
    let client = node.lock().client.clone();
    match node.rt.block_on(client.reconnect()) {
        Ok(()) => json!({"ok": true}).to_string(),
        Err(error) => error_json(&error),
    }
}

fn close_node(node: Box<Node>) {
    let Node { rt, state } = *node;
    let state = state.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner());
    let State { client, pairing, .. } = state;
    if let Some(mut session) = pairing {
        let _ = rt.block_on(session.cancel());
    }
    let _ = rt.block_on(client.shutdown());
    rt.shutdown_timeout(Duration::from_secs(2));
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeOpen(
    mut env: JNIEnv,
    _class: JClass,
    state_dir: JString,
    device_name: JString,
) -> jlong {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let state_dir = read_java_string(&mut env, &state_dir)
            .map_err(|error| format!("read state directory: {error}"))?;
        let device_name = read_java_string(&mut env, &device_name)
            .map_err(|error| format!("read device name: {error}"))?;
        open_node(&state_dir, &device_name)
    }));
    match result {
        Ok(Ok(node)) => Box::into_raw(Box::new(node)) as jlong,
        Ok(Err(message)) => {
            throw_runtime(&mut env, &format!("open sync core failed: {message}"));
            0
        }
        Err(_) => {
            throw_runtime(&mut env, "open sync core failed");
            0
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeClose(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if handle == 0 {
        return;
    }
    let node = unsafe { Box::from_raw(handle as *mut c_void as *mut Node) };
    let _ = catch_unwind(AssertUnwindSafe(move || close_node(node)));
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeStatus(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    run_json(&mut env, || match unsafe { node_from_handle(handle) } {
        Some(node) => status_json(node),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeRequestCode(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    run_json(&mut env, || match unsafe { node_from_handle(handle) } {
        Some(node) => request_code_json(node),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeJoinCode(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    code: JString,
) -> jstring {
    let code = match read_java_string(&mut env, &code) {
        Ok(code) => code,
        Err(error) => {
            let output = json!({"ok": false, "kind": "invalid_code", "message": error.to_string()}).to_string();
            return json_to_jstring(&mut env, output);
        }
    };
    run_json(&mut env, || match unsafe { node_from_handle(handle) } {
        Some(node) => join_code_json(node, &code),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativePollPairing(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    run_json(&mut env, || match unsafe { node_from_handle(handle) } {
        Some(node) => poll_pairing_json(node),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeConfirmPairing(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    run_json(&mut env, || match unsafe { node_from_handle(handle) } {
        Some(node) => confirm_pairing_json(node),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeCancelPairing(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    run_json(&mut env, || match unsafe { node_from_handle(handle) } {
        Some(node) => cancel_pairing_json(node),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeUnpair(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    run_json(&mut env, || match unsafe { node_from_handle(handle) } {
        Some(node) => unpair_json(node),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeSendText(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    text: JString,
) -> jstring {
    let text = match read_java_string(&mut env, &text) {
        Ok(text) => text,
        Err(error) => {
            let output = json!({"ok": false, "kind": "error", "message": error.to_string()}).to_string();
            return json_to_jstring(&mut env, output);
        }
    };
    run_json(&mut env, || match unsafe { node_from_handle(handle) } {
        Some(node) => send_text_json(node, &text),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativePollRemote(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    run_json(&mut env, || match unsafe { node_from_handle(handle) } {
        Some(node) => poll_remote_json(node),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeAck(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    run_json(&mut env, || match unsafe { node_from_handle(handle) } {
        Some(node) => ack_json(node),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeReconnect(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    run_json(&mut env, || match unsafe { node_from_handle(handle) } {
        Some(node) => reconnect_json(node),
        None => closed_json(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_limit_is_exactly_256_kib() {
        assert_eq!(MAX_INLINE_BYTES, 262_144);
        let limit = "a".repeat(MAX_INLINE_BYTES);
        assert_eq!(limit.len(), MAX_INLINE_BYTES);
        let over = "a".repeat(MAX_INLINE_BYTES + 1);
        assert!(over.len() > MAX_INLINE_BYTES);
    }

    #[test]
    fn multibyte_text_is_measured_in_utf8_bytes() {
        let cjk = "汉".repeat(87_382); // 262146 bytes
        assert!(cjk.len() > MAX_INLINE_BYTES);
        assert!(cjk.chars().count() < MAX_INLINE_BYTES);
    }

    #[test]
    fn error_mapping_distinguishes_retryable_unknown_outcome() {
        assert_eq!(error_kind(&Error::OutcomeUnknown), "outcome_unknown");
        assert_eq!(error_kind(&Error::NotPaired), "not_paired");
        assert_eq!(
            error_kind(&Error::Business { command: 36, status: 5 }),
            "business"
        );
        let text = error_json(&Error::OutcomeUnknown);
        let parsed: Value = serde_json::from_str(&text).expect("valid json");
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["kind"], "outcome_unknown");
    }

    #[test]
    fn closed_handle_returns_structured_error() {
        let parsed: Value = serde_json::from_str(&closed_json()).expect("valid json");
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["kind"], "closed");
    }
}
