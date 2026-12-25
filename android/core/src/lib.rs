use jni::objects::{JByteArray, JClass, JObject, JString, JValue};
use jni::sys::{jbyteArray, jlong, jstring};
use jni::JNIEnv;
use serde_json::{json, Value};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::runtime::{Builder, Runtime};
use wx_ime_sdk::{
    Client, ClientOptions, ClipboardContent, Device, DownloadedImage, Error, Group, PairingCode,
    PairingPeer, PairingSession, PairingUpdate, ReceivedClipboard, ReceivedId, SendReceipt,
    MAX_IMAGE_BYTES,
};

const MAX_INLINE_BYTES: usize = 256 * 1024;

struct State {
    client: Client,
    own_uin: u64,
    pairing: Option<PairingSession>,
    pending: Option<Arc<PendingReply>>,
}

struct PendingReply {
    id: ReceivedId,
    json: String,
    image: Option<DownloadedImage>,
}

impl PendingReply {
    fn new(received: ReceivedClipboard) -> Self {
        let mut reply = json!({
            "ok": true,
            "version": received.id.version().to_string(),
            "from_uin": received.source.uin.to_string(),
            "from_name": received.source.name,
        });
        // Keep the cache reference private to Rust. Java requests verified bytes
        // only if this receipt still wins the local clipboard race.
        let image = match received.content {
            ClipboardContent::Text(text) => {
                reply["bytes"] = text.len().into();
                if text.len() > MAX_INLINE_BYTES {
                    reply["kind"] = "too_large".into();
                } else {
                    reply["kind"] = "text".into();
                    reply["text"] = text.into();
                }
                None
            }
            ClipboardContent::Image(image) => {
                reply["kind"] = "image".into();
                reply["bytes"] = image.bytes.into();
                Some(image)
            }
        };
        Self {
            id: received.id,
            json: reply.to_string(),
            image,
        }
    }

    fn replay(
        &self,
        valid: Result<bool, Error>,
        acknowledge: impl FnOnce() -> Result<(), Error>,
    ) -> String {
        match valid {
            Ok(true) => self.json.clone(),
            Ok(false) => match acknowledge() {
                Ok(()) => json!({"ok": true, "kind": "none"}).to_string(),
                Err(error) => error_json(&error),
            },
            Err(error) => error_json(&error),
        }
    }
}

struct Node {
    rt: Runtime,
    state: Mutex<State>,
}

impl Node {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn error_kind(error: &Error) -> &'static str {
    match error {
        Error::Canceled => "canceled",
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
        Error::Invalid("session not initialized") => "disconnected",
        Error::Invalid("object exceeds server COS limit") | Error::CosHttp(413) => "too_large",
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

#[derive(Debug)]
struct OpenError {
    message: String,
    retry: bool,
}

impl From<String> for OpenError {
    fn from(message: String) -> Self {
        Self {
            message,
            retry: false,
        }
    }
}

impl From<Error> for OpenError {
    fn from(error: Error) -> Self {
        // A previous worker can still be closing the identity after a fast restart.
        let retry = matches!(
            error,
            Error::IdentityInUse
                | Error::Transport
                | Error::Timeout(_)
                | Error::Http(408 | 429 | 500..=599)
        );
        Self {
            message: error.to_string(),
            retry,
        }
    }
}

fn json_to_jstring(env: &mut JNIEnv, output: String) -> jstring {
    match env.new_string(output) {
        Ok(value) => value.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

fn run_json<F>(env: &mut JNIEnv, action: F) -> jstring
where
    F: FnOnce(&mut JNIEnv) -> String,
{
    let output = match catch_unwind(AssertUnwindSafe(|| action(env))) {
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
    if handle == 0 || handle == -1 {
        None
    } else {
        Some(&*(handle as *const c_void as *const Node))
    }
}

fn open_node(state_dir: &str, device_name: &str) -> Result<Node, OpenError> {
    if state_dir.trim().is_empty() {
        return Err("state directory is empty".to_string().into());
    }
    if device_name.trim().is_empty() || device_name.chars().count() > 64 {
        return Err("device name must contain 1 to 64 characters"
            .to_string()
            .into());
    }
    let state_path = Path::new(state_dir);
    std::fs::create_dir_all(state_path)
        .map_err(|error| format!("create state directory: {error}"))?;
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
            }),
        }),
        Err(error) => {
            rt.shutdown_timeout(Duration::from_secs(2));
            Err(error.into())
        }
    }
}

fn status_json(node: &Node) -> String {
    let client = node.lock().client.clone();
    let result = node.rt.block_on(async {
        let local = client.local_device().await?;
        let group = client.group().await?;
        Ok::<_, Error>((local, group))
    });
    match result {
        Ok((local, group)) => {
            let own = local.uin;
            let group_id = group
                .as_ref()
                .map(|group| group.id.to_string())
                .unwrap_or_default();
            let devices = group.map(|group| group.devices).unwrap_or_default();
            let paired = devices.iter().any(|device| device.uin == own)
                && devices.iter().any(|device| device.uin != own);
            json!({
                "ok": true,
                "local": {"uin": local.uin.to_string(), "name": local.name},
                "paired": paired,
                "group_id": group_id,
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
            let code = session
                .code()
                .map(PairingCode::expose)
                .unwrap_or_default()
                .to_string();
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
            return json!({"ok": false, "kind": "invalid_code", "message": error.to_string()})
                .to_string()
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
        Ok(PairingUpdate::ConfirmationRequired {
            peer_name,
            peer_platform,
        }) => {
            let request_id = session.pending_request_id().map(str::to_owned);
            node.lock().pairing = Some(session);
            json!({
                "ok": true,
                "state": "confirmation_required",
                "request_id": request_id,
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

fn matches_request(current: Option<&str>, shown: &str) -> bool {
    !shown.is_empty() && current == Some(shown)
}

fn confirm_pairing_json(node: &Node, request_id: &str) -> String {
    let mut session = match node.lock().pairing.take() {
        Some(session) => session,
        None => return json!({"ok": false, "kind": "no_pairing", "message": "no pairing session is active"}).to_string(),
    };
    if !matches_request(session.pending_request_id(), request_id) {
        node.lock().pairing = Some(session);
        return json!({"ok": false, "kind": "stale_request", "message": "配对请求已变化，请重新核对"}).to_string();
    }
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

fn selected_peer(group: &Group, own: u64, group_id: u64, peer: u64) -> bool {
    group.id == group_id
        && peer != 0
        && peer != own
        && group.devices.iter().any(|d| d.uin == own)
        && group.devices.iter().any(|d| d.uin == peer)
}

fn removal_confirmed(before: &Group, after: Option<&Group>, own: u64, peer: u64) -> bool {
    let Some(after) = after else {
        // A two-member group can disappear after the only peer has left. In a
        // larger group, losing access to its membership is not corroboration.
        return before.devices.iter().all(|d| d.uin == own || d.uin == peer);
    };
    after.id == before.id
        && !after.devices.iter().any(|d| d.uin == peer)
        && before
            .devices
            .iter()
            .filter(|d| d.uin != peer)
            .all(|device| after.devices.iter().any(|d| d.uin == device.uin))
}

fn unpair_json(node: &Node, group_id: u64, peer: u64) -> String {
    let client = node.lock().client.clone();
    let own = node.lock().own_uin;
    let result = node.rt.block_on(async {
        let group = client.group().await?.ok_or(Error::NotPaired)?;
        if !selected_peer(&group, own, group_id, peer) {
            return Err(Error::Invalid("device group or selected peer changed"));
        }
        client.unbind(peer).await?;
        let after = client.group().await?;
        if !removal_confirmed(&group, after.as_ref(), own, peer) {
            return Err(Error::Invalid("peer removal not confirmed"));
        }
        Ok(())
    });
    match result {
        Ok(()) => json!({"ok": true, "removed": peer.to_string()}).to_string(),
        Err(error) => error_json(&error),
    }
}

fn can_publish(env: &mut JNIEnv, current: &JObject, version: u64) -> bool {
    env.call_method(current, "test", "(J)Z", &[JValue::Long(version as jlong)])
        .and_then(|result| result.z())
        .unwrap_or(false)
}

fn send_text_json(
    node: &Node,
    text: &str,
    group_id: u64,
    current: impl FnMut(u64) -> bool,
) -> String {
    if text.is_empty() {
        return json!({"ok": false, "kind": "empty", "message": "text is empty"}).to_string();
    }
    let bytes = text.len();
    if bytes > MAX_INLINE_BYTES {
        return json!({"ok": false, "kind": "too_large", "message": "text exceeds the inline text limit", "bytes": bytes}).to_string();
    }
    let client = node.lock().client.clone();
    send_result(
        node.rt
            .block_on(client.send_text_to_group_if(text, group_id, current)),
        bytes,
    )
}

fn send_result(result: Result<SendReceipt, Error>, bytes: usize) -> String {
    match result {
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
    let client = node.lock().client.clone();
    // Never reapply a cached reply after expiry or a membership change. Keep it
    // pending on transient failures, including a failed durable cursor update.
    let pending = node.lock().pending.clone();
    if let Some(pending) = pending {
        let valid = node.rt.block_on(client.pending_is_valid(&pending.id));
        return pending.replay(valid, || acknowledge_pending(node, &pending.id));
    }
    match node.rt.block_on(client.poll_clipboard_once()) {
        Ok(Some(received)) => {
            let pending = Arc::new(PendingReply::new(received));
            node.lock().pending = Some(pending.clone());
            pending.json.clone()
        }
        Ok(None) => json!({"ok": true, "kind": "none"}).to_string(),
        Err(error) => error_json(&error),
    }
}

fn pending_image(node: &Node) -> Result<Option<Vec<u8>>, Error> {
    let Some(pending) = node.lock().pending.clone() else {
        return Ok(None);
    };
    let Some(image) = &pending.image else {
        return Ok(None);
    };
    let client = node.lock().client.clone();
    node.rt.block_on(async {
        let Some(bytes) = image.read_available().await? else {
            return Ok(None);
        };
        // The download may have outlived the original group or expiry.
        Ok(client.pending_is_valid(&pending.id).await?.then_some(bytes))
    })
}

fn acknowledge_pending(node: &Node, id: &ReceivedId) -> Result<(), Error> {
    let client = node.lock().client.clone();
    node.rt.block_on(client.acknowledge(id.clone()))?;
    node.lock().pending = None;
    Ok(())
}

fn ack_json(node: &Node) -> String {
    let pending = node.lock().pending.clone();
    let Some(pending) = pending else {
        return json!({"ok": true, "acked": false}).to_string();
    };
    let id = &pending.id;
    match acknowledge_pending(node, id) {
        Ok(()) => {
            json!({"ok": true, "acked": true, "version": id.version().to_string()}).to_string()
        }
        Err(error) => error_json(&error),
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
    let state = state
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let State {
        client, pairing, ..
    } = state;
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
        Ok(Err(error)) => {
            let class = if error.retry {
                "com/wetype/link/NativeCore$RetryableOpenException"
            } else {
                "java/lang/RuntimeException"
            };
            let _ = env.throw_new(class, format!("open sync core failed: {}", error.message));
            0
        }
        Err(_) => {
            let _ = env.throw_new("java/lang/RuntimeException", "open sync core failed");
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
    if handle == 0 || handle == -1 {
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
    run_json(&mut env, |_| match unsafe { node_from_handle(handle) } {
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
    run_json(&mut env, |_| match unsafe { node_from_handle(handle) } {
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
            let output = json!({"ok": false, "kind": "invalid_code", "message": error.to_string()})
                .to_string();
            return json_to_jstring(&mut env, output);
        }
    };
    run_json(&mut env, |_| match unsafe { node_from_handle(handle) } {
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
    run_json(&mut env, |_| match unsafe { node_from_handle(handle) } {
        Some(node) => poll_pairing_json(node),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeConfirmRequest(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    request_id: JString,
) -> jstring {
    let request_id = read_java_string(&mut env, &request_id).unwrap_or_default();
    run_json(&mut env, |_| match unsafe { node_from_handle(handle) } {
        Some(node) => confirm_pairing_json(node, &request_id),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeCancelPairing(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    run_json(&mut env, |_| match unsafe { node_from_handle(handle) } {
        Some(node) => cancel_pairing_json(node),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeUnpairPeer(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    group_id: jlong,
    peer: jlong,
) -> jstring {
    run_json(&mut env, |_| match unsafe { node_from_handle(handle) } {
        Some(node) => unpair_json(node, group_id as u64, peer as u64),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeSendToGroup(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    text: JString,
    group_id: jlong,
    current: JObject,
) -> jstring {
    let text = match read_java_string(&mut env, &text) {
        Ok(text) => text,
        Err(error) => {
            let output =
                json!({"ok": false, "kind": "error", "message": error.to_string()}).to_string();
            return json_to_jstring(&mut env, output);
        }
    };
    run_json(&mut env, |env| match unsafe { node_from_handle(handle) } {
        Some(node) => send_text_json(node, &text, group_id as u64, |version| {
            can_publish(env, &current, version)
        }),
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeSendImageToGroup(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    image: JByteArray,
    group_id: jlong,
    current: JObject,
) -> jstring {
    // Bound the Java array before copying it into native memory.
    let len = env.get_array_length(&image).unwrap_or_default() as usize;
    if len == 0 || len > MAX_IMAGE_BYTES {
        let kind = if len == 0 { "empty" } else { "too_large" };
        return json_to_jstring(
            &mut env,
            json!({"ok": false, "kind": kind, "message": "invalid image size", "bytes": len})
                .to_string(),
        );
    }
    let bytes = match env.convert_byte_array(image) {
        Ok(bytes) => bytes,
        Err(_) => return json_to_jstring(&mut env, error_json(&Error::Invalid("image bytes"))),
    };
    run_json(&mut env, |env| match unsafe { node_from_handle(handle) } {
        Some(node) => {
            let client = node.lock().client.clone();
            send_result(
                node.rt.block_on(client.send_image_to_group_if(
                    &bytes,
                    group_id as u64,
                    |version| can_publish(env, &current, version),
                )),
                len,
            )
        }
        None => closed_json(),
    })
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativeReadImage(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jbyteArray {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let node = unsafe { node_from_handle(handle) }.ok_or(Error::Closed)?;
        pending_image(node)
    }));
    match result {
        Ok(Ok(Some(bytes))) => env
            .byte_array_from_slice(&bytes)
            .map(JByteArray::into_raw)
            .unwrap_or(ptr::null_mut()),
        Ok(Ok(None)) => ptr::null_mut(),
        Ok(Err(_)) | Err(_) => {
            // The worker preserves the pending receipt on transient failures.
            let _ = env.throw_new(
                "java/lang/IllegalStateException",
                "could not load pending image",
            );
            ptr::null_mut()
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_wetype_link_NativeCore_nativePollRemote(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    run_json(&mut env, |_| match unsafe { node_from_handle(handle) } {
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
    run_json(&mut env, |_| match unsafe { node_from_handle(handle) } {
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
    run_json(&mut env, |_| match unsafe { node_from_handle(handle) } {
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
            error_kind(&Error::Business {
                command: 36,
                status: 5
            }),
            "business"
        );
        let text = error_json(&Error::OutcomeUnknown);
        let parsed: Value = serde_json::from_str(&text).expect("valid json");
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["kind"], "outcome_unknown");
    }

    #[test]
    fn server_upload_limits_are_not_retried() {
        for error in [
            Error::Invalid("object exceeds server COS limit"),
            Error::CosHttp(413),
        ] {
            let reply: Value =
                serde_json::from_str(&send_result(Err(error), MAX_IMAGE_BYTES)).unwrap();
            assert_eq!(reply["ok"], false);
            assert_eq!(reply["kind"], "too_large");
        }
    }

    #[test]
    fn only_transient_open_failures_retry() {
        for error in [
            Error::Transport,
            Error::Timeout("open"),
            Error::IdentityInUse,
            Error::Http(503),
            Error::Http(429),
        ] {
            assert!(OpenError::from(error).retry);
        }
        assert!(!OpenError::from(Error::Invalid("device name")).retry);
        assert!(!OpenError::from(Error::Http(403)).retry);
    }

    #[test]
    fn confirmation_rejects_changed_or_missing_request() {
        assert!(matches_request(Some("one"), "one"));
        assert!(!matches_request(Some("two"), "one"));
        assert!(!matches_request(None, "one"));
        assert!(!matches_request(Some(""), ""));
    }

    #[test]
    fn unpair_rejects_self_unknown_peer_and_group_changes() {
        let group = Group {
            id: 7,
            devices: [1, 2, 3]
                .into_iter()
                .map(|uin| Device {
                    uin,
                    name: "same name".into(),
                    platform: 1,
                    supports_file_transfer: false,
                })
                .collect(),
        };
        assert!(selected_peer(&group, 1, 7, 2));
        assert!(!selected_peer(&group, 1, 7, 1));
        assert!(!selected_peer(&group, 1, 7, 4));
        assert!(!selected_peer(&group, 4, 7, 2));
        assert!(!selected_peer(&group, 1, 8, 2));
        assert!(!removal_confirmed(&group, Some(&group), 1, 2));
        assert!(!removal_confirmed(&group, None, 1, 2));
        let mut after = group.clone();
        after.devices.remove(1);
        assert!(removal_confirmed(&group, Some(&after), 1, 2));
        assert!(removal_confirmed(&after, None, 1, 3));
        after.devices.pop();
        assert!(!removal_confirmed(&group, Some(&after), 1, 2));
    }

    fn pending_reply(content: ClipboardContent) -> PendingReply {
        PendingReply::new(ReceivedClipboard {
            id: serde_json::from_value(
                json!({"group": 1, "version": 2, "from_uin": 3, "trace_id": "test"}),
            )
            .unwrap(),
            source: Device {
                uin: 3,
                name: "source".into(),
                platform: 1,
                supports_file_transfer: false,
            },
            content,
            expire_at: 10,
        })
    }

    #[test]
    fn pending_image_replays_only_metadata_without_exposing_cache_details() {
        let image = DownloadedImage {
            path: "private/path.image".into(),
            bytes: MAX_IMAGE_BYTES,
            sha256: "digest".into(),
        };
        let pending = pending_reply(ClipboardContent::Image(image.clone()));
        assert_eq!(pending.image.as_ref().unwrap().path, image.path);
        let replay = pending.replay(Ok(true), || panic!("image is not written yet"));
        assert_eq!(
            serde_json::from_str::<Value>(&replay).unwrap(),
            json!({
                "ok": true, "kind": "image", "bytes": MAX_IMAGE_BYTES,
                "version": "2", "from_uin": "3", "from_name": "source"
            })
        );
        let stale = pending.replay(Ok(false), || Ok(()));
        assert_eq!(
            serde_json::from_str::<Value>(&stale).unwrap()["kind"],
            "none"
        );
    }

    #[test]
    fn oversized_text_is_skipped_even_when_images_are_enabled() {
        let pending = pending_reply(ClipboardContent::Text("a".repeat(MAX_INLINE_BYTES + 1)));
        let reply: Value = serde_json::from_str(&pending.json).unwrap();
        assert_eq!(reply["kind"], "too_large");
        assert!(reply.get("text").is_none());
        assert!(pending.image.is_none());
    }

    #[test]
    fn invalid_or_unverified_cached_text_is_never_returned() {
        let pending = pending_reply(ClipboardContent::Text("cached-text".into()));
        let valid = pending.replay(Ok(true), || panic!("valid receipt should remain pending"));
        let reply: Value = serde_json::from_str(&valid).unwrap();
        assert_eq!(reply["kind"], "text");
        assert_eq!(reply["text"], "cached-text");
        assert!(pending.image.is_none());
        let offline = pending.replay(Err(Error::Transport), || {
            panic!("no ack on transport error")
        });
        assert_eq!(
            serde_json::from_str::<Value>(&offline).unwrap()["kind"],
            "transport"
        );
        let failed = pending.replay(Ok(false), || Err(Error::Invalid("failed ack")));
        assert_eq!(serde_json::from_str::<Value>(&failed).unwrap()["ok"], false);
        let cleared = pending.replay(Ok(false), || Ok(()));
        assert_eq!(
            serde_json::from_str::<Value>(&cleared).unwrap()["kind"],
            "none"
        );
    }

    #[test]
    fn closed_handle_returns_structured_error() {
        let parsed: Value = serde_json::from_str(&closed_json()).expect("valid json");
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["kind"], "closed");
    }
}
