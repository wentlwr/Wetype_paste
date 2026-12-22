package com.wetype.link;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.Process;

public final class BridgeProvider extends ContentProvider {
    private static final String CAPTURE = "capture";
    private static final String EXTRA_TEXT = "text";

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
        Object raw = extras.get(EXTRA_TEXT);
        if (!(raw instanceof String)) {
            return result(false, "missing");
        }
        String text = (String) raw;
        if (text.isEmpty()) {
            return result(false, "empty");
        }
        if (SyncPolicy.classifyOutgoing(text) != SyncPolicy.Decision.SEND) {
            return result(false, "too_large");
        }
        Context context = getContext();
        if (context == null || !Prefs.isEnabled(context)) {
            return result(false, "disabled");
        }
        SyncBus.offerLocal(text);
        return result(true, "ok");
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
