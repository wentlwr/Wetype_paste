package com.wetype.link;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.util.Log;

public final class BootReceiver extends BroadcastReceiver {
    @Override
    public void onReceive(Context context, Intent intent) {
        String action = intent == null ? null : intent.getAction();
        if (!Intent.ACTION_LOCKED_BOOT_COMPLETED.equals(action)
                && !Intent.ACTION_BOOT_COMPLETED.equals(action)
                && !Intent.ACTION_MY_PACKAGE_REPLACED.equals(action)) {
            return;
        }
        Prefs.restoreChoice(context, false);
        startIfEnabled(context);
    }

    static void startIfEnabled(Context context) {
        SyncRuntime.Snapshot state = SyncRuntime.get();
        // BOOT_COMPLETED and opening the app can recover a missed USER_UNLOCKED.
        if (!Prefs.isEnabled(context) || (state.serviceRunning
                && !(state.waitingForUnlock && CaptureGate.storageReady(context)))) {
            return;
        }
        try {
            if (context.startForegroundService(new Intent(context, SyncService.class)) == null) {
                state.lastError = "无法启动同步服务，请检查应用是否已启用";
            }
        } catch (RuntimeException error) {
            Log.w("WeTypeLink", "Could not start sync service", error);
            state.lastError = "系统未允许启动同步服务，请检查自启动和后台运行权限";
        }
    }
}
