package com.wetype.link;

import java.lang.reflect.Field;
import java.lang.reflect.Method;

/** ClipboardService owns the temporary read grant and revokes it on the next copy.
 * Never open another app's URI as system_server or grant a whole ClipData/Intent. */
final class ClipboardGrant {
    private ClipboardGrant() {}

    private static Object field(Object target, String name) throws ReflectiveOperationException {
        Field field = target.getClass().getDeclaredField(name);
        field.setAccessible(true);
        return field.get(target);
    }

    static <T> boolean grant(Object impl, Object clip, int sourceUid, Class<T> uriType, T uri)
            throws ReflectiveOperationException {
        Object service = field(impl, "this$0");
        Class<?> type = service.getClass();
        Method lookup;
        Method grant;
        Object lock;
        try {
            // Android 12+; newer versions also take a virtual device ID.
            lock = field(service, "mLock");
            try {
                lookup = type.getDeclaredMethod("getClipboardLocked", int.class, int.class);
            } catch (NoSuchMethodException singleDevice) {
                lookup = type.getDeclaredMethod("getClipboardLocked", int.class);
            }
            grant = type.getDeclaredMethod("grantUriPermission", uriType, int.class,
                    String.class, int.class);
        } catch (NoSuchFieldException legacy) {
            // Android 10 and 11 synchronize on ClipboardImpl itself.
            lock = impl;
            lookup = type.getDeclaredMethod("getClipboard", int.class);
            grant = type.getDeclaredMethod("grantUriLocked", uriType, int.class,
                    String.class, int.class);
        }
        lookup.setAccessible(true);
        grant.setAccessible(true);
        synchronized (lock) {
            // setPrimaryClip can silently reject an app. Require the exact accepted
            // clip and its original UID on the primary user's default device.
            Object current = lookup.getParameterCount() == 2
                    ? lookup.invoke(service, 0, 0) : lookup.invoke(service, 0);
            if (current == null || field(current, "primaryClip") != clip
                    || (int) field(current, "primaryClipUid") != sourceUid) {
                return false;
            }
            grant.invoke(service, uri, sourceUid, "com.wetype.link", 0);
            return true;
        }
    }
}
