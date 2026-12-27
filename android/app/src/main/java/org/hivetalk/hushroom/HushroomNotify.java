package org.hivetalk.hushroom;

import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.os.Build;

import androidx.core.app.NotificationCompat;

/**
 * Local notifications posted with any {@link Context}, for the background
 * sync pass and push paths where no Activity is attached. Mirrors the
 * channel and style the GPUI path uses so both land in the same place.
 */
public final class HushroomNotify {
    private static final String CHANNEL_ID = "hushroom_messages";
    private static final String CHANNEL_NAME = "Messages";
    private static final String CHANNEL_DESC = "Hushroom messages and calls";

    private HushroomNotify() {}

    public static void show(
            Context context, int id, String title, String body, String payload) {
        NotificationManager nm =
                (NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm == null) {
            return;
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            NotificationChannel channel =
                    new NotificationChannel(
                            CHANNEL_ID, CHANNEL_NAME, NotificationManager.IMPORTANCE_HIGH);
            channel.setDescription(CHANNEL_DESC);
            nm.createNotificationChannel(channel);
        }
        Intent open = context.getPackageManager().getLaunchIntentForPackage(context.getPackageName());
        NotificationCompat.Builder builder =
                new NotificationCompat.Builder(context, CHANNEL_ID)
                        .setSmallIcon(android.R.drawable.stat_notify_chat)
                        .setContentTitle(title)
                        .setContentText(body)
                        .setAutoCancel(true)
                        .setPriority(NotificationCompat.PRIORITY_HIGH);
        if (open != null) {
            open.setFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP);
            if (payload != null && !payload.isEmpty()) {
                open.putExtra("hushroom_room", payload);
            }
            builder.setContentIntent(
                    PendingIntent.getActivity(
                            context,
                            id,
                            open,
                            PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
        }
        nm.notify(id, builder.build());
    }
}
