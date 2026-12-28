package org.hivetalk.hushroom;

import android.app.Activity;
import android.content.Context;
import android.content.SharedPreferences;
import android.os.Build;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import java.nio.ByteBuffer;
import java.security.KeyStore;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * Hardware-backed Android Keystore wrapper for Hushroom's 32-byte device key.
 *
 * Uses an AES-256-GCM wrapping key stored exclusively inside AndroidKeyStore to
 * seal/unseal the device key blob persisted in MODE_PRIVATE SharedPreferences.
 * Write semantics are strictly write-once so an existing sealed account key can
 * never be clobbered.
 */
public final class HushroomKeystore {
    private static final String ANDROID_KEYSTORE = "AndroidKeyStore";
    private static final String KEY_ALIAS = "hushroom_storage_key_v1";
    private static final String PREFS_NAME = "hushroom_keystore_prefs";
    private static final String KEY_BLOB = "sealed_device_key_v1";
    private static final String TRANSFORMATION = "AES/GCM/NoPadding";
    private static final int GCM_TAG_BITS = 128;

    private HushroomKeystore() {}

    private static SecretKey getOrCreateWrappingKey() throws Exception {
        KeyStore ks = KeyStore.getInstance(ANDROID_KEYSTORE);
        ks.load(null);
        KeyStore.Entry entry = ks.getEntry(KEY_ALIAS, null);
        if (entry instanceof KeyStore.SecretKeyEntry) {
            return ((KeyStore.SecretKeyEntry) entry).getSecretKey();
        }
        KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE);
        KeyGenParameterSpec spec = new KeyGenParameterSpec.Builder(
                KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT
        )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build();
        generator.init(spec);
        return generator.generateKey();
    }

    public static synchronized byte[] readSecret(Context context) throws Exception {
        SharedPreferences prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
        String encoded = prefs.getString(KEY_BLOB, null);
        if (encoded == null || encoded.isEmpty()) {
            return null;
        }
        byte[] raw = Base64.decode(encoded, Base64.NO_WRAP);
        if (raw.length < 5) {
            throw new IllegalStateException("corrupted Android Keystore blob");
        }
        ByteBuffer buf = ByteBuffer.wrap(raw);
        int ivLen = buf.getInt();
        if (ivLen <= 0 || ivLen > 64 || raw.length < 4 + ivLen) {
            throw new IllegalStateException("invalid IV length in Android Keystore blob");
        }
        byte[] iv = new byte[ivLen];
        buf.get(iv);
        byte[] ciphertext = new byte[buf.remaining()];
        buf.get(ciphertext);

        SecretKey key = getOrCreateWrappingKey();
        Cipher cipher = Cipher.getInstance(TRANSFORMATION);
        cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(GCM_TAG_BITS, iv));
        return cipher.doFinal(ciphertext);
    }

    public static synchronized void writeSecretIfAbsent(Context context, byte[] secret) throws Exception {
        SharedPreferences prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
        if (prefs.contains(KEY_BLOB)) {
            return;
        }
        SecretKey key = getOrCreateWrappingKey();
        Cipher cipher = Cipher.getInstance(TRANSFORMATION);
        cipher.init(Cipher.ENCRYPT_MODE, key);
        byte[] iv = cipher.getIV();
        byte[] ciphertext = cipher.doFinal(secret);

        ByteBuffer buf = ByteBuffer.allocate(4 + iv.length + ciphertext.length);
        buf.putInt(iv.length);
        buf.put(iv);
        buf.put(ciphertext);
        String encoded = Base64.encodeToString(buf.array(), Base64.NO_WRAP);

        boolean committed = prefs.edit().putString(KEY_BLOB, encoded).commit();
        if (!committed) {
            throw new IllegalStateException("failed to persist sealed device key");
        }
    }

    private static volatile int lastImeBottomPx = 0;

    private static native void nativeOnImeInsetChanged(int bottomPx);

    public static void installImeInsetWatcher(final Activity activity) {
        if (activity == null) {
            return;
        }
        activity.runOnUiThread(() -> {
            Window window = activity.getWindow();
            if (window == null) {
                return;
            }
            final View decor = window.getDecorView();
            if (decor == null) {
                return;
            }
            final Runnable checkInsets = () -> {
                WindowInsets insets = decor.getRootWindowInsets();
                int imeBottom = 0;
                if (insets != null) {
                    if (Build.VERSION.SDK_INT >= 30) {
                        imeBottom = insets.getInsets(WindowInsets.Type.ime()).bottom;
                    } else {
                        imeBottom = Math.max(
                                0,
                                insets.getSystemWindowInsetBottom() - insets.getStableInsetBottom()
                        );
                    }
                }
                if (imeBottom != lastImeBottomPx) {
                    lastImeBottomPx = imeBottom;
                    try {
                        nativeOnImeInsetChanged(imeBottom);
                    } catch (UnsatisfiedLinkError ignored) {
                    }
                }
            };
            decor.getViewTreeObserver().addOnGlobalLayoutListener(checkInsets::run);
            decor.setOnApplyWindowInsetsListener((v, insets) -> {
                v.post(checkInsets);
                return v.onApplyWindowInsets(insets);
            });
            checkInsets.run();
        });
    }

    public static void moveTaskToBack(final Activity activity) {
        if (activity != null) {
            activity.runOnUiThread(() -> activity.moveTaskToBack(true));
        }
    }

    public static boolean initWebRtcContext(Context context) {
        try {
            Class<?> cls = Class.forName("livekit.org.webrtc.ContextUtils");
            cls.getMethod("initialize", Context.class)
                    .invoke(null, context.getApplicationContext());
            return true;
        } catch (Throwable ignored) {
            return false;
        }
    }
}
