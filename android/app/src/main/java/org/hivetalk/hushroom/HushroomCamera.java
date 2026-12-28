package org.hivetalk.hushroom;

import android.app.Activity;
import android.content.Context;
import android.graphics.ImageFormat;
import android.graphics.SurfaceTexture;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.hardware.display.DisplayManager;
import android.media.Image;
import android.media.ImageReader;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Range;
import android.util.Size;
import android.view.Display;
import android.view.Surface;

import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicLong;

import dev.gpui.mobile.GpuiPermissions;

/**
 * Camera2 frame pump for Hushroom's Rust camera pipeline.
 *
 * <p>Each capture session opens a {@link CameraDevice}, attaches an
 * {@link ImageReader} producing {@link ImageFormat#YUV_420_888} frames, and
 * streams every frame's Y/U/V planes to Rust through {@link #nativeCameraFrame}
 * while the {@link Image} is still acquired. Rust converts the planes to I420
 * and forwards them to the LiveKit video source, so the buffers only need to
 * stay valid for the duration of that call.</p>
 *
 * <p>Camera ids are the Camera2 ids ("0", "1", ...). {@link #listCameras}
 * returns them as {@code "id|name"} pairs for the Rust device picker.</p>
 */
public final class HushroomCamera {
    private static final String TAG = "HushroomCamera";
    private static final String PERMISSION_CAMERA = "android.permission.CAMERA";

    private static final class Session {
        Context appContext;
        CameraDevice device;
        CameraCaptureSession captureSession;
        ImageReader reader;
        HandlerThread thread;
        Handler handler;
        long sessionId;
        int width;
        int height;
        int fps;
        int sensorOrientation;
        boolean frontFacing;
        volatile boolean closed;
        volatile boolean reportedError;
    }

    private static final Map<Long, Session> SESSIONS = new HashMap<>();
    private static final AtomicLong NEXT_ID = new AtomicLong(1);

    private HushroomCamera() {}

    // ── Called from Rust ────────────────────────────────────────────────

    /**
     * List the camera ids with a display name, as {@code "id|name"}.
     */
    public static String[] listCameras(Context context) {
        try {
            CameraManager manager =
                    (CameraManager) context.getSystemService(Context.CAMERA_SERVICE);
            if (manager == null) return new String[0];
            String[] ids = manager.getCameraIdList();
            String[] out = new String[ids.length];
            for (int i = 0; i < ids.length; i++) {
                out[i] = ids[i] + "|" + cameraName(manager, ids[i]);
            }
            return out;
        } catch (Exception e) {
            android.util.Log.e(TAG, "listCameras failed", e);
            return new String[0];
        }
    }

    /**
     * Open the camera and start streaming frames for {@code sessionId}.
     * Returns immediately; frames and failures arrive through the native
     * callbacks. If the CAMERA permission is missing, the runtime dialog is
     * shown first (this blocks until the user answers).
     */
    public static void startCapture(
            Context context, String cameraId, int width, int height, int fps, long sessionId) {
        Session session = new Session();
        session.appContext = context.getApplicationContext();
        session.sessionId = sessionId;
        session.width = width;
        session.height = height;
        session.fps = fps;
        synchronized (SESSIONS) {
            SESSIONS.put(sessionId, session);
        }
        try {
            CameraManager manager =
                    (CameraManager) context.getSystemService(Context.CAMERA_SERVICE);
            if (manager == null) {
                failSession(session, "No camera service on this device.");
                return;
            }
            if (!ensureCameraPermission(context)) {
                failSession(session, "Camera permission was not granted.");
                return;
            }
            HushroomCallAudio.refreshForegroundService(session.appContext);
            CameraCharacteristics characteristics = manager.getCameraCharacteristics(cameraId);
            Integer sensorRot = characteristics.get(CameraCharacteristics.SENSOR_ORIENTATION);
            session.sensorOrientation = sensorRot != null ? ((sensorRot % 360) + 360) % 360 : 0;
            Integer facing = characteristics.get(CameraCharacteristics.LENS_FACING);
            session.frontFacing =
                    facing != null && facing == CameraCharacteristics.LENS_FACING_FRONT;
            Size size = chooseSize(characteristics, width, height);
            session.width = size.getWidth();
            session.height = size.getHeight();

            session.thread = new HandlerThread("HushroomCamera");
            session.thread.start();
            session.handler = new Handler(session.thread.getLooper());

            session.reader =
                    ImageReader.newInstance(
                            session.width, session.height, ImageFormat.YUV_420_888, 3);
            session.reader.setOnImageAvailableListener(
                    reader -> onImage(sessionId, reader), session.handler);

            List<Surface> surfaces = new ArrayList<>();
            surfaces.add(session.reader.getSurface());
            openDevice(manager, cameraId, session, surfaces);
        } catch (Exception e) {
            android.util.Log.e(TAG, "startCapture failed", e);
            failSession(session, "Could not open the camera: " + e.getMessage());
        }
    }

    /**
     * Stop the session and release the camera.
     */
    public static void stopCapture(long sessionId) {
        Session session;
        synchronized (SESSIONS) {
            session = SESSIONS.remove(sessionId);
        }
        if (session != null) {
            closeSession(session);
        }
    }

    // ── Internals ───────────────────────────────────────────────────────

    private static boolean ensureCameraPermission(Context context) {
        if (context.checkSelfPermission(PERMISSION_CAMERA)
                == android.content.pm.PackageManager.PERMISSION_GRANTED) {
            return true;
        }
        if (context instanceof Activity) {
            int status =
                    GpuiPermissions.requestPermission((Activity) context, PERMISSION_CAMERA);
            return status == 0; // STATUS_GRANTED
        }
        return false;
    }

    private static void openDevice(
            CameraManager manager, String cameraId, Session session, List<Surface> surfaces) {
        try {
            manager.openCamera(
                    cameraId,
                    new CameraDevice.StateCallback() {
                        @Override
                        public void onOpened(CameraDevice camera) {
                            if (session.closed) {
                                camera.close();
                                return;
                            }
                            session.device = camera;
                            configureSession(session, surfaces);
                        }

                        @Override
                        public void onDisconnected(CameraDevice camera) {
                            camera.close();
                            failSession(session, "The camera disconnected.");
                        }

                        @Override
                        public void onError(CameraDevice camera, int error) {
                            camera.close();
                            failSession(
                                    session, "The camera failed with error " + error);
                        }
                    },
                    session.handler);
        } catch (Exception e) {
            failSession(session, "Could not open the camera: " + e.getMessage());
        }
    }

    private static void configureSession(Session session, List<Surface> surfaces) {
        try {
            session.device.createCaptureSession(
                    surfaces,
                    new CameraCaptureSession.StateCallback() {
                        @Override
                        public void onConfigured(CameraCaptureSession s) {
                            if (session.closed) {
                                s.close();
                                return;
                            }
                            session.captureSession = s;
                            startRepeating(session);
                        }

                        @Override
                        public void onConfigureFailed(CameraCaptureSession s) {
                            failSession(session, "The camera could not be configured.");
                        }
                    },
                    session.handler);
        } catch (Exception e) {
            failSession(session, "Capture session failed: " + e.getMessage());
        }
    }

    private static void startRepeating(Session session) {
        if (session.closed) return;
        try {
            CaptureRequest.Builder builder =
                    session.device.createCaptureRequest(CameraDevice.TEMPLATE_RECORD);
            builder.addTarget(session.reader.getSurface());
            try {
                builder.set(
                        CaptureRequest.CONTROL_AF_MODE,
                        CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO);
                builder.set(
                        CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE,
                        new Range<>(session.fps, session.fps));
            } catch (IllegalArgumentException ignored) {
                // Optional 3A controls; the defaults still stream frames.
            }
            session.captureSession.setRepeatingRequest(
                    builder.build(), null, session.handler);
        } catch (Exception e) {
            failSession(session, "Could not start the camera stream: " + e.getMessage());
        }
    }

    private static void onImage(long sessionId, ImageReader reader) {
        Image image = reader.acquireLatestImage();
        if (image == null) return;
        try {
            Session session;
            synchronized (SESSIONS) {
                session = SESSIONS.get(sessionId);
            }
            if (session == null || session.closed) return;
            Image.Plane[] planes = image.getPlanes();
            int displayDeg = displayRotationDegrees(session.appContext);
            int rotation =
                    session.frontFacing
                            ? (session.sensorOrientation + displayDeg) % 360
                            : (session.sensorOrientation - displayDeg + 360) % 360;
            nativeCameraFrame(
                    sessionId,
                    planes[0].getBuffer(),
                    planes[0].getRowStride(),
                    planes[0].getPixelStride(),
                    planes[1].getBuffer(),
                    planes[1].getRowStride(),
                    planes[1].getPixelStride(),
                    planes[2].getBuffer(),
                    planes[2].getRowStride(),
                    planes[2].getPixelStride(),
                    image.getWidth(),
                    image.getHeight(),
                    rotation);
        } catch (Throwable t) {
            android.util.Log.e(TAG, "frame delivery failed", t);
        } finally {
            image.close();
        }
    }

    private static void closeSession(Session session) {
        session.closed = true;
        try {
            if (session.captureSession != null) {
                session.captureSession.close();
            }
        } catch (Exception ignored) {}
        try {
            if (session.device != null) {
                session.device.close();
            }
        } catch (Exception ignored) {}
        try {
            if (session.reader != null) {
                session.reader.close();
            }
        } catch (Exception ignored) {}
        if (session.thread != null) {
            session.thread.quitSafely();
        }
    }

    private static void reportError(long sessionId, String message) {
        Session session;
        synchronized (SESSIONS) {
            session = SESSIONS.get(sessionId);
            if (session != null && session.reportedError) return;
            if (session != null) session.reportedError = true;
        }
        try {
            nativeCameraError(sessionId, message);
        } catch (Throwable t) {
            android.util.Log.e(TAG, "nativeCameraError failed", t);
        }
    }

    /// Reports the failure to Rust, then releases everything the session
    /// opened so a dead camera never leaks its device or threads.
    private static void failSession(Session session, String message) {
        reportError(session.sessionId, message);
        synchronized (SESSIONS) {
            SESSIONS.remove(session.sessionId);
        }
        closeSession(session);
    }

    private static String cameraName(CameraManager manager, String id) {
        try {
            CameraCharacteristics chars = manager.getCameraCharacteristics(id);
            Integer facing = chars.get(CameraCharacteristics.LENS_FACING);
            if (facing != null) {
                switch (facing) {
                    case CameraCharacteristics.LENS_FACING_FRONT:
                        return "Front camera";
                    case CameraCharacteristics.LENS_FACING_BACK:
                        return "Back camera";
                    case CameraCharacteristics.LENS_FACING_EXTERNAL:
                        return "External camera";
                }
            }
        } catch (Exception ignored) {}
        return "Camera " + id;
    }

    private static Size chooseSize(CameraCharacteristics characteristics, int wantW, int wantH) {
        StreamConfigurationMap map =
                characteristics.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
        Size[] sizes = null;
        if (map != null) {
            sizes = map.getOutputSizes(ImageFormat.YUV_420_888);
            if (sizes == null || sizes.length == 0) {
                sizes = map.getOutputSizes(SurfaceTexture.class);
            }
        }
        if (sizes == null || sizes.length == 0) {
            return new Size(wantW, wantH);
        }
        // Prefer the largest size no bigger than the request, then the closest.
        Size best = null;
        long bestScore = Long.MAX_VALUE;
        for (Size s : sizes) {
            long area = (long) s.getWidth() * s.getHeight();
            long want = (long) wantW * wantH;
            long score;
            if (area <= want) {
                score = want - area; // undersized: smaller gap is better
            } else {
                score = (area - want) + want; // oversized: penalize heavily
            }
            // Tie-break toward 16:9-ish shapes.
            long diff = Math.abs((long) s.getWidth() * wantH - (long) wantW * s.getHeight());
            score = score * 1000 + diff;
            if (score < bestScore) {
                bestScore = score;
                best = s;
            }
        }
        return best != null ? best : sizes[0];
    }

    private static int displayRotationDegrees(Context context) {
        if (context == null) return 0;
        try {
            DisplayManager dm = (DisplayManager) context.getSystemService(Context.DISPLAY_SERVICE);
            if (dm == null) return 0;
            Display display = dm.getDisplay(Display.DEFAULT_DISPLAY);
            if (display == null) return 0;
            switch (display.getRotation()) {
                case Surface.ROTATION_90:
                    return 90;
                case Surface.ROTATION_180:
                    return 180;
                case Surface.ROTATION_270:
                    return 270;
                case Surface.ROTATION_0:
                default:
                    return 0;
            }
        } catch (Exception ignored) {
            return 0;
        }
    }

    // ── JNI → Rust ──────────────────────────────────────────────────────

    private static native void nativeCameraFrame(
            long session,
            ByteBuffer y,
            int yRowStride,
            int yPixStride,
            ByteBuffer u,
            int uRowStride,
            int uPixStride,
            ByteBuffer v,
            int vRowStride,
            int vPixStride,
            int width,
            int height,
            int rotation);

    private static native void nativeCameraError(long session, String message);
}
