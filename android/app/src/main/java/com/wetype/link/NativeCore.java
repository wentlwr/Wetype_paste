package com.wetype.link;

import java.util.function.LongPredicate;

final class NativeCore {
    static {
        System.loadLibrary("wetype_core");
    }

    private NativeCore() {}

    static final class RetryableOpenException extends RuntimeException {
        public RetryableOpenException(String message) {
            super(message);
        }
    }

    static native long nativeOpen(String stateDir, String deviceName);

    static native void nativeClose(long handle);

    static native String nativeStatus(long handle);

    static native String nativeRequestCode(long handle);

    static native String nativeJoinCode(long handle, String code);

    static native String nativePollPairing(long handle);

    static native String nativeConfirmRequest(long handle, String requestId);

    static native String nativeCancelPairing(long handle);

    static native String nativeUnpairPeer(long handle, long groupId, long uin);

    static native String nativeSendToGroup(long handle, String text, long groupId, LongPredicate current);

    static native String nativeSendImageToGroup(long handle, byte[] image, long groupId, LongPredicate current);

    static native String nativePollRemote(long handle);

    // Read before ACK. Invalid or stale images return null, transient failures throw.
    static native byte[] nativeReadImage(long handle);

    static native String nativeAck(long handle);

    static native String nativeReconnect(long handle);
}
