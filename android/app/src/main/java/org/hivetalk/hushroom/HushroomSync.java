package org.hivetalk.hushroom;

import android.content.Context;

import androidx.work.ExistingPeriodicWorkPolicy;
import androidx.work.PeriodicWorkRequest;
import androidx.work.WorkManager;

import java.io.File;
import java.util.concurrent.TimeUnit;

/**
 * Periodic background sync: the transport-agnostic fallback that keeps
 * notifications flowing when no push channel is configured. The interval is
 * the floor WorkManager allows for periodic work.
 */
public final class HushroomSync {
    private static final String WORK_NAME = "hushroom_sync";
    private static final long INTERVAL_MINUTES = 15;

    static {
        // A worker-started process never runs GpuiActivity, so nothing else
        // loads the native library.
        System.loadLibrary("hushroom_android");
    }

    private HushroomSync() {}

    /** The directory the Rust side resolves as its data root. */
    public static File dataDir(Context context) {
        return new File(context.getFilesDir(), "hushroom");
    }

    /** Runs one headless sync pass; implemented in `libhushroom_android.so`. */
    public static native void nativeSyncOnce(Context context, String dataDir);

    /** Schedules (or re-affirms) the periodic sync worker. */
    public static void schedule(Context context) {
        PeriodicWorkRequest request =
                new PeriodicWorkRequest.Builder(
                                HushroomSyncWorker.class, INTERVAL_MINUTES, TimeUnit.MINUTES)
                        .build();
        WorkManager.getInstance(context)
                .enqueueUniquePeriodicWork(
                        WORK_NAME, ExistingPeriodicWorkPolicy.KEEP, request);
    }
}
