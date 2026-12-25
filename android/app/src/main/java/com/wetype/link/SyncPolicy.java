package com.wetype.link;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;

public final class SyncPolicy {
    public static final int MAX_INLINE_BYTES = 256 * 1024;

    static final int MAX_IMAGE_BYTES = 16 * 1024 * 1024;

    static boolean allowedImageUri(String scheme, String authority) {
        if (!"content".equals(scheme) || authority == null) {
            return false;
        }
        // Reject other users' providers and our own received image cache, even
        // when a paste target has stripped the remote marker from ClipDescription.
        String provider = authority.startsWith("0@") ? authority.substring(2) : authority;
        return !provider.isEmpty() && !provider.contains("@")
                && !SyncBus.IMAGE_AUTHORITY.equals(provider);
    }

    static boolean validImageSize(int width, int height) {
        return width > 0 && height > 0 && width <= 16384 && height <= 16384
                && (long) width * height <= 32L * 1024 * 1024;
    }

    // Content providers may omit the size or return a pipe. Bound the actual stream.
    static byte[] readImage(InputStream input) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        byte[] buffer = new byte[32 * 1024];
        int count;
        while ((count = input.read(buffer)) != -1) {
            if (count <= 0 || count > MAX_IMAGE_BYTES - bytes.size()) {
                return null;
            }
            bytes.write(buffer, 0, count);
        }
        return bytes.size() == 0 ? null : bytes.toByteArray();
    }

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
