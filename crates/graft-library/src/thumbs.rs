//! Thumbnails for the strip and the drawer's grid, cached on disk in the app-data folder (as
//! JPEG), and larger previews for the drawer's quick look (not cached).

use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};

/// Longest edge of a cached thumbnail: sharp at the grid's largest size on a high-DPI screen.
pub const THUMB_EDGE: u32 = 320;

/// Longest edge of a quick-look preview.
pub const PREVIEW_EDGE: u32 = 2048;

pub struct ThumbnailCache {
    /// `None`: generate every time, keep nothing on disk.
    dir: Option<PathBuf>,
}

impl ThumbnailCache {
    pub fn new(dir: Option<PathBuf>) -> Self {
        // Thumbnails from before they were JPEGs.
        if let Some(entries) = dir.as_ref().and_then(|d| std::fs::read_dir(d).ok()) {
            for e in entries.flatten() {
                if e.path().extension().is_some_and(|x| x == "png") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        ThumbnailCache { dir }
    }

    /// The thumbnail of `photo` (orientation applied), from the cache or freshly made.
    pub fn get(&self, photo: &Path) -> image::ImageResult<RgbaImage> {
        let cached = self
            .dir
            .as_ref()
            .map(|d| d.join(format!("{}.jpg", key(photo))));
        if let Some(path) = &cached
            && let Ok(img) = image::open(path)
        {
            return Ok(img.into_rgba8());
        }
        let thumb = make(photo, THUMB_EDGE)?;
        if let Some(path) = &cached {
            let _ = std::fs::create_dir_all(path.parent().expect("has a parent"));
            save_jpeg(&thumb, path);
        }
        Ok(thumb)
    }

    /// Whether `photo`'s thumbnail is on disk already.
    pub fn has(&self, photo: &Path) -> bool {
        self.dir
            .as_ref()
            .is_some_and(|d| d.join(format!("{}.jpg", key(photo))).exists())
    }
}

/// A large view of `photo` (orientation applied; a RAW file's embedded preview), at most
/// `edge` px on its longer side.
pub fn preview(photo: &Path, edge: u32) -> image::ImageResult<RgbaImage> {
    make(photo, edge)
}

/// Written through a temporary file, so a half-written thumbnail is never read.
fn save_jpeg(img: &RgbaImage, path: &Path) {
    let rgb = DynamicImage::ImageRgba8(img.clone()).into_rgb8();
    let mut bytes = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 88);
    if rgb.write_with_encoder(encoder).is_ok() {
        let _ = crate::write_atomically(path, &bytes);
    }
}

fn make(photo: &Path, edge: u32) -> image::ImageResult<RgbaImage> {
    if crate::file_kind(photo) == crate::FileKind::Raw {
        return make_raw(photo, edge);
    }
    let mut decoder = ImageReader::open(photo)?
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    Ok(img.thumbnail(edge, edge).into_rgba8())
}

/// RAW files: the camera's embedded preview (fast; no sensor decoding), turned upright.
fn make_raw(photo: &Path, edge: u32) -> image::ImageResult<RgbaImage> {
    let bytes = std::fs::read(photo)?;
    let (preview, flip) = graft_raw::preview(&bytes).map_err(|e| {
        image::ImageError::Decoding(image::error::DecodingError::new(
            image::error::ImageFormatHint::Unknown,
            e.to_string(),
        ))
    })?;
    let img = match preview {
        graft_raw::Preview::Jpeg(jpeg) => image::load_from_memory(&jpeg)?,
        graft_raw::Preview::Rgb8 {
            width,
            height,
            pixels,
        } => DynamicImage::ImageRgb8(image::RgbImage::from_raw(width, height, pixels).ok_or_else(
            || {
                image::ImageError::Parameter(image::error::ParameterError::from_kind(
                    image::error::ParameterErrorKind::DimensionMismatch,
                ))
            },
        )?),
    };
    let img = img.thumbnail(edge, edge);
    let img = match flip {
        3 => img.rotate180(),
        5 => img.rotate270(),
        6 => img.rotate90(),
        _ => img,
    };
    Ok(img.into_rgba8())
}

/// Cache key: the photo's path, size and modification time, so a changed file gets a new one.
fn key(photo: &Path) -> String {
    let meta = std::fs::metadata(photo).ok();
    let mut h = Fnv::default();
    h.write(photo.to_string_lossy().as_bytes());
    h.write(&meta.as_ref().map_or(0, |m| m.len()).to_le_bytes());
    let modified = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    h.write(&modified.to_le_bytes());
    format!("{:016x}", h.0)
}

/// FNV-1a: stable across Rust versions, unlike `DefaultHasher`.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_and_caches_thumbnails() {
        let dir = std::env::temp_dir().join(format!("graft-thumbs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("wide.png");
        RgbaImage::from_pixel(1000, 500, image::Rgba([10, 20, 30, 255]))
            .save(&photo)
            .unwrap();
        let cache = ThumbnailCache::new(Some(dir.join("cache")));
        let thumb = cache.get(&photo).unwrap();
        assert_eq!(thumb.dimensions(), (THUMB_EDGE, THUMB_EDGE / 2));
        assert_eq!(std::fs::read_dir(dir.join("cache")).unwrap().count(), 1);
        assert!(cache.has(&photo));
        // Second time from the cache (a JPEG: nearly the same pixels).
        let again = cache.get(&photo).unwrap();
        assert_eq!(again.dimensions(), thumb.dimensions());
        let p = again.get_pixel(10, 10).0;
        assert!(p[0].abs_diff(10) <= 3 && p[2].abs_diff(30) <= 3, "{p:?}");
        assert_eq!(key(&photo), key(&photo));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn raw_thumbnails_come_from_the_embedded_preview() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../reference/raw");
        for name in ["ricoh-gr3.dng", "apple-iphone12pro-linear.dng"] {
            let path = dir.join(name);
            if !path.exists() {
                eprintln!("skipping missing sample {name}");
                continue;
            }
            let thumb = ThumbnailCache::new(None).get(&path).unwrap();
            let (w, h) = thumb.dimensions();
            assert_eq!(w.max(h), THUMB_EDGE, "{name}");
            if name.starts_with("apple") {
                assert!(h > w, "{name} is portrait (flip applied)");
            }
        }
    }
}
