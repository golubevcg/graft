//! The workspace's paper: a faint, still grain in its background (`Theme.bg`), so the empty
//! area round the photo and behind the graph reads as a surface (a darkroom's print paper)
//! rather than flat digital grey. One tile, made once, that the window repeats one texel to a
//! device pixel (`Paper` in `app.slint`).
//!
//! Monochrome (every texel moves R, G and B by the same whole step) and neutral (the steps add
//! up to nothing, so the average colour is the background's). Fine grain, plus a softer,
//! larger one (a wrapped blur of more noise) for a paper feel rather than digital noise; both
//! wrap round, so the tile repeats seamlessly. Made from a fixed seed: the same paper every
//! run.

use slint::{Rgb8Pixel, SharedPixelBuffer};

/// The tile's side (px).
pub const TILE: usize = 256;
/// How far the grain strays (8-bit levels): a standard deviation of 1, so about ±2 for nearly
/// all of it, and never past ±3.
const SPREAD: f32 = 1.0;
const LIMIT: i32 = 3;
/// The fine grain's share of the grain's strength (its variance); the rest is the larger,
/// softer grain.
const FINE: f32 = 0.65;
/// How soft the larger grain is: the blur's standard deviation (px).
const SOFT: f32 = 0.9;

/// The tile: background `bg` with the grain.
pub fn tile(bg: [u8; 3]) -> SharedPixelBuffer<Rgb8Pixel> {
    let grain = grain();
    let mut buf = SharedPixelBuffer::<Rgb8Pixel>::new(TILE as u32, TILE as u32);
    for (p, d) in buf.make_mut_slice().iter_mut().zip(&grain) {
        let step = |v: u8| (i32::from(v) + i32::from(*d)).clamp(0, 255) as u8;
        *p = Rgb8Pixel {
            r: step(bg[0]),
            g: step(bg[1]),
            b: step(bg[2]),
        };
    }
    buf
}

/// The grain: each texel's step from the background (levels), row by row; they add up to 0.
pub fn grain() -> Vec<i8> {
    let n = TILE * TILE;
    let mut rng = Rng(0x7061_7065_7267_7261);
    let fine = unit((0..n).map(|_| rng.gauss()).collect());
    let coarse = unit(blur(&(0..n).map(|_| rng.gauss()).collect::<Vec<_>>(), SOFT));
    let (a, b) = (FINE.sqrt(), (1.0 - FINE).sqrt());
    let mix = unit(
        fine.iter()
            .zip(&coarse)
            .map(|(f, c)| a * f + b * c)
            .collect(),
    );
    let exact: Vec<f32> = mix.iter().map(|v| v * SPREAD).collect();
    let mut steps: Vec<i32> = exact
        .iter()
        .map(|v| (v.round() as i32).clamp(-LIMIT, LIMIT))
        .collect();
    // Exactly neutral: the texels rounded furthest the way the sum is off go one step back.
    let sum: i32 = steps.iter().sum();
    if sum != 0 {
        let dir = sum.signum();
        let mut order: Vec<usize> = (0..n).filter(|&i| steps[i] != -dir * LIMIT).collect();
        order.sort_by(|&i, &j| {
            let over = |k: usize| (steps[k] as f32 - exact[k]) * dir as f32;
            over(j).total_cmp(&over(i))
        });
        for &i in order.iter().take(sum.unsigned_abs() as usize) {
            steps[i] -= dir;
        }
    }
    steps.into_iter().map(|s| s as i8).collect()
}

/// `values` (a tile) at mean 0 and standard deviation 1.
fn unit(mut values: Vec<f32>) -> Vec<f32> {
    let n = values.len() as f32;
    let mean = values.iter().sum::<f32>() / n;
    let sd = (values.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt();
    for v in &mut values {
        *v = (*v - mean) / sd;
    }
    values
}

/// A Gaussian blur of a tile (standard deviation `sigma`), wrapping round its edges so it still
/// tiles.
fn blur(values: &[f32], sigma: f32) -> Vec<f32> {
    let r = (3.0 * sigma).ceil() as isize;
    let kernel: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f32 = kernel.iter().sum();
    let t = TILE as isize;
    let pass = |src: &[f32], across: bool| -> Vec<f32> {
        let mut out = vec![0.0; src.len()];
        for y in 0..t {
            for x in 0..t {
                let mut acc = 0.0;
                for (k, w) in kernel.iter().enumerate() {
                    let o = k as isize - r;
                    let (sx, sy) = if across {
                        ((x + o).rem_euclid(t), y)
                    } else {
                        (x, (y + o).rem_euclid(t))
                    };
                    acc += w * src[(sy * t + sx) as usize];
                }
                out[(y * t + x) as usize] = acc / total;
            }
        }
        out
    };
    pass(&pass(values, true), false)
}

/// SplitMix64: small, fast, and the same numbers from the same seed everywhere.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// In (0, 1].
    fn uniform(&mut self) -> f32 {
        ((self.next() >> 40) as f32 + 1.0) / (1u64 << 24) as f32
    }

    /// Normal, mean 0, standard deviation 1 (Box–Muller).
    fn gauss(&mut self) -> f32 {
        let (u, v) = (self.uniform(), self.uniform());
        (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grain_is_faint_neutral_and_still() {
        let g = grain();
        assert_eq!(g.len(), TILE * TILE);
        // Never shifts the average colour.
        assert_eq!(g.iter().map(|&d| i64::from(d)).sum::<i64>(), 0);
        // About ±2 levels: nearly all within it, none past 3.
        assert!(g.iter().all(|d| d.abs() <= 3));
        let within = g.iter().filter(|d| d.abs() <= 2).count() as f32 / g.len() as f32;
        assert!(within > 0.95, "{within}");
        let sd = (g.iter().map(|&d| f32::from(d).powi(2)).sum::<f32>() / g.len() as f32).sqrt();
        assert!((0.9..1.15).contains(&sd), "{sd}");
        // The same every time (never re-randomised).
        assert_eq!(g, grain());
    }

    #[test]
    fn the_tile_is_the_background_moved_evenly() {
        let bg = [0x1D, 0x20, 0x21];
        let tile = tile(bg);
        let grain = grain();
        for (p, d) in tile.as_slice().iter().zip(&grain) {
            let d = i32::from(*d);
            assert_eq!(
                [i32::from(p.r), i32::from(p.g), i32::from(p.b)],
                [
                    i32::from(bg[0]) + d,
                    i32::from(bg[1]) + d,
                    i32::from(bg[2]) + d
                ],
                "monochrome: no colour noise"
            );
        }
    }

    #[test]
    fn grain_has_a_softer_larger_part_and_tiles_seamlessly() {
        let g: Vec<f32> = grain().into_iter().map(f32::from).collect();
        let at = |x: usize, y: usize| g[y * TILE + x];
        // Neighbours agree a little (the larger grain), unlike pure white noise.
        let corr = |pairs: &[(f32, f32)]| {
            let n = pairs.len() as f32;
            pairs.iter().map(|(a, b)| a * b).sum::<f32>()
                / n
                / (pairs.iter().map(|(a, _)| a * a).sum::<f32>() / n)
        };
        let inside: Vec<(f32, f32)> = (0..TILE)
            .flat_map(|y| (0..TILE - 1).map(move |x| (x, y)))
            .map(|(x, y)| (at(x, y), at(x + 1, y)))
            .collect();
        let across_seam: Vec<(f32, f32)> = (0..TILE).map(|y| (at(TILE - 1, y), at(0, y))).collect();
        let (c_in, c_seam) = (corr(&inside), corr(&across_seam));
        assert!((0.1..0.4).contains(&c_in), "{c_in}");
        // Across the seam, as anywhere inside: no edge where tiles meet.
        assert!((c_seam - c_in).abs() < 0.12, "{c_seam} vs {c_in}");
    }
}
