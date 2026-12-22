package com.wetype.link;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

public final class BootReceiver extends BroadcastReceiver {
    @Override
    public void onReceive(Context context, Intent intent) {
        if (intent == null || !Intent.ACTION_BOOT_COMPLETED.equals(intent.getAction())) {
            return;
        }
        if (!Prefs.isEnabled(context)) {
            return;
        }
        Intent service = new Intent(context, SyncService.class).setAction(SyncService.ACTION_START);
        try {
            context.startForegroundService(service);
        } catch (Throwable error) {
            SyncRuntime.get().lastError = "开机自启未能启动同步服务，请手动打开应用并点“开始同步”";
        }
    }
}
