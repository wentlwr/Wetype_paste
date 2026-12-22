package com.wetype.link;

import android.app.KeyguardManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.os.PersistableBundle;
import android.os.PowerManager;
import android.os.SystemClock;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.TimeUnit;

public final class SyncService extends Service {
    private static final String TAG = "WeTypeLinkService";
    private static final String CHANNEL_ID = "wetype-sync";
    private static final int NOTIFICATION_ID = 1001;

    static final String ACTION_START = "com.wetype.link.action.START";
    static final String ACTION_STOP = "com.wetype.link.action.STOP";
    static final String ACTION_REQUEST_CODE = "com.wetype.link.action.REQUEST_CODE";
    static final String ACTION_JOIN_CODE = "com.wetype.link.action.JOIN_CODE";
    static final String ACTION_CONFIRM = "com.wetype.link.action.CONFIRM";
    static final String ACTION_CANCEL = "com.wetype.link.action.CANCEL";
    static final String ACTION_UNPAIR = "com.wetype.link.action.UNPAIR";
    static final String EXTRA_CODE = "code";

    private static final long TICK_MS = 400;
    private static final long REMOTE_POLL_MS = 1200;
    private static final long PAIRING_POLL_MS = 1000;
    private static final long STATUS_REFRESH_MS = 30_000;

    private final BlockingQueue<Command> commands = new LinkedBlockingQueue<>();
    private volatile boolean quitting;
    private Thread worker;

    private static final class Command {
        final String action;
        final String argument;

        Command(String action, String argument) {
            this.action = action;
            this.argument = argument;
        }
    }

    @Override
    public void onCreate() {
        super.onCreate();
        createChannel();
        quitting = false;
        worker = new Thread(this::workerLoop, "WeTypeLinkSync");
        worker.start();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent == null ? null : intent.getAction();
        boolean enabled = Prefs.isEnabled(this);

        if (action == null) {
            if (!enabled) {
                stopSelf();
                return START_NOT_STICKY;
            }
            ensureForeground();
            commands.offer(new Command(ACTION_START, null));
            return START_STICKY;
        }
        ensureForeground();
        if (ACTION_STOP.equals(action)) {
            Prefs.setEnabled(this, false);
            commands.offer(new Command(ACTION_STOP, null));
            return START_NOT_STICKY;
        }
        if (ACTION_START.equals(action)) {
            Prefs.setEnabled(this, true);
            commands.offer(new Command(ACTION_START, null));
            return START_STICKY;
        }
        if (action.equals(ACTION_REQUEST_CODE) || action.equals(ACTION_JOIN_CODE)
                || action.equals(ACTION_CONFIRM) || action.equals(ACTION_CANCEL)
                || action.equals(ACTION_UNPAIR)) {
            if (!enabled) {
                stopSelf();
                return START_NOT_STICKY;
            }
            String argument = intent.getStringExtra(EXTRA_CODE);
            commands.offer(new Command(ACTION_START, null));
            commands.offer(new Command(action, argument));
            return START_STICKY;
        }
        stopSelf();
        return START_NOT_STICKY;
    }

    @Override
    public void onDestroy() {
        quitting = true;
        if (worker != null) {
            worker.interrupt();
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
                .setContentText("同步服务运行中")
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

    private void stopForegroundAndSelf() {
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    private long handle;

    private void workerLoop() {
        long lastLocalSeen = SyncBus.currentSeq();
        long pendingSendSince = 0;
        String pendingSend = null;
        String lastAppliedRemote = null;
        boolean paired = false;
        boolean pairingActive = false;
        boolean pairingJoined = false;
        boolean confirmationRequired = false;
        int sendFailures = 0;
        int remoteFailures = 0;
        long nextSendAt = 0;
        long nextRemotePoll = 0;
        long nextPairingPoll = 0;
        long nextStatusAt = 0;
        long nextLockCheck = 0;
        boolean locked = false;

        try {
            while (!quitting && !Thread.currentThread().isInterrupted()) {
                long now = SystemClock.elapsedRealtime();
                Command command = null;
                if (handle == 0) {
                    command = commands.take();
                } else {
                    command = commands.poll(TICK_MS, TimeUnit.MILLISECONDS);
                }
                if (command != null) {
                    if (ACTION_STOP.equals(command.action)) {
                        break;
                    }
                    if (ACTION_START.equals(command.action)) {
                        if (handle == 0) {
                            Prefs.setEnabled(this, true);
                            SyncRuntime.resetForStart();
                            pendingSend = null;
                            sendFailures = 0;
                            remoteFailures = 0;
                            paired = false;
                            pairingActive = false;
                            pairingJoined = false;
                            confirmationRequired = false;
                            lastLocalSeen = SyncBus.resetBaseline();
                            try {
                                File directory = new File(getNoBackupFilesDir(), "wetype-core");
                                handle = NativeCore.nativeOpen(
                                        directory.getAbsolutePath(), Prefs.getDeviceName(this));
                                SyncRuntime.get().opened = true;
                                lastAppliedRemote = null;
                                nextRemotePoll = 0;
                                nextStatusAt = 0;
                            } catch (Throwable error) {
                                handle = 0;
                                SyncRuntime.get().status = "核心启动失败";
                                SyncRuntime.get().lastError = describeThrowable(error);
                                Log.e(TAG, "failed to open sync core", error);
                            }
                        }
                    } else if (handle != 0) {
                        JSONObject outcome = dispatchCommand(command.action, command.argument);
                        String kind = outcome.optString("kind", "");
                        boolean ok = outcome.optBoolean("ok", false);
                        if (ok) {
                            switch (command.action) {
                                case ACTION_REQUEST_CODE:
                                    pairingActive = true;
                                    pairingJoined = false;
                                    confirmationRequired = false;
                                    SyncRuntime.get().pairingActive = true;
                                    SyncRuntime.get().confirmationRequired = false;
                                    SyncRuntime.get().pairingCode = outcome.optString("code", "");
                                    SyncRuntime.get().status = "等待在电脑端输入手机上的配对码";
                                    SyncRuntime.get().lastError = "";
                                    nextPairingPoll = SystemClock.elapsedRealtime() + PAIRING_POLL_MS;
                                    break;
                                case ACTION_JOIN_CODE:
                                    pairingActive = true;
                                    pairingJoined = true;
                                    confirmationRequired = false;
                                    SyncRuntime.get().pairingActive = true;
                                    SyncRuntime.get().confirmationRequired = false;
                                    SyncRuntime.get().pairingCode = "";
                                    SyncRuntime.get().status = "已提交配对码，等待电脑端确认";
                                    SyncRuntime.get().lastError = "";
                                    nextPairingPoll = SystemClock.elapsedRealtime() + PAIRING_POLL_MS;
                                    break;
                                case ACTION_CONFIRM:
                                    pairingActive = false;
                                    pairingJoined = false;
                                    confirmationRequired = false;
                                    paired = true;
                                    SyncRuntime.get().pairingActive = false;
                                    SyncRuntime.get().confirmationRequired = false;
                                    SyncRuntime.get().pairingCode = "";
                                    SyncRuntime.get().paired = true;
                                    SyncRuntime.get().status = "配对成功，正在同步剪贴板";
                                    SyncRuntime.get().lastEvent = "配对成功";
                                    SyncRuntime.get().lastError = "";
                                    nextStatusAt = 0;
                                    break;
                                case ACTION_CANCEL:
                                    pairingActive = false;
                                    pairingJoined = false;
                                    confirmationRequired = false;
                                    SyncRuntime.get().pairingActive = false;
                                    SyncRuntime.get().confirmationRequired = false;
                                    SyncRuntime.get().pairingCode = "";
                                    SyncRuntime.get().status = paired ? "已连接，正在同步剪贴板" : "已取消配对";
                                    SyncRuntime.get().lastError = "";
                                    break;
                                case ACTION_UNPAIR:
                                    paired = false;
                                    pendingSend = null;
                                    SyncRuntime.get().paired = false;
                                    SyncRuntime.get().devices = "";
                                    SyncRuntime.get().status = "已解除配对";
                                    SyncRuntime.get().lastEvent = "已解除配对";
                                    SyncRuntime.get().lastError = "";
                                    nextStatusAt = 0;
                                    break;
                                default:
                                    break;
                            }
                        } else {
                            handleCommandError(outcome, command.action);
                            if ("no_pairing".equals(kind)) {
                                pairingActive = false;
                                confirmationRequired = false;
                                SyncRuntime.get().pairingActive = false;
                                SyncRuntime.get().confirmationRequired = false;
                            }
                        }
                    }
                }
                if (handle == 0) {
                    continue;
                }

                now = SystemClock.elapsedRealtime();
                if (now >= nextLockCheck) {
                    locked = isLocked();
                    nextLockCheck = now + 1000;
                }
                if (locked) {
                    lastLocalSeen = SyncBus.resetBaseline();
                    pendingSend = null;
                }

                if (pairingActive && now >= nextPairingPoll) {
                    nextPairingPoll = now + PAIRING_POLL_MS;
                    JSONObject update = parseObject(NativeCore.nativePollPairing(handle));
                    if (update == null) {
                        SyncRuntime.get().lastError = "配对状态返回格式异常";
                    } else if (!update.optBoolean("ok", false)) {
                        SyncRuntime.get().lastError = describeOutcome(update);
                    } else {
                        String state = update.optString("state", "");
                        switch (state) {
                            case "awaiting_peer":
                                SyncRuntime.get().status = pairingJoined
                                        ? "等待电脑端确认本次加入请求"
                                        : "等待在电脑端输入手机上的配对码";
                                break;
                            case "confirmation_required":
                                confirmationRequired = true;
                                SyncRuntime.get().confirmationRequired = true;
                                SyncRuntime.get().peerName =
                                        update.optString("peer_name", "");
                                SyncRuntime.get().status =
                                        "电脑端请求加入设备组，请在手机上核对并确认";
                                break;
                            case "paired":
                                pairingActive = false;
                                pairingJoined = false;
                                confirmationRequired = false;
                                paired = true;
                                SyncRuntime.get().pairingActive = false;
                                SyncRuntime.get().confirmationRequired = false;
                                SyncRuntime.get().pairingCode = "";
                                SyncRuntime.get().peerName = "";
                                SyncRuntime.get().paired = true;
                                SyncRuntime.get().status = "配对成功，正在同步剪贴板";
                                SyncRuntime.get().lastEvent = "配对成功";
                                SyncRuntime.get().lastError = "";
                                nextStatusAt = 0;
                                break;
                            case "expired":
                                pairingActive = false;
                                pairingJoined = false;
                                confirmationRequired = false;
                                SyncRuntime.get().pairingActive = false;
                                SyncRuntime.get().confirmationRequired = false;
                                SyncRuntime.get().pairingCode = "";
                                SyncRuntime.get().status = "配对码已过期，请重新生成";
                                break;
                            case "cancelled":
                                pairingActive = false;
                                pairingJoined = false;
                                confirmationRequired = false;
                                SyncRuntime.get().pairingActive = false;
                                SyncRuntime.get().confirmationRequired = false;
                                SyncRuntime.get().pairingCode = "";
                                SyncRuntime.get().status = "配对已取消";
                                break;
                            case "code_unavailable":
                                pairingActive = false;
                                pairingJoined = false;
                                confirmationRequired = false;
                                SyncRuntime.get().pairingActive = false;
                                SyncRuntime.get().confirmationRequired = false;
                                SyncRuntime.get().pairingCode = "";
                                SyncRuntime.get().status = "暂时取不到配对码，请稍后重试";
                                break;
                            case "idle":
                                pairingActive = false;
                                pairingJoined = false;
                                confirmationRequired = false;
                                SyncRuntime.get().pairingActive = false;
                                SyncRuntime.get().confirmationRequired = false;
                                break;
                            default:
                                break;
                        }
                    }
                }

                now = SystemClock.elapsedRealtime();
                if (nextStatusAt == 0 || now >= nextStatusAt) {
                    refreshStatus();
                    paired = SyncRuntime.get().paired;
                    if (!pairingActive) {
                        SyncRuntime.get().status = paired
                                ? "已连接，正在同步剪贴板" : "尚未配对";
                    }
                    nextStatusAt = now + STATUS_REFRESH_MS;
                }

                if (!locked) {
                    long sequence = SyncBus.currentSeq();
                    if (sequence != lastLocalSeen) {
                        SyncBus.Event event = SyncBus.takeSince(lastLocalSeen);
                        if (event != null) {
                            lastLocalSeen = event.seq;
                            if (paired) {
                                // A newer local copy supersedes one that has not started sending.
                                if (pendingSend == null || pendingSendSince != event.seq) {
                                    pendingSend = event.text;
                                    pendingSendSince = event.seq;
                                    sendFailures = 0;
                                    nextSendAt = now;
                                }
                            } else {
                                SyncRuntime.get().lastError = "尚未与电脑配对，本地复制不会同步";
                            }
                        }
                    }

                    if (pendingSend != null) {
                        if (!paired) {
                            pendingSend = null;
                        } else if (now >= nextSendAt) {
                            String textToSend = pendingSend;
                            JSONObject sent = parseObject(NativeCore.nativeSendText(handle, textToSend));
                            if (sent == null) {
                                sendFailures++;
                                nextSendAt = now + SyncPolicy.retryDelayMs(sendFailures);
                                SyncRuntime.get().lastError = "发送返回格式异常";
                            } else if (sent.optBoolean("ok", false)) {
                                pendingSend = null;
                                sendFailures = 0;
                                SyncRuntime.get().lastEvent =
                                        "本地复制已同步（" + textToSend.length() + " 字符）";
                                SyncRuntime.get().lastError = "";
                                nextRemotePoll = now + REMOTE_POLL_MS;
                            } else {
                                String kind = sent.optString("kind", "");
                                SyncRuntime.get().lastError = describeOutcome(sent);
                                switch (kind) {
                                    case "too_large":
                                    case "empty":
                                        pendingSend = null;
                                        break;
                                    case "outcome_unknown":
                                        pendingSend = null;
                                                SyncRuntime.get().lastError =
                                                "发送结果未知，请重新复制一次该文本";
                                        break;
                                    case "not_paired":
                                        paired = false;
                                        pendingSend = null;
                                        SyncRuntime.get().paired = false;
                                        nextStatusAt = 0;
                                        break;
                                    default:
                                        sendFailures++;
                                        nextSendAt = now + SyncPolicy.retryDelayMs(sendFailures);
                                        break;
                                }
                            }
                        }
                    } else if (paired && now >= nextRemotePoll) {
                        JSONObject polled = parseObject(NativeCore.nativePollRemote(handle));
                        nextRemotePoll = now + REMOTE_POLL_MS;
                        if (polled == null) {
                            remoteFailures++;
                            SyncRuntime.get().lastError = "接收返回格式异常";
                        } else if (!polled.optBoolean("ok", false)) {
                            String kind = polled.optString("kind", "");
                            if ("not_paired".equals(kind)) {
                                paired = false;
                                SyncRuntime.get().paired = false;
                                nextStatusAt = 0;
                            } else {
                                remoteFailures++;
                                SyncRuntime.get().lastError = describeOutcome(polled);
                                if (remoteFailures >= 5) {
                                    remoteFailures = 0;
                                    JSONObject reconnected =
                                            parseObject(NativeCore.nativeReconnect(handle));
                                    if (reconnected == null || !reconnected.optBoolean("ok", false)) {
                                        nextStatusAt = 0;
                                    }
                                }
                                nextRemotePoll = now + Math.min(30_000, REMOTE_POLL_MS * 4);
                            }
                        } else {
                            remoteFailures = 0;
                            String kind = polled.optString("kind", "none");
                            if (!"none".equals(kind)) {
                                boolean applied = false;
                                boolean skipped = false;
                                if ("text".equals(kind)) {
                                    String text = polled.optString("text", "");
                                    if (text.isEmpty()) {
                                        skipped = true;
                                    } else if (text.equals(lastAppliedRemote)) {
                                        skipped = true;
                                    } else if (applyRemoteClipboard(text)) {
                                        applied = true;
                                        lastAppliedRemote = text;
                                                SyncRuntime.get().lastEvent =
                                                "已粘贴来自 " + polled.optString("from_name", "电脑")
                                                        + " 的内容（" + text.length() + " 字符）";
                                    } else {
                                        SyncRuntime.get().lastError = "写入系统剪贴板失败，稍后重试";
                                        nextRemotePoll = now + 5000;
                                    }
                                } else if ("too_large".equals(kind)
                                        || "unsupported".equals(kind)) {
                                    skipped = true;
                                    SyncRuntime.get().lastEvent = "已跳过一条"
                                            + ("unsupported".equals(kind)
                                            ? "图片或非文本内容" : "超过 256 KiB 的内容");
                                } else {
                                    skipped = true;
                                }
                                if (applied || skipped) {
                                    JSONObject acked = parseObject(NativeCore.nativeAck(handle));
                                    if (acked == null || !acked.optBoolean("ok", false)) {
                                        SyncRuntime.get().lastError =
                                                acked == null ? "确认回执格式异常"
                                                        : describeOutcome(acked);
                                        nextRemotePoll = now + 5000;
                                    } else {
                                        lastAppliedRemote = null;
                                        SyncRuntime.get().lastError = "";
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } catch (InterruptedException ignored) {
            Thread.currentThread().interrupt();
        } catch (Throwable error) {
            SyncRuntime.get().lastError = describeThrowable(error);
            Log.e(TAG, "sync worker stopped unexpectedly", error);
        } finally {
            if (handle != 0) {
                try {
                    NativeCore.nativeClose(handle);
                } catch (Throwable ignored) {
                }
                handle = 0;
            }
            Prefs.setEnabled(this, false);
            SyncRuntime.resetStopped();
            SyncRuntime.get().status = "服务已停止";
            stopForegroundAndSelf();
        }
    }

    private JSONObject dispatchCommand(String action, String argument) {
        try {
            switch (action) {
                case ACTION_REQUEST_CODE:
                    return parseObject(NativeCore.nativeRequestCode(handle));
                case ACTION_JOIN_CODE:
                    if (argument == null || !argument.matches("\\d{6}")) {
                        JSONObject invalid = new JSONObject();
                        invalid.put("ok", false);
                        invalid.put("kind", "invalid_code");
                        invalid.put("message", "配对码必须是 6 位数字");
                        return invalid;
                    }
                    return parseObject(NativeCore.nativeJoinCode(handle, argument));
                case ACTION_CONFIRM:
                    return parseObject(NativeCore.nativeConfirmPairing(handle));
                case ACTION_CANCEL:
                    return parseObject(NativeCore.nativeCancelPairing(handle));
                case ACTION_UNPAIR:
                    return parseObject(NativeCore.nativeUnpair(handle));
                default:
                    JSONObject unknown = new JSONObject();
                    unknown.put("ok", false);
                    unknown.put("kind", "error");
                    unknown.put("message", "unsupported command");
                    return unknown;
            }
        } catch (Throwable error) {
            JSONObject failed = new JSONObject();
            try {
                failed.put("ok", false);
                failed.put("kind", "internal");
                failed.put("message", describeThrowable(error));
            } catch (Throwable ignored) {
            }
            return failed;
        }
    }

    private void handleCommandError(JSONObject outcome, String action) {
        SyncRuntime.get().lastError = describeOutcome(outcome);
        if (ACTION_CONFIRM.equals(action) || ACTION_JOIN_CODE.equals(action)) {
            SyncRuntime.get().status = "配对请求未成功，请查看错误信息";
        }
    }

    private void refreshStatus() {
        if (handle == 0) {
            return;
        }
        JSONObject status = parseObject(NativeCore.nativeStatus(handle));
        if (status == null) {
            SyncRuntime.get().lastError = "状态返回格式异常";
            return;
        }
        if (!status.optBoolean("ok", false)) {
            SyncRuntime.get().lastError = describeOutcome(status);
            if ("not_paired".equals(status.optString("kind", ""))) {
                SyncRuntime.get().paired = false;
            }
            return;
        }
        boolean paired = status.optBoolean("paired", false);
        SyncRuntime.get().paired = paired;
        JSONObject local = status.optJSONObject("local");
        if (local != null) {
            SyncRuntime.get().localName = local.optString("name", "");
        }
        JSONArray devices = status.optJSONArray("devices");
        StringBuilder builder = new StringBuilder();
        if (devices != null) {
            for (int i = 0; i < devices.length(); i++) {
                JSONObject device = devices.optJSONObject(i);
                if (device == null || device.optBoolean("self", false)) {
                    continue;
                }
                if (builder.length() > 0) {
                    builder.append('\n');
                }
                builder.append(device.optString("name", "未命名设备"));
                builder.append(" · 平台 ").append(device.optInt("platform", -1));
            }
        }
        SyncRuntime.get().devices = builder.toString();
        if (paired) {
            SyncRuntime.get().pairingCode = "";
            SyncRuntime.get().confirmationRequired = false;
            SyncRuntime.get().pairingActive = false;
        }
    }

    private boolean applyRemoteClipboard(String text) {
        ClipboardManager manager = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        if (manager == null) {
            return false;
        }
        try {
            ClipData clip = ClipData.newPlainText("WeType", text);
            PersistableBundle extras = new PersistableBundle();
            extras.putBoolean(SyncBus.EXTRA_REMOTE, true);
            clip.getDescription().setExtras(extras);
            manager.setPrimaryClip(clip);
            return true;
        } catch (Throwable error) {
            Log.w(TAG, "setPrimaryClip failed", error);
            return false;
        }
    }

    private boolean isLocked() {
        PowerManager power = (PowerManager) getSystemService(Context.POWER_SERVICE);
        KeyguardManager keyguard = (KeyguardManager) getSystemService(Context.KEYGUARD_SERVICE);
        boolean screenOff = power != null && !power.isInteractive();
        boolean keyguardLocked = keyguard != null && keyguard.isKeyguardLocked();
        return screenOff || keyguardLocked;
    }

    private static JSONObject parseObject(String json) {
        if (json == null) {
            return null;
        }
        try {
            return new JSONObject(json);
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static String describeOutcome(JSONObject outcome) {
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
