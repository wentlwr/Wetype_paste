use super::util::{
    ct_eq, now_ms, random_hex, render_qr, sanitize_text, sha256_hex, write_private,
};
use super::{BridgeInfo, BridgeSnapshot, PhoneSink, PhoneView};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch, Notify};
use tokio::task::JoinHandle;

pub(crate) const MAX_PHONES: usize = 32;
pub(crate) const JOIN_TOKEN_TTL: Duration = Duration::from_secs(300);
pub(crate) const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;

const EVENT_CAPACITY: usize = 256;
const MAX_NAME_CHARS: usize = 24;
const MAX_UA_CHARS: usize = 200;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn read<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|e| e.into_inner())
}

fn write<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PhoneRecord {
    pub id: String,
    pub name: String,
    /// 长期设备令牌的 SHA-256（hex），明文只在加入响应里返回一次。
    pub token_hash: String,
    pub ua: String,
    pub joined_at: u64,
    pub last_seen: u64,
}

struct JoinToken {
    token: String,
    expires_at: Instant,
}

#[derive(Debug)]
pub(crate) enum JoinError {
    Invalid,
    Expired,
    TooMany,
    Internal(String),
}

#[derive(Debug, Clone)]
pub(crate) struct CachedClip {
    pub text: String,
    pub ts: u64,
}

/// 广播给所有已认证在线手机的事件。
#[derive(Debug, Clone)]
pub(crate) enum Event {
    /// 预序列化好的 `clip` 消息 JSON。
    Clip(Arc<str>),
    /// 被吊销的手机 id；对应连接应关闭。
    Revoke(String),
}

struct Inner {
    phones_path: PathBuf,
    base_url: String,
    info: RwLock<BridgeInfo>,
    join: Mutex<Option<JoinToken>>,
    join_ttl: Duration,
    phones: Mutex<Vec<PhoneRecord>>,
    online: Mutex<HashMap<String, BTreeSet<u64>>>,
    next_conn_id: AtomicU64,
    next_clip_id: AtomicU64,
    clip: Mutex<Option<CachedClip>>,
    events: broadcast::Sender<Event>,
    shutdown_tx: watch::Sender<bool>,
    running: AtomicBool,
    notify: Arc<Notify>,
    pc_name: String,
    sink: PhoneSink,
    server_task: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Clone)]
pub(crate) struct Shared {
    inner: Arc<Inner>,
}

impl Shared {
    pub(crate) fn new(
        state_dir: PathBuf,
        info: BridgeInfo,
        pc_name: String,
        sink: PhoneSink,
        notify: Arc<Notify>,
        join_ttl: Duration,
    ) -> Self {
        let bridge_dir = state_dir.join("bridge");
        let phones_path = bridge_dir.join("phones.json");
        let phones = load_phones(&phones_path);
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let (shutdown_tx, _) = watch::channel(false);
        let shared = Self {
            inner: Arc::new(Inner {
                phones_path,
                base_url: info.url.clone(),
                info: RwLock::new(info),
                join: Mutex::new(None),
                join_ttl,
                phones: Mutex::new(phones),
                online: Mutex::new(HashMap::new()),
                next_conn_id: AtomicU64::new(1),
                next_clip_id: AtomicU64::new(1),
                clip: Mutex::new(None),
                events,
                shutdown_tx,
                running: AtomicBool::new(true),
                notify,
                pc_name,
                sink,
                server_task: Mutex::new(None),
            }),
        };
        shared.issue_join_token();
        shared
    }

    pub(crate) fn set_server_task(&self, task: JoinHandle<()>) {
        *lock(&self.inner.server_task) = Some(task);
    }

    pub(crate) fn is_running(&self) -> bool {
        self.inner.running.load(Ordering::Acquire)
    }

    pub(crate) fn pc_name(&self) -> &str {
        &self.inner.pc_name
    }

    pub(crate) fn notify_sync(&self) {
        self.inner.notify.notify_one();
    }

    /// 手机发来的文本写入电脑剪贴板；由 sync 层提供的 sink 完成实际操作。
    pub(crate) async fn deliver_to_pc(&self, text: String) -> Result<(), String> {
        (self.inner.sink)(text).await
    }

    pub(crate) fn mark_stopped(&self) {
        self.inner.running.store(false, Ordering::Release);
    }

    // ── 加入令牌与 BridgeInfo ────────────────────────────────────────────

    pub(crate) fn info(&self) -> BridgeInfo {
        let mut info = read(&self.inner.info).clone();
        info.token_expires_in = self.join_seconds_left();
        info
    }

    fn join_seconds_left(&self) -> u64 {
        let join = lock(&self.inner.join);
        let Some(current) = join.as_ref() else {
            return 0;
        };
        let left = current.expires_at.saturating_duration_since(Instant::now());
        let secs = left.as_secs();
        // 向上取整：刚生成时显示完整的 300 秒。
        if left.subsec_nanos() > 0 {
            secs.saturating_add(1)
        } else {
            secs
        }
    }

    pub(crate) fn issue_join_token(&self) -> BridgeInfo {
        let token = random_hex(16);
        let join_url = format!("{}join?token={}", self.inner.base_url, token);
        let qr = render_qr(&join_url);
        {
            let mut join = lock(&self.inner.join);
            *join = Some(JoinToken {
                token,
                expires_at: Instant::now() + self.inner.join_ttl,
            });
        }
        {
            let mut info = write(&self.inner.info);
            info.join_url = join_url;
            info.qr = qr;
        }
        self.info()
    }

    pub(crate) fn rotate_token(&self) -> BridgeInfo {
        self.issue_join_token()
    }

    // ── 手机管理 ────────────────────────────────────────────────────────

    /// 一次性令牌兑换：无论成功与否都会消耗当前一次性令牌；成功后返回新手机记录与长期令牌明文。
    pub(crate) fn try_join(
        &self,
        token: &str,
        name: Option<&str>,
        ua: &str,
    ) -> Result<(PhoneRecord, String), JoinError> {
        {
            let mut join = lock(&self.inner.join);
            let Some(current) = join.as_ref() else {
                return Err(JoinError::Invalid);
            };
            let matched = !token.is_empty() && ct_eq(current.token.as_bytes(), token.as_bytes());
            let expired = Instant::now() >= current.expires_at;
            // 一次性令牌：任何一次兑换尝试后立即作废，防止暴力尝试。
            *join = None;
            if !matched {
                return Err(JoinError::Invalid);
            }
            if expired {
                return Err(JoinError::Expired);
            }
        }

        let now = now_ms();
        let mut phones = lock(&self.inner.phones);
        // 上限 32 台：已满时直接拒绝新加入（不淘汰已有手机，避免静默踢掉用户设备）。
        if phones.len() >= MAX_PHONES {
            return Err(JoinError::TooMany);
        }
        let id = loop {
            let candidate = format!("p_{}", random_hex(4));
            if !phones.iter().any(|p| p.id == candidate) {
                break candidate;
            }
        };
        let raw_token = random_hex(32);
        let record = PhoneRecord {
            id,
            name: normalize_phone_name(name),
            token_hash: sha256_hex(raw_token.as_bytes()),
            ua: sanitize_text(ua.trim(), MAX_UA_CHARS),
            joined_at: now,
            last_seen: now,
        };
        phones.push(record.clone());
        if let Err(error) = self.persist_phones(&phones) {
            phones.pop();
            return Err(JoinError::Internal(error.to_string()));
        }
        drop(phones);
        self.notify_sync();
        Ok((record, raw_token))
    }

    pub(crate) fn find_phone_by_token(&self, token: &str) -> Option<PhoneRecord> {
        if token.is_empty() || token.len() > 256 {
            return None;
        }
        let hash = sha256_hex(token.as_bytes());
        let phones = lock(&self.inner.phones);
        phones
            .iter()
            .find(|p| ct_eq(p.token_hash.as_bytes(), hash.as_bytes()))
            .cloned()
    }

    pub(crate) fn phone_exists(&self, id: &str) -> bool {
        lock(&self.inner.phones).iter().any(|p| p.id == id)
    }

    pub(crate) fn revoke(&self, id: &str) -> bool {
        let removed = {
            let mut phones = lock(&self.inner.phones);
            let Some(pos) = phones.iter().position(|p| p.id == id) else {
                return false;
            };
            let removed = phones.remove(pos);
            if let Err(error) = self.persist_phones(&phones) {
                crate::log_error!("[wetype-paste] 保存手机列表失败: {error}");
            }
            removed
        };
        lock(&self.inner.online).remove(&removed.id);
        let _ = self.inner.events.send(Event::Revoke(removed.id));
        true
    }

    pub(crate) fn mark_online(&self, phone_id: &str) -> Option<u64> {
        let now = now_ms();
        {
            let mut phones = lock(&self.inner.phones);
            let record = phones.iter_mut().find(|p| p.id == phone_id)?;
            record.last_seen = now;
            if let Err(error) = self.persist_phones(&phones) {
                crate::log_error!("[wetype-paste] 保存手机列表失败: {error}");
            }
        }
        let conn_id = self.inner.next_conn_id.fetch_add(1, Ordering::Relaxed);
        lock(&self.inner.online)
            .entry(phone_id.to_owned())
            .or_default()
            .insert(conn_id);
        Some(conn_id)
    }

    pub(crate) fn mark_offline(&self, phone_id: &str, conn_id: u64) {
        {
            let mut online = lock(&self.inner.online);
            if let Some(conns) = online.get_mut(phone_id) {
                conns.remove(&conn_id);
                if conns.is_empty() {
                    online.remove(phone_id);
                }
            }
        }
        let now = now_ms();
        let mut phones = lock(&self.inner.phones);
        if let Some(record) = phones.iter_mut().find(|p| p.id == phone_id) {
            record.last_seen = now;
            if let Err(error) = self.persist_phones(&phones) {
                crate::log_error!("[wetype-paste] 保存手机列表失败: {error}");
            }
        }
    }

    pub(crate) fn snapshot(&self, running: bool) -> BridgeSnapshot {
        let info = self.info();
        let online_ids: std::collections::HashSet<String> = lock(&self.inner.online)
            .iter()
            .filter(|(_, conns)| !conns.is_empty())
            .map(|(id, _)| id.clone())
            .collect();
        let phones = lock(&self.inner.phones)
            .iter()
            .map(|p| PhoneView {
                id: p.id.clone(),
                name: p.name.clone(),
                ua: p.ua.clone(),
                joined_at: p.joined_at,
                last_seen: p.last_seen,
                online: online_ids.contains(&p.id),
            })
            .collect();
        BridgeSnapshot {
            running,
            url: info.url,
            join_url: info.join_url,
            qr: info.qr,
            tls: info.tls,
            phones,
        }
    }

    fn persist_phones(&self, phones: &[PhoneRecord]) -> std::io::Result<()> {
        let raw = serde_json::to_vec_pretty(phones)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        write_private(&self.inner.phones_path, &raw)
    }

    // ── 剪贴板广播 ──────────────────────────────────────────────────────

    pub(crate) fn subscribe_events(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    /// 更新最新 PC 剪贴板缓存并广播给所有在线手机；同步上下文调用，不阻塞。
    pub(crate) fn push_pc_clipboard(&self, text: &str) {
        if text.is_empty() || text.len() > MAX_TEXT_BYTES {
            return;
        }
        let mut cache = lock(&self.inner.clip);
        if let Some(last) = cache.as_ref() {
            if last.text == text {
                return;
            }
        }
        let ts = now_ms();
        *cache = Some(CachedClip {
            text: text.to_owned(),
            ts,
        });
        let payload = self.build_clip_payload(text, ts, "pc");
        let _ = self.inner.events.send(Event::Clip(Arc::from(payload)));
    }

    /// 手机发送成功：向所有在线手机广播 origin 为 phone 的 clip。
    pub(crate) fn broadcast_phone_clip(&self, text: &str) {
        let payload = self.build_clip_payload(text, now_ms(), "phone");
        let _ = self.inner.events.send(Event::Clip(Arc::from(payload)));
    }

    pub(crate) fn latest_pc_clip(&self) -> Option<CachedClip> {
        lock(&self.inner.clip).clone()
    }

    /// 为缓存中的 PC 剪贴板生成一条新的 clip 消息（新加入的手机也会收到）。
    pub(crate) fn cached_clip_payload(&self, clip: &CachedClip) -> String {
        self.build_clip_payload(&clip.text, clip.ts, "pc")
    }

    fn build_clip_payload(&self, text: &str, ts: u64, origin: &str) -> String {
        let id = format!(
            "c_{}",
            self.inner.next_clip_id.fetch_add(1, Ordering::Relaxed)
        );
        serde_json::json!({
            "type": "clip",
            "id": id,
            "text": text,
            "ts": ts,
            "origin": origin,
        })
        .to_string()
    }

    // ── 生命周期 ────────────────────────────────────────────────────────

    pub(crate) fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.inner.shutdown_tx.subscribe()
    }

    pub(crate) fn shutdown(&self) {
        if !self.inner.running.swap(false, Ordering::AcqRel) {
            return;
        }
        let _ = self.inner.shutdown_tx.send(true);
        if let Some(task) = lock(&self.inner.server_task).take() {
            task.abort();
        }
    }

    #[cfg(test)]
    pub(crate) fn debug_cached_clip(&self) -> Option<String> {
        lock(&self.inner.clip).as_ref().map(|c| c.text.clone())
    }
}

fn load_phones(path: &Path) -> Vec<PhoneRecord> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn normalize_phone_name(name: Option<&str>) -> String {
    let raw = name.unwrap_or("");
    let cleaned = sanitize_text(raw.trim(), MAX_NAME_CHARS);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "手机".to_string()
    } else {
        trimmed.to_string()
    }
}
