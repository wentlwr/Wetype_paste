package com.wetype.link;

final class NativeCore {
    static {
        System.loadLibrary("wetype_core");
    }

    private NativeCore() {}

    static native long nativeOpen(String stateDir, String deviceName);

    static native void nativeClose(long handle);

    static native String nativeStatus(long handle);

    static native String nativeRequestCode(long handle);

    static native String nativeJoinCode(long handle, String code);

    static native String nativePollPairing(long handle);

    static native String nativeConfirmPairing(long handle);

    static native String nativeCancelPairing(long handle);

    static native String nativeUnpair(long handle);

    static native String nativeSendText(long handle, String text);

    static native String nativePollRemote(long handle);

    static native String nativeAck(long handle);

    static native String nativeReconnect(long handle);
}
