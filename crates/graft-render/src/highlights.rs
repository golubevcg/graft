//! Highlight reconstruction, the CPU half.
//!
//! Where a photosite reached the sensor's saturation, its true value is lost. Clipping every
//! channel at the lowest saturation keeps such highlights neutral but throws colour away (a
//! sunset turns white). Graft rebuilds them with **inpaint opposed**, darktable's default
//! method:
//!
//! - In a clipped photosite of colour *c*, the other two colours around it (3 × 3) usually
//!   still hold real values. Their mean (taken over cube roots, which keeps one bright channel
//!   from dominating) says how bright the spot is.
//! - The colour of the clipped area is assumed to be that of its surroundings: just outside
//!   the clipped areas, the typical difference between colour *c* and that opposed mean is the
//!   **chroma** for *c*. It is measured here, once per photo, on the CPU.
//! - On the GPU (`shaders/raw/highlights.wgsl`, `rgb.wgsl`), a clipped value becomes
//!   `max(value, opposed mean + chroma)`: never darker than what was recorded.
//!
//! Values are black-subtracted, scaled so saturation is 1 and white-balanced, as on the GPU.

use graft_raw::{Layout, RawImage};

/// A value at or above this fraction of its channel's saturation counts as clipped
/// (darktable's 0.987: a hair below saturation, where sensors stop being linear).
pub const CLIP: f32 = 0.987;

/// Values below this fraction of their channel's saturation are too dark (too noisy) to tell
/// the colour of the clipped area.
const DARK: [f32; 3] = [0.03, 0.125, 0.03];

/// Photosites are grouped into 3 × 3 blocks to find the clipped areas, which are then grown by
/// this many blocks to reach the unclipped photosites around them.
const BLOCK: usize = 3;
const GROW: usize = 2;

/// White-balanced, normalised values of a RAW image, as the GPU sees them.
struct Values<'a> {
    raw: &'a RawImage,
    wb: [f32; 3],
    /// Mosaic colour per `[y % 6][x % 6]`; `None` for full-colour data.
    pattern: Option<[[u8; 6]; 6]>,
}

impl Values<'_> {
    fn channels(&self) -> usize {
        if self.pattern.is_some() { 1 } else { 3 }
    }

    /// Colour and value of sample `i` (0..channels) at (x, y).
    fn at(&self, x: usize, y: usize, i: usize) -> (usize, f32) {
        let raw = self.raw;
        let w = raw.width as usize;
        match self.pattern {
            Some(p) => {
                let c = p[y % 6][x % 6] as usize;
                let b = raw.black[y % 6][x % 6];
                let v = raw.data[y * w + x] as f32;
                (c, ((v - b) / (raw.white - b)).max(0.0) * self.wb[c])
            }
            None => {
                let b = raw.black[0][i];
                let v = raw.data[(y * w + x) * 3 + i] as f32;
                (i, ((v - b) / (raw.white - b)).max(0.0) * self.wb[i])
            }
        }
    }

    /// The opposed mean for colour `c` at (x, y): the 3 × 3 mean of each colour, as cube
    /// roots, averaged over the two colours other than `c`, cubed. Mirrors the GPU.
    fn opposed(&self, x: usize, y: usize, c: usize) -> f32 {
        let (w, h) = (self.raw.width as usize, self.raw.height as usize);
        let mut sum = [0.0f32; 3];
        let mut n = [0.0f32; 3];
        for yy in y.saturating_sub(1)..(y + 2).min(h) {
            for xx in x.saturating_sub(1)..(x + 2).min(w) {
                for i in 0..self.channels() {
                    let (k, v) = self.at(xx, yy, i);
                    sum[k] += v;
                    n[k] += 1.0;
                }
            }
        }
        let root = |k: usize| {
            if n[k] > 0.0 {
                (sum[k] / n[k]).cbrt()
            } else {
                0.0
            }
        };
        let (a, b) = match c {
            0 => (1, 2),
            1 => (0, 2),
            _ => (0, 1),
        };
        (0.5 * (root(a) + root(b))).powi(3)
    }
}

/// The chroma of each colour around the clipped areas (see the module docs), or `None` when
/// nothing clips. `wb` is the white balance the GPU applies.
pub fn opposed_chroma(raw: &RawImage, wb: [f32; 3]) -> Option<[f32; 3]> {
    let pattern = match raw.layout {
        Layout::Mosaic { pattern, .. } => Some(pattern),
        Layout::Rgb => None,
    };
    let values = Values { raw, wb, pattern };
    let (w, h) = (raw.width as usize, raw.height as usize);
    if w < 3 || h < 3 {
        return None;
    }
    let clip = wb.map(|v| v * CLIP);

    // Clipped areas per colour, by 3 × 3 block.
    let (bw, bh) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
    let mut mask = vec![[false; 3]; bw * bh];
    let mut any = false;
    for_rows(h, |rows| {
        let mut local = Vec::new();
        for y in rows {
            for x in 0..w {
                for i in 0..values.channels() {
                    let (c, v) = values.at(x, y, i);
                    if v >= clip[c] {
                        local.push(((y / BLOCK) * bw + x / BLOCK, c));
                    }
                }
            }
        }
        local
    })
    .into_iter()
    .for_each(|(block, c)| {
        mask[block][c] = true;
        any = true;
    });
    if !any {
        return None;
    }

    // Grown by GROW blocks: separably, rows then columns.
    let grow = |mask: &[[bool; 3]], (bw, bh): (usize, usize), across: bool| {
        let mut out = vec![[false; 3]; bw * bh];
        for by in 0..bh {
            for bx in 0..bw {
                let (pos, len) = if across { (bx, bw) } else { (by, bh) };
                let lo = pos.saturating_sub(GROW);
                let hi = (pos + GROW).min(len - 1);
                for p in lo..=hi {
                    let src = if across {
                        mask[by * bw + p]
                    } else {
                        mask[p * bw + bx]
                    };
                    for c in 0..3 {
                        out[by * bw + bx][c] |= src[c];
                    }
                }
            }
        }
        out
    };
    let near = grow(&grow(&mask, (bw, bh), true), (bw, bh), false);

    // Unclipped, not-too-dark values near clipped areas of their colour.
    let sums = for_rows(h, |rows| {
        let mut sum = [0.0f64; 3];
        let mut count = [0u64; 3];
        for y in rows {
            for x in 0..w {
                let block = near[(y / BLOCK) * bw + x / BLOCK];
                for i in 0..values.channels() {
                    let (c, v) = values.at(x, y, i);
                    if block[c] && v > DARK[c] * clip[c] && v < clip[c] {
                        sum[c] += (v - values.opposed(x, y, c)) as f64;
                        count[c] += 1;
                    }
                }
            }
        }
        vec![(sum, count)]
    });
    let mut chroma = [0.0f32; 3];
    for c in 0..3 {
        let (s, n) = sums
            .iter()
            .fold((0.0, 0), |(s, n), (sum, count)| (s + sum[c], n + count[c]));
        if n > 0 {
            chroma[c] = (s / n as f64) as f32;
        }
    }
    Some(chroma)
}

/// The white-balanced mosaic with clipped highlights rebuilt, as `shaders/raw/highlights.wgsl`
/// computes it (for demosaicing on the CPU: X-Trans). Mosaic data only.
pub(crate) fn rebuild(raw: &RawImage, wb: [f32; 3], chroma: Option<[f32; 3]>) -> Vec<f32> {
    let Layout::Mosaic { pattern, .. } = raw.layout else {
        return Vec::new();
    };
    let values = Values {
        raw,
        wb,
        pattern: Some(pattern),
    };
    let (w, h) = (raw.width as usize, raw.height as usize);
    let clip = wb.map(|v| v * CLIP);
    for_rows(h, |rows| {
        let mut out = Vec::with_capacity(rows.len() * w);
        for y in rows {
            for x in 0..w {
                let (c, v) = values.at(x, y, 0);
                out.push(match chroma {
                    Some(chroma) if v >= clip[c] => v.max(values.opposed(x, y, c) + chroma[c]),
                    _ => v,
                });
            }
        }
        out
    })
}

/// Runs `f` over bands of rows `0..h` on all cores and concatenates the results.
fn for_rows<T: Send>(h: usize, f: impl Fn(std::ops::Range<usize>) -> Vec<T> + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(16);
    let band = h.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..h)
            .step_by(band)
            .map(|y0| {
                let f = &f;
                scope.spawn(move || f(y0..(y0 + band).min(h)))
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("highlight worker"))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_raw::Metadata;

    /// RGGB mosaic of a flat colour (white-balanced values `rgb`, white 1000, black 0), with a
    /// bright disc where every channel is `factor` times brighter (clipped where that passes
    /// saturation).
    fn mosaic(rgb: [f32; 3], wb: [f32; 3], factor: f32) -> RawImage {
        let (w, h) = (90u32, 60u32);
        let pattern = [[0, 1, 0, 1, 0, 1], [1, 2, 1, 2, 1, 2]].repeat(3);
        let pattern: [[u8; 6]; 6] = pattern.try_into().unwrap();
        let mut data = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let c = pattern[(y % 6) as usize][(x % 6) as usize] as usize;
                let inside = ((x as f32 - 45.0).powi(2) + (y as f32 - 30.0).powi(2)).sqrt() < 15.0;
                let v = rgb[c] * if inside { factor } else { 1.0 } / wb[c];
                data.push((v * 1000.0).min(1000.0) as u16);
            }
        }
        RawImage {
            width: w,
            height: h,
            layout: Layout::Mosaic {
                pattern,
                xtrans: false,
            },
            data,
            black: [[0.0; 6]; 6],
            white: 1000.0,
            as_shot: wb,
            cam_xyz: None,
            rgb_cam: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            flip: 0,
            baseline_exposure: 0.0,
            meta: Metadata::default(),
        }
    }

    #[test]
    fn nothing_clips_nothing_to_do() {
        let wb = [2.0, 1.0, 1.5];
        assert_eq!(opposed_chroma(&mosaic([0.3, 0.4, 0.2], wb, 1.5), wb), None);
    }

    #[test]
    fn chroma_is_the_colour_around_the_clipped_area() {
        // An orange patch: green clips inside the disc, red and blue don't.
        let wb = [2.0, 1.0, 1.6];
        let rgb = [0.45, 0.30, 0.12];
        let raw = mosaic(rgb, wb, 3.5);
        let chroma = opposed_chroma(&raw, wb).expect("green clips");
        // Around the disc the colour is flat, so chroma = value − opposed mean exactly.
        let opposed = |a: f32, b: f32| (0.5 * (a.cbrt() + b.cbrt())).powi(3);
        let want = [
            rgb[0] - opposed(rgb[1], rgb[2]),
            rgb[1] - opposed(rgb[0], rgb[2]),
            rgb[2] - opposed(rgb[0], rgb[1]),
        ];
        // Only green clipped, so only green has a chroma measured. Photosites right at the
        // disc's edge see some of its brighter red and blue, which pulls the average down a
        // little (darktable's method does the same).
        assert!(
            (chroma[1] - want[1]).abs() < 0.025,
            "{chroma:?} vs {want:?}"
        );
        assert_eq!((chroma[0], chroma[2]), (0.0, 0.0));
    }
}
