//! What exposure a RAW photo starts at (`graft_core::presets::Start`): the stops that make it,
//! through the standard curve, as bright as the camera's own picture of it (the JPEG inside the
//! RAW file). Cameras place middle grey differently, by model and by mode (highlight priority
//! exposes a stop or more darker and brightens its JPEGs), so no one value suits them all.
//!
//! The two are compared as a whole, not place by place (the camera's picture may be cropped,
//! turned, or corrected for its lens): the brightness of small patches spread over the middle of
//! each, where lenses darken it least, and of those the middle half once sorted. Deep shadows
//! and highlights say more about a camera's own curve than about its exposure.

use graft_core::{NodeKind, Params};
use graft_raw::{Layout, Preview};
use image::{DynamicImage, RgbImage};

use crate::colour;
use crate::maths::{Look, luma, srgb8_to_linear};
use crate::source::RawSource;

/// Patches across and down, over this much of the width and height.
const GRID: (u32, u32) = (96, 64);
const PART: f64 = 0.7;
/// A patch's side, sensor pixels: whole repeats of every colour filter pattern (2 and 6).
const PATCH: u32 = 12;
/// How far it goes either way (the exposure slider goes a stop further), and the slider's step.
const RANGE: f64 = 2.0;
const STEP: f64 = 0.05;

/// The camera's own picture in a RAW file, if it has one that reads.
pub(crate) fn camera_picture(bytes: &[u8]) -> Option<RgbImage> {
    match graft_raw::preview(bytes).ok()?.0 {
        Preview::Jpeg(jpeg) => image::load_from_memory(&jpeg)
            .ok()
            .map(DynamicImage::into_rgb8),
        Preview::Rgb8 {
            width,
            height,
            pixels,
        } => RgbImage::from_raw(width, height, pixels),
    }
}

/// The stops that make `raw` as bright as `camera`, the camera's picture of it (in the
/// exposure slider's steps); `None` for one too small to tell.
pub(crate) fn exposure(raw: &RawSource, camera: &RgbImage) -> Option<f64> {
    let (light, picture) = (patches(raw)?, picture_patches(raw, camera)?);
    let look = Look::new(&Params::defaults(NodeKind::Look));
    let target = middle(picture);
    // How much brighter than the camera's the photo is at `ev`, as the eye sees it.
    let over = |ev: f64| -> f64 {
        let gain = ev.exp2() as f32;
        let ours = light
            .iter()
            .map(|c| luma(look.apply(c.map(|v| v * gain))))
            .collect();
        (middle(ours).iter().zip(&target))
            .map(|(a, b)| a.cbrt() as f64 - b.cbrt() as f64)
            .sum()
    };
    let (mut lo, mut hi) = (-RANGE, RANGE);
    while hi - lo > STEP / 8.0 {
        let mid = (lo + hi) / 2.0;
        if over(mid) < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let steps = ((lo + hi) / 2.0 / STEP).round();
    Some((steps / (1.0 / STEP).round()).clamp(-RANGE, RANGE))
}

/// The middle half of `values`, sorted, at even steps.
fn middle(mut values: Vec<f32>) -> Vec<f32> {
    values.sort_by(f32::total_cmp);
    let last = (values.len() - 1) as f64;
    (0..=10)
        .map(|i| values[((0.25 + 0.05 * i as f64) * last).round() as usize])
        .collect()
}

/// The top left corners of patches of `side` pixels, spread evenly over an image's middle.
fn corners((width, height): (u32, u32), side: u32) -> Option<impl Iterator<Item = (u32, u32)>> {
    let (w, h) = (width.checked_sub(side)?, height.checked_sub(side)?);
    let at = |i: u32, n: u32, room: u32| {
        let t = i as f64 / (n - 1) as f64 - 0.5;
        ((0.5 + t * PART) * room as f64).round() as u32
    };
    Some((0..GRID.0 * GRID.1).map(move |i| (at(i % GRID.0, GRID.0, w), at(i / GRID.0, GRID.1, h))))
}

/// The RAW's light in each patch (linear Rec.2020, as it is developed at no exposure).
fn patches(source: &RawSource) -> Option<Vec<[f32; 3]>> {
    let raw = &source.raw;
    let patch = |(x0, y0): (u32, u32)| {
        let (mut sum, mut n) = ([0.0f32; 3], [0u32; 3]);
        for y in y0..y0 + PATCH {
            for x in x0..x0 + PATCH {
                let i = y as usize * raw.width as usize + x as usize;
                let (px, py) = ((x % 6) as usize, (y % 6) as usize);
                match &raw.layout {
                    Layout::Mosaic { pattern, .. } => {
                        let c = pattern[py][px] as usize;
                        sum[c] += raw.data[i] as f32 - raw.black[py][px];
                        n[c] += 1;
                    }
                    Layout::Rgb => {
                        for c in 0..3 {
                            sum[c] += raw.data[i * 3 + c] as f32 - raw.black[0][c];
                            n[c] += 1;
                        }
                    }
                }
            }
        }
        let black = match raw.layout {
            Layout::Rgb => raw.black[0][1],
            Layout::Mosaic { .. } => raw.black.as_flattened().iter().sum::<f32>() / 36.0,
        };
        let full = (raw.white - black).max(1.0);
        let camera =
            [0, 1, 2].map(|c| (sum[c] / n[c].max(1) as f32 / full * raw.as_shot[c]) as f64);
        colour::mul_vec(&source.to_working, camera).map(|v| (v as f32 * source.gain).max(0.0))
    };
    Some(
        corners((raw.width, raw.height), PATCH)?
            .map(patch)
            .collect(),
    )
}

/// The brightness of the camera's picture (linear) in as many patches, as big a part of it.
fn picture_patches(raw: &RawSource, camera: &RgbImage) -> Option<Vec<f32>> {
    let to_working = colour::srgb_to_rec2020();
    let (w, h) = camera.dimensions();
    if w.min(h) < 32 {
        return None;
    }
    let side = (PATCH * w.max(h) / raw.raw.width.max(raw.raw.height)).max(1);
    let patch = |(x0, y0): (u32, u32)| {
        let mut sum = [0.0f64; 3];
        for y in y0..y0 + side {
            for x in x0..x0 + side {
                let px = camera.get_pixel(x, y).0;
                for c in 0..3 {
                    sum[c] += srgb8_to_linear(px[c]) as f64;
                }
            }
        }
        let mean = sum.map(|v| v / (side * side) as f64);
        luma(colour::mul_vec(&to_working, mean).map(|v| v as f32))
    };
    Some(corners((w, h), side)?.map(patch).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SourceImage;
    use crate::maths::linear_to_srgb8;
    use crate::source::Pixels;
    use graft_raw::{Metadata, RawImage};

    const SIZE: (u32, u32) = (900, 600);
    const BLACK: f32 = 512.0;
    const WHITE: f32 = 16383.0;

    /// A grey ramp across the sensor, dark to light, every filter seeing the same.
    fn light(x: u32) -> f32 {
        0.01 * 40f32.powf(x as f32 / SIZE.0 as f32)
    }

    fn raw(layout: Layout) -> SourceImage {
        let channels = if layout == Layout::Rgb { 3 } else { 1 };
        // Green twice as sensitive as red and blue, as shot put right.
        let as_shot = [2.0, 1.0, 2.0];
        let mut data = Vec::new();
        for y in 0..SIZE.1 {
            for x in 0..SIZE.0 {
                for c in 0..channels {
                    let c = match layout {
                        Layout::Rgb => c,
                        Layout::Mosaic { pattern, .. } => {
                            pattern[y as usize % 6][x as usize % 6] as usize
                        }
                    };
                    let v = light(x) / as_shot[c] * (WHITE - BLACK) + BLACK;
                    data.push(v.round() as u16);
                }
            }
        }
        let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        SourceImage::from_raw(
            "ramp",
            RawImage {
                width: SIZE.0,
                height: SIZE.1,
                layout,
                data,
                black: [[BLACK; 6]; 6],
                white: WHITE,
                as_shot,
                cam_xyz: None,
                rgb_cam: id,
                flip: 0,
                baseline_exposure: 0.0,
                meta: Metadata::default(),
            },
        )
    }

    /// The camera's picture of it, `ev` stops brighter through the standard curve: a smaller
    /// one, turned, as cameras may store it.
    fn picture(ev: f32) -> RgbImage {
        let look = Look::new(&Params::defaults(NodeKind::Look));
        RgbImage::from_fn(SIZE.1 / 3, SIZE.0 / 3, |_, y| {
            let v = light(y * 3) * ev.exp2();
            image::Rgb(look.apply([v; 3]).map(linear_to_srgb8))
        })
    }

    #[test]
    fn a_raw_starts_as_bright_as_the_cameras_picture() {
        let bayer = Layout::Mosaic {
            pattern: std::array::from_fn(|y| {
                std::array::from_fn(|x| [[0, 1], [1, 2]][y % 2][x % 2])
            }),
            xtrans: false,
        };
        for layout in [bayer, Layout::Rgb] {
            let source = raw(layout);
            let Pixels::Raw(source) = &source.pixels else {
                unreachable!()
            };
            for ev in [0.0, 0.7, 1.55, -0.4] {
                let measured = exposure(source, &picture(ev)).unwrap();
                assert!((measured - ev as f64).abs() <= STEP, "{ev}: {measured}");
            }
            // Never past a stop short of what the slider reaches; nothing from a picture of nothing.
            assert_eq!(exposure(source, &picture(4.0)), Some(RANGE));
            assert_eq!(exposure(source, &RgbImage::new(1, 1)), None);
        }
    }
}
