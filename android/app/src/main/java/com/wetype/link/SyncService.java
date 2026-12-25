package com.wetype.link;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PersistableBundle;
import android.os.SystemClock;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.function.LongPredicate;

public final class SyncService extends Service {
    private static final String TAG = "WeTypeLinkService";
    private static final String CHANNEL_ID = "wetype-sync";
    private static final int NOTIFICATION_ID = 1001;

    static final String ACTION_REQUEST_CODE = "com.wetype.link.action.REQUEST_CODE";
    static final String ACTION_JOIN_CODE = "com.wetype.link.action.JOIN_CODE";
    static final String ACTION_CONFIRM = "com.wetype.link.action.CONFIRM";
    static final String ACTION_CANCEL = "com.wetype.link.action.CANCEL";
    static final String ACTION_UNPAIR = "com.wetype.link.action.UNPAIR";
    static final String EXTRA_ARGUMENT = "argument";

    private static final long TICK_MS = 400;
    private static final long PAIRING_POLL_MS = 1000;
    private static final long STATUS_REFRESH_MS = 30_000;
    private final Handler main = new Handler(Looper.getMainLooper());
    private Worker worker;
    private BroadcastReceiver unlockReceiver;

    @Override
    public void onCreate() {
        super.onCreate();
        createChannel();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent == null ? null : intent.getAction();
        if (!Prefs.isEnabled(this)) {
            stopWorker("");
            stopForeground(STOP_FOREGROUND_REMOVE);
            stopSelfResult(startId);
            return START_NOT_STICKY;
        }
        try {
            ensureForeground();
        } catch (IllegalStateException | SecurityException denied) {
            Log.w(TAG, "Foreground service unavailable", denied);
            stopWorker("系统限制了后台同步，请检查自启动和后台运行权限");
            stopSelfResult(startId);
            return START_NOT_STICKY;
        }
        if (worker == null) {
            worker = new Worker(SyncRuntime.start());
            CaptureGate.publish(this, worker.state);
            if (CaptureGate.storageReady(this)) {
                worker.thread.start();
            } else {
                // Direct Boot: keep the notification, but don't poll or open the
                // native identity until credential-protected storage is available.
                worker.state.waitingForUnlock = true;
                unlockReceiver = new BroadcastReceiver() {
                    @Override public void onReceive(Context context, Intent intent) {
                        resumeAfterUnlock();
                    }
                };
                registerReceiver(unlockReceiver, new IntentFilter(Intent.ACTION_USER_UNLOCKED));
            }
        }
        // Also closes the race between checking storage and registering the receiver.
        resumeAfterUnlock();
        if (action != null) {
            String argument = intent.getStringExtra(EXTRA_ARGUMENT);
            if (!worker.cycle.commands.offer(new SyncCycle.Command(action, argument))) {
                worker.state.lastError = "操作过于频繁，请稍后重试";
            }
        }
        return START_STICKY;
    }

    private void resumeAfterUnlock() {
        if (unlockReceiver == null || !CaptureGate.storageReady(this) || !Prefs.isEnabled(this)) {
            return;
        }
        unregisterReceiver(unlockReceiver);
        unlockReceiver = null;
        worker.state.waitingForUnlock = false;
        worker.thread.start();
    }

    private void stopWorker(String error) {
        if (unlockReceiver != null) {
            unregisterReceiver(unlockReceiver);
            unlockReceiver = null;
        }
        if (worker != null) {
            worker.thread.interrupt();
            worker.cycle.commands.clear();
            worker.state.serviceRunning = false;
            worker.state.bus.setGroup(null, SystemClock.elapsedRealtimeNanos());
            worker = null;
        }
        CaptureGate.publish(this, SyncRuntime.stop(error));
    }

    @Override
    public void onDestroy() {
        if (worker != null) {
            stopWorker("");
        }
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    private void createChannel() {
        NotificationManager manager = getSystemService(NotificationManager.class);
        if (manager == null) {
            return;
        }
        NotificationChannel channel = new NotificationChannel(
                CHANNEL_ID, "跨设备剪贴板同步", NotificationManager.IMPORTANCE_LOW);
        channel.setDescription("保持 WeType Paste 跨设备剪贴板同步运行");
        channel.setShowBadge(false);
        manager.createNotificationChannel(channel);
    }

    private Notification buildNotification() {
        Intent open = new Intent(this, MainActivity.class);
        PendingIntent pending = PendingIntent.getActivity(
                this, 0, open, PendingIntent.FLAG_IMMUTABLE);
        return new Notification.Builder(this, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_notification)
                .setContentTitle("WeType Paste 剪贴板同步")
                .setContentText("首次解锁后，熄屏和锁屏时也会同步")
                .setContentIntent(pending)
                .setOngoing(true)
                .setCategory(Notification.CATEGORY_SERVICE)
                .build();
    }

    private void ensureForeground() {
        Notification notification = buildNotification();
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(NOTIFICATION_ID, notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE);
        } else {
            startForeground(NOTIFICATION_ID, notification);
        }
    }

    private final class Worker implements Runnable, SyncCycle.Port {
        private final Context startupContext = createDeviceProtectedStorageContext();
        private final Thread thread = new Thread(this, "WeTypeLinkSync");
        private final SyncRuntime.Snapshot state;
        private final SyncCycle cycle;
        private long handle;
        private long nextPairingPoll;
        private long nextStatusAt;
        private int statusFailures;

        Worker(SyncRuntime.Snapshot state) {
            this.state = state;
            cycle = new SyncCycle(this, state);
        }

        @Override
        public long now() {
            return SystemClock.elapsedRealtime();
        }

        private boolean running() {
            return state.serviceRunning && SyncRuntime.get() == state && !thread.isInterrupted()
                    && Prefs.isEnabled(startupContext);
        }

        @Override
        public boolean active() {
            return running() && CaptureGate.storageReady(SyncService.this);
        }

        @Override
        public void run() {
            String error = "";
            try {
                while (running()) {
                    if (cycle.commands.isEmpty() || state.reconnecting || !state.verified) {
                        Thread.sleep(TICK_MS);
                    }
                    if (handle == 0) {
                        handle = cycle.openWhenDue(this::open);
                    }
                    if (handle == 0 || !cycle.connected()) {
                        continue;
                    }
                    if (!state.verified && now() >= nextStatusAt && active()) {
                        refreshStatus();
                    }
                    if (!state.verified || state.reconnecting) {
                        continue;
                    }
                    SyncCycle.Command command = cycle.pollCommand();
                    if (command != null) {
                        dispatch(command);
                        if (!cycle.commands.isEmpty()) {
                            continue;
                        }
                    }
                    if (state.pairingActive && now() >= nextPairingPoll && active()) {
                        pollPairing();
                    }
                    if (now() >= nextStatusAt && active()) {
                        refreshStatus();
                    }
                    if (state.verified) {
                        cycle.tick();
                    }
                }
            } catch (InterruptedException stopped) {
                thread.interrupt();
            } catch (RuntimeException | LinkageError failure) {
                error = describeThrowable(failure);
                Log.e(TAG, "sync worker stopped", failure);
            } finally {
                String reason = error;
                main.post(() -> {
                    if (worker == this) {
                        stopWorker(reason);
                        stopForeground(STOP_FOREGROUND_REMOVE);
                        stopSelf();
                    }
                });
                // Only this thread owns the native handle. An outstanding call finishes
                // before close, even when the user immediately starts a new service.
                if (handle != 0) {
                    NativeCore.nativeClose(handle);
                    handle = 0;
                }
            }
        }

        private long open() {
            File directory = new File(getNoBackupFilesDir(), "wetype-core");
            return NativeCore.nativeOpen(directory.getAbsolutePath(),
                    Prefs.getDeviceName(SyncService.this));
        }

        private void dispatch(SyncCycle.Command command) {
            String argument = command.argument;
            JSONObject outcome;
            switch (command.action) {
                case ACTION_REQUEST_CODE:
                    if (!state.verified || state.pairingActive || state.bus.group() != null) {
                        return;
                    }
                    outcome = parseObject(NativeCore.nativeRequestCode(handle));
                    break;
                case ACTION_JOIN_CODE:
                    if (!state.verified || state.pairingActive || state.bus.group() != null
                            || argument == null || !argument.matches("[0-9]{6}")) {
                        return;
                    }
                    outcome = parseObject(NativeCore.nativeJoinCode(handle, argument));
                    break;
                case ACTION_CONFIRM:
                    SyncRuntime.Confirmation shown = state.confirmation;
                    if (shown == null || !shown.token.equals(argument)) {
                        state.lastError = "配对请求已变化，请重新核对";
                        return;
                    }
                    state.confirmation = null;
                    outcome = parseObject(NativeCore.nativeConfirmRequest(handle, shown.requestId));
                    nextPairingPoll = 0;
                    break;
                case ACTION_CANCEL:
                    state.clearPairing();
                    outcome = parseObject(NativeCore.nativeCancelPairing(handle));
                    break;
                case ACTION_UNPAIR:
                    SyncRuntime.Group group = state.bus.group();
                    SyncRuntime.Peer selected = group == null ? null : group.selected(argument);
                    if (selected == null || state.pairingActive) {
                        state.lastError = "设备组已变化，请重新选择要解除配对的设备";
                        return;
                    }
                    // Revoke pending sends and the capture generation before the RPC.
                    invalidateGroup();
                    outcome = parseObject(NativeCore.nativeUnpairPeer(handle, group.id, selected.uin));
                    if (success(outcome)) {
                        state.lastEvent = "已移除设备 " + selected.label;
                        state.lastError = "";
                    } else {
                        state.lastError = "无法确认设备已移除，请检查设备组。" + describeOutcome(outcome);
                    }
                    return;
                default:
                    return;
            }
            if (!success(outcome)) {
                state.lastError = describeOutcome(outcome);
                if (outcome != null && "no_pairing".equals(outcome.optString("kind"))) {
                    state.clearPairing();
                }
                state.status = "配对操作未成功，请查看最近错误";
                return;
            }
            state.lastError = "";
            if (ACTION_CONFIRM.equals(command.action)) {
                paired();
            } else if (ACTION_CANCEL.equals(command.action)) {
                state.status = "已取消配对";
            } else {
                state.pairingActive = true;
                state.confirmation = null;
                state.pairingCode = outcome.optString("code", "");
                state.status = awaitingPeer();
                nextPairingPoll = now() + PAIRING_POLL_MS;
            }
        }

        private String awaitingPeer() {
            return state.pairingCode.isEmpty() ? "等待对方确认本次加入请求" : "等待对方输入配对码";
        }

        private void pollPairing() {
            JSONObject update = parseObject(NativeCore.nativePollPairing(handle));
            nextPairingPoll = now() + PAIRING_POLL_MS;
            if (!success(update)) {
                state.confirmation = null;
                state.lastError = describeOutcome(update);
                state.status = "等待重新核对配对请求";
                return;
            }
            String kind = update.optString("state", "");
            if (!"confirmation_required".equals(kind)) {
                state.confirmation = null;
            }
            switch (kind) {
                case "awaiting_peer":
                    state.status = awaitingPeer();
                    break;
                case "confirmation_required":
                    String id = update.isNull("request_id") ? "" : update.optString("request_id");
                    state.showConfirmation(id, deviceLabel(update.optString("peer_name", ""),
                            update.optInt("peer_platform", -1)));
                    state.status = state.confirmation == null ? "等待核对请求" : "请核对设备并确认配对";
                    break;
                case "paired":
                    paired();
                    break;
                default:
                    state.clearPairing();
                    state.status = "expired".equals(kind) ? "配对码已过期，请重新生成"
                            : "code_unavailable".equals(kind) ? "配对码不可用，请重新生成" : "配对已取消";
                    break;
            }
        }

        private void paired() {
            state.verified = false;
            state.clearPairing();
            state.lastEvent = "配对成功";
            state.lastError = "";
            state.status = "配对成功，正在读取设备组…";
            nextStatusAt = 0;
        }

        @Override
        public void invalidateGroup() {
            state.verified = false;
            installGroup(null);
            nextStatusAt = 0;
            state.status = "正在重新核对设备组…";
        }

        private void installGroup(SyncRuntime.Group group) {
            SyncRuntime.Group previous = state.bus.group();
            state.bus.setGroup(group, SystemClock.elapsedRealtimeNanos());
            if (state.bus.group() != previous) {
                cycle.groupChanged();
            }
            CaptureGate.publish(SyncService.this, state);
        }

        private void refreshStatus() {
            JSONObject status = parseObject(NativeCore.nativeStatus(handle));
            if (!success(status)) {
                state.lastError = describeOutcome(status);
                if (status != null && "not_paired".equals(status.optString("kind"))) {
                    invalidateGroup();
                } else if (++statusFailures >= 3) {
                    cycle.requestReconnect();
                }
                nextStatusAt = now() + SyncPolicy.retryDelayMs(statusFailures);
                return;
            }
            statusFailures = 0;
            nextStatusAt = now() + STATUS_REFRESH_MS;
            JSONObject local = status.optJSONObject("local");
            if (local != null) {
                state.localName = local.optString("name", "");
            }
            SyncRuntime.Group group = parseGroup(status);
            installGroup(group);
            state.verified = true;
            if (!state.pairingActive) {
                state.status = group == null ? "尚未配对" : "已连接，正在同步剪贴板";
            }
        }

        @Override
        public SyncCycle.Reply send(SyncBus.Event event, LongPredicate current) {
            return reply(event.image == null
                    ? NativeCore.nativeSendToGroup(handle, event.text, event.group.id, current)
                    : NativeCore.nativeSendImageToGroup(handle, event.image, event.group.id, current));
        }

        @Override
        public SyncCycle.Reply poll() {
            return reply(NativeCore.nativePollRemote(handle));
        }

        @Override
        public SyncCycle.Reply acknowledge() {
            return reply(NativeCore.nativeAck(handle));
        }

        @Override
        public SyncCycle.Reply reconnect() {
            state.verified = false;
            statusFailures = 0;
            nextStatusAt = 0;
            return reply(NativeCore.nativeReconnect(handle));
        }

        private void writeRemote(ClipData clip) {
            PersistableBundle extras = new PersistableBundle();
            extras.putBoolean(SyncBus.EXTRA_REMOTE, true);
            clip.getDescription().setExtras(extras);
            getSystemService(ClipboardManager.class).setPrimaryClip(clip);
        }

        @Override
        public SyncCycle.PreparedWrite prepareWrite(String text) {
            ClipData clip = ClipData.newPlainText("WeType", text);
            return () -> writeRemote(clip);
        }

        @Override
        public SyncCycle.PreparedWrite prepareImageWrite() {
            return ClipboardImage.prepare(SyncService.this, NativeCore.nativeReadImage(handle),
                    this::writeRemote);
        }
    }

    private static SyncRuntime.Group parseGroup(JSONObject status) {
        JSONArray devices = status.optJSONArray("devices");
        if (!status.optBoolean("paired", false) || devices == null) {
            return null;
        }
        long id = Long.parseUnsignedLong(status.optString("group_id"));
        ArrayList<SyncRuntime.Peer> peers = new ArrayList<>();
        for (int i = 0; i < devices.length(); i++) {
            JSONObject device = devices.optJSONObject(i);
            if (device == null || device.optBoolean("self", false)) {
                continue;
            }
            String uin = device.optString("uin", "");
            String label = deviceLabel(device.optString("name", ""), device.optInt("platform", -1))
                    + " · ID " + uin;
            peers.add(new SyncRuntime.Peer(Long.parseUnsignedLong(uin), label));
        }
        if (id == 0 || peers.isEmpty()) {
            return null;
        }
        return new SyncRuntime.Group(id, peers.toArray(new SyncRuntime.Peer[0]));
    }

    private static String deviceLabel(String name, int platform) {
        String cleaned = name.replaceAll("[\\p{Cntrl}\\p{Cf}\\p{Zl}\\p{Zp}]", "").trim();
        if (cleaned.length() > 64) {
            cleaned = cleaned.substring(0, 64) + "…";
        }
        return (cleaned.isEmpty() ? "未命名设备" : cleaned) + " · 平台 " + platform;
    }

    private static SyncCycle.Reply reply(String raw) {
        JSONObject parsed = parseObject(raw);
        if (!success(parsed)) {
            return new SyncCycle.Reply(parsed == null ? "invalid" : parsed.optString("kind", "error"),
                    describeOutcome(parsed), "", "");
        }
        return new SyncCycle.Reply(parsed.optString("kind", "none"), null,
                parsed.optString("text", ""), parsed.optString("from_name", "其他设备"));
    }

    private static boolean success(JSONObject outcome) {
        return outcome != null && outcome.optBoolean("ok", false);
    }

    private static JSONObject parseObject(String json) {
        if (json == null) {
            return null;
        }
        try {
            return new JSONObject(json);
        } catch (org.json.JSONException ignored) {
            return null;
        }
    }

    private static String describeOutcome(JSONObject outcome) {
        if (outcome == null) {
            return "同步核心返回格式异常";
        }
        String kind = outcome.optString("kind", "error");
        String message = outcome.optString("message", "unknown error");
        return truncate("[" + kind + "] " + message);
    }

    private static String describeThrowable(Throwable error) {
        String message = error.getMessage();
        return truncate(error.getClass().getSimpleName() + (message == null ? "" : ": " + message));
    }

    private static String truncate(String value) {
        String singleLine = value.replace('\n', ' ').replace('\r', ' ');
        return singleLine.length() <= 300 ? singleLine : singleLine.substring(0, 300);
    }
}
