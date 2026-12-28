package org.hivetalk.hushroom;

import android.content.Context;

import androidx.annotation.NonNull;
import androidx.work.Worker;
import androidx.work.WorkerParameters;

import java.io.File;

/**
 * Runs one headless sync pass in the app process via the native library.
 * {@link HushroomSync#dataDir} must match the path the GPUI Activity hands
 * Rust at startup.
 */
public final class HushroomSyncWorker extends Worker {
    public HushroomSyncWorker(@NonNull Context context, @NonNull WorkerParameters params) {
        super(context, params);
    }

    @Override
    public Result doWork() {
        try {
            File dir = HushroomSync.dataDir(getApplicationContext());
            dir.mkdirs();
            HushroomSync.nativeSyncOnce(getApplicationContext(), dir.getAbsolutePath());
            return Result.success();
        } catch (Throwable t) {
            return Result.retry();
        }
    }
}
