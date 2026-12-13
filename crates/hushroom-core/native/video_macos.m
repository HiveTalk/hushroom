/* Native macOS video file reader via AVFoundation (AVAssetReader), used as a
 * fallback when libwebrtc's open-source FFmpeg lacks a decoder (notably H.264,
 * HEVC/H.265, and AAC in MP4/MOV files). Hardware-accelerated on Apple Silicon
 * and Intel Macs; compiled only on macOS. */
#import <AVFoundation/AVFoundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Foundation/Foundation.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "libyuv/convert_from_argb.h"
#include "libyuv/scale_argb.h"

enum { MAX_SIDE = 8192 };
enum { END = 0, PICTURE = 1, SOUND = 2, HELD = 3, FAILED = -1 };
enum { AUDIO_RATE = 48000, AUDIO_CHANNELS = 2 };

struct hushroom_macos_video_info {
  int width;
  int height;
  int64_t duration_ms;
  int sample_rate;
  int channels;
};

struct hushroom_macos_video {
  AVURLAsset *asset;
  AVAssetTrack *video_track;
  AVAssetTrack *audio_track;
  AVAssetReader *reader;
  AVAssetReaderOutput *video_output;
  AVAssetReaderTrackOutput *audio_output;
  int want_sound;
  int width;
  int height;
  int video_done;
  int audio_done;
  int64_t last_video_ms;
  int64_t last_audio_ms;
  CMSampleBufferRef video_sample;
  float *samples;
  size_t samples_size;
  int sample_frames;
  uint8_t *scaled;
  size_t scaled_size;
};

static int64_t cmtime_ms(CMTime t) {
  if (!CMTIME_IS_NUMERIC(t)) return -1;
  double secs = CMTimeGetSeconds(t);
  if (secs < 0.0) return 0;
  return (int64_t)(secs * 1000.0);
}

static void release_reader(struct hushroom_macos_video *v) {
  if (v->video_sample) {
    CFRelease(v->video_sample);
    v->video_sample = NULL;
  }
  if (v->reader) {
    [v->reader cancelReading];
    [v->reader release];
    v->reader = NULL;
  }
  if (v->video_output) {
    [v->video_output release];
    v->video_output = NULL;
  }
  if (v->audio_output) {
    [v->audio_output release];
    v->audio_output = NULL;
  }
}

static int start_reader(struct hushroom_macos_video *v, int64_t start_ms) {
  release_reader(v);
  NSError *error = nil;
  AVAssetReader *reader = [[AVAssetReader alloc] initWithAsset:v->asset error:&error];
  if (!reader || error) {
    [reader release];
    return FAILED;
  }
  if (start_ms > 0) {
    reader.timeRange = CMTimeRangeMake(CMTimeMake(start_ms, 1000), kCMTimePositiveInfinity);
  }

  NSDictionary *video_settings = @{
    (id)kCVPixelBufferPixelFormatTypeKey : @(kCVPixelFormatType_32BGRA),
  };

  AVAssetReaderOutput *video_output = nil;
  /* A file of sound alone, such as a voice message's recording, has no
   * pictures to read. */
  CGAffineTransform transform =
      v->video_track ? v->video_track.preferredTransform : CGAffineTransformIdentity;
  if (v->video_track && !CGAffineTransformIsIdentity(transform)) {
    AVMutableVideoComposition *comp =
        [AVMutableVideoComposition videoCompositionWithPropertiesOfAsset:v->asset];
    if (comp) {
      AVAssetReaderVideoCompositionOutput *comp_out =
          [[AVAssetReaderVideoCompositionOutput alloc] initWithVideoTracks:@[ v->video_track ]
                                                             videoSettings:video_settings];
      comp_out.videoComposition = comp;
      comp_out.alwaysCopiesSampleData = NO;
      video_output = comp_out;
    }
  }
  if (!video_output && v->video_track) {
    AVAssetReaderTrackOutput *track_out =
        [[AVAssetReaderTrackOutput alloc] initWithTrack:v->video_track
                                         outputSettings:video_settings];
    track_out.alwaysCopiesSampleData = NO;
    video_output = track_out;
  }

  if (video_output) {
    if (![reader canAddOutput:video_output]) {
      [video_output release];
      [reader release];
      return FAILED;
    }
    [reader addOutput:video_output];
  }

  AVAssetReaderTrackOutput *audio_output = nil;
  if (v->want_sound && v->audio_track) {
    NSDictionary *audio_settings = @{
      AVFormatIDKey : @(kAudioFormatLinearPCM),
      AVSampleRateKey : @(AUDIO_RATE),
      AVNumberOfChannelsKey : @(AUDIO_CHANNELS),
      AVLinearPCMBitDepthKey : @(32),
      AVLinearPCMIsFloatKey : @YES,
      AVLinearPCMIsBigEndianKey : @NO,
      AVLinearPCMIsNonInterleaved : @NO,
    };
    AVAssetReaderTrackOutput *candidate =
        [[AVAssetReaderTrackOutput alloc] initWithTrack:v->audio_track
                                         outputSettings:audio_settings];
    candidate.alwaysCopiesSampleData = NO;
    if ([reader canAddOutput:candidate]) {
      [reader addOutput:candidate];
      audio_output = candidate;
    } else {
      [candidate release];
    }
  }

  if (![reader startReading]) {
    [audio_output release];
    [video_output release];
    [reader release];
    return FAILED;
  }

  v->reader = reader;
  v->video_output = video_output;
  v->audio_output = audio_output;
  v->video_done = (video_output == nil);
  v->audio_done = (audio_output == nil);
  v->last_video_ms = start_ms;
  v->last_audio_ms = start_ms;
  return 0;
}

void hushroom_macos_video_free(struct hushroom_macos_video *v) {
  if (!v) return;
  @autoreleasepool {
    release_reader(v);
    [v->video_track release];
    [v->audio_track release];
    [v->asset release];
    free(v->samples);
    free(v->scaled);
    free(v);
  }
}

struct hushroom_macos_video *hushroom_macos_video_open(const char *path, int sound,
                                                 struct hushroom_macos_video_info *info) {
  if (!path || !info) return NULL;
  @autoreleasepool {
    NSString *ns_path = [NSString stringWithUTF8String:path];
    if (!ns_path) return NULL;
    NSURL *url = [NSURL fileURLWithPath:ns_path];
    if (!url) return NULL;

    AVURLAsset *asset = [[AVURLAsset alloc] initWithURL:url options:nil];
    if (!asset) return NULL;

    NSArray<AVAssetTrack *> *video_tracks = [asset tracksWithMediaType:AVMediaTypeVideo];
    /* Without pictures, a file opens for its sound alone, when that's asked
     * for: its width and height are zero. */
    AVAssetTrack *video_track = nil;
    int width = 0;
    int height = 0;
    if (video_tracks.count > 0) {
      video_track = [video_tracks[0] retain];
      CGSize nat = video_track.naturalSize;
      CGAffineTransform transform = video_track.preferredTransform;
      CGRect box = CGRectApplyAffineTransform(CGRectMake(0, 0, nat.width, nat.height), transform);
      width = (int)(fabs(box.size.width) + 0.5);
      height = (int)(fabs(box.size.height) + 0.5);
      if (width <= 0 || height <= 0 || width > MAX_SIDE || height > MAX_SIDE) {
        [video_track release];
        [asset release];
        return NULL;
      }
    } else if (!sound || [asset tracksWithMediaType:AVMediaTypeAudio].count == 0) {
      [asset release];
      return NULL;
    }

    AVAssetTrack *audio_track = nil;
    if (sound) {
      NSArray<AVAssetTrack *> *audio_tracks = [asset tracksWithMediaType:AVMediaTypeAudio];
      if (audio_tracks.count > 0) {
        audio_track = [audio_tracks[0] retain];
      }
    }

    struct hushroom_macos_video *v = calloc(1, sizeof *v);
    if (!v) {
      [audio_track release];
      [video_track release];
      [asset release];
      return NULL;
    }
    v->asset = asset;
    v->video_track = video_track;
    v->audio_track = audio_track;
    v->want_sound = sound ? 1 : 0;
    v->width = width;
    v->height = height;

    if (start_reader(v, 0) < 0 || (!video_track && !v->audio_output)) {
      hushroom_macos_video_free(v);
      return NULL;
    }

    info->width = width;
    info->height = height;
    info->duration_ms = cmtime_ms(asset.duration);
    if (v->audio_output) {
      info->sample_rate = AUDIO_RATE;
      info->channels = AUDIO_CHANNELS;
    } else {
      info->sample_rate = 0;
      info->channels = 0;
    }
    return v;
  }
}

static int pull_sound(struct hushroom_macos_video *v, int64_t *time_ms) {
  if (v->audio_done || !v->audio_output) return 0;
  for (;;) {
    CMSampleBufferRef sample = [v->audio_output copyNextSampleBuffer];
    if (!sample) {
      v->audio_done = 1;
      return 0;
    }
    CMBlockBufferRef block = CMSampleBufferGetDataBuffer(sample);
    size_t bytes = block ? CMBlockBufferGetDataLength(block) : 0;
    size_t frame_bytes = (size_t)AUDIO_CHANNELS * sizeof(float);
    if (!block || bytes < frame_bytes) {
      CFRelease(sample);
      continue;
    }
    if (v->samples_size < bytes) {
      float *grown = realloc(v->samples, bytes);
      if (!grown) {
        CFRelease(sample);
        return FAILED;
      }
      v->samples = grown;
      v->samples_size = bytes;
    }
    OSStatus status = CMBlockBufferCopyDataBytes(block, 0, bytes, v->samples);
    int64_t pts = cmtime_ms(CMSampleBufferGetPresentationTimeStamp(sample));
    CFRelease(sample);
    if (status != kCMBlockBufferNoErr) return FAILED;
    v->sample_frames = (int)(bytes / frame_bytes);
    if (pts >= 0) v->last_audio_ms = pts;
    *time_ms = pts;
    return SOUND;
  }
}

static int pull_picture(struct hushroom_macos_video *v, int64_t *time_ms) {
  if (v->video_done || !v->video_output) return 0;
  for (;;) {
    CMSampleBufferRef sample = [v->video_output copyNextSampleBuffer];
    if (!sample) {
      v->video_done = 1;
      return 0;
    }
    CVImageBufferRef image = CMSampleBufferGetImageBuffer(sample);
    if (!image) {
      CFRelease(sample);
      continue;
    }
    if (v->video_sample) CFRelease(v->video_sample);
    v->video_sample = sample;
    int64_t pts = cmtime_ms(CMSampleBufferGetPresentationTimeStamp(sample));
    if (pts >= 0) v->last_video_ms = pts;
    *time_ms = pts;
    return PICTURE;
  }
}

int hushroom_macos_video_next(struct hushroom_macos_video *v, int64_t *time_ms, int pictures) {
  if (!v || !time_ms) return FAILED;
  @autoreleasepool {
    if (!pictures) {
      int got = pull_sound(v, time_ms);
      if (got == SOUND || got < 0) return got;
      return HELD;
    }

    int try_audio_first = !v->audio_done && (v->video_done || v->last_audio_ms <= v->last_video_ms);
    if (try_audio_first) {
      int got = pull_sound(v, time_ms);
      if (got != 0) return got;
      got = pull_picture(v, time_ms);
      if (got != 0) return got;
    } else {
      int got = pull_picture(v, time_ms);
      if (got != 0) return got;
      got = pull_sound(v, time_ms);
      if (got != 0) return got;
    }

    if (v->reader && v->reader.status == AVAssetReaderStatusFailed) {
      return FAILED;
    }
    return END;
  }
}

int hushroom_macos_video_picture(struct hushroom_macos_video *v, unsigned char *rgba, int width,
                              int height) {
  if (!v || !v->video_sample || !rgba || width <= 0 || height <= 0) return FAILED;
  CVPixelBufferRef pb = CMSampleBufferGetImageBuffer(v->video_sample);
  if (!pb) return FAILED;
  if (CVPixelBufferLockBaseAddress(pb, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) {
    return FAILED;
  }
  const uint8_t *src = (const uint8_t *)CVPixelBufferGetBaseAddress(pb);
  int src_stride = (int)CVPixelBufferGetBytesPerRow(pb);
  int src_w = (int)CVPixelBufferGetWidth(pb);
  int src_h = (int)CVPixelBufferGetHeight(pb);
  int rc = 0;
  if (!src || src_w <= 0 || src_h <= 0) {
    rc = FAILED;
  } else if (width != src_w || height != src_h) {
    size_t needed = (size_t)width * (size_t)height * 4;
    if (v->scaled_size < needed) {
      uint8_t *grown = realloc(v->scaled, needed);
      if (!grown) {
        rc = FAILED;
      } else {
        v->scaled = grown;
        v->scaled_size = needed;
      }
    }
    if (rc == 0) {
      if (ARGBScale(src, src_stride, src_w, src_h, v->scaled, width * 4, width, height,
                    kFilterBox) != 0 ||
          ARGBToABGR(v->scaled, width * 4, rgba, width * 4, width, height) != 0) {
        rc = FAILED;
      }
    }
  } else {
    if (ARGBToABGR(src, src_stride, rgba, width * 4, width, height) != 0) {
      rc = FAILED;
    }
  }
  CVPixelBufferUnlockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
  return rc;
}

const float *hushroom_macos_video_sound(const struct hushroom_macos_video *v, int *frames, int *rate,
                                     int *channels) {
  if (!v) return NULL;
  *frames = v->sample_frames;
  *rate = AUDIO_RATE;
  *channels = AUDIO_CHANNELS;
  return v->samples;
}

int hushroom_macos_video_seek(struct hushroom_macos_video *v, int64_t time_ms) {
  if (!v) return FAILED;
  @autoreleasepool {
    return start_reader(v, time_ms < 0 ? 0 : time_ms);
  }
}
