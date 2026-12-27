package org.hivetalk.hushroom;

import android.content.Context;
import android.content.Intent;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.os.Build;
import android.content.pm.ServiceInfo;

/// Call audio routing for the Rust voice stack: communication mode, audio
/// focus, the foreground service that keeps the call alive, and the
/// speakerphone toggle. Called from Rust over JNI by hushroom-android.
public final class HushroomCallAudio {
    private static AudioFocusRequest sFocusRequest;

    private HushroomCallAudio() {}

    private static AudioManager audioManager(Context context) {
        return (AudioManager) context.getSystemService(Context.AUDIO_SERVICE);
    }

    /**
     * Enters call audio mode: voice-communication routing, transient audio
     * focus, and the foreground service. `camera` adds the camera FGS type so
     * video calls keep the camera while backgrounded. Idempotent; safe to
     * re-call when the camera turns on mid-call.
     */
    public static void enterCall(Context context, boolean camera) {
        AudioManager am = audioManager(context);
        if (am == null) return;
        am.setMode(AudioManager.MODE_IN_COMMUNICATION);
        if (Build.VERSION.SDK_INT >= 26 && sFocusRequest == null) {
            sFocusRequest =
                    new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
                            .setAudioAttributes(
                                    new AudioAttributes.Builder()
                                            .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                                            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                                            .build())
                            .build();
            am.requestAudioFocus(sFocusRequest);
        }
        int type = ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE;
        if (camera) type |= ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA;
        Intent intent =
                new Intent(context, HushroomCallService.class)
                        .setAction(HushroomCallService.ACTION_START)
                        .putExtra(HushroomCallService.EXTRA_FGS_TYPE, type);
        try {
            context.startForegroundService(intent);
        } catch (Exception e) {
            android.util.Log.w("HushroomCallAudio", "startForegroundService failed", e);
        }
    }

    /** Leaves call audio mode and stops the foreground service. */
    public static void exitCall(Context context) {
        AudioManager am = audioManager(context);
        if (am != null) {
            try {
                am.setSpeakerphoneOn(false);
            } catch (Exception ignored) {}
            am.setMode(AudioManager.MODE_NORMAL);
            if (Build.VERSION.SDK_INT >= 26 && sFocusRequest != null) {
                am.abandonAudioFocusRequest(sFocusRequest);
                sFocusRequest = null;
            }
        }
        try {
            context.stopService(
                    new Intent(context, HushroomCallService.class)
                            .setAction(HushroomCallService.ACTION_STOP));
        } catch (Exception ignored) {}
    }

    /** Routes call audio to the loudspeaker, or back to the earpiece. */
    public static boolean setSpeakerphone(Context context, boolean on) {
        AudioManager am = audioManager(context);
        if (am == null) return false;
        try {
            am.setSpeakerphoneOn(on);
        } catch (Exception e) {
            android.util.Log.w("HushroomCallAudio", "setSpeakerphoneOn failed", e);
            return false;
        }
        return on;
    }

    /** Whether call audio currently routes to the loudspeaker. */
    public static boolean isSpeakerphoneOn(Context context) {
        AudioManager am = audioManager(context);
        return am != null && am.isSpeakerphoneOn();
    }
}
