package com.wetype.link;

import android.app.Application;
import android.app.KeyguardManager;
import android.app.Service;
import android.content.ComponentName;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.Intent;
import android.content.SharedPreferences;
import android.net.Uri;
import android.os.Bundle;
import android.os.PowerManager;
import android.os.Process;
import android.os.SystemClock;
import android.os.UserManager;

import org.junit.After;
import org.junit.Before;
import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.Robolectric;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.GraphicsMode;
import org.robolectric.shadows.ShadowBinder;

import java.io.ByteArrayInputStream;
import java.util.concurrent.TimeUnit;

import static org.junit.Assert.*;
import static org.robolectric.Shadows.shadowOf;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
public final class SyncStartupTest {
    private Application app;
    private SharedPreferences legacy;
    private SharedPreferences startup;
    private final BootReceiver receiver = new BootReceiver();

    @Before public void setup() {
        app = RuntimeEnvironment.getApplication();
        legacy = app.getSharedPreferences("settings", Context.MODE_PRIVATE);
        startup = app.createDeviceProtectedStorageContext()
                .getSharedPreferences("sync_startup", Context.MODE_PRIVATE);
        shadowOf(app.getSystemService(UserManager.class)).setUserUnlocked(true);
        shadowOf(app).clearStartedServices();
        SyncRuntime.stop("");
    }

    @After public void cleanUp() {
        SyncRuntime.stop("");
        startup.edit().clear().commit();
        legacy.edit().clear().commit();
    }

    private void expectStart() {
        Intent start = shadowOf(app).getNextStartedService();
        assertNotNull(start);
        assertEquals(new ComponentName(app, SyncService.class), start.getComponent());
        assertNull(shadowOf(app).peekNextStartedService());
    }

    @Test public void freshInstallWaitsForFirstLaunchAndHonorsManualStop() {
        receiver.onReceive(app, new Intent(Intent.ACTION_BOOT_COMPLETED));
        receiver.onReceive(app, new Intent(Intent.ACTION_MY_PACKAGE_REPLACED));
        assertFalse(startup.contains("enabled"));
        assertNull(shadowOf(app).peekNextStartedService());

        Prefs.restoreChoice(app, true);
        BootReceiver.startIfEnabled(app);
        expectStart();
        Prefs.setEnabled(app, false);
        Prefs.restoreChoice(app, true);
        BootReceiver.startIfEnabled(app);
        receiver.onReceive(app, new Intent(Intent.ACTION_MY_PACKAGE_REPLACED));
        receiver.onReceive(app, new Intent(Intent.ACTION_LOCKED_BOOT_COMPLETED));
        receiver.onReceive(app, new Intent(Intent.ACTION_BOOT_COMPLETED));
        assertFalse(Prefs.isEnabled(app));
        assertNull(shadowOf(app).peekNextStartedService());
    }

    @Test public void migrateOnlyTheSwitchAfterFirstUnlockAndOnlyOnce() {
        legacy.edit().putBoolean("enabled", true).putString("device_name", "test-phone").commit();
        shadowOf(app.getSystemService(UserManager.class)).setUserUnlocked(false);
        receiver.onReceive(app, new Intent(Intent.ACTION_LOCKED_BOOT_COMPLETED));
        assertTrue(startup.getAll().isEmpty());
        assertNull(shadowOf(app).peekNextStartedService());

        shadowOf(app.getSystemService(UserManager.class)).setUserUnlocked(true);
        receiver.onReceive(app, new Intent(Intent.ACTION_BOOT_COMPLETED));
        expectStart();
        assertTrue(startup.getBoolean("enabled", false));
        assertEquals(1, startup.getAll().size());
        assertEquals("test-phone", Prefs.getDeviceName(app));
        Prefs.setEnabled(app, false);
        receiver.onReceive(app, new Intent(Intent.ACTION_MY_PACKAGE_REPLACED));
        assertFalse(Prefs.isEnabled(app));
        assertNull(shadowOf(app).peekNextStartedService());
    }

    @Test public void upgradingDoesNotReactivateAStoppedInstallation() {
        legacy.edit().putBoolean("enabled", false).commit();
        receiver.onReceive(app, new Intent(Intent.ACTION_MY_PACKAGE_REPLACED));
        Prefs.restoreChoice(app, true);
        BootReceiver.startIfEnabled(app);
        assertFalse(startup.getBoolean("enabled", true));
        assertNull(shadowOf(app).peekNextStartedService());
    }

    @Test public void directBootStartsForegroundWithoutOpeningCredentialsOrChangingChoice() {
        Prefs.setEnabled(app, true);
        shadowOf(app.getSystemService(UserManager.class)).setUserUnlocked(false);
        receiver.onReceive(app, new Intent(Intent.ACTION_LOCKED_BOOT_COMPLETED));
        expectStart();
        var controller = Robolectric.buildService(SyncService.class).create();
        SyncService service = controller.get();
        try {
            assertEquals(Service.START_STICKY, service.onStartCommand(null, 0, 1));
            assertNotNull(shadowOf(service).getLastForegroundNotification());
            assertTrue(SyncRuntime.get().serviceRunning);
            assertTrue(SyncRuntime.get().waitingForUnlock);
            assertFalse(SyncRuntime.get().opened);
            assertFalse(CaptureGate.enabled(app));
            assertTrue(legacy.getAll().isEmpty());
            receiver.onReceive(app, new Intent(Intent.ACTION_LOCKED_BOOT_COMPLETED));
            assertNull(shadowOf(app).peekNextStartedService());
            shadowOf(app.getSystemService(UserManager.class)).setUserUnlocked(true);
            receiver.onReceive(app, new Intent(Intent.ACTION_BOOT_COMPLETED));
            expectStart();
        } finally {
            controller.destroy();
        }
        assertTrue(Prefs.isEnabled(app));
        assertFalse(SyncRuntime.get().serviceRunning);
    }

    @Test public void failedForegroundPromotionKeepsTheChoiceAndAllowsRetry() {
        Prefs.setEnabled(app, true);
        var controller = Robolectric.buildService(SyncService.class).create();
        SyncService service = controller.get();
        try {
            shadowOf(service).setThrowInStartForeground(new SecurityException("not allowed"));
            assertEquals(Service.START_NOT_STICKY, service.onStartCommand(null, 0, 1));
            assertFalse(SyncRuntime.get().serviceRunning);
            assertFalse(SyncRuntime.get().lastError.isEmpty());
        } finally {
            controller.destroy();
        }
        assertTrue(Prefs.isEnabled(app));
        BootReceiver.startIfEnabled(app);
        expectStart();
    }

    @Test public void deniedStartupCanRecoverOnNextLaunchOrUpdate() {
        Prefs.setEnabled(app, true);
        Context denied = new ContextWrapper(app) {
            @Override public ComponentName startForegroundService(Intent service) {
                throw new IllegalStateException("background start denied");
            }
        };
        receiver.onReceive(denied, new Intent(Intent.ACTION_BOOT_COMPLETED));
        assertTrue(Prefs.isEnabled(app));
        assertFalse(SyncRuntime.get().lastError.isEmpty());
        BootReceiver.startIfEnabled(app);
        expectStart();
        receiver.onReceive(app, new Intent(Intent.ACTION_MY_PACKAGE_REPLACED));
        expectStart();
        SyncRuntime.start();
        receiver.onReceive(app, new Intent(Intent.ACTION_BOOT_COMPLETED));
        assertNull(shadowOf(app).peekNextStartedService());
    }

    @Test public void delayedServiceStartAndStickyRestartCannotUndoStop() {
        Prefs.setEnabled(app, true);
        receiver.onReceive(app, new Intent(Intent.ACTION_BOOT_COMPLETED));
        Intent delayed = shadowOf(app).getNextStartedService();
        assertNotNull(delayed);
        Prefs.setEnabled(app, false);
        var controller = Robolectric.buildService(SyncService.class).create();
        SyncService service = controller.get();
        try {
            assertEquals(Service.START_NOT_STICKY, service.onStartCommand(delayed, 0, 1));
            assertEquals(Service.START_NOT_STICKY, service.onStartCommand(null, 0, 2));
            assertFalse(SyncRuntime.get().serviceRunning);
            assertFalse(Prefs.isEnabled(app));
        } finally {
            controller.destroy();
        }
    }

    private BridgeProvider lockedPhone() {
        Prefs.setEnabled(app, true);
        SyncRuntime.Snapshot state = SyncRuntime.start();
        state.bus.setGroup(new SyncRuntime.Group(7, new SyncRuntime.Peer[0]), 0);
        CaptureGate.publish(app, state);
        assertTrue(CaptureGate.enabled(app));
        BridgeProvider bridge = Robolectric.setupContentProvider(BridgeProvider.class);
        shadowOf(app.getSystemService(PowerManager.class)).turnScreenOn(false);
        KeyguardManager keyguard = app.getSystemService(KeyguardManager.class);
        shadowOf(keyguard).setIsDeviceLocked(true);
        shadowOf(keyguard).setKeyguardLocked(true);
        assertTrue(keyguard.isDeviceLocked());
        assertFalse(app.getSystemService(PowerManager.class).isInteractive());
        ShadowBinder.setCallingUid(Process.SYSTEM_UID);
        return bridge;
    }

    @Test public void screenLockAllowsCaptureOnlyAfterFirstUnlockAndUntilStopped() {
        BridgeProvider bridge = lockedPhone();
        SyncRuntime.Snapshot state = SyncRuntime.get();
        Bundle copy = new Bundle();
        copy.putString("text", "while locked");
        copy.putLong(SyncBus.CAPTURED_AT, SystemClock.elapsedRealtimeNanos());
        shadowOf(app.getSystemService(UserManager.class)).setUserUnlocked(false);
        assertEquals("before_unlock", bridge.call("capture", null, copy).getString("reason"));
        assertNull(state.bus.take());
        shadowOf(app.getSystemService(UserManager.class)).setUserUnlocked(true);
        assertTrue(bridge.call("capture", null, copy).getBoolean("ok"));
        assertEquals("while locked", state.bus.take().text);
        Prefs.setEnabled(app, false);
        assertFalse(CaptureGate.enabled(app));
        assertEquals("disabled", bridge.call("capture", null, copy).getString("reason"));
    }

    @Test @GraphicsMode(GraphicsMode.Mode.NATIVE)
    public void lockedPhoneCanReadAndQueueAClipboardImage() throws Exception {
        BridgeProvider bridge = lockedPhone();
        Uri source = Uri.parse("content://example.images/screenshot.png");
        byte[] png = ClipboardImageTest.sample(android.graphics.Bitmap.CompressFormat.PNG);
        shadowOf(app.getContentResolver()).registerInputStreamSupplier(source,
                () -> new ByteArrayInputStream(png));
        Bundle copy = new Bundle();
        copy.putString(SyncBus.IMAGE_URI, source.toString());
        copy.putLong(SyncBus.CAPTURED_AT, SystemClock.elapsedRealtimeNanos());
        assertTrue(bridge.call("capture", null, copy).getBoolean("ok"));
        // The provider reads on its own thread, outside the system_server call.
        SyncBus bus = SyncRuntime.get().bus;
        long until = System.nanoTime() + TimeUnit.SECONDS.toNanos(5);
        SyncBus.Event event;
        while ((event = bus.take()) == null && System.nanoTime() < until) {
            Thread.sleep(10);
        }
        assertNotNull(event);
        assertArrayEquals(png, event.image);
    }
}
