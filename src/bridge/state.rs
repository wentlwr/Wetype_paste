use super::util::{ct_eq, now_ms, random_hex, render_qr, sanitize_text, sha256_hex, write_private};
use super::{BridgeInfo, BridgeSnapshot, PhoneSink, PhoneView, Refresh};
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{watch, Notify};
use tokio::task::JoinHandle;

pub(crate) const MAX_PHONES: usize = 32;
pub(crate) const JOIN_TOKEN_TTL: Duration = Duration::from_secs(300);
pub(crate) const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;

const MAX_NAME_CHARS: usize = 24;
const MAX_UA_CHARS: usize = 200;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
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

#[derive(Default)]
struct Phones {
    records: Vec<PhoneRecord>,
    // 每台手机的所有会话共用一个只会变成 true 的撤销信号，独立于剪贴板流量。
    online: HashMap<String, watch::Sender<bool>>,
    pending_revokes: HashSet<String>,
}

struct JoinToken {
    token: String,
    expires_at: Instant,
    qr: String,
}

#[derive(Debug)]
pub(crate) enum JoinError {
    Invalid,
    Expired,
    TooMany,
    Internal(String),
}

pub(crate) struct CachedClip {
    text: String,
    origin: &'static str,
    pub payload: String,
}

struct Inner {
    phones_path: PathBuf,
    info: BridgeInfo,
    join: Mutex<Option<JoinToken>>,
    join_ttl: Duration,
    phones: Mutex<Phones>,
    retry_revoke: Notify,
    next_clip_id: AtomicU64,
    clip: watch::Sender<Option<Arc<CachedClip>>>,
    shutdown_tx: watch::Sender<bool>,
    running: AtomicBool,
    refresh: Refresh,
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
        refresh: Refresh,
        join_ttl: Duration,
    ) -> anyhow::Result<Self> {
        let phones_path = state_dir.join("bridge").join("phones.json");
        let phones = Phones {
            records: load_phones(&phones_path).context("读取手机授权列表失败")?,
            ..Phones::default()
        };
        Ok(Self {
            inner: Arc::new(Inner {
                phones_path,
                info,
                join: Mutex::new(None),
                join_ttl,
                phones: Mutex::new(phones),
                retry_revoke: Notify::new(),
                next_clip_id: AtomicU64::new(1),
                clip: watch::channel(None).0,
                shutdown_tx: watch::channel(false).0,
                running: AtomicBool::new(true),
                refresh,
                pc_name,
                sink,
                server_task: Mutex::new(None),
            }),
        })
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

    /// 同步循环按实际写入顺序发布剪贴板，此处只等待写入回执。
    pub(crate) async fn deliver_to_pc(&self, text: String) -> Result<(), String> {
        (self.inner.sink)(text).await
    }

    pub(crate) fn mark_stopped(&self) {
        if !self.inner.running.swap(false, Ordering::AcqRel) {
            return;
        }
        self.inner.shutdown_tx.send_replace(true);
        // 等待正在提交的名单；关闭后旧连接的收尾不能再覆盖下一实例的撤销结果。
        let mut phones = lock(&self.inner.phones);
        if !phones.pending_revokes.is_empty() {
            if let Err(error) = self.persist_phones(&mut phones) {
                crate::log_error!(
                    "[wetype-paste] 退出时仍无法保存手机撤销结果，重启可能恢复授权: {error}"
                );
            }
        }
    }

    /// 后台日志和普通状态查询只返回基础地址，不签发也不暴露加入凭证。
    pub(crate) fn info(&self) -> BridgeInfo {
        self.inner.info.clone()
    }

    fn join_info(&self, rotate: bool) -> BridgeInfo {
        let mut info = self.info();
        let mut join = lock(&self.inner.join);
        if !self.is_running() {
            return info;
        }
        let mut now = Instant::now();
        if rotate || join.as_ref().is_none_or(|token| token.expires_at <= now) {
            let token = random_hex(16);
            let qr = render_qr(&format!("{}join#token={token}", info.url));
            now = Instant::now();
            *join = Some(JoinToken {
                token,
                qr,
                expires_at: now + self.inner.join_ttl,
            });
        }
        let current = join.as_ref().expect("已签发加入令牌");
        let left = current.expires_at.saturating_duration_since(now);
        info.token_expires_in = left.as_secs() + u64::from(left.subsec_nanos() != 0);
        info.join_url = format!("{}join#token={}", info.url, current.token);
        info.qr.clone_from(&current.qr);
        info
    }

    pub(crate) fn rotate_token(&self) -> BridgeInfo {
        self.join_info(true)
    }

    // ── 手机管理 ────────────────────────────────────────────────────────

    pub(crate) fn try_join(
        &self,
        token: &str,
        name: Option<&str>,
        ua: &str,
    ) -> Result<(PhoneRecord, String), JoinError> {
        // 包括输错在内的每次尝试都消耗令牌。仅显式 phone 命令重新签发。
        let Some(current) = lock(&self.inner.join).take() else {
            return Err(JoinError::Invalid);
        };
        if !self.is_running() || !ct_eq(current.token.as_bytes(), token.as_bytes()) {
            return Err(JoinError::Invalid);
        }
        if Instant::now() >= current.expires_at {
            return Err(JoinError::Expired);
        }

        let now = now_ms();
        let mut phones = lock(&self.inner.phones);
        if !self.is_running() {
            return Err(JoinError::Invalid);
        }
        if phones.records.len() >= MAX_PHONES {
            return Err(JoinError::TooMany);
        }
        let id = loop {
            let candidate = format!("p_{}", random_hex(4));
            if !phones.records.iter().any(|p| p.id == candidate)
                && !phones.pending_revokes.contains(&candidate)
            {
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
        phones.records.push(record.clone());
        if let Err(error) = self.persist_phones(&mut phones) {
            phones.records.pop();
            return Err(JoinError::Internal(error.to_string()));
        }
        drop(phones);
        if let Refresh::Notify(notify) = &self.inner.refresh {
            notify.notify_one();
        }
        Ok((record, raw_token))
    }

    pub(crate) fn find_phone_by_token(&self, token: &str) -> Option<PhoneRecord> {
        if token.is_empty() || token.len() > 256 || !self.is_running() {
            return None;
        }
        let hash = sha256_hex(token.as_bytes());
        lock(&self.inner.phones)
            .records
            .iter()
            .find(|p| ct_eq(p.token_hash.as_bytes(), hash.as_bytes()))
            .cloned()
    }

    pub(crate) fn phone_exists(&self, id: &str) -> bool {
        self.is_running() && lock(&self.inner.phones).records.iter().any(|p| p.id == id)
    }

    pub(crate) fn revoke(&self, id: &str) -> anyhow::Result<bool> {
        let mut phones = lock(&self.inner.phones);
        anyhow::ensure!(self.is_running(), "手机桥接已停止");
        if let Some(pos) = phones.records.iter().position(|p| p.id == id) {
            phones.records.remove(pos);
            if let Some(signal) = phones.online.remove(id) {
                signal.send_replace(true);
            }
            phones.pending_revokes.insert(id.to_owned());
        } else if !phones.pending_revokes.contains(id) {
            return Ok(false);
        }
        if let Err(error) = self.persist_phones(&mut phones) {
            self.inner.retry_revoke.notify_one();
            return Err(error).context(
                "已断开该手机，但未能持久保存撤销结果。服务会自动重试，保存成功前重启可能恢复授权",
            );
        }
        Ok(true)
    }

    /// 每个桥接实例只运行一个重试循环，始终写入锁内最新的名单。
    pub(crate) async fn retry_revocations(&self) {
        loop {
            self.inner.retry_revoke.notified().await;
            let mut delay = Duration::from_secs(1);
            loop {
                tokio::time::sleep(delay).await;
                let shared = self.clone();
                let retry = tokio::task::spawn_blocking(move || {
                    let mut phones = lock(&shared.inner.phones);
                    shared.is_running()
                        && !phones.pending_revokes.is_empty()
                        && shared.persist_phones(&mut phones).is_err()
                })
                .await;
                if matches!(retry, Ok(false)) {
                    break;
                }
                delay = (delay * 2).min(Duration::from_secs(60));
            }
        }
    }

    pub(crate) fn mark_online(&self, phone: &PhoneRecord) -> Option<watch::Receiver<bool>> {
        let mut phones = lock(&self.inner.phones);
        if !self.is_running() {
            return None;
        }
        // 令牌查找与登记之间可能发生撤销。登记和订阅必须一起完成。
        let record = phones
            .records
            .iter_mut()
            .find(|p| p.id == phone.id && p.token_hash == phone.token_hash)?;
        record.last_seen = now_ms();
        let revoked = phones
            .online
            .entry(phone.id.clone())
            .or_insert_with(|| watch::channel(false).0)
            .subscribe();
        if let Err(error) = self.persist_phones(&mut phones) {
            crate::log_error!("[wetype-paste] 保存手机列表失败: {error}");
        }
        Some(revoked)
    }

    pub(crate) fn mark_offline(&self, phone_id: &str, session: watch::Receiver<bool>) {
        let mut phones = lock(&self.inner.phones);
        drop(session);
        if !self.is_running() {
            return;
        }
        if phones
            .online
            .get(phone_id)
            .is_some_and(|tx| tx.receiver_count() == 0)
        {
            phones.online.remove(phone_id);
        }
        if let Some(record) = phones.records.iter_mut().find(|p| p.id == phone_id) {
            record.last_seen = now_ms();
            if let Err(error) = self.persist_phones(&mut phones) {
                crate::log_error!("[wetype-paste] 保存手机列表失败: {error}");
            }
        }
    }

    pub(crate) fn snapshot(&self, running: bool) -> BridgeSnapshot {
        let phones = lock(&self.inner.phones);
        let views = phones
            .records
            .iter()
            .map(|p| PhoneView {
                id: p.id.clone(),
                name: p.name.clone(),
                ua: p.ua.clone(),
                joined_at: p.joined_at,
                last_seen: p.last_seen,
                online: phones
                    .online
                    .get(&p.id)
                    .is_some_and(|tx| tx.receiver_count() > 0),
            })
            .collect();
        BridgeSnapshot {
            running,
            url: self.inner.info.url.clone(),
            join_url: String::new(),
            qr: String::new(),
            tls: self.inner.info.tls,
            token_expires_in: 0,
            phones: views,
        }
    }

    pub(crate) fn join_snapshot(&self) -> BridgeSnapshot {
        let mut snapshot = self.snapshot(self.is_running());
        let info = self.join_info(false);
        snapshot.join_url = info.join_url;
        snapshot.qr = info.qr;
        snapshot.token_expires_in = info.token_expires_in;
        snapshot
    }

    fn persist_phones(&self, phones: &mut Phones) -> std::io::Result<()> {
        let raw = serde_json::to_vec_pretty(&phones.records)?;
        write_private(&self.inner.phones_path, &raw)?;
        phones.pending_revokes.clear();
        Ok(())
    }

    // ── 剪贴板广播 ──────────────────────────────────────────────────────

    /// 连接时先复核两次轮询之间的变化。读取失败时，桌面端先清空缓存再应答。
    pub(crate) async fn refresh_before_replay(&self) -> bool {
        let Refresh::BeforeReplay(requests) = &self.inner.refresh else {
            return true;
        };
        let (done, wait) = tokio::sync::oneshot::channel();
        requests.send(done).await.is_ok() && wait.await.is_ok()
    }

    pub(crate) fn has_subscribers(&self) -> bool {
        self.inner.clip.receiver_count() != 0
    }

    /// 缓存即当前状态。慢连接也只读最新值，清空后无法再从积压队列取出旧文本。
    pub(crate) fn subscribe_clip(&self) -> watch::Receiver<Option<Arc<CachedClip>>> {
        self.inner.clip.subscribe()
    }

    pub(crate) fn clear_pc_clipboard(&self) {
        self.inner
            .clip
            .send_if_modified(|clip| clip.take().is_some());
    }

    pub(crate) fn push_pc_clipboard(&self, text: &str) {
        self.publish_clip(text, "pc");
    }

    pub(crate) fn push_phone_clipboard(&self, text: &str) {
        self.publish_clip(text, "phone");
    }

    fn publish_clip(&self, text: &str, origin: &'static str) {
        if text.is_empty() || text.len() > MAX_TEXT_BYTES {
            self.clear_pc_clipboard();
            return;
        }
        self.inner.clip.send_if_modified(|clip| {
            // 本地回读不应把手机消息改标为电脑；显式手机写入则更新来源。
            if clip
                .as_ref()
                .is_some_and(|last| last.text == text && (origin == "pc" || last.origin == origin))
            {
                return false;
            }
            let id = self.inner.next_clip_id.fetch_add(1, Ordering::Relaxed);
            let payload = serde_json::json!({
                "type": "clip",
                "id": format!("c_{id}"),
                "text": text,
                "ts": now_ms(),
                "origin": origin,
            })
            .to_string();
            *clip = Some(Arc::new(CachedClip {
                text: text.to_owned(),
                origin,
                payload,
            }));
            true
        });
    }

    // ── 生命周期 ────────────────────────────────────────────────────────

    pub(crate) fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.inner.shutdown_tx.subscribe()
    }

    pub(crate) fn shutdown(&self) -> Option<JoinHandle<()>> {
        self.mark_stopped();
        let task = lock(&self.inner.server_task).take()?;
        task.abort();
        Some(task)
    }

    #[cfg(test)]
    pub(crate) fn debug_cached_clip(&self) -> Option<String> {
        self.inner.clip.borrow().as_ref().map(|c| c.text.clone())
    }
}

fn load_phones(path: &Path) -> anyhow::Result<Vec<PhoneRecord>> {
    match std::fs::read(path) {
        Ok(raw) => Ok(serde_json::from_slice(&raw)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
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
