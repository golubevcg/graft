// Graft's C shim over LibRaw.
//
// LibRaw's data structures are large and change between versions, so instead of mirroring
// them in Rust, this file copies what Graft needs into flat, fixed-layout structs (see
// `graft_raw_info` below and `src/ffi.rs`, which must match it). Graft does demosaicing and
// colour on the GPU itself; LibRaw is only used to decode the sensor data and metadata, and
// to extract embedded previews.

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <new>

#include "libraw/libraw.h"

extern "C" {

// What `graft_raw_decode` returns besides the pixels.
struct graft_raw_info {
  // Visible area in sensor pixels (before orientation).
  uint32_t width;
  uint32_t height;
  // 1: a colour filter mosaic (one value per pixel, colour from `cfa`).
  // 3: already full colour (linear DNG, sRAW): RGB triplets.
  uint32_t channels;
  // Mosaic colour per position, repeating every 6 × 6 pixels (0 R, 1 G, 2 B, 3 second G).
  // Bayer patterns repeat every 2 and fit too.
  uint8_t cfa[6][6];
  // 1 if the pattern only repeats every 6 pixels (Fuji X-Trans), 0 for Bayer.
  uint32_t xtrans;
  // Black level per mosaic position (same 6 × 6 layout), and the white (saturation) level.
  float black[6][6];
  float white;
  // As-shot white balance multipliers (R, G, B, G2) and daylight multipliers.
  float cam_mul[4];
  float pre_mul[4];
  // XYZ (D65) to camera RGB, Adobe DNG style; all zero if unknown.
  float cam_xyz[4][3];
  // Camera RGB to linear sRGB as LibRaw computed it.
  float rgb_cam[3][4];
  // dcraw orientation code: 0 none, 3 180°, 5 90° counter-clockwise, 6 90° clockwise.
  int32_t flip;
  // DNG BaselineExposure in stops (0 if absent).
  float baseline_exposure;
  float iso;
  float shutter;
  float aperture;
  float focal_length;
  char make[64];
  char model[64];
  char lens[128];
  // Capture time as the camera wrote it ("YYYY:MM:DD HH:MM:SS", local time); empty if unknown.
  char datetime[20];
  char lens_make[64];
  char artist[64];
  // 35 mm equivalent focal length (0 if unknown).
  float focal_35mm;
  // GPS position (degrees, south and west negative; metres); has_gps is 0 without one.
  uint32_t has_gps;
  float latitude;
  float longitude;
  float altitude;
};

// Fills `info` and returns the pixels (malloc'd, free with graft_raw_free): width × height ×
// channels values, black level not yet subtracted. On failure returns NULL and writes a
// message into `error`.
uint16_t *graft_raw_decode(const uint8_t *data, size_t len, graft_raw_info *info, char *error,
                           size_t error_len);

// Fills `info`'s metadata only (camera, lens, exposure, time, GPS), without decoding the
// sensor data: fast. Returns 0 on success.
int graft_raw_metadata(const uint8_t *data, size_t len, graft_raw_info *info, char *error,
                       size_t error_len);

// The largest embedded preview. Returns a malloc'd buffer (free with graft_raw_free) holding
// JPEG bytes (`*kind` = 1) or 8-bit RGB pixels (`*kind` = 2, `*w` × `*h`), and the orientation
// code in `*flip`. NULL on failure.
uint8_t *graft_raw_preview(const uint8_t *data, size_t len, size_t *out_len, int *kind,
                           int *w, int *h, int *flip, char *error, size_t error_len);

void graft_raw_free(void *p);

// Markesteijn 1-pass demosaicing of an X-Trans mosaic (LibRaw's xtrans_interpolate), run on a
// mosaic Graft prepared (normalised, white-balanced, highlights rebuilt). `image` holds w × h
// pixels of 4 values, each pixel's value in its colour's slot (0 R, 1 G, 2 B) and the others 0;
// on success slots 0-2 hold RGB. `pattern` is the colour at [y % 6][x % 6]; `rgb_cam` (camera
// to sRGB) only steers the method's homogeneity measure. Both sides must be at least 512.
// Returns 0, or -1 with a message in `error`.
int graft_raw_xtrans_demosaic(uint16_t *image, uint32_t w, uint32_t h,
                              const uint8_t pattern[6][6], const float rgb_cam[3][4],
                              char *error, size_t error_len);
}

namespace {

void set_error(char *error, size_t error_len, const char *what, int code) {
  if (!error || error_len == 0)
    return;
  if (code != 0)
    std::snprintf(error, error_len, "%s: %s", what, libraw_strerror(code));
  else
    std::snprintf(error, error_len, "%s", what);
}

void copy_str(char *dst, size_t n, const char *src) {
  std::strncpy(dst, src ? src : "", n - 1);
  dst[n - 1] = 0;
}

float degrees(const float dms[3]) { return dms[0] + dms[1] / 60.f + dms[2] / 3600.f; }

// Camera, lens, exposure, capture time and GPS.
void fill_metadata(LibRaw &lr, graft_raw_info *info) {
  const libraw_iparams_t &I = lr.imgdata.idata;
  const libraw_imgother_t &O = lr.imgdata.other;
  info->iso = O.iso_speed;
  info->shutter = O.shutter;
  info->aperture = O.aperture;
  info->focal_length = O.focal_len;
  copy_str(info->make, sizeof(info->make), I.make);
  copy_str(info->model, sizeof(info->model), I.model);
  copy_str(info->lens, sizeof(info->lens), lr.imgdata.lens.Lens);
  copy_str(info->lens_make, sizeof(info->lens_make), lr.imgdata.lens.LensMake);
  copy_str(info->artist, sizeof(info->artist), O.artist);
  info->focal_35mm = float(lr.imgdata.lens.FocalLengthIn35mmFormat);
  // LibRaw turned the EXIF date into a timestamp with mktime (local time): undo that.
  if (O.timestamp > 0) {
    std::time_t t = O.timestamp;
    std::tm tm{};
#ifdef _WIN32
    bool ok = localtime_s(&tm, &t) == 0;
#else
    bool ok = localtime_r(&t, &tm) != nullptr;
#endif
    if (ok)
      std::strftime(info->datetime, sizeof(info->datetime), "%Y:%m:%d %H:%M:%S", &tm);
  }
  const libraw_gps_info_t &G = O.parsed_gps;
  if (G.gpsparsed && (G.latitude[0] != 0.f || G.longitude[0] != 0.f)) {
    info->has_gps = 1;
    info->latitude = degrees(G.latitude) * (G.latref == 'S' ? -1.f : 1.f);
    info->longitude = degrees(G.longitude) * (G.longref == 'W' ? -1.f : 1.f);
    info->altitude = G.altitude * (G.altref == 1 ? -1.f : 1.f);
  }
}

// LibRaw is large (hundreds of KB); always on the heap.
struct Handle {
  LibRaw *raw;
  Handle() : raw(new (std::nothrow) LibRaw(0)) {}
  ~Handle() {
    if (raw) {
      raw->recycle();
      delete raw;
    }
  }
};

} // namespace

uint16_t *graft_raw_decode(const uint8_t *data, size_t len, graft_raw_info *info, char *error,
                           size_t error_len) {
  std::memset(info, 0, sizeof(*info));
  Handle h;
  if (!h.raw) {
    set_error(error, error_len, "out of memory", 0);
    return nullptr;
  }
  LibRaw &lr = *h.raw;
  int rc = lr.open_buffer(data, len);
  if (rc != LIBRAW_SUCCESS) {
    set_error(error, error_len, "not a supported RAW file", rc);
    return nullptr;
  }
  rc = lr.unpack();
  if (rc != LIBRAW_SUCCESS) {
    set_error(error, error_len, "cannot decode the RAW data", rc);
    return nullptr;
  }

  const libraw_image_sizes_t &S = lr.imgdata.sizes;
  const libraw_iparams_t &I = lr.imgdata.idata;
  const libraw_colordata_t &C = lr.imgdata.color;
  const libraw_rawdata_t &R = lr.imgdata.rawdata;

  uint32_t w = S.width, hgt = S.height;
  if (w == 0 || hgt == 0 || S.top_margin + hgt > S.raw_height ||
      S.left_margin + w > S.raw_width) {
    set_error(error, error_len, "unexpected RAW dimensions", 0);
    return nullptr;
  }
  info->width = w;
  info->height = hgt;

  uint16_t *pixels = nullptr;
  if (R.raw_image && I.filters) {
    // Colour filter mosaic: copy the visible area.
    info->channels = 1;
    info->xtrans = I.filters == 9 ? 1 : 0;
    if (I.colors != 3) {
      set_error(error, error_len, "sensors with four filter colours aren't supported yet", 0);
      return nullptr;
    }
    pixels = static_cast<uint16_t *>(std::malloc(sizeof(uint16_t) * w * hgt));
    if (!pixels) {
      set_error(error, error_len, "out of memory", 0);
      return nullptr;
    }
    const size_t pitch = S.raw_pitch / 2;
    for (uint32_t y = 0; y < hgt; y++) {
      const uint16_t *src = R.raw_image + (y + S.top_margin) * pitch + S.left_margin;
      std::memcpy(pixels + size_t(y) * w, src, sizeof(uint16_t) * w);
    }
    for (int y = 0; y < 6; y++)
      for (int x = 0; x < 6; x++)
        info->cfa[y][x] = uint8_t(lr.COLOR(y, x));
  } else if (R.color3_image || R.color4_image) {
    // Already full colour (linear DNG, sRAW): copy RGB.
    info->channels = 3;
    pixels = static_cast<uint16_t *>(std::malloc(sizeof(uint16_t) * w * hgt * 3));
    if (!pixels) {
      set_error(error, error_len, "out of memory", 0);
      return nullptr;
    }
    const size_t pitch = S.raw_pitch / 2;
    for (uint32_t y = 0; y < hgt; y++) {
      for (uint32_t x = 0; x < w; x++) {
        uint16_t *dst = pixels + (size_t(y) * w + x) * 3;
        if (R.color3_image) {
          const uint16_t *src =
              R.color3_image[0] + (y + S.top_margin) * (pitch / 3) * 3 + (x + S.left_margin) * 3;
          dst[0] = src[0], dst[1] = src[1], dst[2] = src[2];
        } else {
          const uint16_t *src =
              R.color4_image[0] + (y + S.top_margin) * (pitch / 4) * 4 + (x + S.left_margin) * 4;
          dst[0] = src[0], dst[1] = src[1], dst[2] = src[2];
        }
      }
    }
    for (int y = 0; y < 6; y++)
      for (int x = 0; x < 6; x++)
        info->cfa[y][x] = 0;
  } else {
    set_error(error, error_len, "this kind of RAW data (floating point or monochrome) isn't supported yet", 0);
    return nullptr;
  }

  // Black level per mosaic position: common + per colour + repeating pattern.
  for (int y = 0; y < 6; y++) {
    for (int x = 0; x < 6; x++) {
      // Full-colour data: row 0 holds the black level per channel instead.
      int c = info->channels == 1 ? info->cfa[y][x] : (x < 3 ? x : 0);
      float b = float(C.black) + float(C.cblack[c & 3]);
      if (C.cblack[4] && C.cblack[5])
        b += float(C.cblack[6 + (y % C.cblack[4]) * C.cblack[5] + (x % C.cblack[5])]);
      info->black[y][x] = b;
    }
  }
  info->white = float(C.maximum);
  for (int c = 0; c < 4; c++) {
    info->cam_mul[c] = C.cam_mul[c];
    info->pre_mul[c] = C.pre_mul[c];
  }
  std::memcpy(info->cam_xyz, C.cam_xyz, sizeof(info->cam_xyz));
  std::memcpy(info->rgb_cam, C.rgb_cam, sizeof(info->rgb_cam));
  info->flip = S.flip;
  // LibRaw marks "no BaselineExposure tag" with -999.
  float baseline = C.dng_levels.baseline_exposure;
  info->baseline_exposure = (baseline > -100.f && baseline < 100.f) ? baseline : 0.f;
  fill_metadata(lr, info);
  return pixels;
}

int graft_raw_metadata(const uint8_t *data, size_t len, graft_raw_info *info, char *error,
                       size_t error_len) {
  std::memset(info, 0, sizeof(*info));
  Handle h;
  if (!h.raw) {
    set_error(error, error_len, "out of memory", 0);
    return -1;
  }
  int rc = h.raw->open_buffer(data, len);
  if (rc != LIBRAW_SUCCESS) {
    set_error(error, error_len, "not a supported RAW file", rc);
    return -1;
  }
  info->width = h.raw->imgdata.sizes.width;
  info->height = h.raw->imgdata.sizes.height;
  info->flip = h.raw->imgdata.sizes.flip;
  fill_metadata(*h.raw, info);
  return 0;
}

uint8_t *graft_raw_preview(const uint8_t *data, size_t len, size_t *out_len, int *kind,
                           int *w, int *h, int *flip, char *error, size_t error_len) {
  *out_len = 0;
  *kind = 0;
  Handle hd;
  if (!hd.raw) {
    set_error(error, error_len, "out of memory", 0);
    return nullptr;
  }
  LibRaw &lr = *hd.raw;
  int rc = lr.open_buffer(data, len);
  if (rc != LIBRAW_SUCCESS) {
    set_error(error, error_len, "not a supported RAW file", rc);
    return nullptr;
  }
  // Pick the largest embedded preview.
  int best = -1;
  int best_area = 0;
  for (int i = 0; i < lr.imgdata.thumbs_list.thumbcount; i++) {
    const libraw_thumbnail_item_t &t = lr.imgdata.thumbs_list.thumblist[i];
    int area = int(t.twidth) * int(t.theight);
    if (area > best_area) {
      best = i;
      best_area = area;
    }
  }
  rc = best >= 0 ? lr.unpack_thumb_ex(best) : lr.unpack_thumb();
  if (rc != LIBRAW_SUCCESS) {
    set_error(error, error_len, "no embedded preview", rc);
    return nullptr;
  }
  int err = 0;
  libraw_processed_image_t *img = lr.dcraw_make_mem_thumb(&err);
  if (!img) {
    set_error(error, error_len, "cannot read the embedded preview", err);
    return nullptr;
  }
  uint8_t *out = static_cast<uint8_t *>(std::malloc(img->data_size));
  if (out) {
    std::memcpy(out, img->data, img->data_size);
    *out_len = img->data_size;
    *kind = img->type == LIBRAW_IMAGE_JPEG ? 1 : 2;
    *w = img->width;
    *h = img->height;
    *flip = lr.imgdata.sizes.flip;
  } else {
    set_error(error, error_len, "out of memory", 0);
  }
  LibRaw::dcraw_clear_mem(img);
  return out;
}

void graft_raw_free(void *p) { std::free(p); }

namespace {

// Runs LibRaw's (protected) X-Trans demosaicing on an image set up by hand.
class Demosaicer : public LibRaw {
public:
  Demosaicer() : LibRaw(0) {}

  bool run(uint16_t *pixels, uint32_t w, uint32_t h, const uint8_t pattern[6][6],
           const float cam[3][4]) {
    imgdata.sizes.width = imgdata.sizes.iwidth = ushort(w);
    imgdata.sizes.height = imgdata.sizes.iheight = ushort(h);
    imgdata.sizes.raw_width = ushort(w);
    imgdata.sizes.raw_height = ushort(h);
    imgdata.idata.filters = 9;
    imgdata.idata.colors = 3;
    for (int y = 0; y < 6; y++)
      for (int x = 0; x < 6; x++)
        imgdata.idata.xtrans[y][x] = char(pattern[y][x]);
    std::memcpy(imgdata.color.rgb_cam, cam, sizeof(imgdata.color.rgb_cam));
    // LibRaw reads a little past the image (its own buffers are padded the same way).
    size_t padded = (size_t(w) + 6) * (size_t(h) + 6);
    ushort(*image)[4] = static_cast<ushort(*)[4]>(calloc(padded, sizeof(*image)));
    if (!image)
      return false;
    std::memcpy(image, pixels, size_t(w) * h * sizeof(*image));
    imgdata.image = image;
    xtrans_interpolate(1);
    std::memcpy(pixels, imgdata.image, size_t(w) * h * sizeof(*imgdata.image));
    free(imgdata.image);
    imgdata.image = nullptr;
    return true;
  }
};

} // namespace

int graft_raw_xtrans_demosaic(uint16_t *image, uint32_t w, uint32_t h,
                              const uint8_t pattern[6][6], const float rgb_cam[3][4],
                              char *error, size_t error_len) {
  if (w < LIBRAW_AHD_TILE || h < LIBRAW_AHD_TILE || w > 65535 || h > 65535) {
    set_error(error, error_len, "image size out of range for X-Trans demosaicing", 0);
    return -1;
  }
  Demosaicer *d = new (std::nothrow) Demosaicer();
  if (!d) {
    set_error(error, error_len, "out of memory", 0);
    return -1;
  }
  bool ok = false;
  try {
    ok = d->run(image, w, h, pattern, rgb_cam);
  } catch (...) {
    ok = false;
  }
  delete d;
  if (!ok) {
    set_error(error, error_len, "X-Trans demosaicing failed", 0);
    return -1;
  }
  return 0;
}
