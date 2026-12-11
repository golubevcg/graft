//! X-Trans demosaicing on the CPU, with Markesteijn's method.
//!
//! Fujifilm's X-Trans sensors repeat their colour pattern every 6 × 6 pixels, which the GPU's
//! colour-difference method only handles roughly. Frank Markesteijn's method (dcraw's, also in
//! LibRaw, RawTherapee and darktable) interpolates green in four directions, fills in red and
//! blue for each, and keeps per pixel the directions whose result is most homogeneous in
//! CIELab. Graft runs LibRaw's 1-pass version ([`graft_raw::xtrans_demosaic`]) on its own
//! mosaic: normalised, white-balanced and with highlights rebuilt, exactly what the GPU would
//! demosaic. Then the GPU only applies the camera matrix and orientation.
//!
//! The method works on 16-bit integers: saturation (1.0) becomes 16384, leaving two stops of
//! room for rebuilt highlights. The frame is cut into blocks (aligned to the pattern, with
//! margins wider than the method's 8-pixel border) that run on all cores.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use graft_raw::{Layout, RawImage};
use half::f16;

const SCALE: f32 = 16384.0;
/// Block core size and margin, multiples of the 6-pixel pattern.
const BLOCK: u32 = 1020;
const MARGIN: u32 = 24;
/// The method's minimum image size.
const MIN: u32 = 512;

/// Blocks along one axis of `n` pixels: (core start, core end, region start, region end).
fn spans(n: u32) -> Vec<(u32, u32, u32, u32)> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < n {
        let mut end = (start + BLOCK).min(n);
        // A tail too short for a margin joins this block.
        if n - end < MARGIN {
            end = n;
        }
        let mut r0 = start.saturating_sub(MARGIN);
        let mut r1 = (end + MARGIN).min(n);
        if r1 - r0 < MIN {
            r0 = r1.saturating_sub(MIN) / 6 * 6;
            r1 = (r0 + MIN).max(r1).min(n);
        }
        out.push((start, end, r0, r1));
        start = end;
    }
    out
}

/// Camera RGB (white-balanced, 1.0 = saturation) as RGBA half floats, or `None` when this
/// isn't an X-Trans mosaic or the method can't run (too small): the GPU then demosaics.
pub(crate) fn demosaic(raw: &RawImage, chroma: Option<[f32; 3]>) -> Option<Vec<f16>> {
    let Layout::Mosaic {
        pattern,
        xtrans: true,
    } = raw.layout
    else {
        return None;
    };
    let (w, h) = (raw.width, raw.height);
    if w < MIN || h < MIN {
        return None;
    }
    let mosaic = crate::highlights::rebuild(raw, raw.as_shot, chroma);
    let blocks: Vec<_> = spans(h)
        .into_iter()
        .flat_map(|y| spans(w).into_iter().map(move |x| (x, y)))
        .collect();
    let out = Mutex::new(vec![f16::ZERO; w as usize * h as usize * 4]);
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    // Each worker needs about 30 MB (its block plus the method's buffers).
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(16);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&((cx0, cx1, rx0, rx1), (cy0, cy1, ry0, ry1))) = blocks.get(i) else {
                        break;
                    };
                    if failed.load(Ordering::Relaxed) {
                        break;
                    }
                    let (rw, rh) = (rx1 - rx0, ry1 - ry0);
                    let mut image = vec![0u16; rw as usize * rh as usize * 4];
                    for y in ry0..ry1 {
                        for x in rx0..rx1 {
                            let c = pattern[(y % 6) as usize][(x % 6) as usize] as usize;
                            let v = mosaic[(y * w + x) as usize];
                            let j = (((y - ry0) * rw + (x - rx0)) * 4) as usize + c;
                            image[j] = (v * SCALE).round().clamp(0.0, 65535.0) as u16;
                        }
                    }
                    // Regions start on multiples of 6: the pattern lines up as is.
                    if graft_raw::xtrans_demosaic(&mut image, (rw, rh), &pattern, &raw.rgb_cam)
                        .is_err()
                    {
                        failed.store(true, Ordering::Relaxed);
                        break;
                    }
                    let mut out = out.lock().expect("no panics while held");
                    for y in cy0..cy1 {
                        for x in cx0..cx1 {
                            let j = (((y - ry0) * rw + (x - rx0)) * 4) as usize;
                            let k = ((y * w + x) * 4) as usize;
                            for c in 0..3 {
                                out[k + c] = f16::from_f32(image[j + c] as f32 / SCALE);
                            }
                            out[k + 3] = f16::ONE;
                        }
                    }
                }
            });
        }
    });
    (!failed.load(Ordering::Relaxed)).then(|| out.into_inner().expect("not poisoned"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_cover_the_frame_on_the_pattern() {
        for n in [512, 600, 1020, 1021, 4170, 6246] {
            let s = spans(n);
            assert_eq!(s.first().unwrap().0, 0);
            assert_eq!(s.last().unwrap().1, n);
            for w in s.windows(2) {
                assert_eq!(w[0].1, w[1].0, "cores are contiguous");
            }
            for &(c0, c1, r0, r1) in &s {
                assert_eq!(r0 % 6, 0, "{n}: region start {r0} on the pattern");
                assert!(r1 - r0 >= MIN, "{n}: region {r0}..{r1} big enough");
                assert!(r0 <= c0 && c1 <= r1);
                // Margins around inner cores.
                assert!(c0 == 0 || c0 - r0 >= 12, "{n}: margin before {c0}");
                assert!(c1 == n || r1 - c1 >= 12, "{n}: margin after {c1}");
            }
        }
    }
}
