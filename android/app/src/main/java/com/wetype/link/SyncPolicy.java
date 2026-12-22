package com.wetype.link;

import java.nio.charset.StandardCharsets;

public final class SyncPolicy {
    public static final int MAX_INLINE_BYTES = 256 * 1024;

    public enum Decision {
        SEND,
        EMPTY,
        TOO_LARGE,
    }

    private static final int[] RETRY_DELAYS_MS = {2000, 4000, 8000, 16000, 30000, 60000};

    private SyncPolicy() {}

    public static Decision classifyOutgoing(String text) {
        if (text == null || text.isEmpty()) {
            return Decision.EMPTY;
        }
        if (text.length() > MAX_INLINE_BYTES) {
            return Decision.TOO_LARGE;
        }
        if (text.getBytes(StandardCharsets.UTF_8).length > MAX_INLINE_BYTES) {
            return Decision.TOO_LARGE;
        }
        return Decision.SEND;
    }

    public static int retryDelayMs(int failureCount) {
        int index = Math.max(0, Math.min(failureCount - 1, RETRY_DELAYS_MS.length - 1));
        return RETRY_DELAYS_MS[index];
    }
}
