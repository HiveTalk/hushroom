/* Video and sound files on Android: MediaExtractor demuxes and MediaCodec
 * decodes, one extractor and codec per track so their positions never tangle.
 * The file is a complete local tempfile — Cordn media decrypts fully before
 * playback — so the decoder reads a path, not a stream. Mirrors video.c's
 * hushroom_video_* contract for video.rs's Android backend: pictures come out
 * as YUV planes the caller scales to RGBA, sound as interleaved floats. */
#include <android/log.h>
#include <fcntl.h>
#include <math.h>
#include <media/NdkMediaCodec.h>
#include <media/NdkMediaExtractor.h>
#include <media/NdkMediaFormat.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

/* What hushroom_video_android_next returns; video.c's values. */
enum { END = 0, PICTURE = 1, SOUND = 2, HELD = 3, FAILED = -1, UNSUPPORTED = -2 };

enum { TRACK_NONE = 0, TRACK_VIDEO = 1, TRACK_AUDIO = 2 };

/* COLOR_FormatYUV420* as AOSP's codec.h defines them; the NDK headers don't
 * export the constants. */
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

/* A decoded picture's planes, copied out of the codec buffer tightly:
 * Y then chroma, rows back to back. `w`/`h` are the coded size; the crop
 * rect, when the format gave one, is the part that shows. */
struct pic {
    int w, h;
    int crop_l, crop_t, crop_r, crop_b;
    int color; /* COLOR_YUV420_PLANAR or COLOR_YUV420_SEMIPLANAR */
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

/* The display crop as left, top, right, bottom; false when the format has
 * none. Codecs report it either as a "crop" buffer of four int32s or as the
 * four crop-* integer keys. */
static int format_crop(AMediaFormat *format, int *l, int *t, int *r, int *b) {
    void *data = NULL;
    size_t size = 0;
    if (AMediaFormat_getBuffer(format, KEY_DISPLAY_CROP, &data, &size) && data &&
        size >= 4 * sizeof(int32_t)) {
        const int32_t *rect = data;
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
        t->stride[0] = format_int(format, AMEDIAFORMAT_KEY_STRIDE, t->out_w);
        /* One stride key covers the planes; 4:2:0 chroma is half-width. */
        t->stride[1] = t->stride[0] / 2;
        t->stride[2] = t->stride[0] / 2;
        t->slice_h = format_int(format, KEY_SLICE_HEIGHT, t->out_h);
        t->have_crop = format_crop(
            format, &t->crop_l, &t->crop_t, &t->crop_r, &t->crop_b);
        /* COLOR_RANGE_*: limited is 1, full is 2; absent defaults limited. */
        t->full_range = format_int(format, KEY_COLOR_RANGE, 1) == 2;
        /* COLOR_STANDARD_*: BT709 is 1, the BT601 variants are 2 and up;
         * absent (-1) leaves the resolution heuristic to copy_picture. */
        int standard = format_int(format, KEY_COLOR_STANDARD, -1);
        t->bt709 = standard == 1 ? 1 : (standard < 0 ? -1 : 0);
        __android_log_print(ANDROID_LOG_INFO, "hushroom-video",
                            "video out %dx%d color=0x%x stride=%d slice=%d "
                            "crop=%d range=%d std=%d",
                            t->out_w, t->out_h, t->color_format, t->stride[0],
                            t->slice_h, t->have_crop, (int)t->full_range,
                            standard);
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
        if (fstat(fd, &st) != 0) {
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
        if (stat(path, &st) == 0) file_size = st.st_size;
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
    /* The container's claims for the report: coded size and sound layout. */
    if (video_index >= 0) {
        AMediaFormat *format = AMediaExtractor_getTrackFormat(probe, (size_t)video_index);
        if (format) {
            info->width = format_int(format, AMEDIAFORMAT_KEY_WIDTH, 0);
            info->height = format_int(format, AMEDIAFORMAT_KEY_HEIGHT, 0);
            AMediaFormat_delete(format);
        }
    }
    if (sound && audio_index >= 0) {
        AMediaFormat *format = AMediaExtractor_getTrackFormat(probe, (size_t)audio_index);
        if (format) {
            info->sample_rate = format_int(format, AMEDIAFORMAT_KEY_SAMPLE_RATE, 0);
            info->channels = format_int(format, AMEDIAFORMAT_KEY_CHANNEL_COUNT, 0);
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

/* Chroma plane geometry for 4:2:0 from the coded size. */
static void plane_dims(const struct track *t, int *yw, int *yh, int *cw, int *ch) {
    *yw = t->out_w;
    *yh = t->slice_h > 0 ? t->slice_h : t->out_h;
    *cw = (*yw + 1) / 2;
    *ch = (*yh + 1) / 2;
}

/* Copies one decoded video buffer's planes out tightly. Returns 0 on success,
 * -1 on failure, -2 when the color format isn't one Hushroom shows. */
static int copy_picture(struct track *t, const uint8_t *buffer, size_t capacity,
                        int64_t pts_us) {
    if (t->color_format != COLOR_YUV420_PLANAR && t->color_format != COLOR_YUV420_SEMIPLANAR) {
        return -2;
    }
    int yw, yh, cw, ch;
    plane_dims(t, &yw, &yh, &cw, &ch);
    if (yw <= 0 || yh <= 0 || yw > MAX_SIDE || yh > MAX_SIDE) return -1;
    if (t->bt709 < 0) {
        /* The codec didn't say: HD and up is BT.709, smaller BT.601, the
         * split broadcast practice uses. */
        t->bt709 = (yw >= 1280 || yh >= 720) ? 1 : 0;
    }
    size_t y_rows = (size_t)yh;
    size_t y_size = (size_t)t->stride[0] * y_rows;
    /* Chroma rows: half the luma height for 4:2:0. */
    size_t c_rows = (size_t)((yh + 1) / 2);
    /* The buffer must hold every plane at its stride. */
    size_t needed;
    if (t->color_format == COLOR_YUV420_SEMIPLANAR) {
        needed = y_size + ((size_t)t->stride[0] + (size_t)(t->stride[0] & 1)) * c_rows;
    } else {
        needed = y_size + (size_t)t->stride[1] * c_rows + (size_t)t->stride[2] * c_rows;
    }
    if (needed > capacity) return -1;

    /* Tight copy: each row's coded width, rows packed. */
    size_t tight_y = (size_t)yw * y_rows;
    uint8_t *data;
    uint8_t *c_out;
    size_t tight_c;
    if (t->color_format == COLOR_YUV420_SEMIPLANAR) {
        /* Interleaved VU: two bytes per chroma pair, so an odd luma width
         * rounds the row up to whole pairs. */
        int cv = yw + (yw & 1);
        tight_c = (size_t)cv * c_rows;
        data = malloc(tight_y + tight_c);
        if (!data) return -1;
        c_out = data + tight_y;
        const uint8_t *c_in = buffer + y_size;
        for (size_t row = 0; row < c_rows; row++) {
            memcpy(c_out + row * (size_t)cv, c_in + row * (size_t)t->stride[0],
                   (size_t)cv);
        }
    } else {
        tight_c = 2 * (size_t)cw * c_rows;
        data = malloc(tight_y + tight_c);
        if (!data) return -1;
        c_out = data + tight_y;
        const uint8_t *u_in = buffer + y_size;
        const uint8_t *v_in = buffer + y_size + (size_t)t->stride[1] * c_rows;
        uint8_t *u_out = c_out;
        uint8_t *v_out = c_out + (size_t)cw * c_rows;
        for (size_t row = 0; row < c_rows; row++) {
            memcpy(u_out + row * (size_t)cw, u_in + row * (size_t)t->stride[1],
                   (size_t)cw);
            memcpy(v_out + row * (size_t)cw, v_in + row * (size_t)t->stride[2],
                   (size_t)cw);
        }
    }
    {
        uint8_t *y_out = data;
        const uint8_t *y_in = buffer;
        for (size_t row = 0; row < y_rows; row++) {
            memcpy(y_out + row * (size_t)yw, y_in + row * (size_t)t->stride[0],
                   (size_t)yw);
        }
    }
    pic_clear(&t->pic);
    t->pic.w = yw;
    t->pic.h = yh;
    t->pic.crop_l = t->have_crop ? t->crop_l : 0;
    t->pic.crop_t = t->have_crop ? t->crop_t : 0;
    t->pic.crop_r = t->have_crop ? t->crop_r : 0;
    t->pic.crop_b = t->have_crop ? t->crop_b : 0;
    t->pic.color = t->color_format;
    t->pic.full_range = t->full_range;
    t->pic.bt709 = t->bt709;
    t->pic.data = data;
    t->pic.len = tight_y + tight_c;
    t->pic.pts_ms = pts_us / 1000;
    t->have_pic = 1;
    return 0;
}

/* Converts one decoded PCM buffer to interleaved f32 and holds it as the
 * track's pending sound. */
static int copy_sound(struct track *t, const uint8_t *buffer, size_t capacity,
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
    size_t frames = capacity / frame_bytes;
    if (frames == 0) return 0;
    float *samples = malloc(frames * (size_t)channels * sizeof(float));
    if (!samples) return -1;
    size_t count = frames * (size_t)channels;
    if (is_float) {
        memcpy(samples, buffer, count * sizeof(float));
    } else if (bytes == 4) {
        const int32_t *in = (const int32_t *)buffer;
        for (size_t i = 0; i < count; i++) {
            samples[i] = (float)in[i] / 2147483648.0f;
        }
    } else if (bytes == 2) {
        const int16_t *in = (const int16_t *)buffer;
        for (size_t i = 0; i < count; i++) {
            samples[i] = (float)in[i] / 32768.0f;
        }
    } else {
        const uint8_t *in = buffer;
        for (size_t i = 0; i < count; i++) {
            samples[i] = ((float)in[i] - 128.0f) / 128.0f;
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
        if (buffer && info.size > 0) {
            if (t->kind == TRACK_VIDEO) {
                /* The buffer's real capacity bounds the plane math; info.size
                 * is the bytes this output wrote. */
                int copied = copy_picture(t, buffer, capacity, info.presentationTimeUs);
                if (copied == -2) {
                    AMediaCodec_releaseOutputBuffer(t->codec, (size_t)index, false);
                    t->dead = 2;
                    return -2;
                }
            } else {
                copy_sound(t, buffer, (size_t)info.size, info.presentationTimeUs);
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
 * `height`, scaling the YUV planes bilinearly into BT.601/709 RGB. */
int hushroom_video_android_picture(struct hushroom_video_android *video,
                                   unsigned char *rgba, int width, int height) {
    struct pic *pic = &video->video.cur_pic;
    if (!video->video.have_cur_pic || !pic->data || width <= 0 || height <= 0) return -1;

    /* The visible rect: the crop when the format gave one, else the frame. */
    int vis_l = 0, vis_t = 0, vis_r = pic->w, vis_b = pic->h;
    if (pic->crop_r > pic->crop_l && pic->crop_b > pic->crop_t) {
        vis_l = pic->crop_l;
        vis_t = pic->crop_t;
        vis_r = pic->crop_r;
        vis_b = pic->crop_b;
    }
    int vis_w = vis_r - vis_l;
    int vis_h = vis_b - vis_t;
    if (vis_w <= 0 || vis_h <= 0) return -1;

    int cw = (pic->w + 1) / 2;
    int ch = (pic->h + 1) / 2;
    /* Plane pointers into the tight copy. */
    const uint8_t *y_plane = pic->data;
    const uint8_t *c_plane = pic->data + (size_t)pic->w * pic->h;
    int planar = pic->color == COLOR_YUV420_PLANAR;
    const uint8_t *u_plane = planar ? c_plane : NULL;
    const uint8_t *v_plane = planar ? c_plane + (size_t)cw * ch : NULL;

    /* Studio-swing coefficients: Y' is (Y-16)*255/219 for limited range, and
     * chroma differences are (sample-128) on the 224-wide limited scale or
     * the 255-wide full scale. The tables are the standard BT.601/709 ones. */
    double y_mul, r_cr, g_cb, g_cr, b_cb;
    if (pic->full_range) {
        y_mul = 1.0;
        if (pic->bt709) {
            /* BT.709 full-range (JPEG-style) coefficients. */
            r_cr = 1.5748;
            g_cb = -0.1873;
            g_cr = -0.4681;
            b_cb = 1.8556;
        } else {
            r_cr = 1.402;
            g_cb = -0.344136;
            g_cr = -0.714136;
            b_cb = 1.772;
        }
    } else if (pic->bt709) {
        y_mul = 255.0 / 219.0;
        r_cr = 1.793;
        g_cb = -0.533;
        g_cr = -0.213;
        b_cb = 2.112;
    } else {
        y_mul = 255.0 / 219.0;
        r_cr = 1.596;
        g_cb = -0.392;
        g_cr = -0.813;
        b_cb = 2.017;
    }
    double y_sub = pic->full_range ? 0.0 : 16.0;

    for (int oy = 0; oy < height; oy++) {
        /* Source position in the visible rect, top-left convention. */
        double sy = (oy + 0.5) * vis_h / height - 0.5 + vis_t;
        int y0 = (int)floor(sy);
        double fy = sy - y0;
        if (y0 < 0) {
            y0 = 0;
            fy = 0;
        }
        if (y0 >= pic->h - 1) {
            y0 = pic->h > 1 ? pic->h - 2 : 0;
            fy = 0;
        }
        int y1 = y0 + 1 < pic->h ? y0 + 1 : y0;
        for (int ox = 0; ox < width; ox++) {
            double sx = (ox + 0.5) * vis_w / width - 0.5 + vis_l;
            int x0 = (int)floor(sx);
            double fx = sx - x0;
            if (x0 < 0) {
                x0 = 0;
                fx = 0;
            }
            if (x0 >= pic->w - 1) {
                x0 = pic->w > 1 ? pic->w - 2 : 0;
                fx = 0;
            }
            int x1 = x0 + 1 < pic->w ? x0 + 1 : x0;

            /* Luma: full-res bilinear. */
            double yv = y_plane[(size_t)y0 * pic->w + x0] * (1 - fx) * (1 - fy) +
                         y_plane[(size_t)y0 * pic->w + x1] * fx * (1 - fy) +
                         y_plane[(size_t)y1 * pic->w + x0] * (1 - fx) * fy +
                         y_plane[(size_t)y1 * pic->w + x1] * fx * fy;
            double y = (yv - y_sub) * y_mul;

            /* Chroma at half resolution, in coded-plane coordinates. */
            double csx = sx * 0.5;
            double csy = sy * 0.5;
            int cu0 = (int)floor(csx);
            double cfx = csx - cu0;
            int cv0 = (int)floor(csy);
            double cfy = csy - cv0;
            if (cu0 < 0) {
                cu0 = 0;
                cfx = 0;
            }
            if (cu0 >= cw - 1) {
                cu0 = cw > 1 ? cw - 2 : 0;
                cfx = 0;
            }
            if (cv0 < 0) {
                cv0 = 0;
                cfy = 0;
            }
            if (cv0 >= ch - 1) {
                cv0 = ch > 1 ? ch - 2 : 0;
                cfy = 0;
            }
            int cu1 = cu0 + 1 < cw ? cu0 + 1 : cu0;
            int cv1 = cv0 + 1 < ch ? cv0 + 1 : cv0;

            double u, v;
            if (planar) {
                double u00 = u_plane[(size_t)cv0 * cw + cu0];
                double u01 = u_plane[(size_t)cv0 * cw + cu1];
                double u10 = u_plane[(size_t)cv1 * cw + cu0];
                double u11 = u_plane[(size_t)cv1 * cw + cu1];
                double v00 = v_plane[(size_t)cv0 * cw + cu0];
                double v01 = v_plane[(size_t)cv0 * cw + cu1];
                double v10 = v_plane[(size_t)cv1 * cw + cu0];
                double v11 = v_plane[(size_t)cv1 * cw + cu1];
                u = (u00 * (1 - cfx) + u01 * cfx) * (1 - cfy) +
                    (u10 * (1 - cfx) + u11 * cfx) * cfy;
                v = (v00 * (1 - cfx) + v01 * cfx) * (1 - cfy) +
                    (v10 * (1 - cfx) + v11 * cfx) * cfy;
            } else {
                /* Interleaved VU (NV12): even bytes V, odd bytes U, bilinear
                 * over the four corners. Tight rows hold whole pairs, so an
                 * odd width rounds the stride up. */
                int cs = pic->w + (pic->w & 1);
                const uint8_t *row0 = c_plane + (size_t)cv0 * cs;
                const uint8_t *row1 = c_plane + (size_t)cv1 * cs;
                u = row0[cu0 * 2 + 1] * (1 - cfx) * (1 - cfy) +
                    row0[cu1 * 2 + 1] * cfx * (1 - cfy) +
                    row1[cu0 * 2 + 1] * (1 - cfx) * cfy +
                    row1[cu1 * 2 + 1] * cfx * cfy;
                v = row0[cu0 * 2] * (1 - cfx) * (1 - cfy) +
                    row0[cu1 * 2] * cfx * (1 - cfy) +
                    row1[cu0 * 2] * (1 - cfx) * cfy +
                    row1[cu1 * 2] * cfx * cfy;
            }
            u -= 128.0;
            v -= 128.0;

            double r = y + r_cr * v;
            double g = y + g_cb * u + g_cr * v;
            double b = y + b_cb * u;

            size_t px = ((size_t)oy * (size_t)width + (size_t)ox) * 4;
            rgba[px + 0] = (unsigned char)(r < 0 ? 0 : r > 255 ? 255 : r + 0.5);
            rgba[px + 1] = (unsigned char)(g < 0 ? 0 : g > 255 ? 255 : g + 0.5);
            rgba[px + 2] = (unsigned char)(b < 0 ? 0 : b > 255 ? 255 : b + 0.5);
            rgba[px + 3] = 255;
        }
    }
    return 0;
}

/* The sound next() last handed out. */
const float *hushroom_video_android_sound(struct hushroom_video_android *video, int *frames,
                                          int *rate, int *channels) {
    struct snd *snd = &video->audio.cur_snd;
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
