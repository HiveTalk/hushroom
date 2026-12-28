package org.hivetalk.hushroom;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

import java.io.File;

/**
 * Runs one headless sync pass on demand. Not exported: the shell (`adb`)
 * and the system can still reach it for debugging, and a later push
 * service can deliver its wake through an explicit intent.
 */
public final class HushroomSyncReceiver extends BroadcastReceiver {
    @Override
    public void onReceive(Context context, Intent intent) {
        final Context app = context.getApplicationContext();
        final BroadcastReceiver.PendingResult pending = goAsync();
        new Thread(
                        () -> {
                            try {
                                File dir = HushroomSync.dataDir(app);
                                dir.mkdirs();
                                HushroomSync.nativeSyncOnce(app, dir.getAbsolutePath());
                            } finally {
                                pending.finish();
                            }
                        })
                .start();
    }
}
