package com.wetype.link;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.LongPredicate;
import java.util.function.LongSupplier;

/** Run with android/scripts/test-sync.sh. No connections to a device or real clipboard. */
public final class SyncCycleTest {
    private static final SyncCycle.Reply OK = reply("none", null, "");
    private static final SyncCycle.Reply OFFLINE = reply("transport", "offline", "");
    private static final SyncCycle.Reply IMAGE = reply("image", null, "");
    private static final SyncCycle.Reply REMOTE = reply("text", null, "old-remote");

    private static SyncCycle.Reply reply(String kind, String error, String text) {
        return new SyncCycle.Reply(kind, error, text, "laptop");
    }

    private static SyncRuntime.Group group(long id) {
        return new SyncRuntime.Group(id, new SyncRuntime.Peer[] {
                new SyncRuntime.Peer(7, "same name"), new SyncRuntime.Peer(8, "same name")
        });
    }

    private static final class Fixture implements SyncCycle.Port {
        final SyncRuntime.Snapshot state = new SyncRuntime.Snapshot();
        final SyncCycle cycle = new SyncCycle(this, state);
        final List<String> sent = new ArrayList<>();
        final List<String> published = new ArrayList<>();
        final List<String> written = new ArrayList<>();
        long groupVersion;
        long millis;
        long nanos = 1;
        boolean enabled = true;
        boolean storageUnavailable;
        boolean failWrite;
        boolean badImage;
        boolean readError;
        int imageReads;
        int imageDiscards;
        int polls;
        int acks;
        int reconnects;
        SyncCycle.Reply sendResult = OK;
        SyncCycle.Reply pollResult = OK;
        SyncCycle.Reply ackResult = OK;
        SyncCycle.Reply reconnectResult = OK;
        Runnable onSend = () -> {};
        Runnable onPoll = () -> {};
        Runnable beforeWrite = () -> {};

        Fixture() {
            state.bus.setGroup(group(42), nanos);
            state.verified = true;
        }

        void copy(String text) {
            assert state.bus.offerLocal(text, ++nanos, nanos);
        }

        void copyImage(byte value) {
            assert state.bus.beginImage(++nanos, nanos);
            state.bus.finishImage(nanos, nanos, new byte[]{value});
        }

        void advance(long elapsed) {
            millis += elapsed;
            if (cycle.connected()) {
                cycle.tick();
            }
        }

        @Override public long now() { return millis; }
        @Override public boolean active() { return enabled && !storageUnavailable; }
        @Override public void invalidateGroup() {
            state.bus.setGroup(null, ++nanos);
            cycle.groupChanged();
        }
        @Override public SyncCycle.Reply send(SyncBus.Event event, LongPredicate current) {
            assert active();
            String label = event.group.id + "/" + (event.image == null
                    ? event.text : "image-" + event.image[0]);
            sent.add(label);
            if (event.image != null && !current.test(groupVersion)) {
                return reply("canceled", "stale", "");
            }
            onSend.run();
            if (sendResult.error == null) {
                if (!current.test(event.image == null ? 0 : groupVersion)) {
                    return reply("canceled", "stale", "");
                }
                published.add(label);
            }
            return sendResult;
        }
        @Override public SyncCycle.Reply poll() {
            assert active();
            polls++;
            onPoll.run();
            return pollResult;
        }
        @Override public SyncCycle.PreparedWrite prepareImageWrite() {
            imageReads++;
            if (readError) {
                throw new IllegalStateException("temporary read failure");
            }
            if (badImage) {
                return null;
            }
            SyncCycle.PreparedWrite staged = prepareWrite("remote-image");
            return new SyncCycle.PreparedWrite() {
                boolean committed;
                @Override public void commit() {
                    staged.commit();
                    committed = true;
                }
                @Override public void close() {
                    if (!committed) {
                        imageDiscards++;
                    }
                }
            };
        }
        @Override public SyncCycle.PreparedWrite prepareWrite(String text) {
            beforeWrite.run();
            return () -> {
                assert active();
                if (failWrite) {
                    throw new SecurityException("simulated clipboard failure");
                }
                written.add(text);
            };
        }
        @Override public SyncCycle.Reply acknowledge() {
            assert active();
            acks++;
            if (ackResult.error == null) {
                pollResult = OK;
            }
            return ackResult;
        }
        @Override public SyncCycle.Reply reconnect() {
            assert active();
            reconnects++;
            return reconnectResult;
        }
    }

    private static void localWinsDuringPollAndWritePreparation() {
        for (boolean delayedPoll : new boolean[] {true, false}) {
            Fixture f = new Fixture();
            f.pollResult = REMOTE;
            if (delayedPoll) {
                f.onPoll = () -> f.copy("new-local");
            } else {
                f.beforeWrite = () -> f.copy("new-local");
            }
            f.advance(0);
            assert f.written.isEmpty() && f.acks == 1;
            f.advance(400);
            assert f.sent.equals(List.of("42/new-local"));
        }
    }

    private static void writeAndAckRetries() {
        for (boolean interveningCopy : new boolean[] {true, false}) {
            Fixture f = new Fixture();
            f.pollResult = REMOTE;
            f.failWrite = true;
            f.advance(0);
            assert f.written.isEmpty() && f.acks == 0;
            f.failWrite = false;
            if (interveningCopy) {
                f.copy("new-local");
            }
            f.advance(4999);
            assert f.acks == 0 && f.polls == 1;
            f.ackResult = OFFLINE;
            f.advance(1);
            assert f.acks == 1;
            f.copy("even-later");
            f.ackResult = OK;
            f.advance(5000);
            assert f.acks == 2 && f.polls == 2;
            assert f.written.equals(interveningCopy ? List.of() : List.of("old-remote"));
        }
    }

    private static void stopOrStorageLossDuringRemoteOperation() {
        for (boolean storageUnavailable : new boolean[] {true, false}) {
            Fixture f = new Fixture();
            f.pollResult = REMOTE;
            f.onPoll = () -> {
                f.storageUnavailable = storageUnavailable;
                f.enabled = storageUnavailable;
            };
            f.advance(0);
            f.advance(6000);
            assert f.written.isEmpty() && f.acks == 0 && f.polls == 1;
            if (storageUnavailable) {
                f.storageUnavailable = false;
                f.onPoll = () -> {};
                f.copy("after-recovery");
                f.advance(0);
                assert f.written.isEmpty() && f.acks == 1;
            }
        }
        Fixture f = new Fixture();
        f.pollResult = REMOTE;
        f.beforeWrite = () -> f.enabled = false;
        f.advance(0);
        assert f.written.isEmpty() && f.acks == 0;
    }

    private static void storageOutagePreservesQueuedCopyAndFailedSend() {
        for (boolean failed : new boolean[] {false, true}) {
            Fixture f = new Fixture();
            f.copy("before-storage-loss");
            if (failed) {
                f.sendResult = OFFLINE;
                f.advance(0);
                f.sent.clear();
            }
            int polls = f.polls;
            f.storageUnavailable = true;
            f.advance(60000);
            assert f.sent.isEmpty() && f.polls == polls;
            f.sendResult = OK;
            f.storageUnavailable = false;
            f.state.bus.setGroup(group(42), ++f.nanos);
            f.advance(0);
            assert f.sent.equals(List.of("42/before-storage-loss"));
        }
    }

    private static void retriesNeverFollowNewGroup() {
        for (boolean sameId : new boolean[] {false, true}) {
            Fixture f = new Fixture();
            f.copy("old");
            f.sendResult = OFFLINE;
            f.advance(0);
            long delayed = ++f.nanos;
            f.invalidateGroup();
            f.state.bus.setGroup(group(sameId ? 42 : 99), ++f.nanos);
            assert !f.state.bus.offerLocal("stale", delayed, f.nanos);
            f.sendResult = OK;
            f.advance(60000);
            assert f.sent.equals(List.of("42/old"));
        }
        Fixture f = new Fixture();
        f.copy("old");
        f.sendResult = reply("not_paired", "changed", "");
        f.advance(0);
        assert f.state.bus.group() == null;
        f.state.bus.setGroup(group(99), ++f.nanos);
        f.advance(60000);
        assert f.sent.equals(List.of("42/old"));
    }

    private static void sendBackoffDoesNotBlockPollOrReconnect() {
        Fixture f = new Fixture();
        f.copy("local");
        f.sendResult = OFFLINE;
        f.advance(0);
        f.advance(1200);
        assert f.polls == 2 && f.sent.size() == 1;
        f.advance(800);
        f.advance(4000);
        assert f.state.reconnecting && f.sent.size() == 3;
        f.reconnectResult = OFFLINE;
        f.advance(0);
        f.advance(1999);
        assert f.reconnects == 1 && f.sent.size() == 3;
        f.reconnectResult = OK;
        f.pollResult = REMOTE;
        f.advance(1);
        assert f.reconnects == 2 && f.sent.size() == 3 && !f.state.reconnecting;
        assert f.written.equals(List.of("old-remote")) && f.acks == 1;
        f.advance(60000);
        assert f.sent.size() == 3 : "committed remote superseded old retry";
    }

    private static void reconnectAllowsPollAndAckBeforeRetry() {
        SyncCycle.Reply disconnected = reply("disconnected", "no session", "");
        for (int recoveryTime : new int[] {400, 30000}) {
            Fixture f = new Fixture();
            f.sendResult = disconnected;
            f.copy("stalled");
            f.advance(0);
            assert f.state.reconnecting && f.polls == 0;
            f.pollResult = REMOTE;
            f.advance(recoveryTime);
            assert f.polls == 1 && f.acks == 1 && f.written.size() == 1;
            assert f.sent.size() == 1 : "a retry starved the next poll";
        }
        Fixture f = new Fixture();
        f.pollResult = REMOTE;
        f.ackResult = OFFLINE;
        f.advance(0);
        f.copy("waiting");
        f.sendResult = disconnected;
        f.advance(400);
        assert f.state.reconnecting && f.acks == 1;
        f.ackResult = OK;
        f.advance(400);
        assert f.acks == 2 && f.written.size() == 1;
        f.advance(1599);
        assert f.sent.size() == 1 : "reconnection reset the backoff";
        f.sendResult = OK;
        f.advance(1);
        assert f.sent.size() == 2;
    }

    private static void queuedUnpairPrecedesSyncAfterRecovery() {
        for (boolean storageUnavailable : new boolean[] {false, true}) {
            Fixture f = new Fixture();
            SyncCycle.Command unpair = new SyncCycle.Command("unpair", f.state.bus.group().peers[0].token);
            f.pollResult = REMOTE;
            f.onPoll = () -> {
                f.copy("old");
                f.cycle.commands.add(unpair);
            };
            f.advance(0);
            assert f.acks == 0 && f.written.isEmpty();
            if (storageUnavailable) {
                f.storageUnavailable = true;
            } else {
                f.cycle.requestReconnect();
                f.reconnectResult = OFFLINE;
            }
            f.advance(400);
            assert f.cycle.pollCommand() == null;
            f.storageUnavailable = false;
            f.reconnectResult = OK;
            f.state.verified = false;
            f.advance(2000);
            assert f.cycle.pollCommand() == null;
            f.state.verified = true;
            f.advance(400);
            assert f.sent.isEmpty() && f.polls == 1;
            assert f.cycle.pollCommand() == unpair && f.cycle.pollCommand() == null;
            f.invalidateGroup();
            f.advance(400);
            assert f.sent.isEmpty();
        }
    }

    private static void unknownOutcomeAndReplacedCopyAreNotRetried() {
        for (String kind : List.of("invalid", "outcome_unknown", "internal_panic")) {
            Fixture f = new Fixture();
            f.copy("once");
            f.sendResult = reply(kind, "unknown", "");
            f.advance(0);
            f.advance(60000);
            assert f.sent.equals(List.of("42/once"));
        }
        Fixture f = new Fixture();
        f.copy("old");
        f.onSend = () -> f.copy("replacement");
        f.sendResult = OFFLINE;
        f.advance(0);
        assert f.polls == 0 : "do not race an unobserved copy";
        f.onSend = () -> {};
        f.sendResult = OK;
        f.advance(400);
        f.advance(60000);
        assert f.sent.equals(List.of("42/old", "42/replacement"));
    }

    private static void startupRetriesOnlyTransientErrors() {
        Fixture f = new Fixture();
        AtomicInteger attempts = new AtomicInteger();
        LongSupplier open = () -> {
            if (attempts.incrementAndGet() <= 2) {
                throw new NativeCore.RetryableOpenException("offline");
            }
            return 23;
        };
        assert f.cycle.openWhenDue(open) == 0;
        f.millis = 1999;
        assert f.cycle.openWhenDue(open) == 0 && attempts.get() == 1 && !f.state.opened;
        f.millis = 2000;
        assert f.cycle.openWhenDue(open) == 0 && attempts.get() == 2;
        f.millis = 6000;
        f.enabled = false;
        assert f.cycle.openWhenDue(open) == 0 && attempts.get() == 2;
        f.enabled = true;
        assert f.cycle.openWhenDue(open) == 23 && f.state.opened && f.state.lastError.isEmpty();
        for (long handle : new long[] {0, -1}) {
            try {
                new Fixture().cycle.openWhenDue(() -> handle);
                throw new AssertionError("accepted invalid handle");
            } catch (IllegalStateException expected) {
                // Permanent failures are surfaced, not placed on the retry timer.
            }
        }
        assert SyncPolicy.retryDelayMs(999) == 60000;
    }

    private static void requestAndPeerTokensExpire() {
        SyncRuntime.Snapshot state = new SyncRuntime.Snapshot();
        state.showConfirmation("one", "same name");
        String shown = state.confirmation.token;
        state.showConfirmation("one", "same name");
        assert state.confirmation.token.equals(shown);
        state.showConfirmation("two", "same name");
        assert !state.confirmation.token.equals(shown);
        state.showConfirmation(null, "");
        assert state.confirmation == null;
        state.showConfirmation("one", "same name");
        assert !state.confirmation.token.equals(shown);
        state.clearPairing();
        assert state.confirmation == null;
        SyncRuntime.Group group = group(42);
        String target = group.peers[1].token;
        assert group.selected(target).uin == 8;
        assert group(42).selected(target) == null && group.selected(null) == null;
    }

    private static void captureIsBoundedAndDisabledBeforeInspection() throws Exception {
        CaptureQueue queue = new CaptureQueue();
        CountDownLatch started = new CountDownLatch(1);
        CountDownLatch release = new CountDownLatch(1);
        AtomicInteger delivered = new AtomicInteger();
        try {
            queue.offer(0, true, () -> () -> {
                started.countDown();
                try {
                    release.await();
                } catch (InterruptedException interrupted) {
                    Thread.currentThread().interrupt();
                }
            });
            assert started.await(5, TimeUnit.SECONDS);
            for (int i = 1; i <= 10000; i++) {
                int index = i;
                queue.offer(index, true, () -> () -> delivered.set(index));
                assert queue.getQueue().size() == 1;
            }
            queue.offer(10001, false, () -> { throw new AssertionError("read disabled clip"); });
            assert queue.getQueue().isEmpty();
            queue.offer(10000, true, () -> { throw new AssertionError("read stale clip"); });
            // A newer callback finishes while its predecessor is still inspecting.
            queue.offer(10002, true, () -> {
                queue.offer(10003, true, () -> () -> delivered.set(10003));
                return () -> delivered.set(10002);
            });
            queue.offer(10002, false, () -> { throw new AssertionError(); });
            release.countDown();
            queue.shutdown();
            assert queue.awaitTermination(5, TimeUnit.SECONDS);
            assert delivered.get() == 10003 && queue.getCompletedTaskCount() == 2;
        } finally {
            release.countDown();
            queue.shutdownNow();
        }
        Fixture f = new Fixture();
        assert !f.state.bus.offerLocal("expired", 2, 3 + SyncBus.MAX_CAPTURE_AGE_NS);
        f.copy("first");
        f.copy("last");
        assert !f.state.bus.offerLocal("out-of-order", 2, 4);
        f.advance(0);
        assert f.sent.equals(List.of("42/last"));
    }

    private static void textAndImagesShareTheLatestCopy() {
        Fixture f = new Fixture();
        f.copy("before");
        f.copyImage((byte) 1);
        f.sendResult = OFFLINE;
        f.advance(0);
        f.sendResult = OK;
        f.advance(2000);
        f.copyImage((byte) 2);
        f.copy("after");
        f.advance(400);
        f.advance(60000);
        assert f.sent.equals(List.of("42/image-1", "42/image-1", "42/after"));
        f.copyImage((byte) 3);
        f.sendResult = OFFLINE;
        f.advance(0);
        f.invalidateGroup();
        f.state.bus.setGroup(group(99), ++f.nanos);
        f.advance(60000);
        assert f.sent.size() == 4;
    }

    private static void localCopyWinsOverImagePreparation() {
        for (boolean duringPoll : new boolean[] {true, false}) {
            Fixture f = new Fixture();
            f.pollResult = IMAGE;
            if (duringPoll) {
                f.onPoll = () -> f.copy("local");
            } else {
                f.beforeWrite = () -> f.copyImage((byte) 5);
            }
            f.advance(0);
            assert f.acks == 1 && f.written.isEmpty();
            assert f.imageReads == (duringPoll ? 0 : 1) && f.imageDiscards == f.imageReads;
            f.advance(400);
            assert f.sent.equals(List.of(duringPoll ? "42/local" : "42/image-5"));
        }
        Fixture interrupted = new Fixture();
        interrupted.pollResult = IMAGE;
        interrupted.beforeWrite = () -> interrupted.storageUnavailable = true;
        interrupted.advance(0);
        assert interrupted.acks == 0 && interrupted.written.isEmpty() && interrupted.imageDiscards == 1;
    }

    private static void imageFailuresAndAckRetries() {
        Fixture f = new Fixture();
        f.pollResult = IMAGE;
        f.readError = true;
        f.advance(0);
        assert f.acks == 0 && f.written.isEmpty();
        f.readError = false;
        f.failWrite = true;
        f.advance(5000);
        assert f.acks == 0 && f.imageDiscards == 1;
        f.failWrite = false;
        f.ackResult = OFFLINE;
        f.advance(5000);
        assert f.acks == 1 && f.written.equals(List.of("remote-image"));
        f.ackResult = OK;
        f.advance(5000);
        assert f.acks == 2 && f.imageReads == 3 && f.sent.isEmpty();
        f.badImage = true;
        f.pollResult = IMAGE;
        f.advance(1200);
        assert f.acks == 3 && f.written.size() == 1;
        f.pollResult = REMOTE;
        f.advance(1200);
        assert f.acks == 4 && f.written.equals(List.of("remote-image", "old-remote"));
    }

    private static void pendingImagePreventsStalePollAndRetry() {
        Fixture f = new Fixture();
        f.copy("old");
        f.sendResult = OFFLINE;
        f.advance(0);
        assert f.state.bus.beginImage(++f.nanos, f.nanos);
        f.advance(2500);
        assert f.polls == 1 && f.sent.size() == 1;
        f.state.bus.finishImage(f.nanos, f.nanos, new byte[]{9});
        f.sendResult = OK;
        f.advance(400);
        assert f.sent.equals(List.of("42/old", "42/image-9")) && f.polls == 2;
    }

    private static void recheckBeforePublication() {
        for (boolean image : new boolean[] {false, true}) {
            Fixture fixture = new Fixture();
            if (image) {
                fixture.copyImage((byte) 5);
            } else {
                fixture.copy("old");
            }
            fixture.onSend = () -> fixture.copy("new");
            fixture.advance(0);
            assert fixture.published.isEmpty() && fixture.polls == 0;
            fixture.onSend = () -> {};
            fixture.advance(400);
            assert fixture.published.equals(List.of("42/new"));
        }
        for (boolean retry : new boolean[] {false, true}) {
            Fixture fixture = new Fixture();
            fixture.copyImage((byte) 1);
            if (retry) {
                fixture.sendResult = OFFLINE;
                fixture.advance(0);
                fixture.sendResult = OK;
                fixture.groupVersion++;
            } else {
                fixture.onSend = () -> fixture.groupVersion++;
            }
            fixture.advance(2000);
            fixture.pollResult = REMOTE;
            fixture.advance(1200);
            fixture.advance(60000);
            assert fixture.published.isEmpty();
            assert fixture.written.equals(List.of("old-remote"));
        }
    }

    private static void storageLossDuringUploadDelaysPublication() {
        Fixture fixture = new Fixture();
        fixture.copyImage((byte) 7);
        fixture.onSend = () -> fixture.storageUnavailable = true;
        fixture.advance(0);
        assert fixture.published.isEmpty() && fixture.polls == 0;
        fixture.storageUnavailable = false;
        fixture.onSend = () -> {};
        fixture.advance(400);
        assert fixture.published.equals(List.of("42/image-7"));
    }

    public static void main(String[] args) throws Exception {
        if (!SyncCycleTest.class.desiredAssertionStatus()) {
            throw new AssertionError("run with -ea");
        }
        startupRetriesOnlyTransientErrors();
        unknownOutcomeAndReplacedCopyAreNotRetried();
        localWinsDuringPollAndWritePreparation();
        writeAndAckRetries();
        stopOrStorageLossDuringRemoteOperation();
        storageOutagePreservesQueuedCopyAndFailedSend();
        retriesNeverFollowNewGroup();
        sendBackoffDoesNotBlockPollOrReconnect();
        reconnectAllowsPollAndAckBeforeRetry();
        queuedUnpairPrecedesSyncAfterRecovery();
        requestAndPeerTokensExpire();
        captureIsBoundedAndDisabledBeforeInspection();
        textAndImagesShareTheLatestCopy();
        localCopyWinsOverImagePreparation();
        imageFailuresAndAckRetries();
        pendingImagePreventsStalePollAndRetry();
        recheckBeforePublication();
        storageLossDuringUploadDelaysPublication();
        System.out.println("18 Android sync regression scenarios passed");
    }
}
