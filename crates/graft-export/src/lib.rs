//! Export: a rendered photo (linear Rec.2020 at full resolution) to a file.
//!
//! - **Colour:** converted to the chosen RGB space (sRGB, Display P3 or Adobe RGB (1998)) with
//!   its exact transfer curve, and that space's ICC profile is embedded, so other apps don't
//!   have to guess.
//! - **Format and depth:** JPEG (8-bit), PNG (8-bit) or TIFF (16-bit, uncompressed).
//! - **Metadata:** a whitelist of the original's EXIF (camera, lens, exposure, capture time,
//!   GPS, author, copyright); see [`Metadata`].
//!
//! Files are written to `NAME.part` and renamed when complete.

mod metadata;

use std::fmt;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use graft_render::colour::{self, Mat3};
use half::f16;
use image::ImageEncoder;
use serde::{Deserialize, Serialize};

pub use metadata::Metadata;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Format {
    #[default]
    Jpeg,
    Png,
    Tiff,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Jpeg, Format::Png, Format::Tiff];

    pub fn label(self) -> &'static str {
        match self {
            Format::Jpeg => "JPEG",
            Format::Png => "PNG",
            Format::Tiff => "TIFF 16-bit",
        }
    }

    /// File extensions, the usual one first.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Format::Jpeg => &["jpg", "jpeg"],
            Format::Png => &["png"],
            Format::Tiff => &["tif", "tiff"],
        }
    }
}

/// The RGB space an export is encoded in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Space {
    /// For the web and most screens.
    #[default]
    Srgb,
    /// Wide gamut of recent phones, tablets and Macs.
    DisplayP3,
    /// Wide gamut for print.
    AdobeRgb,
}

impl Space {
    pub const ALL: [Space; 3] = [Space::Srgb, Space::DisplayP3, Space::AdobeRgb];

    pub fn label(self) -> &'static str {
        match self {
            Space::Srgb => "sRGB",
            Space::DisplayP3 => "Display P3",
            Space::AdobeRgb => "Adobe RGB (1998)",
        }
    }

    /// Linear Rec.2020 (the working space) → this space's linear RGB.
    fn matrix(self) -> Mat3 {
        match self {
            Space::Srgb => colour::rec2020_to_srgb(),
            Space::DisplayP3 => colour::rec2020_to_display_p3(),
            Space::AdobeRgb => colour::rec2020_to_adobe_rgb(),
        }
    }

    /// The transfer curve: linear 0..1 → encoded 0..1 (out-of-range values are clipped).
    pub fn encode(self, v: f32) -> f32 {
        let v = v.clamp(0.0, 1.0);
        match self {
            // Display P3 uses the sRGB curve.
            Space::Srgb | Space::DisplayP3 => {
                if v <= 0.003_130_8 {
                    12.92 * v
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                }
            }
            Space::AdobeRgb => v.powf(256.0 / 563.0),
        }
    }

    /// The ICC profile to embed.
    pub fn icc(self) -> Vec<u8> {
        let profile = match self {
            Space::Srgb => moxcms::ColorProfile::new_srgb(),
            Space::DisplayP3 => moxcms::ColorProfile::new_display_p3(),
            Space::AdobeRgb => moxcms::ColorProfile::new_adobe_rgb(),
        };
        profile.encode().unwrap_or_default()
    }
}

/// What to write. Remembered between exports by the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub format: Format,
    /// JPEG quality, 50–100.
    pub quality: u8,
    pub space: Space,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            format: Format::Jpeg,
            quality: 92,
            space: Space::Srgb,
        }
    }
}

/// A rendered photo: linear Rec.2020, RGBA half floats, as the renderer reads it back.
pub struct Linear {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<f16>,
}

/// Converts `image` to `space` and encodes each channel with `quantise` (encoded 0..1 → a
/// sample), RGB interleaved. Uses every core.
fn encode<T: Copy + Default + Send>(
    image: &Linear,
    space: Space,
    quantise: impl Fn(f32) -> T + Sync,
) -> Vec<T> {
    let m = space.matrix().map(|r| r.map(|v| v as f32));
    let pixels = image.width as usize * image.height as usize;
    assert_eq!(image.rgba.len(), pixels * 4, "RGBA size");
    let mut out = vec![T::default(); pixels * 3];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = pixels.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (src, dst) in image.rgba.chunks(chunk * 4).zip(out.chunks_mut(chunk * 3)) {
            let (quantise, m) = (&quantise, &m);
            scope.spawn(move || {
                for (s, d) in src
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst.as_chunks_mut::<3>().0)
                {
                    let (r, g, b) = (s[0].to_f32(), s[1].to_f32(), s[2].to_f32());
                    for (c, row) in m.iter().enumerate() {
                        d[c] = quantise(space.encode(row[0] * r + row[1] * g + row[2] * b));
                    }
                }
            });
        }
    });
    out
}

/// 8-bit RGB in `space`.
pub fn encode8(image: &Linear, space: Space) -> Vec<u8> {
    encode(image, space, |v| (v * 255.0).round() as u8)
}

/// 16-bit RGB in `space`.
pub fn encode16(image: &Linear, space: Space) -> Vec<u16> {
    encode(image, space, |v| (v * 65535.0).round() as u16)
}

#[derive(Debug)]
pub enum ExportError {
    Io(std::io::Error),
    Encode(String),
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportError::Io(e) => write!(f, "{e}"),
            ExportError::Encode(e) => write!(f, "cannot encode: {e}"),
        }
    }
}

impl std::error::Error for ExportError {}

impl From<std::io::Error> for ExportError {
    fn from(e: std::io::Error) -> Self {
        ExportError::Io(e)
    }
}

/// Writes `image` to `path` as `settings` say, with `metadata`.
pub fn write(
    path: &Path,
    image: &Linear,
    settings: &Settings,
    metadata: &Metadata,
) -> Result<(), ExportError> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = write_to(&part, image, settings, metadata);
    match result {
        Ok(()) => std::fs::rename(&part, path).map_err(ExportError::Io),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

fn write_to(
    path: &Path,
    image: &Linear,
    settings: &Settings,
    metadata: &Metadata,
) -> Result<(), ExportError> {
    let file = std::fs::File::create(path)?;
    let mut writer = BufWriter::new(file);
    let (w, h, space) = (image.width, image.height, settings.space);
    let encode_err = |e: image::ImageError| ExportError::Encode(e.to_string());
    match settings.format {
        Format::Jpeg => {
            let rgb = encode8(image, space);
            let quality = settings.quality.clamp(1, 100);
            let mut encoder =
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, quality);
            let _ = encoder.set_icc_profile(space.icc());
            let _ = encoder.set_exif_metadata(metadata.exif(space, (w, h)));
            encoder
                .write_image(&rgb, w, h, image::ExtendedColorType::Rgb8)
                .map_err(encode_err)?;
        }
        Format::Png => {
            let rgb = encode8(image, space);
            let mut encoder = image::codecs::png::PngEncoder::new(&mut writer);
            let _ = encoder.set_icc_profile(space.icc());
            let _ = encoder.set_exif_metadata(metadata.exif(space, (w, h)));
            encoder
                .write_image(&rgb, w, h, image::ExtendedColorType::Rgb8)
                .map_err(encode_err)?;
        }
        Format::Tiff => {
            let rgb = encode16(image, space);
            metadata::write_tiff(&mut writer, &rgb, (w, h), space, metadata)?;
        }
    }
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_curves() {
        // sRGB: linear toe, then the power segment; continuous at the joint.
        assert_eq!(Space::Srgb.encode(0.0), 0.0);
        assert!((Space::Srgb.encode(1.0) - 1.0).abs() < 1e-6);
        assert!((Space::Srgb.encode(0.18) - 0.4613).abs() < 1e-3);
        let joint = 0.003_130_8;
        assert!((Space::Srgb.encode(joint) - Space::Srgb.encode(joint + 1e-7)).abs() < 1e-5);
        // Adobe RGB: gamma 563/256.
        assert!((Space::AdobeRgb.encode(0.18) - 0.18f32.powf(256.0 / 563.0)).abs() < 1e-6);
        // Out of range clips.
        assert!((Space::DisplayP3.encode(2.0) - 1.0).abs() < 1e-6);
        assert_eq!(Space::DisplayP3.encode(-1.0), 0.0);
    }

    /// One pixel given in `space`'s own linear RGB, as the working space holds it.
    fn pixel_in(space: Space, rgb: [f64; 3]) -> Linear {
        let w = colour::mul_vec(&colour::invert(&space.matrix()).unwrap(), rgb);
        Linear {
            width: 1,
            height: 1,
            rgba: [w[0], w[1], w[2], 1.0]
                .map(|v| f16::from_f32(v as f32))
                .to_vec(),
        }
    }

    #[test]
    fn colours_land_where_each_space_puts_them() {
        for space in Space::ALL {
            let own = [0.5, 0.2, 0.05];
            let px = encode16(&pixel_in(space, own), space);
            for c in 0..3 {
                let want = space.encode(own[c] as f32) * 65535.0;
                // Half-float working values: within 0.3%.
                assert!(
                    (px[c] as f32 - want).abs() < 200.0,
                    "{space:?} channel {c}: {} vs {want}",
                    px[c]
                );
            }
        }
        // A saturated P3 red is outside sRGB: sRGB clips green and blue, P3 keeps them.
        let red = pixel_in(Space::DisplayP3, [0.9, 0.01, 0.01]);
        let srgb = encode16(&red, Space::Srgb);
        let p3 = encode16(&red, Space::DisplayP3);
        assert!(srgb[1] == 0 || srgb[2] == 0, "{srgb:?}");
        assert!(p3[1] > 5_000 && p3[2] > 5_000, "{p3:?}");
        assert_eq!(encode8(&red, Space::Srgb)[0], 255, "red clips in sRGB");
    }

    #[test]
    fn icc_profiles_are_embeddable() {
        for space in Space::ALL {
            let icc = space.icc();
            assert!(icc.len() > 128, "{space:?}");
            assert_eq!(&icc[36..40], b"acsp", "{space:?} is an ICC profile");
        }
    }
}
