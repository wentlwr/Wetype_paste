package com.wetype.link;

import android.content.Context;
import android.content.SharedPreferences;
import android.os.Build;

final class Prefs {
    private static final String FILE = "settings";
    private static final String KEY_ENABLED = "enabled";
    private static final String KEY_DEVICE_NAME = "device_name";

    private Prefs() {}

    private static SharedPreferences prefs(Context context) {
        return context.getApplicationContext().getSharedPreferences(FILE, Context.MODE_PRIVATE);
    }

    // Only the switch belongs in device-protected storage. Keep the device name,
    // pairing credentials and clipboard in the user's normal storage.
    private static SharedPreferences startup(Context context) {
        Context device = context.isDeviceProtectedStorage() ? context
                : context.createDeviceProtectedStorageContext();
        return device.getSharedPreferences("sync_startup", Context.MODE_PRIVATE);
    }

    static void restoreChoice(Context context, boolean fromActivity) {
        SharedPreferences settings = startup(context);
        if (settings.contains(KEY_ENABLED) || !CaptureGate.storageReady(context)) {
            return;
        }
        SharedPreferences previous = prefs(context);
        if (fromActivity || previous.contains(KEY_ENABLED)) {
            setEnabled(context, previous.getBoolean(KEY_ENABLED, true));
        }
    }

    static boolean isEnabled(Context context) {
        return startup(context).getBoolean(KEY_ENABLED, false);
    }

    static void setEnabled(Context context, boolean enabled) {
        if (!startup(context).edit().putBoolean(KEY_ENABLED, enabled).commit()) {
            SyncRuntime.get().lastError = "无法保存同步开关，请检查设备存储空间";
        }
        if (!enabled) {
            // Revoke capture immediately, even if service shutdown is delayed.
            CaptureGate.publish(context, SyncRuntime.get());
        }
    }

    static synchronized String getDeviceName(Context context) {
        SharedPreferences preferences = prefs(context);
        String saved = preferences.getString(KEY_DEVICE_NAME, "");
        if (saved != null && !saved.isEmpty()) {
            return saved;
        }
        String model = Build.MODEL == null ? "" : Build.MODEL;
        StringBuilder cleaned = new StringBuilder();
        for (int i = 0; i < model.length() && cleaned.length() < 32; i++) {
            char ch = model.charAt(i);
            if (ch >= 0x20 && ch != 0x7f) {
                cleaned.append(ch);
            }
        }
        String suffix = cleaned.toString().trim();
        String name = suffix.isEmpty() ? "Android-Phone" : "Android-" + suffix;
        if (name.length() > 48) {
            name = name.substring(0, 48);
        }
        preferences.edit().putString(KEY_DEVICE_NAME, name).commit();
        return name;
    }
}
