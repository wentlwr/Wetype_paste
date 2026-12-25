package com.wetype.link;

import android.content.ClipData;
import android.content.Context;
import android.graphics.BitmapFactory;
import android.graphics.ImageDecoder;
import android.net.Uri;

import androidx.core.content.FileProvider;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.Comparator;
import java.util.function.Consumer;

/** A paste target reads the URI after the SDK has already removed its download on ACK. */
final class ClipboardImage {
    private ClipboardImage() {}

    // Inspect the actual data, not the type or extension supplied by another app.
    static String mimeType(byte[] bytes) {
        if (bytes == null || bytes.length == 0 || bytes.length > SyncPolicy.MAX_IMAGE_BYTES) {
            return null;
        }
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(bytes, 0, bytes.length, bounds);
        if (!SyncPolicy.validImageSize(bounds.outWidth, bounds.outHeight)
                || bounds.outMimeType == null) {
            return null;
        }
        switch (bounds.outMimeType) {
            case "image/png":
            case "image/jpeg":
            case "image/webp":
            case "image/gif":
            case "image/bmp":
                break;
            default:
                return null;
        }
        int longest = Math.max(bounds.outWidth, bounds.outHeight);
        int sample = Math.max(1, (longest + 511) / 512);
        try {
            ImageDecoder.Source source = ImageDecoder.createSource(ByteBuffer.wrap(bytes));
            ImageDecoder.decodeBitmap(source, (decoder, info, input) -> {
                decoder.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
                decoder.setTargetSampleSize(sample);
            }).recycle();
            return bounds.outMimeType;
        } catch (IOException | IllegalArgumentException invalid) {
            return null;
        }
    }

    static SyncCycle.PreparedWrite prepare(Context context, byte[] bytes, Consumer<ClipData> writer) {
        String mime = mimeType(bytes);
        if (mime == null) {
            return null;
        }
        File directory = new File(context.getCacheDir(), "clipboard-images");
        String suffix = mime.equals("image/jpeg") ? ".jpg" : "." + mime.substring("image/".length());
        try {
            if (!directory.isDirectory() && !directory.mkdirs() && !directory.isDirectory()) {
                throw new IOException("无法创建图片缓存目录");
            }
            File file = File.createTempFile("remote-", suffix, directory);
            try {
                try (FileOutputStream output = new FileOutputStream(file)) {
                    output.write(bytes);
                }
                Uri uri = FileProvider.getUriForFile(context, SyncBus.IMAGE_AUTHORITY, file);
                ClipData clip = new ClipData("WeType 图片", new String[] {mime}, new ClipData.Item(uri));
                return new SyncCycle.PreparedWrite() {
                    private boolean committed;

                    @Override public void commit() {
                        writer.accept(clip);
                        committed = true;
                    }

                    @Override public void close() {
                        if (committed) {
                            trim(directory, file);
                        } else {
                            file.delete();
                        }
                    }
                };
            } catch (IOException | RuntimeException failure) {
                file.delete();
                throw failure;
            }
        } catch (IOException failure) {
            throw new IllegalStateException("写入剪贴板图片缓存失败", failure);
        }
    }

    // Give recent paste operations time to open their URI. Always keep the current one.
    private static void trim(File directory, File current) {
        File[] previous = directory.listFiles(file -> !file.equals(current)
                && file.getName().startsWith("remote-"));
        if (previous == null || previous.length <= 1) {
            return;
        }
        Arrays.sort(previous, Comparator.comparingLong(File::lastModified));
        for (int i = 0; i < previous.length - 1; i++) {
            previous[i].delete();
        }
    }
}
