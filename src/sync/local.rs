//! One owner for all clipboard reads and writes. A successful external write
//! changes the baseline in the same turn, before a timer can classify it as local.
use super::*;

#[derive(Default)]
struct ClipboardState {
    initialized: bool,
    observed_binding: Binding,
    last: Option<Content>,
    // Sequence of the empty clipboard left by a failed remote write, if available.
    cleared_at: u32,
    source: Source,
    last_error: Option<Instant>,
    send_current: bool,
}

#[derive(Default, PartialEq)]
enum Source {
    #[default]
    Local,
    Phone,
    Cloud,
}

impl ClipboardState {
    fn publish(&self, bridge: Option<&BridgeHandle>) {
        let Some(bridge) = bridge else { return };
        match (
            self.source == Source::Cloud,
            self.last.as_ref().and_then(Content::text),
        ) {
            (false, Some(text)) if self.source == Source::Phone => {
                bridge.push_phone_clipboard(text)
            }
            (false, Some(text)) => bridge.push_pc_clipboard(text),
            _ => bridge.clear_pc_clipboard(),
        }
    }

    fn record_copy(
        &mut self,
        value: Option<Content>,
        sequence: u32,
        binding: Binding,
        tx: &watch::Sender<LocalCopy>,
    ) -> bool {
        let value = value.filter(|c| match c {
            Content::Text(text) => !text.is_empty(),
            Content::Image(bytes) => !bytes.is_empty(),
        });
        // Another clear or an unsupported format also reads as None. A new
        // sequence means that it must supersede the failed delivery.
        let replaced_clear = self.cleared_at != 0 && sequence != 0 && sequence != self.cleared_at;
        let changed = self.initialized && (value != self.last || replaced_clear);
        let same_binding = self.observed_binding == binding;
        if changed || !same_binding {
            self.cleared_at = 0;
        }
        if changed || !self.initialized {
            self.source = Source::Local;
            self.last = value;
            self.initialized = true;
        }
        // A rebind may coalesce several watch updates. Content copied before we
        // observed the new group is a baseline, never a new send to that group.
        self.observed_binding = binding;
        let initial_send = self.send_current && binding.group != 0 && binding.generation == 1;
        if initial_send || changed {
            self.send_current = false;
            let content = self
                .last
                .as_ref()
                .filter(|_| same_binding || initial_send)
                .filter(|_| binding.group != 0 && self.source == Source::Local)
                .filter(|c| match c {
                    Content::Text(text) if text.len() > MAX_TEXT_BYTES => {
                        crate::log_error!("[wetype-paste] 文本超过设备组 1 MiB 限制，已跳过");
                        false
                    }
                    Content::Image(bytes) if bytes.len() > clipboard::MAX_IMAGE_BYTES => {
                        crate::log_error!("[wetype-paste] 图片超过设备组 16 MiB 限制，已跳过");
                        false
                    }
                    _ => true,
                })
                .cloned();
            LocalCopy::replace(tx, binding, content);
        }
        changed
    }

    /// Return whether the bridge needs to refresh its view of the clipboard.
    fn record_write(
        &mut self,
        result: &Result<()>,
        content: Content,
        source: Source,
        binding: Binding,
        tx: &watch::Sender<LocalCopy>,
    ) -> bool {
        if let Err(error) = result {
            let Some(clear) = error.downcast_ref::<clipboard::ClearedOnWrite>() else {
                return false;
            };
            if source != Source::Cloud {
                return false;
            }
            // Mirror the clear without advancing the revision that protects
            // the outstanding receipt. A retry must still pass the same guard.
            self.last = None;
            self.cleared_at = clear.0;
            return true;
        }
        // Win32 reads normalize CRLF. Mirror that representation here as well.
        #[cfg(windows)]
        let content = match content {
            Content::Text(text) => clipboard::normalize_crlf_to_lf(&text).into(),
            other => other,
        };
        self.last = Some(content);
        self.cleared_at = 0;
        self.source = source;
        self.observed_binding = binding;
        self.initialized = true;
        self.send_current = false;
        LocalCopy::replace(tx, binding, None);
        true
    }

    async fn observe(
        &mut self,
        shared: &Shared,
        tx: &watch::Sender<LocalCopy>,
        refresh: bool,
    ) -> bool {
        let bridge = shared.bridge.lock().await.clone();
        let binding = shared.binding();
        if binding.group == 0 && !bridge.as_ref().is_some_and(BridgeHandle::has_subscribers) {
            // On the next activation capture a baseline, not everything copied
            // while there were no destinations.
            if let Some(bridge) = bridge {
                bridge.clear_pc_clipboard();
            }
            self.initialized = false;
            self.last = None;
            self.cleared_at = 0;
            return false;
        }
        match clipboard::read(shared.backend, binding.group != 0).await {
            Ok((value, sequence)) => {
                let recovered = self.last_error.take().is_some();
                let was_initialized = self.initialized;
                let changed = self.record_copy(value, sequence, binding, tx);
                if changed || !was_initialized || recovered || refresh {
                    self.publish(bridge.as_ref());
                }
                true
            }
            Err(err) => {
                if self
                    .last_error
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
                {
                    crate::log_error!("[wetype-paste] 读取剪贴板失败: {err:#}");
                    self.last_error = Some(Instant::now());
                }
                if let Some(handle) = bridge {
                    handle.clear_pc_clipboard();
                }
                false
            }
        }
    }

    async fn apply(
        &mut self,
        shared: &Shared,
        tx: &watch::Sender<LocalCopy>,
        command: WriteRequest,
    ) {
        let WriteRequest {
            content,
            guard,
            reply,
        } = command;
        if reply.is_closed() {
            return;
        }
        let (source, sequence) = if let Some(guard) = guard {
            if guard.binding != shared.binding() || guard.revision != tx.borrow().revision {
                let _ = reply.send(Ok(())); // superseded during the fetch
                return;
            }
            if !self.observe(shared, tx, false).await {
                let _ = reply.send(Err("无法核对当前剪贴板".into()));
                return;
            }
            if guard.revision != tx.borrow().revision
                || guard.binding != shared.binding()
                || guard.expires <= Instant::now()
                || self.last.as_ref() == Some(&content)
            {
                let _ = reply.send(Ok(()));
                return;
            }
            // Recheck a failed write's sequence under the Win32 clipboard lock.
            (Source::Cloud, self.cleared_at)
        } else {
            (Source::Phone, 0)
        };
        if reply.is_closed() {
            return;
        }
        let result = clipboard::write(shared.backend, &content, sequence).await;
        if self.record_write(&result, content, source, shared.binding(), tx) {
            self.publish(shared.bridge.lock().await.as_ref());
        }
        let _ = reply.send(result.map_err(|e| format!("{e:#}")));
    }
}

pub(super) async fn run(
    shared: &Shared,
    options: &SyncOptions,
    tx: watch::Sender<LocalCopy>,
    mut writes: mpsc::Receiver<WriteRequest>,
    mut refreshes: mpsc::Receiver<oneshot::Sender<()>>,
) {
    let mut state = ClipboardState {
        send_current: options.send_current,
        ..Default::default()
    };
    let mut timer = interval(options.local_interval);
    timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut bindings = shared.binding.subscribe();
    let mut waiting = Vec::new();
    loop {
        tokio::select! {
            _ = timer.tick() => { state.observe(shared, &tx, false).await; }
            // A burst of reconnects needs one fresh sample. Requests received
            // during the read stay queued for the next one.
            _ = refreshes.recv_many(&mut waiting, 8) => {
                state.observe(shared, &tx, true).await;
                for done in waiting.drain(..) {
                    let _ = done.send(());
                }
            }
            _ = bindings.changed() => {
                let current = *bindings.borrow_and_update();
                if tx.borrow().binding != current {
                    LocalCopy::replace(&tx, current, None);
                }
                state.observe(shared, &tx, false).await;
            }
            Some(command) = writes.recv() => state.apply(shared, &tx, command).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_cloud_write_keeps_the_revision_until_retry_succeeds() {
        let group = Binding {
            group: 7,
            generation: 1,
        };
        let (tx, rx) = watch::channel(LocalCopy {
            binding: group,
            ..Default::default()
        });
        let mut state = ClipboardState::default();
        state.record_copy(Some("desktop".into()), 10, group, &tx);
        let revision = rx.borrow().revision;
        for sequence in [0, 11, 12] {
            let error =
                anyhow::anyhow!("SetClipboardData").context(clipboard::ClearedOnWrite(sequence));
            assert!(state.record_write(&Err(error), "phone".into(), Source::Cloud, group, &tx));
            // Repeated samples, including an unavailable sequence, must not
            // invalidate the pending receipt or remove its write guard.
            for observed in [sequence, 0, sequence] {
                assert!(!state.record_copy(None, observed, group, &tx));
                assert_eq!(rx.borrow().revision, revision);
                assert_eq!(state.cleared_at, sequence);
            }
        }
        assert!(state.record_write(&Ok(()), "phone".into(), Source::Cloud, group, &tx));
        assert_eq!(state.cleared_at, 0);
        assert!(!state.record_copy(Some("phone".into()), 13, group, &tx));
        assert_eq!(rx.borrow().revision, revision + 1);
        assert!(rx.borrow().content.is_none());
    }

    #[test]
    fn local_changes_after_a_failed_write_cancel_the_retry() {
        let group = Binding {
            group: 7,
            generation: 1,
        };
        for next in [Some("desktop".into()), Some("new".into()), None] {
            let (tx, rx) = watch::channel(LocalCopy::default());
            let mut state = ClipboardState::default();
            state.record_copy(Some("desktop".into()), 10, group, &tx);
            let error = anyhow::anyhow!("SetClipboardData").context(clipboard::ClearedOnWrite(11));
            assert!(state.record_write(&Err(error), "phone".into(), Source::Cloud, group, &tx));
            // A second clear or unsupported copy is also None, but has a new sequence.
            assert!(state.record_copy(next.clone(), 12, group, &tx));
            assert_eq!(rx.borrow().revision, 1);
            assert_eq!(rx.borrow().content, next);
        }
    }

    #[test]
    fn failure_before_clear_preserves_the_baseline() {
        let group = Binding {
            group: 7,
            generation: 1,
        };
        let (tx, rx) = watch::channel(LocalCopy::default());
        let mut state = ClipboardState::default();
        state.record_copy(Some("desktop".into()), 10, group, &tx);
        let error = anyhow::anyhow!("OpenClipboard");
        assert!(!state.record_write(&Err(error), "phone".into(), Source::Cloud, group, &tx));
        assert!(!state.record_copy(Some("desktop".into()), 10, group, &tx));
        assert!(state.record_copy(None, 11, group, &tx));
        assert_eq!(rx.borrow().revision, 1);
    }

    #[test]
    fn web_and_cloud_writes_never_become_local_copies() {
        let (tx, rx) = watch::channel(LocalCopy::default());
        let group = Binding {
            group: 3,
            generation: 2,
        };
        let mut s = ClipboardState::default();
        s.record_copy(Some("baseline".into()), 0, group, &tx);
        assert!(rx.borrow().content.is_none());
        for source in [Source::Phone, Source::Cloud] {
            s.record_copy(Some("pending".into()), 0, group, &tx);
            assert_eq!(
                rx.borrow().content.as_ref().and_then(Content::text),
                Some("pending")
            );
            s.record_write(&Ok(()), "received".into(), source, group, &tx);
            assert!(!s.record_copy(Some("received".into()), 0, group, &tx));
            assert!(rx.borrow().content.is_none());
            assert!(s.record_copy(None, 0, group, &tx));
            assert!(s.last.is_none());
        }
    }
    #[test]
    fn rapid_rebind_drops_old_retries_and_captures_a_fresh_baseline() {
        let (tx, rx) = watch::channel(LocalCopy::default());
        let mut group = Binding::default();
        group.transition(7);
        let mut state = ClipboardState::default();
        state.record_copy(None, 0, group, &tx);
        state.record_copy(Some("retry".into()), 0, group, &tx);
        assert_eq!(
            rx.borrow().content.as_ref().and_then(Content::text),
            Some("retry")
        );
        for next in [7, 9] {
            group.transition(0);
            group.transition(next);
            state.record_copy(Some("during change".into()), 0, group, &tx);
            assert!(rx.borrow().content.is_none());
            state.record_copy(Some("after change".into()), 0, group, &tx);
            assert_eq!(
                rx.borrow().content.as_ref().and_then(Content::text),
                Some("after change")
            );
        }
    }

    #[test]
    fn new_copy_cancels_pending_even_when_empty_or_too_large() {
        let (tx, rx) = watch::channel(LocalCopy::default());
        let b = Binding {
            group: 7,
            generation: 1,
        };
        let mut s = ClipboardState {
            send_current: true,
            ..Default::default()
        };
        s.record_copy(Some("first".into()), 0, b, &tx);
        assert_eq!(
            rx.borrow().content.as_ref().and_then(Content::text),
            Some("first")
        );
        s.record_copy(Some("a".repeat(MAX_TEXT_BYTES).into()), 0, b, &tx);
        assert_eq!(
            rx.borrow()
                .content
                .as_ref()
                .and_then(Content::text)
                .unwrap()
                .len(),
            MAX_TEXT_BYTES
        );
        s.record_copy(Some("a".repeat(MAX_TEXT_BYTES + 1).into()), 0, b, &tx);
        assert!(rx.borrow().content.is_none());
        s.record_copy(Some("second".into()), 0, b, &tx);
        s.record_copy(Some(String::new().into()), 0, b, &tx);
        assert!(rx.borrow().content.is_none());
    }
}
