package org.hivetalk.hushroom;

import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;

import dev.gpui.mobile.GpuiActivity;

/**
 * {@link GpuiActivity} plus Hushroom's own intent handling.
 *
 * <ul>
 *   <li>Notifications carry the room to open in {@link #EXTRA_ROOM}, forwarded
 *       to {@link #nativeOnRoomTap}.</li>
 *   <li>Warm deep links ({@code hushroom://}, {@code cordn://}) are intercepted
 *       before {@link GpuiActivity#onNewIntent} so invite/bunker secret URIs
 *       are never printed to {@code logcat} by {@code GpuiActivity}.</li>
 * </ul>
 */
public class HushroomActivity extends GpuiActivity {
    public static final String EXTRA_ROOM = "hushroom_room";

    private static native void nativeOnRoomTap(String roomId);

    private static native void nativeOnDeepLinkUrl(String url);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        dispatchRoomExtra(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        String deepLink = null;
        if (intent != null) {
            Uri data = intent.getData();
            if (data != null) {
                deepLink = data.toString();
                // Clear data URI before super.onNewIntent so GpuiActivity does
                // not log sensitive cordn1 / bunker secret URLs to logcat.
                intent.setData(null);
            }
        }
        super.onNewIntent(intent);
        if (deepLink != null && !deepLink.isEmpty()) {
            try {
                nativeOnDeepLinkUrl(deepLink);
            } catch (UnsatisfiedLinkError ignored) {
            }
        }
        dispatchRoomExtra(intent);
    }

    private void dispatchRoomExtra(Intent intent) {
        if (intent == null) {
            return;
        }
        String room = intent.getStringExtra(EXTRA_ROOM);
        if (room == null || room.isEmpty()) {
            return;
        }
        // Consume it so a later onCreate (process-death relaunch reuses the
        // task's intent) doesn't open the same room twice.
        intent.removeExtra(EXTRA_ROOM);
        try {
            nativeOnRoomTap(room);
        } catch (UnsatisfiedLinkError ignored) {
            // The library failed to load; the app is unusable anyway.
        }
    }
}
