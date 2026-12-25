package com.wetype.link;

import android.content.ComponentName;
import android.content.Context;
import android.content.pm.PackageManager;
import android.os.UserManager;
import android.util.Log;

/** Component state is visible to system_server without binding or starting the app. */
final class CaptureGate {
    private static final ComponentName PROVIDER =
            new ComponentName("com.wetype.link", "com.wetype.link.BridgeProvider");

    private CaptureGate() {}

    static boolean enabled(Context context) {
        return context.getPackageManager().getComponentEnabledSetting(PROVIDER)
                == PackageManager.COMPONENT_ENABLED_STATE_ENABLED;
    }

    static synchronized void publish(Context context, SyncRuntime.Snapshot owner) {
        if (SyncRuntime.get() != owner) {
            return;
        }
        boolean enable = owner.serviceRunning && owner.bus.group() != null && Prefs.isEnabled(context);
        try {
            if (enabled(context) != enable) {
                context.getPackageManager().setComponentEnabledSetting(PROVIDER,
                        enable ? PackageManager.COMPONENT_ENABLED_STATE_ENABLED
                                : PackageManager.COMPONENT_ENABLED_STATE_DISABLED,
                        PackageManager.DONT_KILL_APP);
            }
        } catch (RuntimeException error) {
            Log.w("WeTypeLink", "Could not update capture provider state", error);
            owner.lastError = "无法更新系统剪贴板采集开关，请检查应用状态";
        }
    }

    static boolean storageReady(Context context) {
        try {
            UserManager users = context.getSystemService(UserManager.class);
            return users != null && users.isUserUnlocked();
        } catch (RuntimeException unavailable) {
            return false;
        }
    }
}
