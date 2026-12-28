package org.hivetalk.hushroom;

import android.Manifest;
import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.media.AudioAttributes;
import android.media.AudioDeviceInfo;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.os.Build;
import android.os.SystemClock;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;

import dev.gpui.mobile.GpuiPermissions;

/// Call audio routing for the Rust voice stack: communication mode, audio
/// focus, runtime microphone permission, the foreground service that keeps
/// the call alive, and the speakerphone toggle. Called from Rust over JNI by
/// hushroom-android.
public final class HushroomCallAudio {
    private static final Object PROMPT_LOCK = new Object();
    private static final long DENY_COOLDOWN_MS = 1500;
    private static AudioFocusRequest sFocusRequest;
    private static volatile boolean sInCall;
    private static volatile boolean sWantCamera;
    private static volatile long sLastDeniedElapsedMs = -DENY_COOLDOWN_MS;
    private static final AtomicBoolean sBgPromptRunning = new AtomicBoolean(false);

    private HushroomCallAudio() {}

    private static AudioManager audioManager(Context context) {
        return (AudioManager) context.getSystemService(Context.AUDIO_SERVICE);
    }

    private static boolean hasPermission(Context context, String permission) {
        return context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED;
    }

    /**
     * Ensures {@code RECORD_AUDIO} is granted, prompting on {@code context}
     * when it is an {@link Activity}. Blocks until the user answers; never
     * call on the Android or GPUI UI thread.
     */
    public static boolean ensureRecordAudioPermission(Context context) {
        if (context == null) return false;
        if (hasPermission(context, Manifest.permission.RECORD_AUDIO)) {
            if (sInCall) refreshForegroundService(context.getApplicationContext());
            return true;
        }
        if (!(context instanceof Activity)) {
            return false;
        }
        synchronized (PROMPT_LOCK) {
            if (hasPermission(context, Manifest.permission.RECORD_AUDIO)) {
                if (sInCall) refreshForegroundService(context.getApplicationContext());
                return true;
            }
            if (SystemClock.elapsedRealtime() - sLastDeniedElapsedMs < DENY_COOLDOWN_MS) {
                return false;
            }
            try {
                int status =
                        GpuiPermissions.requestPermission(
                                (Activity) context, Manifest.permission.RECORD_AUDIO);
                boolean granted = status == 0; // STATUS_GRANTED
                if (granted) {
                    if (sInCall) refreshForegroundService(context.getApplicationContext());
                } else {
                    sLastDeniedElapsedMs = SystemClock.elapsedRealtime();
                }
                return granted;
            } catch (Throwable t) {
                android.util.Log.w("HushroomCallAudio", "RECORD_AUDIO request failed", t);
                return false;
            }
        }
    }

    /**
     * Re-evaluates and starts/updates the call foreground service with only
     * the FGS types whose runtime permissions are already granted. Android 14+
     * throws {@code SecurityException} if {@code MICROPHONE} or {@code CAMERA}
     * is passed before the user grants the matching runtime permission.
     */
    public static synchronized void refreshForegroundService(Context context) {
        if (!sInCall || context == null) return;
        int type = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK;
        if (hasPermission(context, Manifest.permission.RECORD_AUDIO)) {
            type |= ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE;
        }
        if (sWantCamera && hasPermission(context, Manifest.permission.CAMERA)) {
            type |= ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA;
        }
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

    /**
     * Enters call audio mode: voice-communication routing, transient audio
     * focus, and the foreground service. `camera` adds the camera FGS type
     * once CAMERA permission is held so video calls keep the camera while
     * backgrounded. Idempotent; safe to re-call when the camera turns on.
     */
    public static synchronized void enterCall(Context context, boolean camera) {
        AudioManager am = audioManager(context);
        if (am == null) return;
        sInCall = true;
        sWantCamera = camera;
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
        refreshForegroundService(context.getApplicationContext());
        if (!hasPermission(context, Manifest.permission.RECORD_AUDIO)
                && context instanceof Activity
                && sBgPromptRunning.compareAndSet(false, true)) {
            final Activity activity = (Activity) context;
            new Thread(
                            () -> {
                                try {
                                    ensureRecordAudioPermission(activity);
                                } finally {
                                    sBgPromptRunning.set(false);
                                }
                            },
                            "HushroomMicPerm")
                    .start();
        }
    }

    /** Leaves call audio mode and stops the foreground service. */
    public static synchronized void exitCall(Context context) {
        sInCall = false;
        sWantCamera = false;
        AudioManager am = audioManager(context);
        if (am != null) {
            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    am.clearCommunicationDevice();
                } else {
                    clearLegacySpeakerphone(am);
                }
            } catch (Exception ignored) {
            }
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
        } catch (Exception ignored) {
        }
    }

    /** Routes call audio to the loudspeaker, or back to the default earpiece/headset. */
    public static boolean setSpeakerphone(Context context, boolean on) {
        AudioManager am = audioManager(context);
        if (am == null) return false;
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                if (on) {
                    List<AudioDeviceInfo> devices = am.getAvailableCommunicationDevices();
                    for (AudioDeviceInfo dev : devices) {
                        if (dev.getType() == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER) {
                            return am.setCommunicationDevice(dev);
                        }
                    }
                    return false;
                } else {
                    am.clearCommunicationDevice();
                    return false;
                }
            }
            return setLegacySpeakerphone(am, on);
        } catch (Exception e) {
            android.util.Log.w("HushroomCallAudio", "setSpeakerphone failed", e);
            return false;
        }
    }

    /** Whether call audio currently routes to the loudspeaker. */
    public static boolean isSpeakerphoneOn(Context context) {
        AudioManager am = audioManager(context);
        if (am == null) return false;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            AudioDeviceInfo dev = am.getCommunicationDevice();
            return dev != null && dev.getType() == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER;
        }
        return isLegacySpeakerphoneOn(am);
    }

    @SuppressWarnings("deprecation")
    private static void clearLegacySpeakerphone(AudioManager am) {
        am.setSpeakerphoneOn(false);
    }

    @SuppressWarnings("deprecation")
    private static boolean setLegacySpeakerphone(AudioManager am, boolean on) {
        am.setSpeakerphoneOn(on);
        return on;
    }

    @SuppressWarnings("deprecation")
    private static boolean isLegacySpeakerphoneOn(AudioManager am) {
        return am.isSpeakerphoneOn();
    }
}
