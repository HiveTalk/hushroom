/* Showing a picture at the size it's shown: an I420 picture scaled and
 * converted to RGBA through the libyuv inside Hushroom's libwebrtc archive, into
 * buffers the caller keeps, so no frame needs a buffer of its own. */
#include "libyuv/convert_argb.h"
#include "libyuv/convert_from_argb.h"
#include "libyuv/scale.h"
#include "libyuv/scale_argb.h"

/* The same layout as decode.c's. */
struct hushroom_picture {
  int width;
  int height;
  const unsigned char *y;
  const unsigned char *u;
  const unsigned char *v;
  int y_stride;
  int u_stride;
  int v_stride;
};

/* Scales `picture` into `scratch`, an I420 buffer of `width` by `height`,
 * unless it's that size already, and converts it to RGBA in `rgba`, whose
 * rows are `stride` bytes apart. */
void hushroom_i420_to_rgba(const struct hushroom_picture *picture, unsigned char *scratch,
                       unsigned char *rgba, int stride, int width, int height) {
  const unsigned char *y = picture->y, *u = picture->u, *v = picture->v;
  int y_stride = picture->y_stride, u_stride = picture->u_stride, v_stride = picture->v_stride;
  if (picture->width != width || picture->height != height) {
    int chroma = (width + 1) / 2;
    unsigned char *sy = scratch;
    unsigned char *su = sy + (size_t)width * height;
    unsigned char *sv = su + (size_t)chroma * ((height + 1) / 2);
    enum FilterMode mode =
        (width < picture->width || height < picture->height) ? kFilterBox : kFilterBilinear;
    I420Scale(y, y_stride, u, u_stride, v, v_stride, picture->width, picture->height, sy,
              width, su, chroma, sv, chroma, width, height, mode);
    y = sy;
    u = su;
    v = sv;
    y_stride = width;
    u_stride = chroma;
    v_stride = chroma;
  }
  /* libyuv's ABGR is R, G, B, A in memory. */
  I420ToABGR(y, y_stride, u, u_stride, v, v_stride, rgba, stride, width, height);
}

/* Scales a 4:4:4 desktop BGRA frame (`libyuv`'s ARGB on little-endian) with box
 * filtering when downscaling and converts it directly to tightly packed RGBA
 * (`libyuv`'s ABGR in memory) without passing through 4:2:0 chroma subsampling. */
void hushroom_bgra_to_rgba(const unsigned char *bgra, int bgra_stride,
                          int src_width, int src_height,
                          unsigned char *scratch,
                          unsigned char *rgba, int dst_stride,
                          int dst_width, int dst_height) {
  if (src_width != dst_width || src_height != dst_height) {
    int scaled_stride = dst_width * 4;
    enum FilterMode mode =
        (dst_width < src_width || dst_height < src_height) ? kFilterBox : kFilterBilinear;
    ARGBScale(bgra, bgra_stride, src_width, src_height,
              scratch, scaled_stride, dst_width, dst_height, mode);
    bgra = scratch;
    bgra_stride = scaled_stride;
  }
  ARGBToABGR(bgra, bgra_stride, rgba, dst_stride, dst_width, dst_height);
}
