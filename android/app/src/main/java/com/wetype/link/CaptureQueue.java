package com.wetype.link;

import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.function.Supplier;

/** One in-flight provider call and, at most, the most recent copy behind it. */
final class CaptureQueue extends ThreadPoolExecutor {
    private long latestCaptureNanos = -1;

    CaptureQueue() {
        super(1, 1, 30, TimeUnit.SECONDS, new ArrayBlockingQueue<>(1), runnable -> {
            Thread thread = new Thread(runnable, "WeTypeLinkCapture");
            thread.setDaemon(true);
            return thread;
        }, new DiscardOldestPolicy());
        allowCoreThreadTimeOut(true);
    }

    void offer(long capturedNanos, boolean enabled, Supplier<Runnable> inspect) {
        synchronized (this) {
            if (capturedNanos <= latestCaptureNanos) {
                return;
            }
            if (!enabled) {
                latestCaptureNanos = capturedNanos;
                getQueue().clear();
                return;
            }
        }
        // Concurrent Binder callbacks may finish inspection in a different order.
        // Never hold the submission lock while reading or encoding the text.
        Runnable task = inspect.get();
        synchronized (this) {
            if (task != null && capturedNanos > latestCaptureNanos) {
                latestCaptureNanos = capturedNanos;
                execute(task);
            }
        }
    }
}
