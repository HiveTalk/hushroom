package org.hivetalk.hushroom;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;

import androidx.core.app.NotificationCompat;

/// Keeps the process alive, with a quiet ongoing notification, while a call
/// is active. Started and stopped by HushroomCallAudio.
public class HushroomCallService extends Service {
    public static final String ACTION_START = "org.hivetalk.hushroom.CALL_START";
    public static final String ACTION_STOP = "org.hivetalk.hushroom.CALL_STOP";
    public static final String EXTRA_FGS_TYPE = "fgs_type";

    private static final int NOTIFICATION_ID = 42;
    private static final String CHANNEL_ID = "hushroom_call";

    @Override
    public void onCreate() {
        super.onCreate();
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationChannel channel =
                    new NotificationChannel(
                            CHANNEL_ID, "Calls", NotificationManager.IMPORTANCE_LOW);
            channel.setDescription("Shown while a Hushroom call is in progress.");
            channel.setSound(null, null);
            getSystemService(NotificationManager.class).createNotificationChannel(channel);
        }
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent == null || ACTION_STOP.equals(intent.getAction())) {
            stopForeground(STOP_FOREGROUND_REMOVE);
            stopSelf();
            return START_NOT_STICKY;
        }
        int type =
                intent.getIntExtra(
                        EXTRA_FGS_TYPE, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
        Notification notification = buildNotification();
        try {
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(NOTIFICATION_ID, notification, type);
            } else {
                startForeground(NOTIFICATION_ID, notification);
            }
        } catch (Exception e) {
            android.util.Log.w("HushroomCallService", "startForeground refused", e);
            stopSelf();
            return START_NOT_STICKY;
        }
        return START_STICKY;
    }

    private Notification buildNotification() {
        Intent open = new Intent(this, HushroomActivity.class);
        open.setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        PendingIntent tap =
                PendingIntent.getActivity(
                        this, 0, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        return new NotificationCompat.Builder(this, CHANNEL_ID)
                .setSmallIcon(android.R.drawable.stat_sys_phone_call)
                .setContentTitle("Hushroom")
                .setContentText("Call in progress")
                .setOngoing(true)
                .setContentIntent(tap)
                .setCategory(NotificationCompat.CATEGORY_CALL)
                .build();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
