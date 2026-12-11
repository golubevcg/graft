//! The original's metadata, carried into exports.
//!
//! Kept (when the original has them): camera make and model, lens, exposure (time, aperture,
//! ISO, bias, program, metering, flash, focal length), capture time and its offsets, GPS
//! position, author, copyright and description.
//!
//! Not kept: orientation (exports are upright), thumbnails, maker notes, pixel layout tags,
//! the camera's own processing settings (contrast, saturation, sharpness: Graft did the
//! processing), and serial numbers of the body and lens.
//!
//! Sources: the file's own EXIF where it has standard EXIF (JPEG, PNG, TIFF, WebP, HEIF, and
//! TIFF-based RAW such as DNG, NEF, ARW, CR2); LibRaw's reading for other RAW files (CR3, RAF,
//! ORF, RW2…).

use std::io::{Seek, Write};
use std::path::Path;

use exif::experimental::Writer;
use exif::{Context, Field, In, Rational, Tag, Value};

use crate::{ExportError, Space};

/// TIFF-context tags copied from the original.
const TIFF_TAGS: [Tag; 6] = [
    Tag::Make,
    Tag::Model,
    Tag::Artist,
    Tag::Copyright,
    Tag::ImageDescription,
    Tag::DateTime,
];

/// Exif-context tags copied from the original.
const EXIF_TAGS: [Tag; 37] = [
    Tag::ExposureTime,
    Tag::FNumber,
    Tag::ExposureProgram,
    Tag::PhotographicSensitivity,
    Tag::SensitivityType,
    Tag::StandardOutputSensitivity,
    Tag::RecommendedExposureIndex,
    Tag::ISOSpeed,
    Tag::ExifVersion,
    Tag::DateTimeOriginal,
    Tag::DateTimeDigitized,
    Tag::OffsetTime,
    Tag::OffsetTimeOriginal,
    Tag::OffsetTimeDigitized,
    Tag::SubSecTime,
    Tag::SubSecTimeOriginal,
    Tag::SubSecTimeDigitized,
    Tag::ShutterSpeedValue,
    Tag::ApertureValue,
    Tag::BrightnessValue,
    Tag::ExposureBiasValue,
    Tag::MaxApertureValue,
    Tag::SubjectDistance,
    Tag::MeteringMode,
    Tag::LightSource,
    Tag::Flash,
    Tag::FocalLength,
    Tag::ExposureMode,
    Tag::WhiteBalance,
    Tag::DigitalZoomRatio,
    Tag::FocalLengthIn35mmFilm,
    Tag::SceneCaptureType,
    Tag::SubjectDistanceRange,
    Tag::LensSpecification,
    Tag::LensMake,
    Tag::LensModel,
    Tag::CameraOwnerName,
];

/// The metadata to write into an export.
#[derive(Debug, Default)]
pub struct Metadata {
    fields: Vec<Field>,
}

impl Metadata {
    /// Reads the metadata of the photo at `path` (see the module docs). Never fails: a photo
    /// without readable metadata exports without it.
    pub fn read(path: &Path) -> Metadata {
        let from_exif = std::fs::File::open(path).ok().and_then(|file| {
            let mut reader = std::io::BufReader::new(file);
            exif::Reader::new().read_from_container(&mut reader).ok()
        });
        if let Some(exif) = from_exif {
            let fields: Vec<Field> = exif
                .fields()
                .filter(|f| f.ifd_num == In::PRIMARY && keep(f.tag))
                .cloned()
                .collect();
            if fields
                .iter()
                .any(|f| f.tag == Tag::Make || f.tag == Tag::Model)
            {
                return Metadata { fields };
            }
        }
        if graft_raw_extension(path)
            && let Ok(bytes) = std::fs::read(path)
            && let Ok(meta) = graft_raw::Metadata::read(&bytes)
        {
            return Metadata::from_raw(&meta);
        }
        Metadata::default()
    }

    /// Metadata from LibRaw's reading of a RAW file.
    pub fn from_raw(meta: &graft_raw::Metadata) -> Metadata {
        let mut fields = Vec::new();
        let mut push = |tag: Tag, value: Value| {
            fields.push(Field {
                tag,
                ifd_num: In::PRIMARY,
                value,
            })
        };
        let ascii = |s: &str| Value::Ascii(vec![s.as_bytes().to_vec()]);
        for (tag, text) in [
            (Tag::Make, &meta.make),
            (Tag::Model, &meta.model),
            (Tag::Artist, &meta.artist),
            (Tag::LensMake, &meta.lens_make),
            (Tag::LensModel, &meta.lens),
            (Tag::DateTimeOriginal, &meta.datetime),
        ] {
            if !text.is_empty() {
                push(tag, ascii(text));
            }
        }
        if meta.shutter > 0.0 {
            push(
                Tag::ExposureTime,
                Value::Rational(vec![exposure_time(meta.shutter)]),
            );
        }
        if meta.aperture > 0.0 {
            push(Tag::FNumber, Value::Rational(vec![tenths(meta.aperture)]));
        }
        if meta.iso > 0.0 {
            push(
                Tag::PhotographicSensitivity,
                Value::Short(vec![meta.iso.round().min(65535.0) as u16]),
            );
        }
        if meta.focal_length > 0.0 {
            push(
                Tag::FocalLength,
                Value::Rational(vec![tenths(meta.focal_length)]),
            );
        }
        if meta.focal_35mm > 0.0 {
            push(
                Tag::FocalLengthIn35mmFilm,
                Value::Short(vec![meta.focal_35mm.round() as u16]),
            );
        }
        if let Some(gps) = meta.gps {
            push(Tag::GPSVersionID, Value::Byte(vec![2, 3, 0, 0]));
            let (lat_ref, lon_ref) = (
                if gps.latitude < 0.0 { "S" } else { "N" },
                if gps.longitude < 0.0 { "W" } else { "E" },
            );
            push(Tag::GPSLatitudeRef, ascii(lat_ref));
            push(Tag::GPSLatitude, Value::Rational(dms(gps.latitude.abs())));
            push(Tag::GPSLongitudeRef, ascii(lon_ref));
            push(Tag::GPSLongitude, Value::Rational(dms(gps.longitude.abs())));
            push(
                Tag::GPSAltitudeRef,
                Value::Byte(vec![(gps.altitude < 0.0) as u8]),
            );
            push(
                Tag::GPSAltitude,
                Value::Rational(vec![Rational {
                    num: (gps.altitude.abs() * 100.0).round() as u32,
                    denom: 100,
                }]),
            );
        }
        Metadata { fields }
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// The value of `tag`, if kept.
    pub fn get(&self, tag: Tag) -> Option<&Value> {
        self.fields.iter().find(|f| f.tag == tag).map(|f| &f.value)
    }

    /// The fields for an export in `space` of `size` pixels: the kept ones plus what describes
    /// the export itself (software, orientation, colour space, size).
    fn export_fields(&self, space: Space, (w, h): (u32, u32)) -> Vec<Field> {
        let mut fields = self.fields.clone();
        let field = |tag, value| Field {
            tag,
            ifd_num: In::PRIMARY,
            value,
        };
        fields.push(field(Tag::Software, Value::Ascii(vec![b"Graft".to_vec()])));
        fields.push(field(Tag::Orientation, Value::Short(vec![1])));
        // EXIF knows only sRGB; anything else is "uncalibrated" plus the embedded profile.
        let colour_space = if space == Space::Srgb { 1 } else { 0xffff };
        fields.push(field(Tag::ColorSpace, Value::Short(vec![colour_space])));
        fields.push(field(Tag::PixelXDimension, Value::Long(vec![w])));
        fields.push(field(Tag::PixelYDimension, Value::Long(vec![h])));
        if !fields.iter().any(|f| f.tag == Tag::ExifVersion) {
            fields.push(field(
                Tag::ExifVersion,
                Value::Undefined(b"0232".to_vec(), 0),
            ));
        }
        fields
    }

    /// An EXIF block (TIFF structure, little-endian) for a JPEG or PNG export.
    pub fn exif(&self, space: Space, size: (u32, u32)) -> Vec<u8> {
        let fields = self.export_fields(space, size);
        let mut writer = Writer::new();
        for f in &fields {
            writer.push_field(f);
        }
        let mut out = std::io::Cursor::new(Vec::new());
        match writer.write(&mut out, true) {
            Ok(()) => out.into_inner(),
            Err(_) => Vec::new(),
        }
    }
}

fn keep(tag: Tag) -> bool {
    match tag.0 {
        Context::Tiff => TIFF_TAGS.contains(&tag),
        Context::Exif => EXIF_TAGS.contains(&tag),
        Context::Gps => true,
        _ => false,
    }
}

fn graft_raw_extension(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        graft_render::RAW_EXTENSIONS
            .iter()
            .any(|r| r.eq_ignore_ascii_case(e))
    })
}

/// An exposure time as a fraction: 1/250 for short ones, tenths of a second for long ones.
fn exposure_time(seconds: f32) -> Rational {
    if seconds < 1.0 {
        Rational {
            num: 1,
            denom: (1.0 / seconds).round().max(1.0) as u32,
        }
    } else {
        tenths(seconds)
    }
}

fn tenths(v: f32) -> Rational {
    Rational {
        num: (v * 10.0).round() as u32,
        denom: 10,
    }
}

/// Degrees as degrees, minutes and hundredths of seconds.
fn dms(degrees: f32) -> Vec<Rational> {
    let d = degrees.floor();
    let m = ((degrees - d) * 60.0).floor();
    let s = ((degrees - d) * 60.0 - m) * 60.0;
    vec![
        Rational {
            num: d as u32,
            denom: 1,
        },
        Rational {
            num: m as u32,
            denom: 1,
        },
        Rational {
            num: (s * 100.0).round() as u32,
            denom: 100,
        },
    ]
}

/// Writes a baseline TIFF: 16-bit RGB, uncompressed, in strips, with the ICC profile and the
/// metadata.
pub(crate) fn write_tiff<W: Write + Seek>(
    out: &mut W,
    rgb: &[u16],
    (w, h): (u32, u32),
    space: Space,
    metadata: &Metadata,
) -> Result<(), ExportError> {
    const ROWS_PER_STRIP: u32 = 32;
    let bytes: Vec<u8> = rgb.iter().flat_map(|v| v.to_le_bytes()).collect();
    let row = w as usize * 6;
    let strips: Vec<&[u8]> = bytes.chunks(row * ROWS_PER_STRIP as usize).collect();

    let field = |tag, value| Field {
        tag,
        ifd_num: In::PRIMARY,
        value,
    };
    let mut fields = metadata.export_fields(space, (w, h));
    fields.extend([
        field(Tag::ImageWidth, Value::Long(vec![w])),
        field(Tag::ImageLength, Value::Long(vec![h])),
        field(Tag::BitsPerSample, Value::Short(vec![16, 16, 16])),
        field(Tag::Compression, Value::Short(vec![1])),
        field(Tag::PhotometricInterpretation, Value::Short(vec![2])),
        field(Tag::SamplesPerPixel, Value::Short(vec![3])),
        field(Tag::RowsPerStrip, Value::Long(vec![ROWS_PER_STRIP])),
        field(Tag::PlanarConfiguration, Value::Short(vec![1])),
        field(
            Tag::XResolution,
            Value::Rational(vec![Rational { num: 300, denom: 1 }]),
        ),
        field(
            Tag::YResolution,
            Value::Rational(vec![Rational { num: 300, denom: 1 }]),
        ),
        field(Tag::ResolutionUnit, Value::Short(vec![2])),
        // InterColorProfile (TIFF/EP, ICC.1 annex B).
        field(Tag(Context::Tiff, 34675), Value::Undefined(space.icc(), 0)),
    ]);
    let mut writer = Writer::new();
    for f in &fields {
        writer.push_field(f);
    }
    writer.set_strips(&strips, In::PRIMARY);
    writer
        .write(out, true)
        .map_err(|e| ExportError::Encode(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractions() {
        let r = exposure_time(1.0 / 250.0);
        assert_eq!((r.num, r.denom), (1, 250));
        let r = exposure_time(2.5);
        assert_eq!((r.num, r.denom), (25, 10));
        let d = dms(51.5125);
        assert_eq!((d[0].num, d[1].num), (51, 30));
        assert!((d[2].num as f32 / 100.0 - 45.0).abs() < 0.01);
    }

    #[test]
    fn raw_metadata_round_trips_through_exif() {
        let meta = graft_raw::Metadata {
            make: "Sony".into(),
            model: "ILCE-7M3".into(),
            lens: "FE 16-35mm F2.8 GM".into(),
            iso: 400.0,
            shutter: 1.0 / 125.0,
            aperture: 5.6,
            focal_length: 32.0,
            datetime: "2018:03:13 16:38:13".into(),
            gps: Some(graft_raw::Gps {
                latitude: -33.8568,
                longitude: 151.2153,
                altitude: 12.5,
            }),
            ..Default::default()
        };
        let blob = Metadata::from_raw(&meta).exif(Space::DisplayP3, (6000, 4000));
        let exif = exif::Reader::new().read_raw(blob).unwrap();
        let get = |tag| {
            exif.get_field(tag, In::PRIMARY)
                .map(|f| f.display_value().to_string())
                .unwrap_or_default()
        };
        assert_eq!(get(Tag::Make), "\"Sony\"");
        assert_eq!(get(Tag::LensModel), "\"FE 16-35mm F2.8 GM\"");
        assert_eq!(get(Tag::ExposureTime), "1/125");
        assert_eq!(get(Tag::FNumber), "5.6");
        assert_eq!(get(Tag::PhotographicSensitivity), "400");
        assert_eq!(get(Tag::DateTimeOriginal), "2018-03-13 16:38:13");
        assert_eq!(get(Tag::GPSLatitudeRef), "S");
        assert_eq!(get(Tag::ColorSpace), "uncalibrated");
        assert_eq!(get(Tag::Orientation), "row 0 at top and column 0 at left");
        assert_eq!(get(Tag::Software), "\"Graft\"");
    }
}
