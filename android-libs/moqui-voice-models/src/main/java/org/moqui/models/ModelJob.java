// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
package org.moqui.models;

import android.app.job.*;
import android.content.*;
import android.net.*;
import android.os.*;
import java.io.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicBoolean;

/** One durable, unmetered on-device model download job per installation. */
public final class ModelJob extends JobService {
    private static final int ID = 71045;
    private static final ExecutorService IO = Executors.newSingleThreadExecutor();
    private static volatile ModelStore store;
    private static volatile Runnable installed;
    private static volatile java.util.function.Consumer<String> diagnostic;
    private static volatile java.util.function.BiConsumer<String, String> outcomeObserver;
    private AtomicBoolean stopped;
    private static final AtomicBoolean requested = new AtomicBoolean();
    private static final CopyOnWriteArraySet<Runnable> observers = new CopyOnWriteArraySet<>();
    private static volatile String message = "Checking saved files";
    private static boolean recovered;
    private static final AtomicBoolean manual = new AtomicBoolean();
    private static volatile boolean allowOnce;

    public static boolean offerDownload() { return allowOnce; }
    public static void onInstalled(Runnable listener) { installed = listener; }
    public static void diagnostics(java.util.function.Consumer<String> value) { diagnostic = value; }
    public static void onOutcome(java.util.function.BiConsumer<String, String> listener) { outcomeObserver = listener; }

    /** Pure unmetered-network policy check (validated + not metered). */
    public static boolean isUnmetered(boolean validated, boolean notMetered) {
        return validated && notMetered;
    }

    private static void waiting() {
        allowOnce = true;
        state("Waiting for unmetered Wi-Fi");
    }

    private static void notifyOutcome(String outcome, String reason) {
        java.util.function.BiConsumer<String, String> listener = outcomeObserver;
        if (listener != null) {
            try { listener.accept(outcome, reason); } catch (Exception ignored) {}
        }
    }

    private static void trace(String code) {
        java.util.function.Consumer<String> sink = diagnostic;
        if (sink != null) sink.accept(code);
    }

    public static void watch(Runnable observer) { observers.add(observer); observer.run(); }
    public static void unwatch(Runnable observer) { observers.remove(observer); }
    private static void changed() { for (Runnable observer : observers) observer.run(); }
    private static void state(String text) { message = text; changed(); }

    private static boolean unmetered(Context app) {
        ConnectivityManager cm = app.getSystemService(ConnectivityManager.class);
        if (cm == null) return false;
        NetworkCapabilities caps = cm.getNetworkCapabilities(cm.getActiveNetwork());
        return caps != null && isUnmetered(
            caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED),
            caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED));
    }

    private static void installed(ModelStore current) {
        Runnable callback = installed;
        if (callback != null && current.ready("")) {
            try { callback.run(); } catch (Exception ignored) { trace("W02"); }
        }
    }

    private static ModelStore prepare(Context context) throws IOException {
        ModelStore current = open(context);
        if (!recovered) {
            state("Checking saved files");
            current.recover(context.getFilesDir(), context.getCodeCacheDir(), context.getCacheDir());
            recovered = true;
            changed();
        }
        return current;
    }

    /** One explicit metered override request. Never saves a metered preference or modifies JobScheduler. */
    public static void downloadOnce(Context context) {
        if (!allowOnce || !manual.compareAndSet(false, true)) return;
        Context app = context.getApplicationContext();
        allowOnce = false;
        state("Connecting\u2026");
        IO.execute(() -> {
            try {
                if (!app.getSystemService(UserManager.class).isUserUnlocked()) {
                    state("Unlock the device first");
                    return;
                }
                transfer(app, prepare(app), new AtomicBoolean(), true);
            } catch (Exception e) {
                notifyOutcome("failed", "interrupted");
                state("Setup interrupted \u00b7 Tap to retry");
                trace("E03");
            } finally { manual.set(false); }
        });
    }

    public static void request(Context context) {
        Context app = context.getApplicationContext();
        schedule(app);
        if (!requested.compareAndSet(false, true)) return;
        IO.execute(() -> {
            try {
                if (!app.getSystemService(UserManager.class).isUserUnlocked()) {
                    state("Unlock the device first");
                    return;
                }
                ModelStore current = prepare(app);
                if (!current.ready("")) transfer(app, current, new AtomicBoolean(), false);
                changed();
            } catch (Exception e) {
                notifyOutcome("failed", "interrupted");
                state("Setup interrupted \u00b7 Tap to retry");
                trace("E03");
            } finally { requested.set(false); }
        });
    }

    static String failureReason(IOException e) {
        String why = e.getMessage();
        if ("Insufficient storage".equals(why)) return "storage";
        if ("Model checksum mismatch".equals(why)) return "verify";
        if (e instanceof java.net.SocketTimeoutException) return "timeout";
        if (e instanceof java.net.UnknownHostException
                || e instanceof javax.net.ssl.SSLException
                || e instanceof java.net.SocketException) return "unreachable";
        if (why != null && why.startsWith("Invalid model response ")) return "invalid_response";
        return "interrupted";
    }

    private static boolean transfer(Context app, ModelStore current, AtomicBoolean cancel, boolean once) {
        allowOnce = false;
        if (app.checkSelfPermission(android.Manifest.permission.INTERNET)
                != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            state("Allow Network in Android app permissions \u00b7 Tap to retry");
            notifyOutcome("failed", "no_network");
            return true;
        }
        boolean retry = false;
        String error = null;
        String reason = null;
        for (ModelStore.Entry entry : current.order(once)) {
            if (cancel.get()) {
                notifyOutcome("failed", "interrupted");
                return true;
            }
            if (entry.ready()) continue;
            if (!once && !unmetered(app)) {
                waiting();
                notifyOutcome("failed", "network.unmetered");
                return true;
            }
            state(entry.path.startsWith("voice/") ? "Downloading voice" : "Downloading models");
            trace("A13");
            try {
                current.install(entry, cancel, () -> {
                    if (!once && !unmetered(app)) throw new CancellationException();
                    changed();
                });
                installed(current);
                trace("W01");
                changed();
            } catch (CancellationException e) {
                waiting();
                notifyOutcome("failed", "network.unmetered");
                return true;
            } catch (IOException e) {
                retry = true;
                reason = failureReason(e);
                String why = e.getMessage();
                error = "Insufficient storage".equals(why) ? "Free storage to resume" :
                    "Model checksum mismatch".equals(why) ? "Verification failed" :
                    why != null && why.startsWith("Invalid model response ") ? why :
                    "Download interrupted";
                if (e instanceof java.net.UnknownHostException) error = "Cannot reach server \u00b7 Check Network permission and DNS";
                else if (e instanceof java.net.SocketTimeoutException) error = "Connection timed out";
                else if (e instanceof javax.net.ssl.SSLException) error = "Secure connection failed";
                else if (e instanceof java.net.SocketException) error = "Connection failed \u00b7 Check Network permission";
                trace("W02");
                if (once || e instanceof java.net.UnknownHostException) break;
            }
        }
        state(error == null ? "Ready offline" : error + " \u00b7 Tap to retry");
        notifyOutcome(error == null ? "ok" : "failed", error == null ? null : (reason == null ? "interrupted" : reason));
        return retry;
    }

    private static synchronized ModelStore open(Context c) throws IOException {
        if (store == null) store = new ModelStore(new File(c.getNoBackupFilesDir(), "models-v1"),
                c.getAssets().open("models.txt"));
        return store;
    }

    public static boolean ready(String prefix) {
        ModelStore current = store;
        return current != null && current.ready(prefix);
    }

    public static String status(String prefix) {
        ModelStore current = store;
        if (current == null) return message;
        if (current.ready(prefix)) return "Ready offline";
        long saved = 0, total = 0;
        for (ModelStore.Entry entry : current.models) {
            if (!entry.path.startsWith(prefix)) continue;
            total += entry.size;
            saved += entry.ready() ? entry.size : new File(entry.file.getPath() + ".part").length();
        }
        if (current.root.exists() && current.root.getUsableSpace() < total - saved + 16777216L)
            return "Free storage to finish setup";
        if (saved >= total) return "Checking downloads\u2026";
        return (saved > 0 && saved < 1000000 ? "<1" : Long.toString(saved / 1000000))
            + " of " + ((total + 999999) / 1000000) + " MB \u00b7 " + message;
    }

    public static String path(String name) { return new File(store.root, name).getAbsolutePath(); }

    public static synchronized String tokens(Context context) throws IOException {
        File file = new File(store.root, "voice/tokens.txt");
        if (!file.exists()) {
            File parent = file.getParentFile();
            if (parent != null && !parent.isDirectory()) parent.mkdirs();
            File tmp = new File(store.root, "voice/tokens.tmp");
            try (InputStream in = context.getAssets().open("voice/tokens.txt");
                 OutputStream out = new FileOutputStream(tmp)) {
                byte[] buf = new byte[8192];
                for (int n; (n = in.read(buf)) != -1;) out.write(buf, 0, n);
            }
            if (!tmp.renameTo(file)) throw new IOException("Cannot install vocabulary");
        }
        return file.getAbsolutePath();
    }

    public static void schedule(Context context) {
        Context app = context.getApplicationContext();
        IO.execute(() -> {
            try {
                if (!app.getSystemService(UserManager.class).isUserUnlocked()) return;
                ModelStore current = prepare(app);
                if (current.ready("")) { installed(current); return; }
                JobScheduler scheduler = app.getSystemService(JobScheduler.class);
                if (scheduler.getPendingJob(ID) == null) {
                    scheduler.schedule(new JobInfo.Builder(ID, new ComponentName(app, ModelJob.class))
                            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED)
                            .setPersisted(true).build());
                }
            } catch (IOException | RuntimeException e) { android.util.Log.w("Models", "Cannot queue model setup", e); }
        });
    }

    @Override public boolean onStartJob(JobParameters params) {
        AtomicBoolean cancel = new AtomicBoolean();
        stopped = cancel;
        IO.execute(() -> {
            boolean retry = false;
            try {
                retry = transfer(this, prepare(this), cancel, false);
            } catch (IOException | RuntimeException e) {
                retry = true;
                android.util.Log.w("Models", "Setup interrupted", e);
            }
            final boolean again = retry;
            new Handler(Looper.getMainLooper()).post(() -> {
                if (!cancel.get()) jobFinished(params, again);
            });
        });
        return true;
    }

    @Override public boolean onStopJob(JobParameters params) {
        if (stopped != null) stopped.set(true);
        return true;
    }
}
