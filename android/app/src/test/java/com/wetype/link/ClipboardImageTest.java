package com.wetype.link;

import android.app.Application;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.graphics.Bitmap;
import android.net.Uri;

import org.junit.Test;
import org.junit.runner.RunWith;
import org.robolectric.RobolectricTestRunner;
import org.robolectric.RuntimeEnvironment;
import org.robolectric.annotation.Config;
import org.robolectric.annotation.GraphicsMode;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.InputStream;
import java.util.Arrays;

import static org.junit.Assert.*;

@RunWith(RobolectricTestRunner.class)
@Config(sdk = 35)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
public final class ClipboardImageTest {
    static byte[] sample(Bitmap.CompressFormat format) {
        Bitmap bitmap = Bitmap.createBitmap(1024, 512, Bitmap.Config.ARGB_8888);
        try {
            bitmap.eraseColor(0x80406090);
            ByteArrayOutputStream output = new ByteArrayOutputStream();
            assertTrue(bitmap.compress(format, 90, output));
            return output.toByteArray();
        } finally {
            bitmap.recycle();
        }
    }

    @Test public void rejectIncompletePixelDataEvenWithValidHeader() {
        byte[] png = sample(Bitmap.CompressFormat.PNG);
        assertEquals("image/png", ClipboardImage.mimeType(png));
        assertNull(ClipboardImage.mimeType(Arrays.copyOf(png, png.length / 2)));
        assertNull(ClipboardImage.mimeType(new byte[]{1, 2, 3}));
    }

    @Test public void pasteTargetCanReadOriginalBytesAfterCommitAndCacheTrimming() throws Exception {
        Application app = RuntimeEnvironment.getApplication();
        ClipboardManager clipboard = app.getSystemService(ClipboardManager.class);
        clipboard.setPrimaryClip(ClipData.newPlainText("test", "previous"));
        byte[] png = sample(Bitmap.CompressFormat.PNG);
        byte[] jpeg = sample(Bitmap.CompressFormat.JPEG);
        File cache = new File(app.getCacheDir(), "clipboard-images");
        try (SyncCycle.PreparedWrite staged = ClipboardImage.prepare(app, png, clipboard::setPrimaryClip)) {
            assertNotNull(staged);
        }
        assertEquals("previous", clipboard.getPrimaryClip().getItemAt(0).getText());
        assertEquals(0, cache.listFiles().length);
        for (byte[] image : new byte[][]{png, jpeg, png, jpeg}) {
            try (SyncCycle.PreparedWrite write = ClipboardImage.prepare(app, image, clipboard::setPrimaryClip)) {
                assertNotNull(write);
                write.commit();
            }
            String mime = image == png ? "image/png" : "image/jpeg";
            ClipData clip = clipboard.getPrimaryClip();
            assertTrue(clip.getDescription().hasMimeType(mime));
            Uri uri = clip.getItemAt(0).getUri();
            assertEquals(SyncBus.IMAGE_AUTHORITY, uri.getAuthority());
            assertEquals(mime, app.getContentResolver().getType(uri));
            try (InputStream input = app.getContentResolver().openInputStream(uri)) {
                assertArrayEquals(image, SyncPolicy.readImage(input));
            }
        }
        assertEquals(2, cache.listFiles().length);
    }
}
