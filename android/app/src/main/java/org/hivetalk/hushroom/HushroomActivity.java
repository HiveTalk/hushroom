package org.hivetalk.hushroom;

import android.content.Intent;
import android.os.Bundle;

import dev.gpui.mobile.GpuiActivity;

/**
 * {@link GpuiActivity} plus the app's own intent extras. Notifications carry
 * the room to open in {@link #EXTRA_ROOM}; the value is forwarded to Rust,
 * which queues it until the signed-in UI can act on it.
 */
public class HushroomActivity extends GpuiActivity {
    public static final String EXTRA_ROOM = "hushroom_room";

    private static native void nativeOnRoomTap(String roomId);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        dispatchRoomExtra(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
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
