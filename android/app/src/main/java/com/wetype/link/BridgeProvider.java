package com.wetype.link;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.Process;
import android.os.SystemClock;

import java.io.IOException;
import java.io.InputStream;

public final class BridgeProvider extends ContentProvider {
    private static final String CAPTURE = "capture";
    private static final String EXTRA_TEXT = "text";
    private final CaptureQueue imageReads = new CaptureQueue();

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public Bundle call(String method, String arg, Bundle extras) {
        if (!CAPTURE.equals(method)) {
            return result(false, "unsupported");
        }
        if (Binder.getCallingUid() != Process.SYSTEM_UID) {
            throw new SecurityException("capture is restricted to the system server");
        }
        if (extras == null) {
            return result(false, "missing");
        }
        Context context = getContext();
        SyncRuntime.Snapshot owner = SyncRuntime.get();
        if (context == null) {
            return result(false, "disabled");
        }
        long identity = Binder.clearCallingIdentity();
        try {
            if (!owner.serviceRunning || owner.bus.group() == null || !Prefs.isEnabled(context)) {
                // Component state survives a process death. Revoke a stale registration.
                CaptureGate.publish(context, owner);
                return result(false, "disabled");
            }
            if (!CaptureGate.storageReady(context)) {
                return result(false, "before_unlock");
            }
            long captured = extras.getLong(SyncBus.CAPTURED_AT);
            String image = extras.getString(SyncBus.IMAGE_URI);
            if (image != null) {
                Uri uri = Uri.parse(image);
                if (!SyncPolicy.allowedImageUri(uri.getScheme(), uri.getAuthority())) {
                    return result(false, "invalid_uri");
                }
                if (!owner.bus.beginImage(captured, SystemClock.elapsedRealtimeNanos())) {
                    return result(false, "stale");
                }
                // Never keep system_server waiting on another app's provider or
                // send image bytes through Binder. A later text copy can supersede this read.
                imageReads.offer(captured, true, () -> () -> readImage(context, owner, uri, captured));
                return result(true, "queued");
            }
            String text = extras.getString(EXTRA_TEXT);
            if (SyncPolicy.classifyOutgoing(text) != SyncPolicy.Decision.SEND) {
                return result(false, "invalid_text");
            }
            boolean offered = owner.bus.offerLocal(text, captured, SystemClock.elapsedRealtimeNanos());
            return result(offered, offered ? "ok" : "stale");
        } finally {
            Binder.restoreCallingIdentity(identity);
        }
    }

    private static boolean stillActive(Context context, SyncRuntime.Snapshot owner, long captured) {
        return owner == SyncRuntime.get() && owner.serviceRunning && Prefs.isEnabled(context)
                && CaptureGate.storageReady(context)
                && owner.bus.awaitingImage(captured, SystemClock.elapsedRealtimeNanos());
    }

    private static void readImage(Context context, SyncRuntime.Snapshot owner, Uri uri, long captured) {
        byte[] bytes = null;
        try {
            if (!stillActive(context, owner, captured)) {
                return;
            }
            try (InputStream input = context.getContentResolver().openInputStream(uri)) {
                byte[] encoded = input == null ? null : SyncPolicy.readImage(input);
                if (ClipboardImage.mimeType(encoded) != null) {
                    bytes = encoded;
                }
            }
        } catch (IOException | RuntimeException ignored) {
            // A source can revoke access between copying and opening its URI.
        } finally {
            boolean active = stillActive(context, owner, captured);
            if (active && bytes == null) {
                owner.lastEvent = "已跳过无法读取、格式不支持或超出限制的图片";
            }
            owner.bus.finishImage(captured, SystemClock.elapsedRealtimeNanos(), active ? bytes : null);
        }
    }

    private static Bundle result(boolean ok, String reason) {
        Bundle bundle = new Bundle();
        bundle.putBoolean("ok", ok);
        bundle.putString("reason", reason);
        return bundle;
    }

    @Override
    public Cursor query(Uri uri, String[] projection, String selection, String[] selectionArgs, String sortOrder) {
        throw new SecurityException("not supported");
    }

    @Override
    public String getType(Uri uri) {
        return null;
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        throw new SecurityException("not supported");
    }

    @Override
    public int delete(Uri uri, String selection, String[] selectionArgs) {
        throw new SecurityException("not supported");
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] selectionArgs) {
        throw new SecurityException("not supported");
    }
}
