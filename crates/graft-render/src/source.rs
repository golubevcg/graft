//! Loading photos: JPEG / PNG / TIFF / WebP through `image`, camera RAW through `graft-raw`.
//!
//! Everything ends up in the linear Rec.2020 working space (see `colour.rs`), but the heavy
//! lifting happens on the GPU where it can:
//! - untagged 8-bit images are uploaded as sRGB and decoded by the GPU;
//! - images with an embedded ICC profile (Display P3, Adobe RGB, gray…) and 16-bit images are
//!   converted on the CPU with moxcms, then uploaded as half floats;
//! - RAW sensor data is uploaded as is and developed by the GPU (black level, white balance,
//!   demosaicing, camera colour, orientation).

use std::fmt;
use std::path::Path;

use graft_raw::{Layout, RawImage};
use half::f16;
use image::{DynamicImage, ImageDecoder, ImageReader};
use moxcms::{ColorProfile, DataColorSpace, ProfileText, ToneReprCurve, TransformOptions};

use crate::colour;

/// Camera RAW extensions (decoded by LibRaw).
pub const RAW_EXTENSIONS: &[&str] = &[
    "3fr", "arw", "cr2", "cr3", "crw", "dcr", "dng", "erf", "iiq", "kdc", "mef", "mos", "mrw",
    "nef", "nrw", "orf", "pef", "raf", "rw2", "rwl", "sr2", "srf", "srw", "x3f",
];

pub fn is_raw(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| RAW_EXTENSIONS.contains(&e.as_str()))
}

/// A decoded photo, orientation applied (`width × height` is the upright size).
#[derive(Clone)]
pub struct SourceImage {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
    /// What it is, for the UI: "sRGB JPEG", "Display P3", "Canon EOS R6 RAW"…
    pub description: String,
    /// The lens's corrections, when its profile is known (RAW photos: cameras already
    /// correct their own JPEGs).
    pub lens: Option<graft_lens::Correction>,
    /// RAW photos: the exposure that makes it as bright as the camera's own picture of it, in
    /// stops (`None`: a file without one; see start.rs).
    pub start: Option<f64>,
}

#[derive(Clone)]
pub enum Pixels {
    /// 8-bit sRGB-encoded RGBA.
    Srgb8(Vec<u8>),
    /// Linear Rec.2020 RGBA, half floats.
    Linear(Vec<f16>),
    /// Camera RAW sensor data, developed on the GPU.
    Raw(Box<RawSource>),
}

/// RAW sensor data plus how to develop it.
#[derive(Clone)]
pub struct RawSource {
    pub raw: RawImage,
    /// White-balanced camera RGB → linear Rec.2020.
    pub to_working: colour::Mat3,
    /// Linear gain applied while developing (DNG BaselineExposure).
    pub gain: f32,
    /// Colour of the areas around clipped highlights, for rebuilding them (`None`: nothing
    /// clips). See highlights.rs.
    pub chroma: Option<[f32; 3]>,
    /// X-Trans only: the camera RGB already demosaiced on the CPU (RGBA, see xtrans.rs).
    pub demosaiced: Option<Vec<half::f16>>,
}

impl SourceImage {
    /// Loads a photo at full quality (see [`load_fast`](Self::load_fast) and
    /// [`refine`](Self::refine)).
    pub fn load(path: &Path) -> Result<Self, SourceError> {
        let mut source = Self::load_fast(path)?;
        source.refine();
        Ok(source)
    }

    /// Whether [`refine`](Self::refine) would improve this photo: X-Trans sensor data not
    /// demosaiced on the CPU yet.
    pub fn refinable(&self) -> bool {
        matches!(
            &self.pixels,
            Pixels::Raw(r) if r.demosaiced.is_none()
                && matches!(r.raw.layout, Layout::Mosaic { xtrans: true, .. })
        )
    }

    /// Demosaics X-Trans sensor data with Markesteijn's method on the CPU (about 2 s for
    /// 26 MP; see xtrans.rs). Other photos are unchanged.
    pub fn refine(&mut self) {
        if let Pixels::Raw(r) = &mut self.pixels
            && r.demosaiced.is_none()
        {
            r.demosaiced = crate::xtrans::demosaic(&r.raw, r.chroma);
        }
    }

    /// Loads a photo as quickly as possible: X-Trans RAW files are left for the GPU's simpler
    /// demosaicing until [`refine`](Self::refine)d.
    pub fn load_fast(path: &Path) -> Result<Self, SourceError> {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if is_raw(path) {
            let bytes = std::fs::read(path)?;
            // The camera's picture decodes next to the sensor data.
            let (raw, camera) = std::thread::scope(|s| {
                let camera = s.spawn(|| crate::start::camera_picture(&bytes));
                let raw = RawImage::decode(&bytes).map_err(|e| SourceError::Raw(e.to_string()));
                (raw, camera.join().ok().flatten())
            });
            let mut source = Self::from_raw(name, raw?);
            if let (Pixels::Raw(raw), Some(camera)) = (&source.pixels, camera) {
                source.start = crate::start::exposure(raw, &camera);
            }
            return Ok(source);
        }
        let mut decoder = ImageReader::open(path)?
            .with_guessed_format()?
            .into_decoder()?;
        let orientation = decoder.orientation()?;
        let icc = decoder.icc_profile()?;
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        Ok(Self::from_image(name, image, icc.as_deref()))
    }

    /// An image from the `image` crate, with its embedded ICC profile if any.
    pub fn from_image(name: impl Into<String>, image: DynamicImage, icc: Option<&[u8]>) -> Self {
        let name = name.into();
        let eight_bit = matches!(
            image,
            DynamicImage::ImageLuma8(_)
                | DynamicImage::ImageLumaA8(_)
                | DynamicImage::ImageRgb8(_)
                | DynamicImage::ImageRgba8(_)
        );
        let profile = icc.and_then(|bytes| match ColorProfile::new_from_slice(bytes) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("[graft] {name}: unreadable ICC profile ({e:?}); assuming sRGB");
                None
            }
        });
        // Most exported JPEGs embed the standard sRGB profile: that's the fast path too.
        let profile = profile.filter(|p| !is_srgb(p));
        if eight_bit && profile.is_none() {
            let rgba = image.into_rgba8();
            return SourceImage {
                name,
                width: rgba.width(),
                height: rgba.height(),
                pixels: Pixels::Srgb8(rgba.into_raw()),
                description: "sRGB".into(),
                lens: None,
                start: None,
            };
        }
        let profile = profile.unwrap_or_else(ColorProfile::new_srgb);
        let description = profile_name(&profile).unwrap_or_else(|| "ICC profile".into());
        let description = if eight_bit {
            description
        } else {
            format!("{description}, 16-bit")
        };
        let (width, height) = (image.width(), image.height());
        let pixels = to_linear_rec2020(&image, &profile);
        SourceImage {
            name,
            width,
            height,
            pixels: Pixels::Linear(pixels),
            description,
            lens: None,
            start: None,
        }
    }

    pub fn from_raw(name: impl Into<String>, raw: RawImage) -> Self {
        let (width, height) = raw.oriented_size();
        let to_working = colour::camera_to_rec2020(raw.cam_xyz, raw.rgb_cam);
        let gain = raw.baseline_exposure.exp2();
        let chroma = crate::highlights::opposed_chroma(&raw, raw.as_shot);
        let demosaiced = None;
        let meta = &raw.meta;
        let lens = graft_lens::Database::embedded().correction(&graft_lens::Shot {
            make: meta.make.clone(),
            model: meta.model.clone(),
            lens: meta.lens.clone(),
            lens_make: meta.lens_make.clone(),
            focal: meta.focal_length,
            focal_35mm: meta.focal_35mm,
            aperture: meta.aperture,
        });
        let mut description = format!("{} {} RAW", raw.meta.make, raw.meta.model);
        if matches!(raw.layout, Layout::Mosaic { xtrans: true, .. }) {
            description.push_str(" (X-Trans)");
        }
        SourceImage {
            name: name.into(),
            width,
            height,
            pixels: Pixels::Raw(Box::new(RawSource {
                raw,
                to_working,
                gain,
                chroma,
                demosaiced,
            })),
            description,
            lens,
            start: None,
        }
    }

    pub fn from_rgba8(name: impl Into<String>, width: u32, height: u32, rgba8: Vec<u8>) -> Self {
        assert_eq!(
            rgba8.len(),
            width as usize * height as usize * 4,
            "RGBA8 buffer size"
        );
        Self {
            name: name.into(),
            width,
            height,
            pixels: Pixels::Srgb8(rgba8),
            description: "sRGB".into(),
            lens: None,
            start: None,
        }
    }

    pub fn is_raw(&self) -> bool {
        matches!(self.pixels, Pixels::Raw(_))
    }

    /// The 8-bit sRGB pixels. Panics for other kinds of source (tests and tools).
    pub fn rgba8(&self) -> &[u8] {
        match &self.pixels {
            Pixels::Srgb8(p) => p,
            _ => panic!("{} is not an 8-bit sRGB image", self.name),
        }
    }

    pub fn megapixels(&self) -> f64 {
        self.width as f64 * self.height as f64 / 1e6
    }

    /// The `w × h` region at (`x`, `y`) of an 8-bit image. Panics if it doesn't fit.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Self {
        assert!(
            x + w <= self.width && y + h <= self.height,
            "crop out of bounds"
        );
        let src = self.rgba8();
        let mut rgba8 = Vec::with_capacity(w as usize * h as usize * 4);
        for row in y..y + h {
            let start = (row as usize * self.width as usize + x as usize) * 4;
            rgba8.extend_from_slice(&src[start..start + w as usize * 4]);
        }
        Self::from_rgba8(self.name.clone(), w, h, rgba8)
    }

    /// Crops away a uniform frame baked into the file (like the white borders of the
    /// reference photos): rows and columns from each edge whose pixels are all within
    /// `tolerance` of the corner pixel, plus `inset` more pixels on every side to drop the
    /// antialiased edge and JPEG ringing next to it.
    pub fn trim_frame(&self, tolerance: u8, inset: u32) -> Self {
        let src = self.rgba8();
        let px = |x: u32, y: u32| {
            let i = (y as usize * self.width as usize + x as usize) * 4;
            &src[i..i + 3]
        };
        let frame = px(0, 0).to_vec();
        let near = |p: &[u8]| {
            p.iter()
                .zip(&frame)
                .all(|(a, b)| a.abs_diff(*b) <= tolerance)
        };
        let row_is_frame = |y: u32| (0..self.width).all(|x| near(px(x, y)));
        let col_is_frame = |x: u32, y0: u32, y1: u32| (y0..y1).all(|y| near(px(x, y)));
        let mut top = 0;
        while top < self.height && row_is_frame(top) {
            top += 1;
        }
        let mut bottom = self.height;
        while bottom > top && row_is_frame(bottom - 1) {
            bottom -= 1;
        }
        let mut left = 0;
        while left < self.width && col_is_frame(left, top, bottom) {
            left += 1;
        }
        let mut right = self.width;
        while right > left && col_is_frame(right - 1, top, bottom) {
            right -= 1;
        }
        let inset = inset.min((right - left) / 2).min((bottom - top) / 2);
        self.crop(
            left + inset,
            top + inset,
            right - left - 2 * inset,
            bottom - top - 2 * inset,
        )
    }
}

/// A profile's own name ("Display P3", "Adobe RGB (1998)"…), if it has one.
fn profile_name(profile: &ColorProfile) -> Option<String> {
    let text = match profile.description.as_ref()? {
        ProfileText::PlainString(s) => s.clone(),
        ProfileText::Localizable(l) => l.first()?.value.clone(),
        ProfileText::Description(d) => d.ascii_string.clone(),
    };
    let text = text.trim_matches(char::from(0)).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// True if `profile` behaves like sRGB: test colours converted to sRGB come back unchanged.
fn is_srgb(profile: &ColorProfile) -> bool {
    if profile.color_space != DataColorSpace::Rgb {
        return false;
    }
    let Ok(t) = profile.create_transform_8bit(
        moxcms::Layout::Rgb,
        &ColorProfile::new_srgb(),
        moxcms::Layout::Rgb,
        TransformOptions::default(),
    ) else {
        return false;
    };
    let samples: Vec<u8> = (0..64u32)
        .flat_map(|i| {
            let v = |k: u32| ((i * k + 17) % 256) as u8;
            [v(37), v(91), v(151)]
        })
        .chain([0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255])
        .collect();
    let mut out = vec![0u8; samples.len()];
    t.transform(&samples, &mut out).is_ok()
        && samples.iter().zip(&out).all(|(a, b)| a.abs_diff(*b) <= 1)
}

/// The working space as an ICC profile: Rec.2020 primaries, D65, linear.
fn linear_rec2020() -> ColorProfile {
    let mut p = ColorProfile::new_bt2020();
    let linear = ToneReprCurve::Parametric(vec![1.0]);
    p.red_trc = Some(linear.clone());
    p.green_trc = Some(linear.clone());
    p.blue_trc = Some(linear);
    p
}

/// Converts any image to linear Rec.2020 RGBA half floats with `profile` as its colour space.
fn to_linear_rec2020(image: &DynamicImage, profile: &ColorProfile) -> Vec<f16> {
    let gray = profile.color_space == DataColorSpace::Gray;
    let (src, layout, channels) = if gray {
        (image.to_luma32f().into_raw(), moxcms::Layout::Gray, 1)
    } else {
        (image.to_rgb32f().into_raw(), moxcms::Layout::Rgb, 3)
    };
    let dst_profile = linear_rec2020();
    let transform = profile
        .create_transform_f32(
            layout,
            &dst_profile,
            moxcms::Layout::Rgb,
            TransformOptions::default(),
        )
        .or_else(|e| {
            eprintln!("[graft] colour profile not usable ({e:?}); assuming sRGB");
            let fallback = if gray {
                None
            } else {
                Some(ColorProfile::new_srgb())
            };
            match fallback {
                Some(p) => p.create_transform_f32(
                    moxcms::Layout::Rgb,
                    &dst_profile,
                    moxcms::Layout::Rgb,
                    TransformOptions::default(),
                ),
                None => Err(e),
            }
        });
    let pixels = src.len() / channels;
    let mut out = Vec::with_capacity(pixels * 4);
    // A million pixels at a time keeps the f32 scratch buffer small.
    const CHUNK: usize = 1 << 20;
    let mut rgb = vec![0f32; CHUNK * 3];
    for start in (0..pixels).step_by(CHUNK) {
        let n = CHUNK.min(pixels - start);
        let input = &src[start * channels..(start + n) * channels];
        let output = &mut rgb[..n * 3];
        match &transform {
            Ok(t) => {
                if t.transform(input, output).is_err() {
                    fallback_srgb(input, channels, output);
                }
            }
            Err(_) => fallback_srgb(input, channels, output),
        }
        for p in output.as_chunks::<3>().0 {
            out.extend_from_slice(&[
                f16::from_f32(p[0]),
                f16::from_f32(p[1]),
                f16::from_f32(p[2]),
                f16::ONE,
            ]);
        }
    }
    out
}

/// sRGB decode plus the matrix, without moxcms (when a profile can't be used).
fn fallback_srgb(input: &[f32], channels: usize, output: &mut [f32]) {
    let m = colour::srgb_to_rec2020();
    let decode = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    for (i, out) in output.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let rgb = if channels == 1 {
            let g = decode(input[i]) as f64;
            [g, g, g]
        } else {
            let p = &input[i * 3..i * 3 + 3];
            [
                decode(p[0]) as f64,
                decode(p[1]) as f64,
                decode(p[2]) as f64,
            ]
        };
        let v = colour::mul_vec(&m, rgb);
        out.copy_from_slice(&[v[0] as f32, v[1] as f32, v[2] as f32]);
    }
}

/// Width and height with the same aspect ratio as `width × height` and about `megapixels` MP.
pub fn size_for_megapixels(width: u32, height: u32, megapixels: f64) -> (u32, u32) {
    let scale = (megapixels * 1e6 / (width as f64 * height as f64)).sqrt();
    let w = (width as f64 * scale).round().max(1.0) as u32;
    let h = (height as f64 * scale).round().max(1.0) as u32;
    (w, h)
}

#[derive(Debug)]
pub enum SourceError {
    Io(std::io::Error),
    Decode(image::ImageError),
    Raw(String),
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SourceError::Io(e) => write!(f, "cannot read photo: {e}"),
            SourceError::Decode(e) => write!(f, "cannot decode photo: {e}"),
            SourceError::Raw(e) => write!(f, "cannot open RAW: {e}"),
        }
    }
}

impl std::error::Error for SourceError {}

impl From<std::io::Error> for SourceError {
    fn from(e: std::io::Error) -> Self {
        SourceError::Io(e)
    }
}

impl From<image::ImageError> for SourceError {
    fn from(e: image::ImageError) -> Self {
        SourceError::Decode(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn megapixel_sizing_keeps_aspect() {
        let (w, h) = size_for_megapixels(1612, 2048, 24.0);
        let mp = w as f64 * h as f64 / 1e6;
        assert!((mp - 24.0).abs() < 0.01, "{w}x{h} = {mp} MP");
        let aspect = |w: u32, h: u32| w as f64 / h as f64;
        assert!((aspect(w, h) - aspect(1612, 2048)).abs() < 1e-3);
    }

    #[test]
    fn profiles_convert_to_linear_rec2020() {
        // A pure Display P3 red is outside sRGB but inside Rec.2020: positive, and redder than
        // sRGB red would be.
        let p3 = ColorProfile::new_display_p3().encode().unwrap();
        let red =
            DynamicImage::ImageRgb8(image::RgbImage::from_pixel(4, 2, image::Rgb([255, 0, 0])));
        let src = SourceImage::from_image("p3", red.clone(), Some(&p3));
        assert_eq!(src.description, "Display P3");
        let Pixels::Linear(px) = &src.pixels else {
            panic!("linear expected")
        };
        let (r, g, b) = (px[0].to_f32(), px[1].to_f32(), px[2].to_f32());
        let srgb_red = colour::mul_vec(&colour::srgb_to_rec2020(), [1.0, 0.0, 0.0]);
        assert!(
            r > srgb_red[0] as f32 - 0.05 && g < srgb_red[1] as f32 && b >= -0.01,
            "{r} {g} {b}"
        );

        // An embedded sRGB profile takes the fast path, like no profile at all.
        let srgb = ColorProfile::new_srgb().encode().unwrap();
        let plain =
            DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 2, image::Rgb([9, 99, 199])));
        assert!(matches!(
            SourceImage::from_image("srgb", plain, Some(&srgb)).pixels,
            Pixels::Srgb8(_)
        ));

        // Untagged 8-bit stays on the fast sRGB path; untagged 16-bit is treated as sRGB.
        assert!(matches!(
            SourceImage::from_image("plain", red, None).pixels,
            Pixels::Srgb8(_)
        ));
        let grey16 = DynamicImage::ImageRgb16(image::ImageBuffer::from_pixel(
            2,
            2,
            image::Rgb([32768u16; 3]),
        ));
        let src = SourceImage::from_image("16", grey16, None);
        let Pixels::Linear(px) = &src.pixels else {
            panic!()
        };
        let expected = ((0.5f32 + 0.055) / 1.055).powf(2.4);
        assert!(
            (px[1].to_f32() - expected).abs() < 2e-3,
            "{} vs {expected}",
            px[1].to_f32()
        );
        assert!(src.description.contains("16-bit"));
    }
}
