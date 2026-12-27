package org.hivetalk.hushroom;

import android.app.Activity;
import android.app.Application;
import android.os.Bundle;

import dev.gpui.mobile.GpuiPermissions;

/**
 * Application entry point: schedules the periodic background sync and asks
 * for the notification permission once the first Activity is up (runtime
 * permission requests need a window context).
 */
public final class HushroomApp extends Application {
    private static final String PREFS = "hushroom_app";
    private static final String KEY_NOTIF_ASKED = "notif_permission_asked";

    @Override
    public void onCreate() {
        super.onCreate();
        HushroomSync.schedule(this);
        registerActivityLifecycleCallbacks(
                new ActivityLifecycleCallbacks() {
                    @Override
                    public void onActivityResumed(Activity activity) {
                        maybeAskNotificationPermission(activity);
                    }

                    @Override
                    public void onActivityCreated(Activity a, Bundle b) {}

                    @Override
                    public void onActivityStarted(Activity a) {}

                    @Override
                    public void onActivityPaused(Activity a) {}

                    @Override
                    public void onActivityStopped(Activity a) {}

                    @Override
                    public void onActivitySaveInstanceState(Activity a, Bundle b) {}

                    @Override
                    public void onActivityDestroyed(Activity a) {}
                });
    }

    private void maybeAskNotificationPermission(Activity activity) {
        if (!activity.getClass().getName().equals("dev.gpui.mobile.GpuiActivity")) {
            return;
        }
        // Ask once ever: the system dialog is easy to dismiss, and re-asking
        // on every cold start would nag.
        boolean asked =
                getSharedPreferences(PREFS, MODE_PRIVATE)
                        .getBoolean(KEY_NOTIF_ASKED, false);
        if (asked) {
            return;
        }
        getSharedPreferences(PREFS, MODE_PRIVATE)
                .edit()
                .putBoolean(KEY_NOTIF_ASKED, true)
                .apply();
        new Thread(
                        () -> {
                            try {
                                if (android.os.Build.VERSION.SDK_INT >= 33) {
                                    GpuiPermissions.requestPermission(
                                            activity,
                                            android.Manifest.permission.POST_NOTIFICATIONS);
                                }
                            } catch (Throwable ignored) {
                            }
                        })
                .start();
    }
}
