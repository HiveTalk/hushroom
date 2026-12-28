/* Video and sound files on Android: MediaExtractor demuxes and MediaCodec
 * decodes, one extractor and codec per track so their positions never tangle.
 * The file is a complete local tempfile — Cordn media decrypts fully before
 * playback — so the decoder reads a path, not a stream. Mirrors video.c's
 * hushroom_video_* contract for video.rs's Android backend: pictures are
 * unpacked, cropped and rotated into tight I420 and scaled to RGBA via libyuv,
 * and sound comes out as interleaved floats. */
#include <fcntl.h>
#include <media/NdkMediaCodec.h>
#include <media/NdkMediaExtractor.h>
#include <media/NdkMediaFormat.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "libyuv/convert_argb.h"
#include "libyuv/rotate.h"
#include "libyuv/scale.h"

/* What hushroom_video_android_next returns; video.c's values. */
enum { END = 0, PICTURE = 1, SOUND = 2, HELD = 3, FAILED = -1, UNSUPPORTED = -2 };

enum { TRACK_NONE = 0, TRACK_VIDEO = 1, TRACK_AUDIO = 2 };

/* COLOR_FormatYUV420* as AOSP's codec.h defines them; the NDK headers don't
 * export the constants. 0x15 is NV12 (Y + interleaved U, V); 0x13 is I420. */
enum {
    COLOR_YUV420_PLANAR = 0x13,
    COLOR_YUV420_SEMIPLANAR = 0x15,
    COLOR_YUV420_FLEXIBLE = 0x7f420888,
};

/* Format keys the NDK marks unavailable below API 28/29 while minSdk is 26;
 * they're plain strings, so naming them here keeps the hints. */
#define KEY_SLICE_HEIGHT "slice-height"
#define KEY_DISPLAY_CROP "crop"
#define KEY_CROP_LEFT "crop-left"
#define KEY_CROP_TOP "crop-top"
#define KEY_CROP_RIGHT "crop-right"
#define KEY_CROP_BOTTOM "crop-bottom"
#define KEY_COLOR_RANGE "color-range"
#define KEY_COLOR_STANDARD "color-standard"
#define KEY_ROTATION "rotation-degrees"
#define KEY_PCM_ENCODING "pcm-encoding"
#define KEY_BITS_PER_SAMPLE "bits-per-sample"

/* The color formats a video decoder is asked for, best first: NV12 is what
 * Android's decoders give most often, then I420, then letting the codec
 * pick — its output format may still name a concrete layout. */
static const int VIDEO_COLOR_FORMATS[] = {
    COLOR_YUV420_SEMIPLANAR,
    COLOR_YUV420_PLANAR,
    COLOR_YUV420_FLEXIBLE,
};

/* The widest or tallest picture decoded, as video.c's MAX_SIDE. */
enum { MAX_SIDE = 8192 };
/* Idle pump iterations before next() gives up on a wedged codec. */
enum { STALL_LIMIT = 4000 };

struct hushroom_video_android_info {
    int width;
    int height;
    /* -1 when the file doesn't say. */
    int64_t duration_ms;
    /* Both 0 without sound. */
    int sample_rate;
    int channels;
};

/* A decoded picture already cropped and rotated into tight I420: Y (w*h),
 * then U (cw*ch), then V (cw*ch). */
struct pic {
    int w, h;
    int full_range, bt709;
    uint8_t *data;
    size_t len;
    int64_t pts_ms;
};

/* One decoded sound chunk: interleaved f32 samples. */
struct snd {
    int64_t pts_ms;
    int rate, channels;
    size_t frames;
    float *samples;
};

struct track {
    AMediaExtractor *ex;
    AMediaCodec *codec;
    int kind;
    int track_index;
    int eos_fed; /* the end-of-stream buffer was queued to the codec */
    int eos_out; /* the codec answered with end-of-stream */
    int dead;
    /* The codec's output format, read at start and on change. */
    int out_w, out_h;
    int color_format;
    int stride[3];
    int slice_h;
    int crop_l, crop_t, crop_r, crop_b, have_crop;
    int rotation; /* 0, 90, 180, or 270 clockwise */
    int full_range, bt709;
    int rate, channels, pcm_encoding, bits_per_sample;
    /* Decoded outputs waiting for next() to hand out. */
    struct pic pic;
    int have_pic;
    struct snd snd;
    int have_snd;
    /* The output last handed out, which picture()/sound() read. */
    struct pic cur_pic;
    int have_cur_pic;
    struct snd cur_snd;
    int have_cur_snd;
};

struct hushroom_video_android {
    struct track video;
    struct track audio;
    /* Reusable I420 scratch buffer when hushroom_video_android_picture scales. */
    uint8_t *scaled;
    size_t scaled_size;
    /* The fd both extractors share when setDataSource(path) failed; -1 when
     * the path worked and nothing needs closing. */
    int fd;
    int64_t file_size;
};

static void pic_clear(struct pic *pic) {
    free(pic->data);
    *pic = (struct pic){0};
}

static void snd_clear(struct snd *snd) {
    free(snd->samples);
    *snd = (struct snd){0};
}

static void track_clear(struct track *t) {
    if (t->ex) AMediaExtractor_delete(t->ex);
    if (t->codec) {
        AMediaCodec_stop(t->codec);
        AMediaCodec_delete(t->codec);
    }
    pic_clear(&t->pic);
    pic_clear(&t->cur_pic);
    snd_clear(&t->snd);
    snd_clear(&t->cur_snd);
    *t = (struct track){0};
}

void hushroom_video_android_free(struct hushroom_video_android *video) {
    if (!video) return;
    track_clear(&video->video);
    track_clear(&video->audio);
    free(video->scaled);
    if (video->fd >= 0) close(video->fd);
    free(video);
}

/* ── Format helpers ─────────────────────────────────────────────────────── */

static int format_int(AMediaFormat *format, const char *key, int fallback) {
    int32_t value = 0;
    return AMediaFormat_getInt32(format, key, &value) ? (int)value : fallback;
}

static int64_t format_int64(AMediaFormat *format, const char *key, int64_t fallback) {
    int64_t value = 0;
    return AMediaFormat_getInt64(format, key, &value) ? value : fallback;
}

static int normalize_rotation(int degrees) {
    int r = ((degrees % 360) + 360) % 360;
    if (r == 90 || r == 180 || r == 270) return r;
    return 0;
}

/* The display crop as inclusive left, top, right, bottom; false when the
 * format has none. Codecs report it either as a "crop" buffer of four int32s
 * or as the four crop-* integer keys. */
static int format_crop(AMediaFormat *format, int *l, int *t, int *r, int *b) {
    void *data = NULL;
    size_t size = 0;
    if (AMediaFormat_getBuffer(format, KEY_DISPLAY_CROP, &data, &size) && data &&
        size >= 4 * sizeof(int32_t)) {
        int32_t rect[4];
        memcpy(rect, data, sizeof rect);
        *l = rect[0];
        *t = rect[1];
        *r = rect[2];
        *b = rect[3];
        return 1;
    }
    int32_t left = 0, top = 0, right = 0, bottom = 0;
    if (AMediaFormat_getInt32(format, KEY_CROP_LEFT, &left) &&
        AMediaFormat_getInt32(format, KEY_CROP_TOP, &top) &&
        AMediaFormat_getInt32(format, KEY_CROP_RIGHT, &right) &&
        AMediaFormat_getInt32(format, KEY_CROP_BOTTOM, &bottom)) {
        *l = left;
        *t = top;
        *r = right;
        *b = bottom;
        return 1;
    }
    return 0;
}

static const char *format_mime(AMediaFormat *format, char *out, size_t size) {
    const char *mime = NULL;
    if (!AMediaFormat_getString(format, AMEDIAFORMAT_KEY_MIME, &mime) || !mime) {
        return NULL;
    }
    snprintf(out, size, "%s", mime);
    return out;
}

/* Reads the codec's output format into the track: geometry for video,
 * sample layout for sound. */
static void read_output_format(struct track *t) {
    AMediaFormat *format = AMediaCodec_getOutputFormat(t->codec);
    if (!format) return;
    if (t->kind == TRACK_VIDEO) {
        t->out_w = format_int(format, AMEDIAFORMAT_KEY_WIDTH, 0);
        t->out_h = format_int(format, AMEDIAFORMAT_KEY_HEIGHT, 0);
        t->color_format = format_int(format, AMEDIAFORMAT_KEY_COLOR_FORMAT, 0);
        int raw_stride = format_int(format, AMEDIAFORMAT_KEY_STRIDE, t->out_w);
        t->stride[0] = raw_stride > 0 ? raw_stride : t->out_w;
        /* One stride key covers the planes; I420 chroma is half-width, rounded
         * up so an odd width still holds every chroma sample. */
        t->stride[1] = (t->stride[0] + 1) / 2;
        t->stride[2] = (t->stride[0] + 1) / 2;
        int raw_slice = format_int(format, KEY_SLICE_HEIGHT, t->out_h);
        t->slice_h = raw_slice > 0 ? raw_slice : t->out_h;
        t->have_crop = format_crop(
            format, &t->crop_l, &t->crop_t, &t->crop_r, &t->crop_b);
        int rot = format_int(format, KEY_ROTATION, -1);
        if (rot >= 0) {
            t->rotation = normalize_rotation(rot);
        }
        /* COLOR_RANGE_*: limited is 1, full is 2; absent defaults limited. */
        t->full_range = format_int(format, KEY_COLOR_RANGE, 1) == 2;
        /* COLOR_STANDARD_*: BT709 is 1, the BT601 variants are 2 and up;
         * absent (-1) leaves the resolution heuristic to copy_picture. */
        int standard = format_int(format, KEY_COLOR_STANDARD, -1);
        t->bt709 = standard == 1 ? 1 : (standard < 0 ? -1 : 0);
    } else {
        t->rate = format_int(format, AMEDIAFORMAT_KEY_SAMPLE_RATE, 0);
        t->channels = format_int(format, AMEDIAFORMAT_KEY_CHANNEL_COUNT, 0);
        t->pcm_encoding = format_int(format, KEY_PCM_ENCODING, 2);
        t->bits_per_sample = format_int(format, KEY_BITS_PER_SAMPLE, 16);
    }
    AMediaFormat_delete(format);
}

/* ── Opening ────────────────────────────────────────────────────────────── */

/* Points an extractor at the file: by path when the platform takes it, else
 * by the shared fd. */
static int extractor_source(AMediaExtractor *ex, const char *path, int fd,
                            int64_t size) {
    if (AMediaExtractor_setDataSource(ex, path) == AMEDIA_OK) return 0;
    return fd >= 0 &&
                   AMediaExtractor_setDataSourceFd(ex, fd, 0, (off64_t)size) == AMEDIA_OK
               ? 0
               : -1;
}

/* Finds the first video and first audio track index. */
static void pick_tracks(AMediaExtractor *ex, int *video_index, int *audio_index) {
    *video_index = -1;
    *audio_index = -1;
    size_t count = AMediaExtractor_getTrackCount(ex);
    for (size_t i = 0; i < count; i++) {
        AMediaFormat *format = AMediaExtractor_getTrackFormat(ex, i);
        if (!format) continue;
        char mime[128];
        const char *kind = format_mime(format, mime, sizeof mime);
        if (kind) {
            if (*video_index < 0 && strncmp(kind, "video/", 6) == 0) {
                *video_index = (int)i;
            } else if (*audio_index < 0 && strncmp(kind, "audio/", 6) == 0) {
                *audio_index = (int)i;
            }
        }
        AMediaFormat_delete(format);
        if (*video_index >= 0 && *audio_index >= 0) break;
    }
}

/* Configures and starts the track's decoder, asking for `color_format` when
 * it's >= 0; NULL on failure, with nothing left allocated. */
static AMediaCodec *start_codec(AMediaExtractor *ex, int index, const char *mime,
                                int color_format) {
    AMediaFormat *format = AMediaExtractor_getTrackFormat(ex, (size_t)index);
    if (!format) return NULL;
    if (color_format >= 0) {
        AMediaFormat_setInt32(format, AMEDIAFORMAT_KEY_COLOR_FORMAT, color_format);
    }
    AMediaCodec *codec = AMediaCodec_createDecoderByType(mime);
    if (!codec) {
        AMediaFormat_delete(format);
        return NULL;
    }
    media_status_t status = AMediaCodec_configure(codec, format, NULL, NULL, 0);
    AMediaFormat_delete(format);
    if (status != AMEDIA_OK || AMediaCodec_start(codec) != AMEDIA_OK) {
        AMediaCodec_delete(codec);
        return NULL;
    }
    return codec;
}

/* Configures and starts one track's codec on its own extractor. On failure
 * the track stays zeroed and the caller still owns `ex`. */
static int open_track(struct track *t, AMediaExtractor *ex, int index, int kind) {
    AMediaFormat *format = AMediaExtractor_getTrackFormat(ex, (size_t)index);
    if (!format) return -1;
    char mime[128];
    if (!format_mime(format, mime, sizeof mime)) {
        AMediaFormat_delete(format);
        return -1;
    }
    int initial_rotation = 0;
    if (kind == TRACK_VIDEO) {
        initial_rotation = normalize_rotation(format_int(format, KEY_ROTATION, 0));
    }
    AMediaFormat_delete(format);
    AMediaCodec *codec = NULL;
    if (kind == TRACK_VIDEO) {
        for (size_t i = 0;
             i < sizeof VIDEO_COLOR_FORMATS / sizeof VIDEO_COLOR_FORMATS[0] && !codec;
             i++) {
            codec = start_codec(ex, index, mime, VIDEO_COLOR_FORMATS[i]);
        }
    } else {
        codec = start_codec(ex, index, mime, -1);
    }
    if (!codec) return -1;
    t->ex = ex;
    t->codec = codec;
    t->kind = kind;
    t->track_index = index;
    t->rotation = initial_rotation;
    AMediaExtractor_selectTrack(ex, (size_t)index);
    read_output_format(t);
    return 0;
}

struct hushroom_video_android *hushroom_video_android_open(const char *path, int sound,
                                                           struct hushroom_video_android_info *info) {
    memset(info, 0, sizeof *info);
    info->duration_ms = -1;

    /* Probe with one extractor to find the tracks and the container's claims;
     * each playing track then gets its own extractor so positions never
     * tangle. */
    AMediaExtractor *probe = AMediaExtractor_new();
    if (!probe) return NULL;
    int fd = -1;
    int64_t file_size = -1;
    if (AMediaExtractor_setDataSource(probe, path) != AMEDIA_OK) {
        fd = open(path, O_RDONLY);
        if (fd < 0) {
            AMediaExtractor_delete(probe);
            return NULL;
        }
        struct stat st;
        if (fstat(fd, &st) != 0 || st.st_size < 0) {
            close(fd);
            AMediaExtractor_delete(probe);
            return NULL;
        }
        file_size = st.st_size;
        if (AMediaExtractor_setDataSourceFd(probe, fd, 0, (off64_t)file_size) != AMEDIA_OK) {
            close(fd);
            AMediaExtractor_delete(probe);
            return NULL;
        }
    } else {
        struct stat st;
        if (stat(path, &st) == 0 && st.st_size >= 0) file_size = st.st_size;
    }
    int video_index = -1, audio_index = -1;
    pick_tracks(probe, &video_index, &audio_index);
    int64_t duration_us = -1;
    for (int i = 0; i < 2 && duration_us < 0; i++) {
        int index = i == 0 ? video_index : audio_index;
        if (index < 0) continue;
        AMediaFormat *format = AMediaExtractor_getTrackFormat(probe, (size_t)index);
        if (format) {
            duration_us = format_int64(format, AMEDIAFORMAT_KEY_DURATION, -1);
            AMediaFormat_delete(format);
        }
    }
    /* The container's display size (accounting for inclusive crop and rotation)
     * and sound layout. */
    if (video_index >= 0) {
        AMediaFormat *format = AMediaExtractor_getTrackFormat(probe, (size_t)video_index);
        if (format) {
            int w = format_int(format, AMEDIAFORMAT_KEY_WIDTH, 0);
            int h = format_int(format, AMEDIAFORMAT_KEY_HEIGHT, 0);
            int cl = 0, ct = 0, cr = 0, cb = 0;
            if (w > 0 && h > 0 && format_crop(format, &cl, &ct, &cr, &cb)) {
                if (cl >= 0 && ct >= 0 && cr >= cl && cb >= ct && cr < w && cb < h) {
                    w = cr - cl + 1;
                    h = cb - ct + 1;
                }
            }
            if (w < 0 || w > MAX_SIDE) w = 0;
            if (h < 0 || h > MAX_SIDE) h = 0;
            int rot = normalize_rotation(format_int(format, KEY_ROTATION, 0));
            if (rot == 90 || rot == 270) {
                info->width = h;
                info->height = w;
            } else {
                info->width = w;
                info->height = h;
            }
            AMediaFormat_delete(format);
        }
    }
    if (sound && audio_index >= 0) {
        AMediaFormat *format = AMediaExtractor_getTrackFormat(probe, (size_t)audio_index);
        if (format) {
            int sr = format_int(format, AMEDIAFORMAT_KEY_SAMPLE_RATE, 0);
            int ch = format_int(format, AMEDIAFORMAT_KEY_CHANNEL_COUNT, 0);
            info->sample_rate = sr > 0 ? sr : 0;
            info->channels = ch > 0 && ch <= 16 ? ch : 0;
            AMediaFormat_delete(format);
        }
    }
    AMediaExtractor_delete(probe);
    info->duration_ms = duration_us >= 0 ? duration_us / 1000 : -1;

    struct hushroom_video_android *video = calloc(1, sizeof *video);
    if (!video) {
        if (fd >= 0) close(fd);
        return NULL;
    }
    video->fd = fd;
    video->file_size = file_size;

    int opened = 0;
    if (video_index >= 0) {
        AMediaExtractor *ex = AMediaExtractor_new();
        if (ex && extractor_source(ex, path, fd, file_size) == 0 &&
            open_track(&video->video, ex, video_index, TRACK_VIDEO) == 0) {
            opened++;
        } else {
            if (ex) AMediaExtractor_delete(ex);
        }
    }
    if (sound && audio_index >= 0) {
        AMediaExtractor *ex = AMediaExtractor_new();
        if (ex && extractor_source(ex, path, fd, file_size) == 0 &&
            open_track(&video->audio, ex, audio_index, TRACK_AUDIO) == 0) {
            opened++;
        } else {
            if (ex) AMediaExtractor_delete(ex);
        }
    }
    /* A file with neither a playable picture nor (asked-for) sound is nothing
     * Hushroom can play; an audio-only file plays as sound alone. */
    if (opened == 0 || (video->video.kind == TRACK_NONE && video->audio.kind == TRACK_NONE)) {
        hushroom_video_android_free(video);
        return NULL;
    }
    return video;
}

/* ── Decode pump ────────────────────────────────────────────────────────── */

/* Hands the codec input buffers until its queue is full or the file ends.
 * Returns 1 when anything was fed, 0 when the queue was already full, -1 on
 * failure. */
static int feed_track(struct track *t) {
    if (t->kind == TRACK_NONE || !t->codec || t->eos_fed || t->dead) return 0;
    int fed = 0;
    for (;;) {
        ssize_t index = AMediaCodec_dequeueInputBuffer(t->codec, 0);
        if (index < 0) break;
        size_t capacity = 0;
        uint8_t *buffer = AMediaCodec_getInputBuffer(t->codec, (size_t)index, &capacity);
        if (!buffer) {
            t->dead = 1;
            return -1;
        }
        ssize_t got = AMediaExtractor_readSampleData(t->ex, buffer, capacity);
        if (got < 0) got = 0;
        int64_t pts = AMediaExtractor_getSampleTime(t->ex);
        uint32_t flags = AMediaExtractor_getSampleFlags(t->ex);
        int advance = AMediaExtractor_advance(t->ex);
        if (flags & AMEDIAEXTRACTOR_SAMPLE_FLAG_ENCRYPTED) {
            t->dead = 1;
            return -1;
        }
        if (!advance) {
            flags |= AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM;
            t->eos_fed = 1;
        }
        if (AMediaCodec_queueInputBuffer(t->codec, (size_t)index, 0, (size_t)got,
                                         pts < 0 ? 0 : (uint64_t)pts, flags) != AMEDIA_OK) {
            t->dead = 1;
            return -1;
        }
        fed = 1;
        if (t->eos_fed) break;
    }
    return fed;
}

/* Unpacks, crops, and rotates one decoded video buffer into tight I420 via
 * libyuv. Returns 0 on success, -1 on failure, -2 when the color format isn't
 * one Hushroom shows. */
static int copy_picture(struct track *t, const uint8_t *buffer, size_t capacity,
                        int64_t pts_us) {
    if (t->color_format != COLOR_YUV420_PLANAR && t->color_format != COLOR_YUV420_SEMIPLANAR) {
        return -2;
    }
    int yw = t->out_w;
    int yh = t->slice_h >= t->out_h ? t->slice_h : t->out_h;
    if (yw <= 0 || t->out_h <= 0 || yh <= 0 || yw > MAX_SIDE || yh > MAX_SIDE) {
        return -1;
    }
    int cw = (yw + 1) / 2;
    int ch = (yh + 1) / 2;

    int y_stride = t->stride[0] > 0 ? t->stride[0] : yw;
    if (y_stride < yw || y_stride > MAX_SIDE * 4) return -1;
    size_t y_size = (size_t)y_stride * (size_t)yh;

    if (t->color_format == COLOR_YUV420_SEMIPLANAR) {
        /* NV12: interleaved U, V pairs — each chroma row needs 2 * cw bytes. */
        if ((size_t)y_stride < 2 * (size_t)cw) return -1;
        size_t needed = y_size + (size_t)(ch - 1) * (size_t)y_stride + 2 * (size_t)cw;
        if (needed > capacity) return -1;
    } else {
        int c_stride = t->stride[1] > 0 ? t->stride[1] : cw;
        if (c_stride < cw || c_stride > MAX_SIDE * 4) return -1;
        size_t c_plane = (size_t)c_stride * (size_t)ch;
        size_t needed = y_size + c_plane + (size_t)(ch - 1) * (size_t)c_stride + (size_t)cw;
        if (needed > capacity) return -1;
    }

    if (t->bt709 < 0) {
        /* Broadcast split when the codec omitted COLOR_STANDARD: HD+ is BT.709. */
        t->bt709 = (yw >= 1280 || t->out_h >= 720) ? 1 : 0;
    }

    /* Inclusive crop rect within the coded frame, aligned to 4:2:0 pairs. */
    int cl = 0, ct = 0, cr = t->out_w - 1, cb = t->out_h - 1;
    if (t->have_crop) {
        int l = t->crop_l < 0 ? 0 : (t->crop_l >= t->out_w ? t->out_w - 1 : t->crop_l);
        int top = t->crop_t < 0 ? 0 : (t->crop_t >= t->out_h ? t->out_h - 1 : t->crop_t);
        int r = t->crop_r < 0 ? 0 : (t->crop_r >= t->out_w ? t->out_w - 1 : t->crop_r);
        int b = t->crop_b < 0 ? 0 : (t->crop_b >= t->out_h ? t->out_h - 1 : t->crop_b);
        if (r >= l && b >= top) {
            cl = l & ~1;
            ct = top & ~1;
            cr = r;
            cb = b;
        }
    }
    int src_w = cr - cl + 1;
    int src_h = cb - ct + 1;
    if (src_w <= 0 || src_h <= 0) return -1;

    enum RotationMode mode = kRotate0;
    if (t->rotation == 90) mode = kRotate90;
    else if (t->rotation == 180) mode = kRotate180;
    else if (t->rotation == 270) mode = kRotate270;

    int dst_w = (mode == kRotate90 || mode == kRotate270) ? src_h : src_w;
    int dst_h = (mode == kRotate90 || mode == kRotate270) ? src_w : src_h;
    int dst_cw = (dst_w + 1) / 2;
    int dst_ch = (dst_h + 1) / 2;
    size_t luma_len = (size_t)dst_w * (size_t)dst_h;
    size_t chroma_len = (size_t)dst_cw * (size_t)dst_ch;
    size_t total_len = luma_len + 2 * chroma_len;

    uint8_t *data = malloc(total_len);
    if (!data) return -1;
    uint8_t *dst_y = data;
    uint8_t *dst_u = dst_y + luma_len;
    uint8_t *dst_v = dst_u + chroma_len;

    const uint8_t *src_y = buffer + (size_t)ct * (size_t)y_stride + (size_t)cl;
    int rc;
    if (t->color_format == COLOR_YUV420_SEMIPLANAR) {
        const uint8_t *src_uv =
            buffer + y_size + (size_t)(ct / 2) * (size_t)y_stride + (size_t)cl;
        rc = NV12ToI420Rotate(src_y, y_stride, src_uv, y_stride,
                              dst_y, dst_w, dst_u, dst_cw, dst_v, dst_cw,
                              src_w, src_h, mode);
    } else {
        int c_stride = t->stride[1] > 0 ? t->stride[1] : cw;
        size_t c_plane = (size_t)c_stride * (size_t)ch;
        const uint8_t *src_u =
            buffer + y_size + (size_t)(ct / 2) * (size_t)c_stride + (size_t)(cl / 2);
        const uint8_t *src_v =
            buffer + y_size + c_plane + (size_t)(ct / 2) * (size_t)c_stride + (size_t)(cl / 2);
        rc = I420Rotate(src_y, y_stride, src_u, c_stride, src_v, c_stride,
                        dst_y, dst_w, dst_u, dst_cw, dst_v, dst_cw,
                        src_w, src_h, mode);
    }
    if (rc != 0) {
        free(data);
        return -1;
    }

    pic_clear(&t->pic);
    t->pic.w = dst_w;
    t->pic.h = dst_h;
    t->pic.full_range = t->full_range;
    t->pic.bt709 = t->bt709;
    t->pic.data = data;
    t->pic.len = total_len;
    t->pic.pts_ms = pts_us / 1000;
    t->have_pic = 1;
    return 0;
}

/* Converts one decoded PCM buffer to interleaved f32 and holds it as the
 * track's pending sound. Uses memcpy for unaligned-safe reads when a codec
 * reports a non-zero buffer offset. */
static int copy_sound(struct track *t, const uint8_t *buffer, size_t size,
                      int64_t pts_us) {
    int channels = t->channels > 0 ? t->channels : 2;
    if (channels <= 0 || channels > 16) return -1;
    /* pcm_encoding follows AudioFormat: 2 is 16-bit PCM, 3 is 8-bit, 4 is
     * float; bits_per_sample disambiguates 32-bit ints from floats. */
    int bytes;
    int is_float = 0;
    if (t->bits_per_sample == 32 && (t->pcm_encoding == 4 || t->pcm_encoding == 5)) {
        bytes = 4;
        is_float = 1;
    } else if (t->bits_per_sample == 32 || t->pcm_encoding == 22) {
        bytes = 4;
    } else if (t->bits_per_sample == 8 || t->pcm_encoding == 3) {
        bytes = 1;
    } else {
        bytes = 2;
    }
    size_t frame_bytes = (size_t)bytes * (size_t)channels;
    if (frame_bytes == 0) return -1;
    size_t frames = size / frame_bytes;
    if (frames == 0) return 0;
    size_t count = frames * (size_t)channels;
    if (count > SIZE_MAX / sizeof(float)) return -1;
    float *samples = malloc(count * sizeof(float));
    if (!samples) return -1;
    if (is_float) {
        memcpy(samples, buffer, count * sizeof(float));
    } else if (bytes == 4) {
        for (size_t i = 0; i < count; i++) {
            int32_t s;
            memcpy(&s, buffer + i * 4, sizeof s);
            samples[i] = (float)s / 2147483648.0f;
        }
    } else if (bytes == 2) {
        for (size_t i = 0; i < count; i++) {
            int16_t s;
            memcpy(&s, buffer + i * 2, sizeof s);
            samples[i] = (float)s / 32768.0f;
        }
    } else {
        for (size_t i = 0; i < count; i++) {
            samples[i] = ((float)buffer[i] - 128.0f) / 128.0f;
        }
    }
    snd_clear(&t->snd);
    t->snd.pts_ms = pts_us / 1000;
    t->snd.rate = t->rate;
    t->snd.channels = channels;
    t->snd.frames = frames;
    t->snd.samples = samples;
    t->have_snd = 1;
    return 1;
}

/* Drains one decoded output buffer from the codec. Returns 1 when an output
 * was taken, 0 when none is ready, -2 for a picture layout Hushroom doesn't
 * show. */
static int drain_track(struct track *t) {
    if (t->kind == TRACK_NONE || !t->codec || t->dead) return 0;
    for (;;) {
        AMediaCodecBufferInfo info;
        ssize_t index = AMediaCodec_dequeueOutputBuffer(t->codec, &info, 0);
        if (index == AMEDIACODEC_INFO_OUTPUT_FORMAT_CHANGED) {
            read_output_format(t);
            continue;
        }
        if (index == AMEDIACODEC_INFO_OUTPUT_BUFFERS_CHANGED) continue;
        if (index < 0) return 0;
        if (info.flags & AMEDIACODEC_BUFFER_FLAG_CODEC_CONFIG) {
            AMediaCodec_releaseOutputBuffer(t->codec, (size_t)index, false);
            continue;
        }
        if (info.flags & AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM) {
            t->eos_out = 1;
            AMediaCodec_releaseOutputBuffer(t->codec, (size_t)index, false);
            return 1;
        }
        size_t capacity = 0;
        uint8_t *buffer = AMediaCodec_getOutputBuffer(t->codec, (size_t)index, &capacity);
        if (buffer && info.size > 0 && info.offset >= 0 &&
            (size_t)info.offset <= capacity &&
            (size_t)info.size <= capacity - (size_t)info.offset) {
            const uint8_t *payload = buffer + (size_t)info.offset;
            size_t avail = capacity - (size_t)info.offset;
            if (t->kind == TRACK_VIDEO) {
                int copied = copy_picture(t, payload, avail, info.presentationTimeUs);
                if (copied == -2) {
                    AMediaCodec_releaseOutputBuffer(t->codec, (size_t)index, false);
                    t->dead = 2;
                    return -2;
                }
            } else {
                copy_sound(t, payload, (size_t)info.size, info.presentationTimeUs);
            }
        }
        AMediaCodec_releaseOutputBuffer(t->codec, (size_t)index, false);
        return 1;
    }
}

static int track_done(const struct track *t) {
    return t->kind == TRACK_NONE || t->eos_out || t->dead;
}

/* Decodes up to the next picture or sound, in the order the file has them,
 * with when it plays in milliseconds. Mirrors video.c: a pending picture is
 * handed out before pending sound, and with `pictures` clear only sound
 * comes — the video track is left unfed, its samples effectively held. */
int hushroom_video_android_next(struct hushroom_video_android *video, int64_t *time_ms,
                                int pictures) {
    struct track *vd = &video->video;
    struct track *ad = &video->audio;
    int stall = 0;
    for (;;) {
        if (pictures && vd->have_pic) {
            pic_clear(&vd->cur_pic);
            vd->cur_pic = vd->pic;
            vd->pic = (struct pic){0};
            vd->have_cur_pic = 1;
            vd->have_pic = 0;
            *time_ms = vd->cur_pic.pts_ms;
            return PICTURE;
        }
        if (ad->have_snd) {
            snd_clear(&ad->cur_snd);
            ad->cur_snd = ad->snd;
            ad->snd = (struct snd){0};
            ad->have_cur_snd = 1;
            ad->have_snd = 0;
            *time_ms = ad->cur_snd.pts_ms;
            return SOUND;
        }
        /* A dead video track fails only picture reads, as video.c's does:
         * sound reads hold the pictures, they don't decode them. */
        if (pictures && vd->dead == 2) return UNSUPPORTED;
        if ((pictures && vd->dead) || ad->dead) return FAILED;

        int progress = 0;
        if (pictures) {
            int fed = feed_track(vd);
            int drained = drain_track(vd);
            if (drained == -2) return UNSUPPORTED;
            if (fed < 0 || drained < 0) return FAILED;
            progress |= fed | (drained > 0);
        }
        {
            int fed = feed_track(ad);
            int drained = drain_track(ad);
            if (fed < 0 || drained < 0) return FAILED;
            progress |= fed | (drained > 0);
        }
        if (vd->have_pic || ad->have_snd) continue;

        int v_done = track_done(vd);
        int a_done = track_done(ad);
        /* Without `pictures` the video track is never pumped, so it never
         * reports done on its own; video.c's contract is that sound-only
         * reads end in HELD, never END — the caller decides. */
        if (pictures && v_done && a_done) return END;
        if (!pictures && a_done) {
            /* The sound is drained: with pictures still held they come when
             * the caller asks, and a sound-only file's caller reads HELD as
             * its end. Either way the caller decides, not the decoder. */
            return HELD;
        }
        if (!progress) {
            /* A decoder mid-GOP or mid-packet produces nothing for a few
             * polls; yield and keep going, but don't wait forever on a
             * wedged codec. */
            if (++stall > STALL_LIMIT) return FAILED;
            usleep(2000);
        } else {
            stall = 0;
        }
    }
}

/* Writes the picture last returned by next() into `rgba` at `width` by
 * `height` via libyuv's NEON scaler and BT.601/709 YUV->RGBA matrix. */
int hushroom_video_android_picture(struct hushroom_video_android *video,
                                   unsigned char *rgba, int width, int height) {
    const struct pic *pic = &video->video.cur_pic;
    if (!video->video.have_cur_pic || !pic->data || width <= 0 || height <= 0 ||
        width > MAX_SIDE || height > MAX_SIDE) {
        return FAILED;
    }

    int src_cw = (pic->w + 1) / 2;
    int src_ch = (pic->h + 1) / 2;
    const uint8_t *y = pic->data;
    const uint8_t *u = y + (size_t)pic->w * (size_t)pic->h;
    const uint8_t *v = u + (size_t)src_cw * (size_t)src_ch;
    int y_stride = pic->w;
    int u_stride = src_cw;
    int v_stride = src_cw;

    if (width != pic->w || height != pic->h) {
        int dst_cw = (width + 1) / 2;
        int dst_ch = (height + 1) / 2;
        size_t luma = (size_t)width * (size_t)height;
        size_t chroma = (size_t)dst_cw * (size_t)dst_ch;
        size_t need = luma + 2 * chroma;
        if (video->scaled_size < need) {
            uint8_t *grown = realloc(video->scaled, need);
            if (!grown) return FAILED;
            video->scaled = grown;
            video->scaled_size = need;
        }
        uint8_t *sy = video->scaled;
        uint8_t *su = sy + luma;
        uint8_t *sv = su + chroma;
        enum FilterMode filter =
            (width < pic->w || height < pic->h) ? kFilterBox : kFilterBilinear;
        if (I420Scale(y, y_stride, u, u_stride, v, v_stride, pic->w, pic->h,
                      sy, width, su, dst_cw, sv, dst_cw, width, height, filter) != 0) {
            return FAILED;
        }
        y = sy;
        u = su;
        v = sv;
        y_stride = width;
        u_stride = dst_cw;
        v_stride = dst_cw;
    }

    const struct YuvConstants *matrix =
        pic->bt709 ? (pic->full_range ? &kYvuF709Constants : &kYvuH709Constants)
                   : (pic->full_range ? &kYvuJPEGConstants : &kYvuI601Constants);
    /* libyuv's ABGR is R, G, B, A in memory: its ARGB with U and V swapped. */
    if (I420ToARGBMatrix(y, y_stride, v, v_stride, u, u_stride,
                         rgba, width * 4, matrix, width, height) != 0) {
        return FAILED;
    }
    return 0;
}

/* The sound next() last handed out. */
const float *hushroom_video_android_sound(const struct hushroom_video_android *video,
                                          int *frames, int *rate, int *channels) {
    const struct snd *snd = &video->audio.cur_snd;
    if (!video->audio.have_cur_snd || !snd->samples) {
        *frames = 0;
        *rate = 0;
        *channels = 0;
        return NULL;
    }
    *frames = (int)snd->frames;
    *rate = snd->rate;
    *channels = snd->channels;
    return snd->samples;
}

int hushroom_video_android_seek(struct hushroom_video_android *video, int64_t time_ms) {
    struct track *tracks[2] = {&video->video, &video->audio};
    for (int i = 0; i < 2; i++) {
        struct track *t = tracks[i];
        if (t->kind == TRACK_NONE || !t->ex || !t->codec) continue;
        /* The NDK offers no unqualified CLOSEST; CLOSEST_SYNC lands audio on
         * the nearest sample anyway, audio frames all being sync points. */
        AMediaExtractor_seekTo(t->ex, time_ms * 1000, AMEDIAEXTRACTOR_SEEK_CLOSEST_SYNC);
        AMediaCodec_flush(t->codec);
        t->eos_fed = 0;
        t->eos_out = 0;
        t->dead = 0;
        t->have_pic = 0;
        t->have_snd = 0;
        pic_clear(&t->pic);
        pic_clear(&t->cur_pic);
        t->have_cur_pic = 0;
        snd_clear(&t->snd);
        snd_clear(&t->cur_snd);
        t->have_cur_snd = 0;
        read_output_format(t);
    }
    return 0;
}
