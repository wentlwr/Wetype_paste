package com.wetype.link;

import java.util.concurrent.ArrayBlockingQueue;
import java.util.function.LongPredicate;
import java.util.function.LongSupplier;

/** Single-worker scheduler. No Android dependencies so delayed RPCs and clipboard races
 * can be exercised with a deterministic clock. All deadlines use elapsed time. */
final class SyncCycle {
    private static final long REMOTE_POLL_MS = 1200;
    private static final int RECONNECT_AFTER = 3;

    static final class Command {
        final String action;
        final String argument;

        Command(String action, String argument) {
            this.action = action;
            this.argument = argument;
        }
    }

    static final class Reply {
        final String kind;
        final String error;
        final String text;
        final String source;

        Reply(String kind, String error, String text, String source) {
            this.kind = kind;
            this.error = error;
            this.text = text;
            this.source = source;
        }
    }

    // Recheck the local sequence after slow file preparation. Discard a staged
    // file if a newer copy or a service stop interrupts the write.
    interface PreparedWrite extends AutoCloseable {
        void commit();
        @Override default void close() {}
    }

    interface Port {
        long now();
        boolean active();
        Reply send(SyncBus.Event event, LongPredicate current);
        Reply poll();
        Reply acknowledge();
        Reply reconnect();
        void invalidateGroup();
        PreparedWrite prepareWrite(String text);
        // Null means a permanently unusable image. Transient failures throw.
        PreparedWrite prepareImageWrite();
    }

    static final class Retry {
        private int failures;
        private long next;

        boolean due(long now) {
            return now >= next;
        }

        int failed(long now) {
            int delay = SyncPolicy.retryDelayMs(++failures);
            next = now + delay;
            return delay;
        }

        void reset() {
            failures = 0;
            next = 0;
        }
    }

    final ArrayBlockingQueue<Command> commands = new ArrayBlockingQueue<>(16);
    private final Port port;
    private final SyncRuntime.Snapshot state;
    private final Retry opens = new Retry();
    private final Retry sends = new Retry();
    private final Retry reconnects = new Retry();
    private long nextPoll;
    private int pollFailures;
    private SyncBus.Event outgoing;
    private Long sendVersion;
    private Long writeBaseline;
    private boolean ackPending;

    SyncCycle(Port port, SyncRuntime.Snapshot state) {
        this.port = port;
        this.state = state;
    }

    long openWhenDue(LongSupplier open) {
        if (!port.active() || !opens.due(port.now())) {
            return 0;
        }
        state.status = "正在连接同步服务…";
        try {
            long handle = open.getAsLong();
            if (handle == 0 || handle == -1) {
                throw new IllegalStateException("同步核心未能启动");
            }
            state.opened = true;
            state.status = "正在读取设备组…";
            state.lastError = "";
            return handle;
        } catch (NativeCore.RetryableOpenException failure) {
            int delay = opens.failed(port.now());
            state.status = "连接失败，" + delay / 1000 + " 秒后重试";
            state.lastError = failure.getMessage() == null ? "连接失败" : failure.getMessage();
            return 0;
        }
    }

    void groupChanged() {
        outgoing = null;
        sends.reset();
        nextPoll = 0;
        pollFailures = 0;
        // Keep the old write baseline until the SDK resolves the outstanding receipt.
        // A group change also advances the local sequence, invalidating the old write.
    }

    void requestReconnect() {
        state.reconnecting = true;
        state.confirmation = null;
    }

    boolean connected() {
        if (!state.reconnecting) {
            return true;
        }
        if (!port.active() || !reconnects.due(port.now())) {
            return false;
        }
        Reply result = port.reconnect();
        if (result.error != null) {
            reconnects.failed(port.now());
            state.lastError = result.error;
            return false;
        }
        state.reconnecting = false;
        state.lastError = "";
        reconnects.reset();
        pollFailures = 0;
        nextPoll = 0;
        return true;
    }

    Command pollCommand() {
        // Keep user actions queued through startup, reconnect and membership verification.
        return !commands.isEmpty() && state.verified && !state.reconnecting && port.active()
                ? commands.poll() : null;
    }

    private boolean canSync() {
        // An unpair may have arrived while a network operation was in progress.
        return state.verified && !state.reconnecting && state.bus.group() != null
                && commands.isEmpty() && port.active();
    }

    void tick() {
        if (!canSync()) {
            return;
        }
        SyncBus.Event event = state.bus.take();
        if (event != null) {
            outgoing = event;
            sendVersion = null;
            sends.reset();
        }
        if (outgoing != null && (outgoing.group != state.bus.group()
                || outgoing.seq != state.bus.currentSeq())) {
            outgoing = null;
            sends.reset();
        }
        // A new copy goes first. A retry must leave room for a newer remote value
        // or an outstanding ACK, even after a reconnect took longer than the backoff.
        boolean retry = sends.failures != 0;
        if (!retry) {
            sendIfDue();
        }
        receiveIfDue();
        if (retry) {
            sendIfDue();
        }
    }

    private void receiveIfDue() {
        if (port.now() < nextPoll || !canSync()) {
            return;
        }
        if (ackPending) {
            acknowledge();
            return;
        }
        Long baseline = state.bus.pollBaseline(port.now() * 1_000_000L);
        if (baseline != null) {
            poll(baseline);
        }
    }

    private boolean canPublish(long version) {
        if (sendVersion == null) {
            sendVersion = version;
        }
        return sendVersion == version && canSync() && outgoing != null
                && outgoing.seq == state.bus.currentSeq() && outgoing.group == state.bus.group();
    }

    private void sendIfDue() {
        if (outgoing == null || !sends.due(port.now()) || !canSync()
                || outgoing.seq != state.bus.currentSeq()) {
            return;
        }
        Reply sent = port.send(outgoing, this::canPublish);
        if ("canceled".equals(sent.kind)) {
            if (!canSync()) {
                return;
            }
            nextPoll = 0;
        } else if (sent.error == null) {
            state.lastEvent = outgoing.image != null
                    ? "本地复制的图片已同步（" + outgoing.image.length + " 字节）"
                    : "本地复制已同步（" + outgoing.text.length() + " 字符）";
            state.lastError = "";
        } else {
            state.lastError = sent.error;
            switch (sent.kind) {
                case "not_paired":
                    port.invalidateGroup();
                    break;
                case "too_large":
                case "empty":
                    break;
                case "invalid":
                case "internal_panic":
                case "outcome_unknown":
                    state.lastError = "发送结果未知，请重新复制一次该内容";
                    break;
                default:
                    sends.failed(port.now());
                    if (sends.failures >= RECONNECT_AFTER || "disconnected".equals(sent.kind)) {
                        requestReconnect();
                    }
                    return;
            }
        }
        outgoing = null;
        sends.reset();
    }

    private void poll(long baseline) {
        Reply remote = port.poll();
        nextPoll = port.now() + REMOTE_POLL_MS;
        if (remote.error != null) {
            state.lastError = remote.error;
            if ("not_paired".equals(remote.kind)) {
                port.invalidateGroup();
            } else {
                nextPoll = port.now() + SyncPolicy.retryDelayMs(++pollFailures);
                if (pollFailures >= RECONNECT_AFTER || "disconnected".equals(remote.kind)) {
                    requestReconnect();
                }
            }
            return;
        }
        pollFailures = 0;
        if ("none".equals(remote.kind)) {
            writeBaseline = null;
            return;
        }
        // Keep the first baseline across pauses and write failures. A later copy wins
        // even if it was already sent by the time this same receipt is retried.
        if (writeBaseline == null) {
            writeBaseline = baseline;
        }
        if (!canSync()) {
            return;
        }
        boolean image = "image".equals(remote.kind);
        if (state.bus.currentSeq() != writeBaseline) {
            state.lastEvent = "已保留较新的本地复制";
        } else if (!image && (!"text".equals(remote.kind) || remote.text.isEmpty())) {
            state.lastEvent = "已跳过不支持的内容、空文本或超过 256 KiB 的文本";
        } else {
            try (PreparedWrite write = image ? port.prepareImageWrite() : port.prepareWrite(remote.text)) {
                if (!canSync()) {
                    return;
                }
                if (state.bus.currentSeq() != writeBaseline) {
                    state.lastEvent = "已保留较新的本地复制";
                } else if (write == null) {
                    state.lastEvent = "已跳过不可用、格式不支持或超出限制的图片";
                } else {
                    write.commit();
                    // An accepted newer remote copy supersedes a stalled local retry.
                    outgoing = null;
                    sends.reset();
                    state.lastEvent = "已写入来自 " + remote.source + (image
                            ? " 的图片" : " 的文字（" + remote.text.length() + " 字符）");
                }
            } catch (RuntimeException error) {
                state.lastError = image ? "接收图片失败，稍后重试" : "写入系统剪贴板失败，稍后重试";
                nextPoll = port.now() + 5000;
                return;
            }
        }
        writeBaseline = null;
        ackPending = true;
        if (canSync()) {
            acknowledge();
        }
    }

    private void acknowledge() {
        Reply result = port.acknowledge();
        ackPending = result.error != null;
        if (ackPending) {
            state.lastError = result.error;
            nextPoll = port.now() + 5000;
        } else if (outgoing == null) {
            state.lastError = "";
        }
    }
}
