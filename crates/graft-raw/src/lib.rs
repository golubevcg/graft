//! Camera RAW decoding with LibRaw (vendored, see `libraw/VENDORED.md`).
//!
//! Only decoding happens here: the sensor values and the metadata needed to develop them.
//! Graft develops on the GPU (black level, white balance, demosaicing, camera colour; see
//! `graft-render`).

mod zlib;

use std::ffi::{c_char, c_int, c_void};
use std::fmt;
use std::path::Path;

mod ffi {
    use super::*;

    /// Must match `graft_raw_info` in `shim/graft_raw.cpp`.
    #[repr(C)]
    pub struct Info {
        pub width: u32,
        pub height: u32,
        pub channels: u32,
        pub cfa: [[u8; 6]; 6],
        pub xtrans: u32,
        pub black: [[f32; 6]; 6],
        pub white: f32,
        pub cam_mul: [f32; 4],
        pub pre_mul: [f32; 4],
        pub cam_xyz: [[f32; 3]; 4],
        pub rgb_cam: [[f32; 4]; 3],
        pub flip: i32,
        pub baseline_exposure: f32,
        pub iso: f32,
        pub shutter: f32,
        pub aperture: f32,
        pub focal_length: f32,
        pub make: [c_char; 64],
        pub model: [c_char; 64],
        pub lens: [c_char; 128],
        pub datetime: [c_char; 20],
        pub lens_make: [c_char; 64],
        pub artist: [c_char; 64],
        pub focal_35mm: f32,
        pub has_gps: u32,
        pub latitude: f32,
        pub longitude: f32,
        pub altitude: f32,
    }

    unsafe extern "C" {
        pub fn graft_raw_decode(
            data: *const u8,
            len: usize,
            info: *mut Info,
            error: *mut c_char,
            error_len: usize,
        ) -> *mut u16;
        pub fn graft_raw_metadata(
            data: *const u8,
            len: usize,
            info: *mut Info,
            error: *mut c_char,
            error_len: usize,
        ) -> c_int;
        pub fn graft_raw_preview(
            data: *const u8,
            len: usize,
            out_len: *mut usize,
            kind: *mut c_int,
            w: *mut c_int,
            h: *mut c_int,
            flip: *mut c_int,
            error: *mut c_char,
            error_len: usize,
        ) -> *mut u8;
        pub fn graft_raw_free(p: *mut c_void);
        pub fn graft_raw_xtrans_demosaic(
            image: *mut u16,
            w: u32,
            h: u32,
            pattern: *const [u8; 6],
            rgb_cam: *const [f32; 4],
            error: *mut c_char,
            error_len: usize,
        ) -> c_int;
    }
}

#[derive(Debug)]
pub enum RawError {
    Io(std::io::Error),
    Decode(String),
}

impl fmt::Display for RawError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RawError::Io(e) => write!(f, "cannot read the file: {e}"),
            RawError::Decode(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for RawError {}

/// How the sensor values are laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout {
    /// One value per pixel behind a colour filter; colour `pattern[y % 6][x % 6]`
    /// (0 red, 1 green, 2 blue). Bayer patterns repeat every 2, X-Trans every 6.
    Mosaic { pattern: [[u8; 6]; 6], xtrans: bool },
    /// Three values per pixel (camera RGB), e.g. a linear DNG.
    Rgb,
}

/// Decoded sensor data plus what is needed to develop it.
#[derive(Clone)]
pub struct RawImage {
    /// Visible sensor area, before orientation.
    pub width: u32,
    pub height: u32,
    pub layout: Layout,
    /// `width × height` values (× 3 for [`Layout::Rgb`]), black not yet subtracted.
    pub data: Vec<u16>,
    /// Black level per mosaic position (`[y % 6][x % 6]`); for RGB data `black[0][c]` per
    /// channel.
    pub black: [[f32; 6]; 6],
    /// Saturation level.
    pub white: f32,
    /// As-shot white balance multipliers (R, G, B), normalised to green = 1. Falls back to the
    /// camera's daylight multipliers when the file has none.
    pub as_shot: [f32; 3],
    /// XYZ (D65) → camera RGB, if the camera is known.
    pub cam_xyz: Option<[[f32; 3]; 3]>,
    /// Camera RGB → linear sRGB as LibRaw computed it (used when `cam_xyz` is unknown).
    pub rgb_cam: [[f32; 3]; 3],
    /// dcraw orientation code: 0 none, 3 180°, 5 90° counter-clockwise, 6 90° clockwise.
    pub flip: i32,
    /// DNG BaselineExposure (stops), 0 if absent.
    pub baseline_exposure: f32,
    pub meta: Metadata,
}

impl fmt::Debug for RawImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawImage")
            .field("size", &(self.width, self.height))
            .field("layout", &self.layout)
            .field("black", &self.black[0])
            .field("white", &self.white)
            .field("as_shot", &self.as_shot)
            .field("flip", &self.flip)
            .field("meta", &self.meta)
            .finish()
    }
}

/// What the camera recorded about the shot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metadata {
    pub make: String,
    pub model: String,
    pub lens: String,
    pub lens_make: String,
    pub iso: f32,
    /// Seconds.
    pub shutter: f32,
    pub aperture: f32,
    /// Millimetres.
    pub focal_length: f32,
    /// 35 mm equivalent, 0 if unknown.
    pub focal_35mm: f32,
    /// "YYYY:MM:DD HH:MM:SS", the camera's local time; empty if unknown.
    pub datetime: String,
    pub artist: String,
    pub gps: Option<Gps>,
}

/// Where the shot was taken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gps {
    /// Degrees, south negative.
    pub latitude: f32,
    /// Degrees, west negative.
    pub longitude: f32,
    /// Metres above sea level.
    pub altitude: f32,
}

impl Metadata {
    fn from_info(info: &ffi::Info) -> Self {
        Metadata {
            make: c_string(&info.make),
            model: c_string(&info.model),
            lens: c_string(&info.lens),
            lens_make: c_string(&info.lens_make),
            iso: info.iso,
            shutter: info.shutter,
            aperture: info.aperture,
            focal_length: info.focal_length,
            focal_35mm: info.focal_35mm,
            datetime: c_string(&info.datetime),
            artist: c_string(&info.artist),
            gps: (info.has_gps != 0).then_some(Gps {
                latitude: info.latitude,
                longitude: info.longitude,
                altitude: info.altitude,
            }),
        }
    }

    /// Reads only the metadata of a RAW file (no sensor data): fast.
    pub fn read(bytes: &[u8]) -> Result<Self, RawError> {
        let mut info: ffi::Info = unsafe { std::mem::zeroed() };
        let mut error = [0 as c_char; 256];
        // SAFETY: as in `RawImage::decode`.
        let rc = unsafe {
            ffi::graft_raw_metadata(
                bytes.as_ptr(),
                bytes.len(),
                &mut info,
                error.as_mut_ptr(),
                error.len(),
            )
        };
        if rc != 0 {
            return Err(RawError::Decode(c_string(&error)));
        }
        Ok(Self::from_info(&info))
    }
}

impl RawImage {
    pub fn open(path: &Path) -> Result<Self, RawError> {
        let bytes = std::fs::read(path).map_err(RawError::Io)?;
        Self::decode(&bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, RawError> {
        let mut info: ffi::Info = unsafe { std::mem::zeroed() };
        let mut error = [0 as c_char; 256];
        // SAFETY: the shim reads `bytes` only during the call and fills `info` and `error`.
        let pixels = unsafe {
            ffi::graft_raw_decode(
                bytes.as_ptr(),
                bytes.len(),
                &mut info,
                error.as_mut_ptr(),
                error.len(),
            )
        };
        if pixels.is_null() {
            return Err(RawError::Decode(c_string(&error)));
        }
        let count = info.width as usize * info.height as usize * info.channels as usize;
        // SAFETY: the shim allocated `count` values; copied before freeing.
        let data = unsafe { std::slice::from_raw_parts(pixels, count) }.to_vec();
        unsafe { ffi::graft_raw_free(pixels.cast()) };

        let layout = if info.channels == 1 {
            let mut pattern = info.cfa;
            // A second green (3) is green.
            for v in pattern.iter_mut().flatten() {
                if *v == 3 {
                    *v = 1;
                }
            }
            Layout::Mosaic {
                pattern,
                xtrans: info.xtrans != 0,
            }
        } else {
            Layout::Rgb
        };

        let mut mul = info.cam_mul;
        if mul[0] <= 0.0 || mul[1] <= 0.0 || mul[2] <= 0.0 {
            mul = info.pre_mul;
        }
        let as_shot = if mul[0] > 0.0 && mul[1] > 0.0 && mul[2] > 0.0 {
            [mul[0] / mul[1], 1.0, mul[2] / mul[1]]
        } else {
            [1.0, 1.0, 1.0]
        };
        let cam_xyz = {
            let m = [info.cam_xyz[0], info.cam_xyz[1], info.cam_xyz[2]];
            let known = m.iter().flatten().any(|v| *v != 0.0 && v.is_finite());
            known.then_some(m)
        };
        let rgb_cam = [
            [info.rgb_cam[0][0], info.rgb_cam[0][1], info.rgb_cam[0][2]],
            [info.rgb_cam[1][0], info.rgb_cam[1][1], info.rgb_cam[1][2]],
            [info.rgb_cam[2][0], info.rgb_cam[2][1], info.rgb_cam[2][2]],
        ];
        Ok(RawImage {
            width: info.width,
            height: info.height,
            layout,
            data,
            black: info.black,
            white: info.white,
            as_shot,
            cam_xyz,
            rgb_cam,
            flip: info.flip,
            baseline_exposure: if info.baseline_exposure.is_finite() {
                info.baseline_exposure
            } else {
                0.0
            },
            meta: Metadata::from_info(&info),
        })
    }

    /// Size after orientation.
    pub fn oriented_size(&self) -> (u32, u32) {
        if matches!(self.flip, 5 | 6) {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

/// An embedded preview: JPEG bytes, or 8-bit RGB pixels.
pub enum Preview {
    Jpeg(Vec<u8>),
    Rgb8 {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
}

/// The largest preview embedded in a RAW file, and the photo's orientation code (see
/// [`RawImage::flip`]). Fast: the sensor data isn't decoded.
pub fn preview(bytes: &[u8]) -> Result<(Preview, i32), RawError> {
    let (mut len, mut kind, mut w, mut h, mut flip) = (0usize, 0, 0, 0, 0);
    let mut error = [0 as c_char; 256];
    // SAFETY: as in `decode`.
    let out = unsafe {
        ffi::graft_raw_preview(
            bytes.as_ptr(),
            bytes.len(),
            &mut len,
            &mut kind,
            &mut w,
            &mut h,
            &mut flip,
            error.as_mut_ptr(),
            error.len(),
        )
    };
    if out.is_null() {
        return Err(RawError::Decode(c_string(&error)));
    }
    let data = unsafe { std::slice::from_raw_parts(out, len) }.to_vec();
    unsafe { ffi::graft_raw_free(out.cast()) };
    let preview = match kind {
        1 => Preview::Jpeg(data),
        _ => Preview::Rgb8 {
            width: w as u32,
            height: h as u32,
            pixels: data,
        },
    };
    Ok((preview, flip))
}

/// Markesteijn 1-pass demosaicing of an X-Trans mosaic, by LibRaw (dcraw's method).
///
/// `image` is `w × h` pixels of 4 values, each pixel's value in its colour's slot (0 R, 1 G,
/// 2 B) and the others 0, as `pattern` says (colour at `[y % 6][x % 6]`); afterwards slots
/// 0–2 hold RGB. `rgb_cam` (camera → sRGB) only steers how the method compares directions.
/// Both sides must be at least 512 pixels. Several calls can run at once.
pub fn xtrans_demosaic(
    image: &mut [u16],
    (w, h): (u32, u32),
    pattern: &[[u8; 6]; 6],
    rgb_cam: &[[f32; 3]; 3],
) -> Result<(), RawError> {
    assert_eq!(image.len(), w as usize * h as usize * 4, "image size");
    let cam: [[f32; 4]; 3] = rgb_cam.map(|r| [r[0], r[1], r[2], 0.0]);
    let mut error = [0 as c_char; 256];
    // SAFETY: the buffers have the sizes the shim expects (checked above) and outlive the call.
    let rc = unsafe {
        ffi::graft_raw_xtrans_demosaic(
            image.as_mut_ptr(),
            w,
            h,
            pattern.as_ptr(),
            cam.as_ptr(),
            error.as_mut_ptr(),
            error.len(),
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(RawError::Decode(c_string(&error)))
    }
}

fn c_string(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars
        .iter()
        .take_while(|c| **c != 0)
        .map(|c| *c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_raw_bytes() {
        let err = RawImage::decode(b"definitely not a raw file").unwrap_err();
        assert!(matches!(err, RawError::Decode(_)), "{err}");
        assert!(preview(b"nope").is_err());
    }

    #[test]
    fn info_layout_matches_the_shim() {
        // 3 u32 + 36 u8 + u32 + 36 f32 + f32 + 4 + 4 + 12 + 12 f32 + i32 + 5 f32 + 256 chars,
        // then 148 chars + f32 + u32 + 3 f32.
        assert_eq!(
            std::mem::size_of::<ffi::Info>(),
            4 * 3 + 36 + 4 + 36 * 4 + 4 + 16 + 16 + 48 + 48 + 4 + 20 + 256 + 148 + 4 + 4 + 12
        );
    }
}
