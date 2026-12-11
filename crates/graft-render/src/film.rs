//! Film v1: a stock's negative, printed on paper and scanned (see `shaders/nodes/film.wgsl`
//! and `shaders/film_blur.wgsl`; the stocks and papers are data, in `graft_core::film`).
//!
//! In order:
//!
//! 1. **Halation.** Light far above grey reaches the film base and comes back into the
//!    emulsion, mostly the red layer: the red layer's exposure above a soft threshold, spread
//!    wide (three Gaussians, sized in millimetres on the film) and added back as exposure where
//!    it spreads past the light's own area. (A stock's curves are measured on even patches, so
//!    an even area's own halation is in them already: a bright sky doesn't turn red.)
//! 2. **Negative.** Scene light (working RGB, linear) exposes each layer through the stock's
//!    sensitivities. Each layer's characteristic curve turns log exposure into density: a toe,
//!    a straight section, a soft shoulder that never clips. Film exposure and Push/Pull move the
//!    scene along the curve (pushing also raises gamma and fog). Interlayer effects mix the
//!    layers' densities. Development edge effects push density away from its local mean.
//! 3. **Grain.** Density noise: a field shared by the layers and one per layer (partly
//!    correlated), clumps at three sizes in micrometres on the film, stronger where the density
//!    is. Its positions are film positions, so a smaller render shows the same grain averaged.
//! 4. **Print.** Light through the negative exposes the paper's layers, whose curves turn it
//!    into dye density. The printer is balanced so scene grey prints as grey (the orange mask
//!    cancels), plus the stock's own tint, the C/M/Y filtration and Print exposure (grey printed
//!    that many stops brighter). A black-and-white paper sees one mix of the printer's light and
//!    has a grade. Bloom mixes in the print spread wide, as a diffusing enlarger lens does.
//! 5. **Scan.** Paper white is display white; the paper black the film base prints at normal
//!    settings is display black. The output is display-referred, 0..1.
//!
//! With Print off the negative itself is scanned: inverted, its base taken away, grey at 0.18
//! and +6 stops at white, with a soft shoulder.
//!
//! A display-referred input (a JPEG: the camera's curve is already in it) is first taken back
//! to scene light through the inverse of a Look curve.
//!
//! The constants are worked out here in f64 ([`FilmNode::new`]); [`FilmNode::render`] mirrors
//! the passes in f32, with the intermediate images rounded to half floats as the GPU stores
//! them, and [`FilmNode::apply`] is the per-pixel tone alone.

use graft_core::film::{self, Paper, Stock};
use graft_core::{NodeId, NodeKind, Params};

use crate::kernel::level_size;
use crate::maths::{LinearImage, Look, box_pyramid, pcg, value_noise};

const LOG2_10: f32 = std::f32::consts::LOG2_10;
const LOG10_2: f32 = std::f32::consts::LOG10_2;
const GREY: f64 = 0.18;

/// Halation's falloff: Gaussians at these multiples of its radius, with these weights.
pub const HALATION_SPREAD: [(f32, f32); 3] = [(0.3, 0.5), (1.0, 0.33), (2.5, 0.17)];
/// Bloom's: Gaussians of these sigmas (millimetres on the film), with these weights.
pub const BLOOM_SPREAD: [(f32, f32); 3] = [(0.12, 0.45), (0.4, 0.35), (1.2, 0.2)];
/// Bloom 100 mixes this much of the spread print in.
const BLOOM_MAX: f64 = 0.5;
/// The halation threshold's soft ramp, in stops either side of it.
const THRESHOLD_SOFT: f64 = 1.0;
/// A display-referred input is taken back through the Look curve of this slope and white point
/// (stops above grey): display white becomes light 4.5 stops over grey.
const DISPLAY_SLOPE: f64 = 1.4;
const DISPLAY_WHITE: f64 = 4.5;
/// The side of a square with the area of the 48 µm round aperture RMS granularity is measured
/// through, in micrometres.
const APERTURE_UM: f64 = 42.54;
/// Edge effects fade out below this sigma in pixels (they are finer than the render shows).
const EDGE_MIN_SIGMA: f32 = 1.5;

/// What the kernel outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilmMode {
    /// A colour paper.
    Colour = 0,
    /// A black-and-white paper: one exposure from the printer's three lights.
    MonoPaper = 1,
    /// Print off: the negative scanned.
    Negative = 2,
}

/// Kernel constants (f32, as the GPU reads them), for one input size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilmNode {
    /// Scene light → each layer's exposure (a black-and-white stock's row three times).
    pub sensitivity: [[f32; 3]; 3],
    /// Each layer's curve: where its toe is (log10 exposure; Film exposure and push folded in),
    /// the toe's softness, gamma, the shoulder's range and hardness, base density.
    pub toe: [f32; 3],
    pub softness: [f32; 3],
    pub gamma: [f32; 3],
    pub range: [f32; 3],
    pub shoulder: [f32; 3],
    pub base: [f32; 3],
    pub interlayer: [[f32; 3]; 3],
    pub mode: FilmMode,
    /// The printer's light per channel (log10).
    pub light: [f32; 3],
    pub paper_base: [f32; 3],
    pub paper_softness: [f32; 3],
    pub paper_gamma: [f32; 3],
    pub paper_range: [f32; 3],
    pub paper_shoulder: [f32; 3],
    /// Paper layers' density → display channels' density: dye crosstalk, or a black-and-white
    /// paper's image tone (diagonal).
    pub paper_dyes: [[f32; 3]; 3],
    /// A black-and-white paper's sensitivity to the printer's red, green and blue light.
    pub paper_weights: [f32; 3],
    /// Reflectance scanned as black and as white.
    pub black: [f32; 3],
    pub white: [f32; 3],
    /// Print off: the density above base scanned as white, and the power that puts grey at
    /// 0.18.
    pub scan_white: [f32; 3],
    pub scan_power: [f32; 3],
    /// Halation: the red layer's exposure (log10) where it starts and where it is full, its
    /// strength (0: none) and each layer's share, and its radius in pixels.
    pub threshold: [f32; 2],
    pub halation: f32,
    pub tint: [f32; 3],
    pub halation_radius: f32,
    /// A display-referred input: the Look curve it is taken back through (M, c, K).
    pub display: Option<[f32; 3]>,
    /// Grain: its strength (density, at density 1; 0: none), the shared and per-layer fields'
    /// weights, its seed, the layers' and the shared field's clump sizes (µm) and a pixel's
    /// size on the film (µm).
    pub grain: f32,
    pub shared: f32,
    pub layered: f32,
    pub seed: u32,
    pub cells: [f32; 4],
    pub pixel_um: f32,
    /// Edge effects: strength (0: none) and the sigma of the mean they push away from (px).
    pub edge: f32,
    pub edge_sigma: f32,
    /// How much of the spread print is mixed in (0: none), and a millimetre in pixels.
    pub bloom: f32,
    pub px_per_mm: f32,
}

fn softplus(z: f64) -> f64 {
    if z > 20.0 { z } else { z.exp().ln_1p() }
}

/// The shoulder: `v` levelled off towards `range`, never past it.
fn shoulder(v: f64, range: f64, n: f64) -> f64 {
    v / (1.0 + (v / range).powf(n)).powf(1.0 / n)
}

fn mul(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

fn f32s(v: [f64; 3]) -> [f32; 3] {
    v.map(|x| x as f32)
}

fn f32m(m: [[f64; 3]; 3]) -> [[f32; 3]; 3] {
    m.map(f32s)
}

/// The negative's curves for one development (f64, for working out the printer).
struct Negative {
    /// Stops the film is exposed over the scene, as far as its curve goes.
    gain: f64,
    /// Gamma relative to normal development.
    contrast: f64,
    sensitivity: [[f64; 3]; 3],
    toe: [f64; 3],
    softness: [f64; 3],
    gamma: [f64; 3],
    range: [f64; 3],
    shoulder: [f64; 3],
    base: [f64; 3],
    interlayer: [[f64; 3]; 3],
}

impl Negative {
    /// `stock` exposed `ev` stops over the scene and pushed `push` stops.
    fn new(stock: &Stock, ev: f64, push: f64) -> Self {
        let p = &stock.push;
        // Rated faster: exposed less; developed longer: some speed back.
        let gain = ev + push * (p.speed - 1.0);
        let contrast = 1.0 + push * if push > 0.0 { p.gamma } else { p.pull_gamma };
        let layer = |c: usize| &stock.layers[c.min(stock.layers.len() - 1)];
        let x_grey = GREY.log10();
        Negative {
            gain,
            contrast,
            sensitivity: [0, 1, 2].map(|c| stock.sensitivity[c.min(stock.sensitivity.len() - 1)]),
            toe: [0, 1, 2].map(|c| x_grey - (layer(c).toe + gain) * 2f64.log10()),
            softness: [0, 1, 2].map(|c| layer(c).toe_softness),
            gamma: [0, 1, 2].map(|c| layer(c).gamma * contrast),
            range: [0, 1, 2].map(|c| layer(c).range),
            shoulder: [0, 1, 2].map(|c| layer(c).shoulder),
            base: [0, 1, 2].map(|c| layer(c).base + p.fog * push.max(0.0)),
            interlayer: if stock.is_mono() {
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            } else {
                stock.interlayer
            },
        }
    }

    /// Density (with base) of each layer for scene light `rgb`.
    fn density(&self, rgb: [f64; 3]) -> [f64; 3] {
        let e = mul(&self.sensitivity, rgb);
        let above = [0, 1, 2].map(|c| {
            let x = e[c].max(1e-10).log10();
            let s = self.softness[c];
            let u = s * softplus((x - self.toe[c]) / s);
            shoulder(self.gamma[c] * u, self.range[c], self.shoulder[c])
        });
        let mixed = mul(&self.interlayer, above);
        [0, 1, 2].map(|c| self.base[c] + mixed[c])
    }
}

/// The paper's curves, per display channel (f64).
struct Print {
    mono: bool,
    weights: [f64; 3],
    base: [f64; 3],
    softness: [f64; 3],
    gamma: [f64; 3],
    range: [f64; 3],
    shoulder: [f64; 3],
    dyes: [[f64; 3]; 3],
}

impl Print {
    fn new(paper: &Paper, grade: f64) -> Self {
        let layer = |c: usize| &paper.layers[c.min(paper.layers.len() - 1)];
        let mono = paper.is_mono();
        let t = paper.tone;
        Print {
            mono,
            weights: paper.sensitivity,
            base: paper.base,
            softness: [0, 1, 2].map(|c| layer(c).toe_softness),
            gamma: [0, 1, 2].map(|c| layer(c).gamma * grade),
            range: [0, 1, 2].map(|c| layer(c).range),
            shoulder: [0, 1, 2].map(|c| layer(c).shoulder),
            dyes: if mono {
                [[t[0], 0.0, 0.0], [0.0, t[1], 0.0], [0.0, 0.0, t[2]]]
            } else {
                paper.crosstalk
            },
        }
    }

    /// Density above base of layer `c` exposed to `x` (log10).
    fn curve(&self, c: usize, x: f64) -> f64 {
        let s = self.softness[c];
        shoulder(
            self.gamma[c] * s * softplus(x / s),
            self.range[c],
            self.shoulder[c],
        )
    }

    /// The exposure (log10) that gives layer `c` density `v` above base.
    fn inverse(&self, c: usize, v: f64) -> f64 {
        let (mut lo, mut hi) = (-10.0, 10.0);
        for _ in 0..100 {
            let mid = (lo + hi) / 2.0;
            if self.curve(c, mid) < v {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        (lo + hi) / 2.0
    }

    /// Each display channel's density for a negative of density `d` under printer light
    /// `light` (log10).
    fn density(&self, d: [f64; 3], light: [f64; 3]) -> [f64; 3] {
        let exposure = [0, 1, 2].map(|c| light[c] - d[c]);
        let x = if self.mono {
            let e: f64 = (0..3)
                .map(|c| self.weights[c] * 10f64.powf(exposure[c]))
                .sum();
            [e.log10(); 3]
        } else {
            exposure
        };
        let v = mul(&self.dyes, [0, 1, 2].map(|c| self.curve(c, x[c])));
        [0, 1, 2].map(|c| self.base[c] + v[c])
    }

    /// The paper exposures (log10, per layer) that scan as display `y`, given the scan's black
    /// and white reflectance.
    fn exposure_for(&self, y: f64, black: [f64; 3], white: [f64; 3]) -> [f64; 3] {
        let density = [0, 1, 2].map(|c| -(black[c] + y * (white[c] - black[c])).log10());
        if self.mono {
            // One exposure; the green channel's tone sets it.
            let v = (density[1] - self.base[1]) / self.dyes[1][1];
            [self.inverse(1, v); 3]
        } else {
            [0, 1, 2].map(|c| self.inverse(c, density[c] - self.base[c]))
        }
    }

    /// Printer light (log10) that exposes the paper by `x` where the negative has density `d`
    /// (grey), with `filter` added (colour papers only).
    fn light(&self, x: [f64; 3], d: [f64; 3], filter: [f64; 3]) -> [f64; 3] {
        if self.mono {
            let e: f64 = (0..3).map(|c| self.weights[c] * 10f64.powf(-d[c])).sum();
            [x[1] - e.log10(); 3]
        } else {
            [0, 1, 2].map(|c| x[c] + d[c] + filter[c])
        }
    }
}

/// A slider where 50 is the stock's own value: 0 to twice it.
fn share(v: f64) -> f64 {
    v / 50.0
}

/// A slider where 50 is the stock's own size: half to twice it.
fn scale(v: f64) -> f64 {
    ((v - 50.0) / 50.0).exp2()
}

impl FilmNode {
    /// For an input of `size` pixels (the whole frame, its long side the format's); `id` seeds
    /// the grain.
    pub fn new(p: &Params, id: NodeId, size: (u32, u32)) -> Self {
        let k = NodeKind::Film;
        let stock = film::stock(p.choice(k, "stock"));
        let paper = film::paper(p.choice(k, "paper"));
        let mono = stock.is_mono() || paper.is_mono();
        let printed = p.bool(k, "print");
        // A grade is a step of about 1.22× in contrast; grade 2 is the paper's own.
        let grade = if mono {
            1.22f64.powf(p.float(k, "grade") - 2.0)
        } else {
            1.0
        };
        let print = Print::new(paper, grade);
        let filter = [
            p.float(k, "cyan") / 100.0,
            p.float(k, "magenta") / 100.0,
            p.float(k, "yellow") / 100.0,
        ];

        // The scan's black and white: worked out at normal settings, so exposing or printing
        // differently shows (thin negatives print grey blacks).
        let white = print.base.map(|b| 10f64.powf(-b));
        let normal = Negative::new(stock, 0.0, 0.0);
        let grey = normal.density([GREY; 3]);
        // Start from the paper's deepest black, then the film base's.
        let mut black = [0, 1, 2].map(|c| {
            let v: f64 = (0..3).map(|k| print.dyes[c][k] * print.range[k]).sum();
            10f64.powf(-(print.base[c] + v))
        });
        for _ in 0..4 {
            let x = print.exposure_for(GREY, black, white);
            let light = print.light(x, grey, stock.print_bias);
            black = print.density(normal.base, light).map(|d| 10f64.powf(-d));
        }

        // These settings: grey prints `print_exposure` stops brighter than grey.
        let negative = Negative::new(stock, p.float(k, "exposure"), p.float(k, "push"));
        let grey = negative.density([GREY; 3]);
        let y = (GREY * p.float(k, "print_exposure").exp2()).min(0.98);
        let x = print.exposure_for(y, black, white);
        let light = print.light(x, grey, [0, 1, 2].map(|c| stock.print_bias[c] + filter[c]));

        // Print off: grey at 0.18, +6 stops at white.
        let bright = negative.density([GREY * 64.0; 3]);
        let scan_white = [0, 1, 2].map(|c| bright[c] - negative.base[c]);
        let scan_power = [0, 1, 2].map(|c| {
            let g = ((grey[c] - negative.base[c]) / scan_white[c]).clamp(1e-6, 0.999);
            GREY.ln() / g.ln()
        });

        // The frame: the input's long side is the format's.
        let px_per_mm = size.0.max(size.1).max(1) as f64 / film::format_mm(p.choice(k, "format"));

        // Halation, on the red layer's exposure above the threshold (relative to the film's
        // grey, so exposing the film more makes more of it).
        let h = &stock.halation;
        let at = GREY.log10() + (h.threshold - negative.gain) * 2f64.log10();
        let soft = THRESHOLD_SOFT * 2f64.log10();
        let halation = if p.bool(k, "halation") {
            h.strength * share(p.float(k, "halation_amount"))
        } else {
            0.0
        };

        let display = (p.choice(k, "input") == "display").then(|| {
            let (m, c, k) = Look::solve(DISPLAY_SLOPE, GREY * DISPLAY_WHITE.exp2());
            [m as f32, c as f32, k as f32]
        });

        // Grain: the stock's RMS granularity (through the 48 µm aperture) is clumps of its
        // size averaged over the aperture, so a clump on its own varies by aperture / size
        // times that. Pushing raises it with the gamma. Normalised at density 1.
        let g = &stock.grain;
        let grain = if p.bool(k, "grain") {
            g.rms / 1000.0 * APERTURE_UM / g.size_um
                * negative.contrast
                * share(p.float(k, "grain_amount"))
                / 1.04f64.sqrt()
        } else {
            0.0
        };
        let cell = g.size_um * scale(p.float(k, "grain_size"));
        let colour = if stock.is_mono() {
            0.0
        } else {
            let s = share(p.float(k, "grain_colour"));
            if s <= 1.0 {
                g.colour * s
            } else {
                g.colour + (1.0 - g.colour) * (s - 1.0)
            }
        };

        let edge_sigma = (stock.edge.radius_mm * px_per_mm) as f32;
        let edge = stock.edge.strength as f32 * (edge_sigma / EDGE_MIN_SIGMA).min(1.0).powi(2);

        FilmNode {
            sensitivity: f32m(negative.sensitivity),
            toe: f32s(negative.toe),
            softness: f32s(negative.softness),
            gamma: f32s(negative.gamma),
            range: f32s(negative.range),
            shoulder: f32s(negative.shoulder),
            base: f32s(negative.base),
            interlayer: f32m(negative.interlayer),
            mode: if !printed {
                FilmMode::Negative
            } else if paper.is_mono() {
                FilmMode::MonoPaper
            } else {
                FilmMode::Colour
            },
            light: f32s(light),
            paper_base: f32s(print.base),
            paper_softness: f32s(print.softness),
            paper_gamma: f32s(print.gamma),
            paper_range: f32s(print.range),
            paper_shoulder: f32s(print.shoulder),
            paper_dyes: f32m(print.dyes),
            paper_weights: f32s(print.weights),
            black: f32s(black),
            white: f32s(white),
            scan_white: f32s(scan_white),
            scan_power: f32s(scan_power),
            threshold: [(at - soft) as f32, (at + soft) as f32],
            halation: halation as f32,
            tint: f32s(h.tint),
            halation_radius: (h.radius_mm * scale(p.float(k, "halation_radius")) * px_per_mm)
                as f32,
            display,
            grain: grain as f32,
            shared: (1.0 - colour * colour).sqrt() as f32,
            layered: colour as f32,
            seed: pcg(id.0),
            cells: [
                (cell * g.layer_size[0]) as f32,
                (cell * g.layer_size[1]) as f32,
                (cell * g.layer_size[2]) as f32,
                cell as f32,
            ],
            pixel_um: (1000.0 / px_per_mm) as f32,
            edge,
            edge_sigma,
            bloom: if printed {
                (p.float(k, "bloom") / 100.0 * BLOOM_MAX) as f32
            } else {
                0.0
            },
            px_per_mm: px_per_mm as f32,
        }
    }

    /// The kernels' constants: 32 vec4s (see `film.wgsl`).
    pub(crate) fn uniform(&self) -> Vec<f32> {
        let mut v = Vec::with_capacity(32 * 4);
        let mut slot = |xyz: [f32; 3], w: f32| v.extend_from_slice(&[xyz[0], xyz[1], xyz[2], w]);
        for row in self.sensitivity {
            slot(row, 0.0);
        }
        slot(self.toe, 0.0);
        slot(self.softness, 0.0);
        slot(self.gamma, 0.0);
        slot(self.range, 0.0);
        slot(self.shoulder, 0.0);
        slot(self.base, self.mode as u32 as f32);
        for row in self.interlayer {
            slot(row, 0.0);
        }
        slot(self.light, 0.0);
        slot(self.paper_base, 0.0);
        slot(self.paper_softness, 0.0);
        slot(self.paper_gamma, 0.0);
        slot(self.paper_range, 0.0);
        slot(self.paper_shoulder, 0.0);
        for row in self.paper_dyes {
            slot(row, 0.0);
        }
        slot(self.paper_weights, 0.0);
        slot(self.black, 0.0);
        slot(self.white, 0.0);
        slot(self.scan_white, 0.0);
        slot(self.scan_power, 0.0);
        slot([self.threshold[0], self.threshold[1], self.halation], 0.0);
        slot(self.tint, 0.0);
        match self.display {
            Some(s) => slot(s, 1.0),
            None => slot([0.0; 3], 0.0),
        }
        slot(
            [self.grain, self.shared, self.layered],
            f32::from_bits(self.seed),
        );
        slot([self.cells[0], self.cells[1], self.cells[2]], self.cells[3]);
        slot([self.pixel_um, self.edge, self.bloom], 0.0);
        v
    }

    /// Halation's Gaussians (sigma in pixels, weight).
    pub fn halation_spread(&self) -> [(f32, f32); 3] {
        HALATION_SPREAD.map(|(s, w)| (s * self.halation_radius, w))
    }

    /// Bloom's Gaussians (sigma in pixels, weight).
    pub fn bloom_spread(&self) -> [(f32, f32); 3] {
        BLOOM_SPREAD.map(|(s, w)| (s * self.px_per_mm, w))
    }

    // ── Per pixel (mirrors `film.wgsl`) ──────────────────────────────────────────────────────

    /// Scene light as the film sees it (a display-referred input taken back first).
    fn scene(&self, rgb: [f32; 3]) -> [f32; 3] {
        let Some([m, c, k]) = self.display else {
            return rgb;
        };
        // Display white is where a JPEG clips: no further (the curve's top is too steep to
        // undo past it).
        rgb.map(|v| {
            let y = v.clamp(0.0, 1.0);
            (k * y / (m - y)).max(1e-20).powf(1.0 / c)
        })
    }

    /// Each layer's exposure.
    fn exposure(&self, rgb: [f32; 3]) -> [f32; 3] {
        let s = self.scene(rgb);
        mul32(&self.sensitivity, s).map(|e| e.max(1e-10))
    }

    /// Each layer's density above base, after interlayer effects.
    fn develop(&self, e: [f32; 3]) -> [f32; 3] {
        let above = [0, 1, 2].map(|c| {
            let x = e[c].log2() * LOG10_2;
            let s = self.softness[c];
            let u = s * softplus32((x - self.toe[c]) / s);
            shoulder32(self.gamma[c] * u, self.range[c], self.shoulder[c])
        });
        mul32(&self.interlayer, above)
    }

    /// Density above base → display-referred.
    fn print(&self, d: [f32; 3]) -> [f32; 3] {
        if self.mode == FilmMode::Negative {
            return [0, 1, 2].map(|c| {
                let y = (d[c].max(0.0) / self.scan_white[c])
                    .max(1e-10)
                    .powf(self.scan_power[c]);
                y / (1.0 + y * y * y * y).powf(0.25)
            });
        }
        let exposure = [0, 1, 2].map(|c| self.light[c] - self.base[c] - d[c]);
        let x = if self.mode == FilmMode::MonoPaper {
            let e: f32 = (0..3)
                .map(|c| self.paper_weights[c] * (exposure[c] * LOG2_10).exp2())
                .sum();
            [e.max(1e-30).log2() * LOG10_2; 3]
        } else {
            exposure
        };
        let v = [0, 1, 2].map(|c| {
            let s = self.paper_softness[c];
            shoulder32(
                self.paper_gamma[c] * s * softplus32(x[c] / s),
                self.paper_range[c],
                self.paper_shoulder[c],
            )
        });
        let v = mul32(&self.paper_dyes, v);
        [0, 1, 2].map(|c| {
            let r = (-(self.paper_base[c] + v[c]) * LOG2_10).exp2();
            ((r - self.black[c]) / (self.white[c] - self.black[c])).max(0.0)
        })
    }

    /// One pixel's tone alone (no halation, edges, grain or bloom): scene-linear `rgb` →
    /// display-referred.
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        self.print(self.develop(self.exposure(rgb)))
    }

    /// Clumps at half, once and twice `cell` µm at film position `u` (µm), each as averaged
    /// over a pixel; standard deviation 1 where the cells are larger than the pixels.
    fn clumps(&self, u: [f32; 2], cell: f32, seed: u32) -> f32 {
        const OCTAVES: [(f32, f32); 3] = [(0.5, 0.35), (1.0, 0.85), (2.0, 0.4)];
        let mut n = 0.0;
        for (o, (size, w)) in OCTAVES.into_iter().enumerate() {
            let c = cell * size;
            let s = pcg(seed.wrapping_add((o as u32).wrapping_mul(0x9e37_79b9)));
            n += w * value_noise([u[0] / c, u[1] / c], s) * (c / self.pixel_um).min(1.0);
        }
        n / 1.0025
    }

    /// Grain in density at pixel (x, y) for density `d`.
    pub fn grain_at(&self, x: u32, y: u32, d: [f32; 3]) -> [f32; 3] {
        if self.grain == 0.0 {
            return [0.0; 3];
        }
        let u = [
            (x as f32 + 0.5) * self.pixel_um,
            (y as f32 + 0.5) * self.pixel_um,
        ];
        let shared = self.shared * self.clumps(u, self.cells[3], self.seed);
        let mut n = [shared; 3];
        if self.layered > 0.0 {
            for (c, v) in n.iter_mut().enumerate() {
                *v += self.layered * self.clumps(u, self.cells[c], pcg(self.seed ^ (c as u32 + 1)));
            }
        }
        [0, 1, 2].map(|c| self.grain * (d[c].max(0.0) + 0.04).sqrt() * n[c])
    }

    // ── The passes (mirrors the renderer's `encode_film`) ─────────────────────────────────────

    /// Halation's spread light, at half size (`None`: no halation).
    pub fn halo(&self, image: &LinearImage) -> Option<LinearImage> {
        if self.halation <= 0.0 {
            return None;
        }
        let [lo, hi] = self.threshold;
        let bright = half(image, |p| {
            let e = self.exposure([p[0], p[1], p[2]])[0];
            let w = smoothstep(lo, hi, e.log2() * LOG10_2);
            [e * w, 0.0, 0.0, 1.0]
        });
        let size = (image.width, image.height);
        Some(spread(bright, size, self.halation_spread()))
    }

    /// The negative's density above base (`halo`: [`FilmNode::halo`]'s).
    pub fn density(&self, image: &LinearImage, halo: Option<&LinearImage>) -> LinearImage {
        let (w, h) = (image.width, image.height);
        let mut rgba = Vec::with_capacity(image.rgba.len());
        for y in 0..h {
            for x in 0..w {
                let p = image.pixel(x, y);
                let mut e = self.exposure([p[0], p[1], p[2]]);
                if let Some(halo) = halo {
                    let [lo, hi] = self.threshold;
                    let own = e[0] * smoothstep(lo, hi, e[0].log2() * LOG10_2);
                    let past = (bilinear(halo, uv(x, y, (w, h)))[0] - own).max(0.0);
                    for c in 0..3 {
                        e[c] += self.halation * self.tint[c] * past;
                    }
                }
                let d = self.develop(e);
                rgba.extend([d[0], d[1], d[2], 1.0].map(f16r));
            }
        }
        LinearImage {
            width: w,
            height: h,
            rgba,
        }
    }

    /// The density's local mean, for edge effects (`None`: none).
    pub fn edge_mean(&self, density: &LinearImage) -> Option<LinearImage> {
        if self.edge <= 0.0 {
            return None;
        }
        let size = (density.width, density.height);
        let level1 = box_pyramid(density, 1).remove(0);
        let plan = blur_plan(self.edge_sigma, size);
        let levels = levels_from(level1, plan.level);
        Some(gauss2(&levels[plan.level as usize - 1], plan))
    }

    /// Density with edge effects, at pixel (x, y).
    fn developed(
        &self,
        density: &LinearImage,
        mean: Option<&LinearImage>,
        x: u32,
        y: u32,
    ) -> [f32; 3] {
        let p = density.pixel(x, y);
        let d = [p[0], p[1], p[2]];
        match mean {
            Some(mean) => {
                let m = bilinear(mean, uv(x, y, (density.width, density.height)));
                [0, 1, 2].map(|c| d[c] + self.edge * (d[c] - m[c]))
            }
            None => d,
        }
    }

    /// Bloom's glow: the print without grain, spread, at half size (`None`: no bloom).
    pub fn glow(&self, density: &LinearImage, mean: Option<&LinearImage>) -> Option<LinearImage> {
        if self.bloom <= 0.0 {
            return None;
        }
        let (w, h) = (density.width, density.height);
        let half_size = level_size((w, h), 1);
        let mut rgba = Vec::with_capacity((half_size.0 * half_size.1 * 4) as usize);
        for y in 0..half_size.1 {
            for x in 0..half_size.0 {
                let mut sum = [0.0f32; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (px, py) = ((2 * x + dx).min(w - 1), (2 * y + dy).min(h - 1));
                    let v = self.print(self.developed(density, mean, px, py));
                    for c in 0..3 {
                        sum[c] += v[c];
                    }
                }
                rgba.extend([sum[0] * 0.25, sum[1] * 0.25, sum[2] * 0.25, 1.0].map(f16r));
            }
        }
        let scan = LinearImage {
            width: half_size.0,
            height: half_size.1,
            rgba,
        };
        Some(spread(scan, (w, h), self.bloom_spread()))
    }

    /// The node's output for `image` (before its mask and Mix), every pass.
    pub fn render(&self, image: &LinearImage) -> LinearImage {
        let halo = self.halo(image);
        let density = self.density(image, halo.as_ref());
        let mean = self.edge_mean(&density);
        let glow = self.glow(&density, mean.as_ref());
        let (w, h) = (image.width, image.height);
        let mut out = image.clone();
        for y in 0..h {
            for x in 0..w {
                let d = self.developed(&density, mean.as_ref(), x, y);
                let g = self.grain_at(x, y, d);
                let mut v = self.print([d[0] + g[0], d[1] + g[1], d[2] + g[2]]);
                if let Some(glow) = &glow {
                    let s = bilinear(glow, uv(x, y, (w, h)));
                    v = [0, 1, 2].map(|c| v[c] + (s[c] - v[c]) * self.bloom);
                }
                let i = ((y * w + x) * 4) as usize;
                out.rgba[i..i + 3].copy_from_slice(&v);
            }
        }
        out
    }
}

fn softplus32(z: f32) -> f32 {
    if z > 20.0 { z } else { (1.0 + z.exp()).ln() }
}

fn shoulder32(v: f32, r: f32, n: f32) -> f32 {
    v / (1.0 + (v / r).powf(n)).powf(1.0 / n)
}

fn mul32(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Rounded to a half float, as a working texture stores it.
fn f16r(v: f32) -> f32 {
    half::f16::from_f32(v).to_f32()
}

/// Pixel (x, y)'s centre in 0..1 of an image of `size`.
fn uv(x: u32, y: u32, size: (u32, u32)) -> [f32; 2] {
    [
        (x as f32 + 0.5) / size.0 as f32,
        (y as f32 + 0.5) / size.1 as f32,
    ]
}

/// `image` read between texels at `uv`, edges clamped (mirrors `bilinear` in the shaders).
fn bilinear(image: &LinearImage, uv: [f32; 2]) -> [f32; 4] {
    let s = [
        uv[0] * image.width as f32 - 0.5,
        uv[1] * image.height as f32 - 0.5,
    ];
    let i = [s[0].floor(), s[1].floor()];
    let f = [s[0] - i[0], s[1] - i[1]];
    let at = |x: f32, y: f32| {
        image.pixel(
            (x as i32).clamp(0, image.width as i32 - 1) as u32,
            (y as i32).clamp(0, image.height as i32 - 1) as u32,
        )
    };
    let (a, b) = (at(i[0], i[1]), at(i[0] + 1.0, i[1]));
    let (c, d) = (at(i[0], i[1] + 1.0), at(i[0] + 1.0, i[1] + 1.0));
    let mix = |p: f32, q: f32, t: f32| p + (q - p) * t;
    [0, 1, 2, 3].map(|k| mix(mix(a[k], b[k], f[0]), mix(c[k], d[k], f[0]), f[1]))
}

/// Each 2 × 2 block of `image` through `f`, averaged: a half-size image (half floats).
fn half(image: &LinearImage, f: impl Fn([f32; 4]) -> [f32; 4]) -> LinearImage {
    let (w, h) = level_size((image.width, image.height), 1);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0f32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let v = f(image.pixel(
                    (2 * x + dx).min(image.width - 1),
                    (2 * y + dy).min(image.height - 1),
                ));
                for c in 0..4 {
                    sum[c] += v[c];
                }
            }
            rgba.extend(sum.map(|v| f16r(v * 0.25)));
        }
    }
    LinearImage {
        width: w,
        height: h,
        rgba,
    }
}

/// A Gaussian blur's plan: the pyramid level it runs on (≥ 1), its sigma and taps there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlurPlan {
    pub level: u32,
    pub sigma: f32,
    pub radius: u32,
}

/// Where a Gaussian of `sigma` pixels of an image of `size` is blurred: on the pyramid level
/// where it is 2 to 4 texels (at least level 1, at most the last one 8 texels across), less
/// what the box averaging and the bilinear read back blur already.
pub fn blur_plan(sigma: f32, size: (u32, u32)) -> BlurPlan {
    let mut top = 1;
    while {
        let next = level_size(size, top + 1);
        next.0.min(next.1) >= 8
    } {
        top += 1;
    }
    let level = ((sigma / 2.0).max(1.0).log2().floor() as u32).clamp(1, top);
    let s = sigma / (1u32 << level) as f32;
    let g = (s * s - 0.25).max(0.0).sqrt().max(1e-3);
    BlurPlan {
        level,
        sigma: g,
        radius: (3.0 * g).ceil().min(64.0) as u32,
    }
}

/// Levels 1..=`top` of a pyramid from its level 1 (index k − 1 is level k).
fn levels_from(level1: LinearImage, top: u32) -> Vec<LinearImage> {
    let mut levels = box_pyramid(&level1, top - 1);
    levels.insert(0, level1);
    levels
}

/// One direction of a Gaussian (mirrors `blur` in `film_blur.wgsl`), in half floats.
fn gauss(image: &LinearImage, dir: (i32, i32), sigma: f32, radius: u32) -> LinearImage {
    let (w, h) = (image.width as i32, image.height as i32);
    let r = radius as i32;
    let mut rgba = Vec::with_capacity(image.rgba.len());
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0f32; 4];
            let mut total = 0.0f32;
            for i in -r..=r {
                let wt = (-((i * i) as f32) / (2.0 * sigma * sigma)).exp();
                let p = image.pixel(
                    (x + i * dir.0).clamp(0, w - 1) as u32,
                    (y + i * dir.1).clamp(0, h - 1) as u32,
                );
                for c in 0..4 {
                    sum[c] += wt * p[c];
                }
                total += wt;
            }
            rgba.extend(sum.map(|v| f16r(v / total)));
        }
    }
    LinearImage {
        width: image.width,
        height: image.height,
        rgba,
    }
}

fn gauss2(image: &LinearImage, plan: BlurPlan) -> LinearImage {
    let across = gauss(image, (1, 0), plan.sigma, plan.radius);
    gauss(&across, (0, 1), plan.sigma, plan.radius)
}

/// A sum of Gaussians (sigma in pixels of `size`, weight) of the half-size `level1`, at half
/// size (mirrors `spread` in `film_blur.wgsl`).
fn spread(level1: LinearImage, size: (u32, u32), gaussians: [(f32, f32); 3]) -> LinearImage {
    let plans = gaussians.map(|(sigma, _)| blur_plan(sigma, size));
    let top = plans.iter().map(|p| p.level).max().unwrap_or(1);
    let (w, h) = (level1.width, level1.height);
    let levels = levels_from(level1, top);
    let blurred = plans.map(|p| gauss2(&levels[p.level as usize - 1], p));
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let at = uv(x, y, (w, h));
            let mut sum = [0.0f32; 4];
            for (b, (_, weight)) in blurred.iter().zip(gaussians) {
                let v = bilinear(b, at);
                for c in 0..4 {
                    sum[c] += weight * v[c];
                }
            }
            rgba.extend(sum.map(f16r));
        }
    }
    LinearImage {
        width: w,
        height: h,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_core::Value;

    fn film(values: &[(&str, Value)]) -> FilmNode {
        FilmNode::new(
            &Params::with(values).complete(NodeKind::Film).unwrap(),
            NodeId(1),
            (3000, 2000),
        )
    }

    fn grey(f: &FilmNode, stops: f32) -> [f32; 3] {
        f.apply([0.18 * stops.exp2(); 3])
    }

    fn flat(w: u32, h: u32, f: impl Fn(u32, u32) -> f32) -> LinearImage {
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let v = f(x, y);
                rgba.extend_from_slice(&[v, v, v, 1.0]);
            }
        }
        LinearImage {
            width: w,
            height: h,
            rgba,
        }
    }

    #[test]
    fn grey_prints_grey_and_the_ramp_rolls_off() {
        for stock in film::stocks() {
            for paper in film::papers() {
                let f = film(&[
                    ("stock", stock.id.as_str().into()),
                    ("paper", paper.id.as_str().into()),
                ]);
                let what = format!("{} on {}", stock.id, paper.id);
                // Grey lands near grey (the stock's tint aside).
                let g = grey(&f, 0.0);
                assert!((g[1] - 0.18).abs() < 0.01, "{what}: {g:?}");
                // Monotonic everywhere, with a smooth shoulder: no step bigger than the last
                // above +2 stops, and never past white.
                let mut last = [0.0f32; 3];
                let mut last_step = [f32::MAX; 3];
                for i in 0..=320 {
                    let stops = -10.0 + i as f32 * 0.0625;
                    let y = grey(&f, stops);
                    for c in 0..3 {
                        assert!(y[c].is_finite() && y[c] >= last[c], "{what} {stops}: {y:?}");
                        assert!(y[c] <= 1.0, "{what} {stops}: {y:?}");
                        let step = y[c] - last[c];
                        if stops > 2.0 {
                            assert!(step <= last_step[c] + 1e-6, "{what} {stops}: {step}");
                        }
                        last_step[c] = step;
                    }
                    last = y;
                }
                // Highlights never clip hard: +4 stops is still short of white.
                assert!(grey(&f, 4.0)[1] < 0.995, "{what}");
            }
        }
    }

    #[test]
    fn greys_keep_the_stocks_tint_and_no_more() {
        for stock in film::stocks() {
            let f = film(&[("stock", stock.id.as_str().into())]);
            for stops in [-3.0, -1.0, 0.0, 1.0, 3.0] {
                let y = grey(&f, stops);
                let tint = [y[0] / y[1], y[2] / y[1]];
                // A tint, not a colour: within ±12% of neutral from deep shadow to highlight.
                assert!(
                    tint.iter().all(|t| (t - 1.0).abs() < 0.12),
                    "{} at {stops}: {y:?}",
                    stock.id
                );
            }
        }
        // A black-and-white print on neutral paper is neutral.
        let f = film(&[
            ("stock", "mono-400".into()),
            ("paper", "fibre-neutral".into()),
        ]);
        let y = grey(&f, 1.0);
        assert!(
            (y[0] - y[1]).abs() < 1e-5 && (y[2] - y[1]).abs() < 1e-5,
            "{y:?} {f:?}"
        );
    }

    #[test]
    fn print_exposure_is_stops_at_grey() {
        for ev in [-1.0, 1.0] {
            let f = film(&[("print_exposure", ev.into())]);
            let y = grey(&f, 0.0)[1];
            assert!((y / 0.18 - (ev as f32).exp2()).abs() < 0.04, "{ev}: {y}");
        }
    }

    #[test]
    fn exposing_moves_along_the_curve_not_the_brightness() {
        let normal = film(&[]);
        for ev in [-2.0, 2.0] {
            let f = film(&[("exposure", ev.into())]);
            assert!((grey(&f, 0.0)[1] - grey(&normal, 0.0)[1]).abs() < 0.005);
        }
        // Underexposed: blacks print grey; pushed: more contrast.
        let thin = film(&[("exposure", (-3.0).into())]);
        assert!(thin.apply([0.0; 3])[1] > 0.02);
        let pushed = film(&[("push", 2.0.into())]);
        let contrast = |f: &FilmNode| grey(f, 1.0)[1] / grey(f, -1.0)[1];
        assert!(contrast(&pushed) > contrast(&normal) * 1.2);
    }

    #[test]
    fn print_off_scans_the_negative() {
        let f = film(&[("print", false.into())]);
        assert_eq!(f.mode, FilmMode::Negative);
        let g = grey(&f, 0.0);
        assert!(g.iter().all(|v| (v - 0.17).abs() < 0.02), "{g:?}");
        assert!(grey(&f, 8.0)[1] < 1.0 && f.apply([0.0; 3])[1] < 1e-3);
    }

    #[test]
    fn filtration_pushes_towards_its_colour() {
        let f = film(&[("yellow", 10.0.into())]);
        let y = grey(&f, 0.0);
        assert!(y[2] < y[1] * 0.8 && y[0] > y[2], "{y:?}");
        let f = film(&[("cyan", 10.0.into())]);
        let y = grey(&f, 0.0);
        assert!(y[0] < y[1] * 0.8, "{y:?}");
    }

    #[test]
    fn a_display_input_keeps_its_white_and_grey() {
        let f = film(&[("input", "display".into())]);
        // Display white is light far up the shoulder: nearly white, not clipped.
        let w = f.apply([1.0; 3])[1];
        assert!(w > 0.95 && w < 1.0, "{w}");
        // Display grey stays about grey.
        let g = f.apply([0.18; 3])[1];
        assert!((g - 0.18).abs() < 0.03, "{g}");
    }

    #[test]
    fn halation_is_zero_below_its_threshold_and_glows_red_above() {
        let f = film(&[("stock", "tungsten-cine-500".into())]);
        // Grey to +1 stop: nothing reaches the threshold (+1.5 stops, ramped ±1).
        let dim = flat(64, 48, |x, _| 0.18 * (x as f32 / 63.0 * 0.4).exp2());
        let halo = f.halo(&dim).unwrap();
        assert!(halo.rgba.iter().step_by(4).all(|v| *v == 0.0));
        assert_eq!(
            f.density(&dim, Some(&halo)).rgba,
            f.density(&dim, None).rgba
        );
        // A light 6 stops over: a glow around it, red more than green more than blue.
        let light = flat(64, 48, |x, y| {
            if (28..36).contains(&x) && (20..28).contains(&y) {
                0.18 * 64.0
            } else {
                0.05
            }
        });
        let halo = f.halo(&light).unwrap();
        let with = f.render(&light);
        let without = film(&[
            ("stock", "tungsten-cine-500".into()),
            ("halation", false.into()),
        ])
        .render(&light);
        let p = with.pixel(24, 24);
        let q = without.pixel(24, 24);
        assert!(bilinear(&halo, uv(24, 24, (64, 48)))[0] > 0.0);
        assert!(p[0] - q[0] > 0.01, "{p:?} {q:?}");
        assert!(p[0] - q[0] > (p[1] - q[1]) * 2.0, "{p:?} {q:?}");
        assert!(p[1] - q[1] >= p[2] - q[2] - 1e-3, "{p:?} {q:?}");
    }

    #[test]
    fn grain_is_the_same_film_at_every_size() {
        // A pixel's grain depends only on where it is on the film...
        let f = film(&[]);
        let d = [0.8f32; 3];
        assert_eq!(f.grain_at(100, 70, d), f.grain_at(100, 70, d));
        assert_ne!(f.grain_at(100, 70, d), f.grain_at(101, 70, d));
        // ...and a smaller render is that film averaged: its spread is about the full
        // render's averaged over its pixels.
        let full = FilmNode::new(
            &Params::default().complete(NodeKind::Film).unwrap(),
            NodeId(1),
            (2048, 1365),
        );
        let quarter = FilmNode::new(
            &Params::default().complete(NodeKind::Film).unwrap(),
            NodeId(1),
            (512, 341),
        );
        let std = |v: &[f32]| {
            let m = v.iter().sum::<f32>() / v.len() as f32;
            (v.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / v.len() as f32).sqrt()
        };
        let mut averaged = Vec::new();
        let mut direct = Vec::new();
        for y in 0..64 {
            for x in 0..64 {
                let mut sum = 0.0;
                for j in 0..4 {
                    for i in 0..4 {
                        sum += full.grain_at(4 * x + i, 4 * y + j, d)[1];
                    }
                }
                averaged.push(sum / 16.0);
                direct.push(quarter.grain_at(x, y, d)[1]);
            }
        }
        let (a, b) = (std(&averaged), std(&direct));
        assert!(b > a * 0.65 && b < a * 1.5, "averaged {a}, direct {b}");
        // Pushing grows the grain; Grain off has none.
        let pushed = film(&[("push", 2.0.into())]);
        assert!(pushed.grain > f.grain * 1.1);
        assert_eq!(film(&[("grain", false.into())]).grain_at(5, 5, d), [0.0; 3]);
    }

    #[test]
    fn grain_follows_colour_and_the_stock() {
        let d = [0.8f32; 3];
        let n = 64 * 64;
        let corr = |f: &FilmNode| {
            let (mut rg, mut rr, mut gg) = (0.0f64, 0.0f64, 0.0f64);
            for i in 0..n {
                let g = f.grain_at(i % 64, i / 64, d);
                rg += (g[0] * g[1]) as f64;
                rr += (g[0] * g[0]) as f64;
                gg += (g[1] * g[1]) as f64;
            }
            rg / (rr * gg).sqrt()
        };
        // Colour 0: one field for every layer; 100: independent layers.
        assert!(corr(&film(&[("grain_colour", 0.0.into())])) > 0.999);
        assert!(corr(&film(&[("grain_colour", 100.0.into())])).abs() < 0.2);
        // A black-and-white stock's grain is the same in every channel.
        assert!(corr(&film(&[("stock", "mono-400".into())])) > 0.999);
    }

    #[test]
    fn blur_plans_run_where_the_gaussian_is_a_few_texels() {
        let size = (4000, 3000);
        let p = blur_plan(10.0, size);
        assert_eq!(p.level, 2);
        assert!(p.sigma > 2.0 && p.sigma < 2.6 && p.radius >= 7);
        assert_eq!(blur_plan(0.5, size).level, 1);
        // Never past a level 8 texels across.
        let p = blur_plan(5000.0, (64, 48));
        assert_eq!(p.level, 2);
        assert!(p.radius <= 64);
    }
}
