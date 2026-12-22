package com.wetype.link;

final class SyncBus {
    static final String EXTRA_REMOTE = "com.wetype.link.REMOTE";
    static final String PROVIDER_AUTHORITY = "com.wetype.link.bridge";
    static final String PROVIDER_URI = "content://com.wetype.link.bridge";

    static final class Event {
        final long seq;
        final String text;

        Event(long seq, String text) {
            this.seq = seq;
            this.text = text;
        }
    }

    private static String latest = "";
    private static long seq;

    private SyncBus() {}

    static synchronized void offerLocal(String text) {
        if (text == null || text.isEmpty()) {
            return;
        }
        latest = text;
        seq++;
    }

    static synchronized long currentSeq() {
        return seq;
    }

    static synchronized long resetBaseline() {
        latest = "";
        return seq;
    }

    static synchronized Event takeSince(long seenSeq) {
        if (seq == seenSeq) {
            return null;
        }
        Event event = new Event(seq, latest);
        latest = "";
        return event;
    }
}
