//! Floating-point DNGs (HDR merges): deflate-compressed, 32-bit float, the floating-point
//! predictor. The test writes one and decodes it.

use exif::experimental::Writer;
use exif::{Context, Field, In, Rational, SRational, Tag, Value};
use graft_raw::{Layout, RawImage};

const W: u32 = 64;
const H: u32 = 48;

/// Linear RGB of each pixel: red ramps to 2 (brighter than white: an HDR merge), green down
/// the image, blue constant.
fn pixel(x: u32, y: u32) -> [f32; 3] {
    [2.0 * x as f32 / W as f32, y as f32 / H as f32, 0.25]
}

/// One row of a tile with the TIFF floating-point predictor (predictor 3): the bytes of every
/// value split into planes, most significant first, then each byte minus the byte one pixel
/// (three samples) before it.
fn predict_row(values: &[f32], samples: usize) -> Vec<u8> {
    let n = values.len();
    let mut planes = vec![0u8; n * 4];
    for (i, v) in values.iter().enumerate() {
        let b = v.to_be_bytes();
        for (p, byte) in b.iter().enumerate() {
            planes[p * n + i] = *byte;
        }
    }
    for i in (samples..planes.len()).rev() {
        planes[i] = planes[i].wrapping_sub(planes[i - samples]);
    }
    planes
}

fn float_dng() -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..H {
        let row: Vec<f32> = (0..W).flat_map(|x| pixel(x, y)).collect();
        raw.extend(predict_row(&row, 3));
    }
    let tile = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    let tiles: Vec<&[u8]> = vec![&tile];

    let field = |tag: u16, value: Value| Field {
        tag: Tag(Context::Tiff, tag),
        ifd_num: In::PRIMARY,
        value,
    };
    let ascii = |s: &str| Value::Ascii(vec![s.as_bytes().to_vec()]);
    // XYZ → linear sRGB: the "camera" sees sRGB.
    let xyz_to_srgb = [
        3.2406, -1.5372, -0.4986, -0.9689, 1.8758, 0.0415, 0.0557, -0.2040, 1.0570,
    ];
    let fields = vec![
        field(254, Value::Long(vec![0])),
        field(256, Value::Long(vec![W])),
        field(257, Value::Long(vec![H])),
        field(258, Value::Short(vec![32, 32, 32])),
        field(259, Value::Short(vec![8])),
        field(262, Value::Short(vec![34892])),
        field(271, ascii("Graft")),
        field(272, ascii("Float Test")),
        field(274, Value::Short(vec![1])),
        field(277, Value::Short(vec![3])),
        field(284, Value::Short(vec![1])),
        field(317, Value::Short(vec![3])),
        field(322, Value::Long(vec![W])),
        field(323, Value::Long(vec![H])),
        field(339, Value::Short(vec![3, 3, 3])),
        field(50706, Value::Byte(vec![1, 4, 0, 0])),
        field(50708, ascii("Graft Float Test")),
        field(
            50721,
            Value::SRational(
                xyz_to_srgb
                    .iter()
                    .map(|v: &f64| SRational {
                        num: (v * 10000.0).round() as i32,
                        denom: 10000,
                    })
                    .collect(),
            ),
        ),
        field(50778, Value::Short(vec![21])),
        field(
            50728,
            Value::Rational(vec![Rational { num: 1, denom: 1 }; 3]),
        ),
    ];
    let mut writer = Writer::new();
    for f in &fields {
        writer.push_field(f);
    }
    writer.set_tiles(&tiles, In::PRIMARY);
    let mut out = std::io::Cursor::new(Vec::new());
    writer.write(&mut out, true).unwrap();
    out.into_inner()
}

#[test]
fn decodes_deflated_float_dngs() {
    let bytes = float_dng();
    let raw = RawImage::decode(&bytes).unwrap_or_else(|e| panic!("float DNG: {e}"));
    assert_eq!((raw.width, raw.height), (W, H));
    assert_eq!(raw.layout, Layout::Rgb);
    // LibRaw scales the floats to integers; the ratios between values survive, and values
    // above 1.0 (red on the right) are kept, not clipped.
    let at = |x: u32, y: u32| {
        let i = ((y * W + x) * 3) as usize;
        let b = |c: usize| raw.black[0][c];
        [0, 1, 2].map(|c| raw.data[i + c] as f32 - b(c))
    };
    let unit = at(0, 0)[2] / 0.25;
    assert!(unit > 100.0, "scale {unit}");
    for (x, y) in [(10, 5), (40, 30), (63, 47)] {
        let got = at(x, y);
        let want = pixel(x, y);
        for c in 0..3 {
            assert!(
                (got[c] / unit - want[c]).abs() < 0.01,
                "({x},{y}) channel {c}: {} vs {}",
                got[c] / unit,
                want[c]
            );
        }
    }
    assert!(at(63, 0)[0] / unit > 1.9, "HDR values are kept");
    assert!(
        raw.white >= at(63, 0)[0],
        "white {} covers the data",
        raw.white
    );
}
