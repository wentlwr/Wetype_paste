package com.wetype.link;

/** Latest local copy for a single service lifetime. Writers also carry the capture time
 * so a delayed system_server call cannot be retargeted after a group change or restart. */
final class SyncBus {
    static final String EXTRA_REMOTE = "com.wetype.link.REMOTE";
    static final String PROVIDER_URI = "content://com.wetype.link.bridge";
    static final String IMAGE_AUTHORITY = "com.wetype.link.images";
    static final String IMAGE_URI = "image_uri";
    static final String CAPTURED_AT = "captured_at_nanos";
    static final long MAX_CAPTURE_AGE_NS = 10_000_000_000L;

    static final class Event {
        final long seq;
        final String text;
        final byte[] image;
        final SyncRuntime.Group group;

        Event(long seq, String text, byte[] image, SyncRuntime.Group group) {
            this.seq = seq;
            this.text = text;
            this.image = image;
            this.group = group;
        }
    }

    private SyncRuntime.Group group;
    private long sinceNanos;
    private long seq;
    private Event latest;
    private boolean readingImage;

    synchronized SyncRuntime.Group group() {
        return group;
    }

    synchronized void setGroup(SyncRuntime.Group next, long nowNanos) {
        if (group == next || (group != null && group.matches(next))) {
            return;
        }
        group = next;
        sinceNanos = nowNanos;
        latest = null;
        readingImage = false;
        seq++;
    }

    private boolean accept(long capturedNanos, long nowNanos) {
        if (group == null || capturedNanos <= sinceNanos || capturedNanos > nowNanos
                || nowNanos - capturedNanos > MAX_CAPTURE_AGE_NS) {
            return false;
        }
        sinceNanos = capturedNanos;
        latest = null;
        seq++;
        return true;
    }

    synchronized boolean offerLocal(String text, long capturedNanos, long nowNanos) {
        if (text == null || text.isEmpty() || !accept(capturedNanos, nowNanos)) {
            return false;
        }
        readingImage = false;
        latest = new Event(seq, text, null, group);
        return true;
    }

    // Reserve the copy immediately, before reading a potentially slow content provider.
    // Older uploads and downloads must lose to this copy even while the URI is opening.
    synchronized boolean beginImage(long capturedNanos, long nowNanos) {
        if (!accept(capturedNanos, nowNanos)) {
            return false;
        }
        readingImage = true;
        return true;
    }

    synchronized boolean awaitingImage(long capturedNanos, long nowNanos) {
        return readingImage && capturedNanos == sinceNanos
                && nowNanos - capturedNanos <= MAX_CAPTURE_AGE_NS;
    }

    synchronized void finishImage(long capturedNanos, long nowNanos, byte[] bytes) {
        if (!awaitingImage(capturedNanos, nowNanos)) {
            return;
        }
        readingImage = false;
        if (bytes != null && bytes.length > 0 && bytes.length <= SyncPolicy.MAX_IMAGE_BYTES) {
            latest = new Event(seq, null, bytes, group);
        }
    }

    synchronized Long pollBaseline(long nowNanos) {
        if (readingImage && !awaitingImage(sinceNanos, nowNanos)) {
            readingImage = false;
        }
        return latest == null && !readingImage ? seq : null;
    }

    synchronized long currentSeq() {
        return seq;
    }

    synchronized Event take() {
        Event event = latest;
        latest = null;
        return event;
    }
}
