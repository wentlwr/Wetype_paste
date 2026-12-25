package com.wetype.link;

import java.io.ByteArrayInputStream;
import java.util.Arrays;

public final class ClipboardCaptureTest {
    private static final String URI = "content://example.images/1.png";
    private static final int UID = 10123;

    private static final class Clipboard {
        Object primaryClip = new Object();
        int primaryClipUid = UID;
    }

    private static final class ClipboardImpl {
        final Object this$0;

        ClipboardImpl(Object service) {
            this$0 = service;
        }
    }

    private abstract static class Service {
        final Clipboard clipboard = new Clipboard();
        final ClipboardImpl impl = new ClipboardImpl(this);
        int grants;

        void record(Object lock, String uri, int uid, String target, int user) {
            assert Thread.holdsLock(lock);
            assert URI.equals(uri) && uid == UID;
            assert "com.wetype.link".equals(target) && user == 0;
            grants++;
        }
    }

    private static final class Legacy extends Service {
        private Clipboard getClipboard(int user) {
            assert user == 0 && Thread.holdsLock(impl);
            return clipboard;
        }

        private void grantUriLocked(String uri, int uid, String target, int user) {
            record(impl, uri, uid, target, user);
        }
    }

    private static final class SingleDevice extends Service {
        private final Object mLock = new Object();

        private Clipboard getClipboardLocked(int user) {
            assert user == 0 && Thread.holdsLock(mLock);
            return clipboard;
        }

        private void grantUriPermission(String uri, int uid, String target, int user) {
            record(mLock, uri, uid, target, user);
        }
    }

    private static final class MultiDevice extends Service {
        private final Object mLock = new Object();

        private Clipboard getClipboardLocked(int user, int device) {
            assert user == 0 && device == 0 && Thread.holdsLock(mLock);
            return clipboard;
        }

        private void grantUriPermission(String uri, int uid, String target, int user) {
            record(mLock, uri, uid, target, user);
        }
    }

    private static void onlyAcceptedClipGetsReadAccess() throws Exception {
        for (Service service : new Service[]{new Legacy(), new SingleDevice(), new MultiDevice()}) {
            Object clip = service.clipboard.primaryClip;
            assert ClipboardGrant.grant(service.impl, clip, UID, String.class, URI);
            assert !ClipboardGrant.grant(service.impl, clip, UID + 1, String.class, URI);
            service.clipboard.primaryClip = new Object();
            assert !ClipboardGrant.grant(service.impl, clip, UID, String.class, URI);
            assert service.grants == 1;
        }
    }

    private static void uriAndSizeLimits() throws Exception {
        assert SyncPolicy.allowedImageUri("content", "example.images");
        assert SyncPolicy.allowedImageUri("content", "0@example.images");
        assert !SyncPolicy.allowedImageUri("file", "example.images");
        assert !SyncPolicy.allowedImageUri("content", "10@example.images");
        assert !SyncPolicy.allowedImageUri("content", "0@10@example.images");
        assert !SyncPolicy.allowedImageUri("content", SyncBus.IMAGE_AUTHORITY);
        assert !SyncPolicy.allowedImageUri("content", "0@" + SyncBus.IMAGE_AUTHORITY);
        assert !SyncPolicy.allowedImageUri("content", null);
        assert SyncPolicy.validImageSize(16384, 2048);
        assert !SyncPolicy.validImageSize(16384, 2049);
        assert !SyncPolicy.validImageSize(16385, 1);
        assert !SyncPolicy.validImageSize(0, 1);
        int limit = SyncPolicy.MAX_IMAGE_BYTES;
        byte[] input = new byte[limit + 1];
        input[limit - 1] = 31;
        assert SyncPolicy.readImage(new ByteArrayInputStream(input, 0, 0)) == null;
        byte[] exact = SyncPolicy.readImage(new ByteArrayInputStream(input, 0, limit));
        assert exact.length == limit && exact[limit - 1] == 31;
        assert SyncPolicy.readImage(new ByteArrayInputStream(input)) == null;
    }

    private static void delayedReadCannotRestoreAnOlderImage() {
        SyncBus bus = new SyncBus();
        SyncRuntime.Group group = new SyncRuntime.Group(7, new SyncRuntime.Peer[0]);
        bus.setGroup(group, 1);
        byte[] photo = {1, 2, 3};
        assert bus.beginImage(2, 2);
        assert bus.pollBaseline(3) == null;
        assert bus.offerLocal("new text", 4, 4);
        bus.finishImage(2, 5, photo);
        assert "new text".equals(bus.take().text);
        assert bus.beginImage(6, 6);
        assert bus.beginImage(7, 7);
        bus.finishImage(6, 8, new byte[]{9});
        assert bus.take() == null && bus.awaitingImage(7, 8);
        bus.finishImage(7, 9, photo);
        assert Arrays.equals(bus.take().image, photo);
        assert bus.beginImage(10, 10);
        bus.setGroup(null, 11);
        bus.setGroup(group, 12);
        bus.finishImage(10, 13, photo);
        assert bus.take() == null;
        assert bus.beginImage(14, 14);
        long expired = 15 + SyncBus.MAX_CAPTURE_AGE_NS;
        assert bus.pollBaseline(expired) != null;
        bus.finishImage(14, expired, photo);
        assert bus.take() == null;
    }

    public static void main(String[] args) throws Exception {
        if (!ClipboardCaptureTest.class.desiredAssertionStatus()) {
            throw new AssertionError("run with -ea");
        }
        onlyAcceptedClipGetsReadAccess();
        uriAndSizeLimits();
        delayedReadCannotRestoreAnOlderImage();
        System.out.println("3 Android image capture scenarios passed");
    }
}
