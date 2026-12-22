package com.wetype.link;

import android.content.ClipData;
import android.content.ClipDescription;
import android.content.Context;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.PersistableBundle;
import android.util.Log;

import java.lang.reflect.Executable;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.nio.charset.StandardCharsets;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

import io.github.libxposed.api.XposedInterface;
import io.github.libxposed.api.XposedModule;
import io.github.libxposed.api.XposedModuleInterface;

public final class WetypeLinkModule extends XposedModule {
    private static final String TAG = "WeTypeLink";
    private static final String CLIPBOARD_IMPL =
            "com.android.server.clipboard.ClipboardService$ClipboardImpl";
    private static final String EXTRA_SENSITIVE = "android.content.extra.IS_SENSITIVE";

    private final Set<String> hookedMethods = new HashSet<>();
    private boolean hooksInstalled;
    private volatile Context systemContext;
    private volatile ExecutorService captureExecutor;

    @Override
    public void onModuleLoaded(XposedModuleInterface.ModuleLoadedParam param) {
        if (param == null || !param.isSystemServer()) {
            log(Log.INFO, TAG, "module loaded outside system_server; hooks are skipped");
            return;
        }
        log(Log.INFO, TAG, "module loaded in system_server; waiting for its class loader");
    }

    @Override
    public void onSystemServerStarting(XposedModuleInterface.SystemServerStartingParam param) {
        ClassLoader loader = param == null ? null : param.getClassLoader();
        if (loader == null) {
            log(Log.ERROR, TAG, "system_server class loader is unavailable");
            return;
        }
        installHooks(loader);
    }

    private synchronized void installHooks(ClassLoader loader) {
        if (hooksInstalled) {
            return;
        }
        Class<?> clipboardImpl = findClipboardImpl(loader);
        if (clipboardImpl == null) {
            log(Log.ERROR, TAG, "ClipboardImpl class is unavailable from " + loader);
            return;
        }

        int installed = 0;
        for (Method method : clipboardImpl.getDeclaredMethods()) {
            String name = method.getName();
            if (!"setPrimaryClip".equals(name) && !"setPrimaryClipAsPackage".equals(name)) {
                continue;
            }
            if (Modifier.isStatic(method.getModifiers()) || Modifier.isAbstract(method.getModifiers())) {
                continue;
            }
            Class<?>[] parameters = method.getParameterTypes();
            if (parameters.length == 0 || parameters[0] != ClipData.class) {
                continue;
            }
            String key = method.toString();
            if (!hookedMethods.add(key)) {
                continue;
            }
            try {
                hook(method)
                        .setPriority(XposedInterface.PRIORITY_DEFAULT)
                        .setExceptionMode(XposedInterface.ExceptionMode.DEFAULT)
                        .intercept(chain -> {
                            Object receiver = chain.getThisObject();
                            List<Object> args = chain.getArgs();
                            Object result = chain.proceed();
                            try {
                                captureFromChain(receiver, args);
                            } catch (Throwable ignored) {
                                // The clipboard write already succeeded; capture is best effort.
                            }
                            return result;
                        });
                installed++;
            } catch (Throwable error) {
                log(Log.WARN, TAG, "failed to hook " + key, error);
            }
        }
        if (installed > 0) {
            hooksInstalled = true;
        }
        log(Log.INFO, TAG, "clipboard hooks installed: " + installed);
    }

    private Class<?> findClipboardImpl(ClassLoader loader) {
        try {
            return Class.forName(CLIPBOARD_IMPL, false, loader);
        } catch (Throwable error) {
            log(Log.ERROR, TAG, "ClipboardImpl lookup failed with " + loader, error);
        }
        ClassLoader contextLoader = Thread.currentThread().getContextClassLoader();
        if (contextLoader != null && contextLoader != loader) {
            try {
                return Class.forName(CLIPBOARD_IMPL, false, contextLoader);
            } catch (Throwable error) {
                log(Log.ERROR, TAG, "ClipboardImpl lookup failed with " + contextLoader, error);
            }
        }
        return null;
    }

    private void captureFromChain(Object clipboardImpl, List<Object> args) {
        if (args == null || args.isEmpty() || !(args.get(0) instanceof ClipData)) {
            return;
        }
        ClipData clip = (ClipData) args.get(0);
        if (clip.getItemCount() <= 0) {
            return;
        }
        ClipboardImplSnapshot snapshot = ClipboardImplSnapshot.inspect(clip);
        if (snapshot == null) {
            return;
        }
        int uid = Binder.getCallingUid();
        if (uid / 100000 != 0) {
            return;
        }
        Context context = resolveContext(clipboardImpl);
        if (context == null) {
            return;
        }
        String text = snapshot.text;
        ExecutorService executor = captureExecutor;
        if (executor == null) {
            synchronized (this) {
                executor = captureExecutor;
                if (executor == null) {
                    executor = Executors.newSingleThreadExecutor(runnable -> {
                        Thread thread = new Thread(runnable, "WeTypeLinkCapture");
                        thread.setDaemon(true);
                        return thread;
                    });
                    captureExecutor = executor;
                }
            }
        }
        try {
            final Context targetContext = context;
            executor.execute(() -> deliver(targetContext, text));
        } catch (Throwable ignored) {
            // Best effort: never affect the clipboard write path.
        }
    }

    private static final class ClipboardImplSnapshot {
        final String text;

        private ClipboardImplSnapshot(String text) {
            this.text = text;
        }

        static ClipboardImplSnapshot inspect(ClipData clip) {
            ClipDescription description = clip.getDescription();
            if (description == null) {
                return null;
            }
            PersistableBundle extras = description.getExtras();
            if (extras != null) {
                if (extras.getBoolean(SyncBus.EXTRA_REMOTE, false)) {
                    return null;
                }
                if (extras.getBoolean(EXTRA_SENSITIVE, false)) {
                    return null;
                }
            }
            ClipData.Item item = clip.getItemAt(0);
            if (item == null) {
                return null;
            }
            CharSequence value = item.getText();
            if (value == null) {
                return null;
            }
            String text = value.toString();
            if (text.isEmpty() || text.length() > SyncPolicy.MAX_INLINE_BYTES) {
                return null;
            }
            if (text.getBytes(StandardCharsets.UTF_8).length > SyncPolicy.MAX_INLINE_BYTES) {
                return null;
            }
            return new ClipboardImplSnapshot(text);
        }
    }

    private Context resolveContext(Object clipboardImpl) {
        Context cached = systemContext;
        if (cached != null) {
            return cached;
        }
        synchronized (this) {
            if (systemContext != null) {
                return systemContext;
            }
            Context resolved = findContextFromClipboardImpl(clipboardImpl);
            if (resolved == null) {
                resolved = findContextFromActivityThread();
            }
            if (resolved == null) {
                resolved = findContextFromAppGlobals();
            }
            if (resolved != null) {
                systemContext = resolved;
            }
            return resolved;
        }
    }

    private static Context findContextFromClipboardImpl(Object clipboardImpl) {
        if (clipboardImpl == null) {
            return null;
        }
        try {
            Field outer = findField(clipboardImpl.getClass(), "this$0");
            if (outer == null) {
                return null;
            }
            outer.setAccessible(true);
            Object service = outer.get(clipboardImpl);
            if (service == null) {
                return null;
            }
            Field contextField = findField(service.getClass(), "mContext");
            if (contextField == null) {
                return null;
            }
            contextField.setAccessible(true);
            Object context = contextField.get(service);
            return context instanceof Context ? (Context) context : null;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static Context findContextFromActivityThread() {
        try {
            Class<?> activityThread = Class.forName("android.app.ActivityThread");
            Method current = activityThread.getDeclaredMethod("currentActivityThread");
            current.setAccessible(true);
            Object thread = current.invoke(null);
            if (thread == null) {
                return null;
            }
            Method getSystemContext = activityThread.getDeclaredMethod("getSystemContext");
            getSystemContext.setAccessible(true);
            Object context = getSystemContext.invoke(thread);
            return context instanceof Context ? (Context) context : null;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static Context findContextFromAppGlobals() {
        try {
            Class<?> appGlobals = Class.forName("android.app.AppGlobals");
            Method getInitialApplication = appGlobals.getDeclaredMethod("getInitialApplication");
            getInitialApplication.setAccessible(true);
            Object application = getInitialApplication.invoke(null);
            return application instanceof Context ? (Context) application : null;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static Field findField(Class<?> type, String name) {
        Class<?> current = type;
        while (current != null && current != Object.class) {
            try {
                return current.getDeclaredField(name);
            } catch (NoSuchFieldException ignored) {
                current = current.getSuperclass();
            }
        }
        return null;
    }

    private static void deliver(Context context, String text) {
        try {
            Bundle extras = new Bundle();
            extras.putString("text", text);
            context.getContentResolver().call(
                    Uri.parse(SyncBus.PROVIDER_URI), "capture", null, extras);
        } catch (Throwable ignored) {
            // Provider may be unavailable while the app is stopped.
        }
    }
}
