//! Node maths: settings → kernel constants, and a CPU reference of every kernel.
//!
//! The GPU kernels in `shaders/nodes/` and the `apply` functions here implement the same
//! formulas with the same constants; the tests hold them together. The CPU path is for tests
//! and determinism checks, not for interactive use.

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

use graft_core::{
    BANDS, BezierPoint, Graph, Node, NodeId, NodeKind, Params, Shape, border_widths, curve_at,
};

pub const GREY: f32 = 0.18;
/// Luminance weights of the working space (linear Rec.2020).
pub const LUMA: [f32; 3] = [0.262_700_2, 0.677_998_1, 0.059_301_7];

pub fn luma(c: [f32; 3]) -> f32 {
    c[0] * LUMA[0] + c[1] * LUMA[1] + c[2] * LUMA[2]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn scale(c: [f32; 3], k: f32) -> [f32; 3] {
    [c[0] * k, c[1] * k, c[2] * k]
}

/// Kernel uniform: 128 floats (32 vec4s, Film's all of them); each kernel's `Params` struct
/// reads a prefix.
pub(crate) type Uniform = [f32; 128];

pub(crate) fn uniform(values: &[f32]) -> Uniform {
    let mut u = [0.0; 128];
    u[..values.len()].copy_from_slice(values);
    u
}

/// Lens v1 (see `shaders/nodes/lens.wgsl`): the photo's lens profile (if any), applied with
/// the node's amounts. Without a profile it passes the image through.
#[derive(Clone, Copy, Debug)]
pub struct LensNode {
    pub kernel: graft_lens::Kernel,
}

impl LensNode {
    pub fn new(
        params: &Params,
        profile: Option<&graft_lens::Correction>,
        input: (u32, u32),
    ) -> Self {
        let amount = |key| (params.float(NodeKind::Lens, key) / 100.0) as f32;
        let kernel = profile.map_or(graft_lens::Kernel::IDENTITY, |c| {
            c.kernel(
                input,
                graft_lens::Amounts {
                    distortion: amount("distortion"),
                    fringing: amount("fringing"),
                    vignetting: amount("vignetting"),
                },
            )
        });
        LensNode { kernel }
    }

    fn uniform(&self) -> Uniform {
        uniform(&self.kernel.uniform())
    }

    pub fn apply(&self, image: &LinearImage) -> LinearImage {
        let size = (image.width, image.height);
        let k = &self.kernel;
        let mut out = image.clone();
        for y in 0..image.height {
            for x in 0..image.width {
                let i = ((y * image.width + x) * 4) as usize;
                let c = if !k.resample {
                    let p = [x as f32 + 0.5, y as f32 + 0.5];
                    scale(
                        [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2]],
                        k.gain(size, p),
                    )
                } else {
                    let s = k.sources(size, x as f32 + 0.5, y as f32 + 0.5);
                    let mut c = [0.0; 3];
                    for (ch, p) in s.iter().enumerate() {
                        c[ch] = bicubic(image, *p)[ch] * k.gain(size, *p);
                    }
                    c
                };
                out.rgba[i..i + 3].copy_from_slice(&c);
            }
        }
        out
    }
}

/// Catmull-Rom weights for the four texels around a sample at fraction `f`.
fn catmull_rom(f: f32) -> [f32; 4] {
    [
        f * (-0.5 + f * (1.0 - 0.5 * f)),
        1.0 + f * f * (-2.5 + 1.5 * f),
        f * (0.5 + f * (2.0 - 1.5 * f)),
        f * f * (-0.5 + 0.5 * f),
    ]
}

/// Bicubic (Catmull-Rom) sample at `p` (pixel centres at +0.5, edges clamped), limited to
/// the range of the four nearest texels so edges don't ring. Mirrors `lens.wgsl`.
pub fn bicubic(image: &LinearImage, p: [f32; 2]) -> [f32; 3] {
    let (w, h) = (image.width as i32, image.height as i32);
    let t = [p[0] - 0.5, p[1] - 0.5];
    let i = [t[0].floor(), t[1].floor()];
    let (wx, wy) = (catmull_rom(t[0] - i[0]), catmull_rom(t[1] - i[1]));
    let texel = |dx: i32, dy: i32| {
        let x = (i[0] as i32 + dx).clamp(0, w - 1);
        let y = (i[1] as i32 + dy).clamp(0, h - 1);
        let j = ((y * w + x) * 4) as usize;
        [image.rgba[j], image.rgba[j + 1], image.rgba[j + 2]]
    };
    let mut sum = [0.0f32; 3];
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for (dy, wy) in wy.iter().enumerate() {
        for (dx, wx) in wx.iter().enumerate() {
            let c = texel(dx as i32 - 1, dy as i32 - 1);
            for k in 0..3 {
                sum[k] += c[k] * wx * wy;
                if (1..=2).contains(&dx) && (1..=2).contains(&dy) {
                    lo[k] = lo[k].min(c[k]);
                    hi[k] = hi[k].max(c[k]);
                }
            }
        }
    }
    [0, 1, 2].map(|k| sum[k].clamp(lo[k], hi[k]))
}

/// Exposure v1 (see `shaders/nodes/exposure.wgsl`).
#[derive(Clone, Copy, Debug)]
pub struct Exposure {
    pub gain: f32,
    pub black: f32,
    pub whites_stops: f32,
}

impl Exposure {
    /// Blacks ±100 moves the black point by this much (linear).
    pub const BLACK_RANGE: f32 = 0.02;
    /// Whites ±100 is this many stops at linear 1.0.
    pub const WHITES_STOPS: f32 = 1.0;
    const WHITE_SPAN: f32 = 2.473_931_2;

    pub fn new(p: &Params) -> Self {
        let k = NodeKind::Exposure;
        Exposure {
            gain: (p.float(k, "ev") as f32).exp2(),
            black: -(p.float(k, "blacks") as f32) / 100.0 * Self::BLACK_RANGE,
            whites_stops: p.float(k, "whites") as f32 / 100.0 * Self::WHITES_STOPS,
        }
    }

    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let mut c = scale(c, self.gain);
        let y = luma(c);
        if y > 0.0 {
            let w = smoothstep(0.0, Self::WHITE_SPAN, (y / GREY).log2());
            c = scale(c, (self.whites_stops * w).exp2());
        }
        c.map(|v| (v - self.black) / (1.0 - self.black))
    }

    fn uniform(&self) -> Uniform {
        uniform(&[self.gain, self.black, self.whites_stops])
    }
}

/// Contrast v1 (see `shaders/nodes/contrast.wgsl`).
#[derive(Clone, Copy, Debug)]
pub struct Contrast {
    pub slope_minus_one: f32,
    pub radius: f32,
    pub shadows: f32,
    pub highlights: f32,
}

impl Contrast {
    /// Contrast ±100 sets the slope at middle grey to 2^±this.
    pub const CONTRAST_STOPS: f32 = 0.7;
    pub const FILM_RADIUS: f32 = 2.5;
    pub const SOFT_RADIUS: f32 = 1.25;
    pub const SHADOWS_STOPS: f32 = 1.0;
    pub const HIGHLIGHTS_STOPS: f32 = 1.0;
    const SHADOW_SPAN: f32 = 5.0;
    const HIGHLIGHT_SPAN: f32 = 2.5;

    pub fn new(p: &Params) -> Self {
        let k = NodeKind::Contrast;
        let radius = match p.choice(k, "response") {
            "linear" => 0.0,
            "soft" => Self::SOFT_RADIUS,
            _ => Self::FILM_RADIUS,
        };
        Contrast {
            slope_minus_one: (p.float(k, "contrast") as f32 / 100.0 * Self::CONTRAST_STOPS).exp2()
                - 1.0,
            radius,
            shadows: p.float(k, "shadows") as f32 / 100.0 * Self::SHADOWS_STOPS,
            highlights: p.float(k, "highlights") as f32 / 100.0 * Self::HIGHLIGHTS_STOPS,
        }
    }

    /// The tone curve in stops around grey: input stops → output stops.
    pub fn curve(&self, l: f32) -> f32 {
        let g = if self.radius > 0.0 {
            self.radius * (l / self.radius).clamp(-10.0, 10.0).tanh()
        } else {
            l
        };
        let l1 = l + self.slope_minus_one * g;
        let ws = 1.0 - smoothstep(-Self::SHADOW_SPAN, 0.0, l1);
        let wh = smoothstep(0.0, Self::HIGHLIGHT_SPAN, l1);
        l1 + self.shadows * ws + self.highlights * wh
    }

    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let y = luma(c);
        if y.is_nan() || y <= 1e-6 {
            return c;
        }
        let l = (y / GREY).log2();
        scale(c, (self.curve(l) - l).exp2())
    }

    fn uniform(&self) -> Uniform {
        uniform(&[
            self.slope_minus_one,
            self.radius,
            self.shadows,
            self.highlights,
        ])
    }
}

/// Grain v1 (see `shaders/nodes/grain.wgsl`).
#[derive(Clone, Copy, Debug)]
pub struct Grain {
    pub stops: f32,
    /// Fine-octave cell size in pixels of the image the node runs on.
    pub cell: f32,
    pub rough: f32,
    pub seed: u32,
}

impl Grain {
    /// Amount 100 is this many stops of noise (standard deviation, at middle grey).
    pub const AMOUNT_STOPS: f32 = 0.5;
    /// Cell size at Size 0 and 100, as a fraction of the short edge.
    pub const CELL_MIN: f32 = 1.0 / 3000.0;
    pub const CELL_MAX: f32 = 1.0 / 1000.0;
    /// Weight of the coarse octave at Roughness 100.
    pub const ROUGH_MIX: f32 = 0.6;
    const TONE_SPAN: f32 = 2.5;
    const NOISE_NORM: f32 = 1.346;

    /// `size` is the node's input size at the resolution being rendered; `id` seeds the noise.
    pub fn new(p: &Params, (w, h): (u32, u32), id: NodeId) -> Self {
        let k = NodeKind::Grain;
        let t = p.float(k, "size") as f32 / 100.0;
        let fraction = Self::CELL_MIN + (Self::CELL_MAX - Self::CELL_MIN) * t;
        Grain {
            stops: p.float(k, "amount") as f32 / 100.0 * Self::AMOUNT_STOPS,
            cell: (fraction * w.min(h) as f32).max(1e-3),
            rough: p.float(k, "roughness") as f32 / 100.0 * Self::ROUGH_MIX,
            seed: pcg(id.0),
        }
    }

    /// The combined, normalised noise at pixel (x, y): mean 0, std ≈ 1 where cells ≥ 1 px.
    pub fn noise(&self, x: u32, y: u32) -> f32 {
        let p = [x as f32 + 0.5, y as f32 + 0.5];
        let fine =
            value_noise([p[0] / self.cell, p[1] / self.cell], pcg(self.seed)) * self.cell.min(1.0);
        let c2 = 2.0 * self.cell;
        let coarse =
            value_noise([p[0] / c2, p[1] / c2], pcg(self.seed ^ 0x9e37_79b9)) * c2.min(1.0);
        let r = self.rough;
        ((1.0 - r) * fine + r * coarse) / ((1.0 - r) * (1.0 - r) + r * r).sqrt()
    }

    pub fn apply(&self, c: [f32; 3], x: u32, y: u32) -> [f32; 3] {
        let yl = luma(c);
        if yl.is_nan() || yl <= 1e-6 || self.stops == 0.0 {
            return c;
        }
        let t = (yl / GREY).log2() / Self::TONE_SPAN;
        let w = (-t * t).exp();
        scale(c, (self.stops * w * self.noise(x, y)).exp2())
    }

    fn uniform(&self) -> Uniform {
        uniform(&[self.stops, self.cell, self.rough, f32::from_bits(self.seed)])
    }
}

pub(crate) fn pcg(v: u32) -> u32 {
    let state = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
    (word >> 22) ^ word
}

fn lattice(x: i32, y: i32, seed: u32) -> f32 {
    let h = pcg((x as u32) ^ pcg((y as u32) ^ seed));
    let s = (h & 255) + ((h >> 8) & 255) + ((h >> 16) & 255) + (h >> 24);
    (s as f32 - 510.0) / 147.8
}

pub(crate) fn value_noise(p: [f32; 2], seed: u32) -> f32 {
    let (fx, fy) = (p[0].floor(), p[1].floor());
    let (ix, iy) = (fx as i32, fy as i32);
    let (tx, ty) = (p[0] - fx, p[1] - fy);
    let (ux, uy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let top = mix(lattice(ix, iy, seed), lattice(ix + 1, iy, seed), ux);
    let bottom = mix(lattice(ix, iy + 1, seed), lattice(ix + 1, iy + 1, seed), ux);
    mix(top, bottom, uy) * Grain::NOISE_NORM
}

/// Look v1 (see `shaders/nodes/look.wgsl`): the tone curve from scene-linear light to the
/// display range.
///
/// A log-logistic sigmoid, `y = M · x^c / (x^c + K)` (display-linear `y` in 0..1), with three
/// constraints: middle grey stays middle grey (0.18 → 0.18), the white point (`white` stops
/// above grey) reaches display white (y = 1, clipped above), and the slope at grey in log-log
/// is the contrast. It is applied per channel, then the middle channel is put back at its
/// original position between the other two, so hues don't shift while bright saturated colours
/// still roll off towards white.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    /// 0: no curve (values pass through and the display clips them).
    pub sigmoid: bool,
    pub m: f32,
    pub c: f32,
    pub k: f32,
}

impl Look {
    /// Slope (log-log) at middle grey at Contrast 0, and the range ±100 covers (×2^±0.6).
    pub const SLOPE: f64 = 1.4;
    pub const CONTRAST_STOPS: f64 = 0.6;

    pub fn new(p: &Params) -> Self {
        let kind = NodeKind::Look;
        let sigmoid = p.choice(kind, "curve") == "sigmoid";
        let slope = Self::SLOPE * (p.float(kind, "contrast") / 100.0 * Self::CONTRAST_STOPS).exp2();
        let white = 0.18 * p.float(kind, "white").exp2();
        let (m, c, k) = Self::solve(slope, white);
        Look {
            sigmoid,
            m: m as f32,
            c: c as f32,
            k: k as f32,
        }
    }

    /// (M, c, K) for slope `s` at grey and white point `xw` (linear).
    pub(crate) fn solve(s: f64, xw: f64) -> (f64, f64, f64) {
        const G: f64 = 0.18;
        let k_of = |c: f64| {
            let (a, b) = (G.powf(c), xw.powf(c));
            0.82 * a * b / (G * b - a)
        };
        let slope_of = |c: f64| {
            let (a, k) = (G.powf(c), k_of(c));
            c * k / (a + k)
        };
        // K is only positive above this exponent (where the white point can still be reached).
        let c_min = -G.ln() / (xw / G).ln();
        let (mut lo, mut hi) = (c_min * (1.0 + 1e-6), 20.0f64);
        let c = if slope_of(lo) >= s {
            lo // Contrast this low can't reach white this close: steepest allowed.
        } else {
            for _ in 0..100 {
                let mid = (lo + hi) / 2.0;
                if slope_of(mid) < s {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            (lo + hi) / 2.0
        };
        let k = k_of(c);
        let m = G * (G.powf(c) + k) / G.powf(c);
        (m, c, k)
    }

    fn curve(&self, x: f32) -> f32 {
        if x <= 0.0 {
            return 0.0;
        }
        let p = x.powf(self.c);
        (self.m * p / (p + self.k)).min(1.0)
    }

    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        if !self.sigmoid {
            return rgb;
        }
        let mut out = rgb.map(|v| self.curve(v));
        // Keep the middle channel's relative position (hue).
        let mut order = [0usize, 1, 2];
        order.sort_by(|a, b| rgb[*a].total_cmp(&rgb[*b]));
        let [lo, mid, hi] = order;
        let span = rgb[hi] - rgb[lo];
        if span > 1e-6 {
            let t = (rgb[mid] - rgb[lo]) / span;
            out[mid] = out[lo] + t * (out[hi] - out[lo]);
        }
        out
    }

    fn uniform(&self) -> Uniform {
        uniform(&[self.m, self.c, self.k, if self.sigmoid { 1.0 } else { 0.0 }])
    }
}

/// Border v1 (see `shaders/nodes/border.wgsl`).
#[derive(Clone, Copy, Debug)]
pub struct Border {
    pub left: u32,
    pub top: u32,
    /// Linear, in the working space.
    pub colour: [f32; 3],
}

/// Border's warm white, as sRGB: an instant print's paper.
const WARM_WHITE: [u8; 3] = [0xF6, 0xF1, 0xE4];

impl Border {
    pub fn new(p: &Params, input: (u32, u32)) -> Self {
        let [left, top, ..] = border_widths(p, input);
        Border {
            left,
            top,
            colour: match p.choice(NodeKind::Border, "colour") {
                "black" => [0.0; 3],
                "warm" => crate::colour::mul_vec(
                    &crate::colour::srgb_to_rec2020(),
                    WARM_WHITE.map(|v| srgb8_to_linear(v) as f64),
                )
                .map(|v| v as f32),
                _ => [1.0; 3],
            },
        }
    }

    fn uniform(&self) -> Uniform {
        let [r, g, b] = self.colour;
        uniform(&[self.left as f32, self.top as f32, 0.0, 0.0, r, g, b])
    }
}

/// Blend: the image mixed with a branch merged back in (`shaders/nodes/blend.wgsl`).
pub struct Blend {
    mix: f32,
}

impl Blend {
    pub fn new(p: &Params) -> Self {
        Blend {
            mix: (p.float(NodeKind::Blend, "mix") / 100.0) as f32,
        }
    }

    /// A Switch, as the Blend that shows what it chose: the branch wholly, or its own column.
    pub fn switch(p: &Params) -> Self {
        Blend {
            mix: if p.choice(NodeKind::Switch, "input") == "branch" {
                1.0
            } else {
                0.0
            },
        }
    }

    fn uniform(&self) -> Uniform {
        uniform(&[self.mix])
    }

    /// `image` mixed with `other`, which is stretched over it (bilinear, clamped) if their
    /// sizes differ.
    pub fn apply(&self, image: &LinearImage, other: &LinearImage) -> LinearImage {
        let same = (image.width, image.height) == (other.width, other.height);
        let (ow, oh) = (other.width as f32, other.height as f32);
        let at = |x: i64, y: i64| {
            let x = x.clamp(0, other.width as i64 - 1) as u32;
            let y = y.clamp(0, other.height as i64 - 1) as u32;
            other.pixel(x, y)
        };
        image.map_rgb(|c, x, y| {
            let b = if same {
                let p = other.pixel(x, y);
                [p[0], p[1], p[2]]
            } else {
                let qx = (x as f32 + 0.5) * ow / image.width as f32 - 0.5;
                let qy = (y as f32 + 0.5) * oh / image.height as f32 - 0.5;
                let (ix, iy) = (qx.floor() as i64, qy.floor() as i64);
                let (fx, fy) = (qx - qx.floor(), qy - qy.floor());
                let (a, b, c2, d) = (
                    at(ix, iy),
                    at(ix + 1, iy),
                    at(ix, iy + 1),
                    at(ix + 1, iy + 1),
                );
                let lerp = |u: f32, v: f32, t: f32| u + (v - u) * t;
                let mut out = [0.0; 3];
                for k in 0..3 {
                    out[k] = lerp(lerp(a[k], b[k], fx), lerp(c2[k], d[k], fx), fy);
                }
                out
            };
            [
                c[0] + (b[0] - c[0]) * self.mix,
                c[1] + (b[1] - c[1]) * self.mix,
                c[2] + (b[2] - c[2]) * self.mix,
            ]
        })
    }
}

/// Kernel constants for `node` running on an input of `input` pixels of a photo whose lens
/// profile is `lens`.
pub(crate) fn node_uniform(
    node: &Node,
    input: (u32, u32),
    lens: Option<&graft_lens::Correction>,
    detail: f32,
) -> Uniform {
    assert_eq!(
        node.version,
        node.kind.spec().version,
        "only the current version of each node is implemented"
    );
    let p = &node.params;
    match node.kind {
        NodeKind::Lens => LensNode::new(p, lens, input).uniform(),
        NodeKind::Exposure => Exposure::new(p).uniform(),
        NodeKind::Contrast => Contrast::new(p).uniform(),
        NodeKind::Grain => Grain::new(p, input, node.id).uniform(),
        NodeKind::Look => Look::new(p).uniform(),
        NodeKind::Border => Border::new(p, input).uniform(),
        NodeKind::WhiteBalance => WhiteBalance::new(p).uniform(),
        NodeKind::Vibrance => Vibrance::new(p).uniform(),
        NodeKind::ColourMixer => ColourMixer::new(p).uniform(),
        NodeKind::BlackWhite => BlackWhite::new(p).uniform(),
        NodeKind::ColourGrading => ColourGrading::new(p).uniform(),
        NodeKind::Vignette => Vignette::new(p).uniform(),
        NodeKind::Sharpen => Sharpen::new(p, detail).uniform(),
        NodeKind::Burn => Burn::new(p).uniform(),
        NodeKind::Crop => CropNode::new(p, input).uniform(),
        NodeKind::Transform => TransformNode::new(p, input).uniform(),
        NodeKind::Label => LabelNode::new(p, input, None).uniform(),
        NodeKind::Clarity => ClarityNode::new(p, input).uniform(),
        NodeKind::NoiseReduction => NoiseNode::new(p, input, detail).uniform(),
        NodeKind::ToneCurve => ToneCurveNode::new(p).uniform(),
        NodeKind::Grade => Grade::new(p).uniform(),
        NodeKind::ColourCorrect => ColourCorrect::new(p).uniform(),
        NodeKind::Reformat => ReformatNode::new(p, input).uniform(),
        NodeKind::Blend => Blend::new(p).uniform(),
        NodeKind::Switch => Blend::switch(p).uniform(),
        NodeKind::Film => uniform(&crate::film::FilmNode::new(p, node.id, input).uniform()),
        NodeKind::Preset => unreachable!("Preset nodes are expanded before rendering"),
        NodeKind::LinearMask
        | NodeKind::RadialMask
        | NodeKind::LuminanceMask
        | NodeKind::ColourRangeMask
        | NodeKind::BezierMask
        | NodeKind::PaintMask
        | NodeKind::MaskFilter
        | NodeKind::MaskMerge => unreachable!("masks are not rendered as nodes"),
    }
}

/// A linear-light RGBA image on the CPU.
#[derive(Clone, Debug, PartialEq)]
pub struct LinearImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<f32>,
}

impl LinearImage {
    /// Decodes 8-bit sRGB RGBA into the working space, linear Rec.2020 (alpha is set to 1, as
    /// the GPU ingest does).
    pub fn from_srgb8(width: u32, height: u32, rgba8: &[u8]) -> Self {
        let lut: Vec<f64> = (0..=255u8).map(|v| srgb8_to_linear(v) as f64).collect();
        let m = crate::colour::srgb_to_rec2020();
        let rgba = rgba8
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let c = crate::colour::mul_vec(
                    &m,
                    [lut[p[0] as usize], lut[p[1] as usize], lut[p[2] as usize]],
                );
                [c[0] as f32, c[1] as f32, c[2] as f32, 1.0]
            })
            .collect();
        LinearImage {
            width,
            height,
            rgba,
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [f32; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }

    /// Converts to sRGB primaries and encodes to 8-bit sRGB with clipping, like the display
    /// transform.
    pub fn to_srgb8(&self) -> Vec<u8> {
        let m = crate::colour::rec2020_to_srgb();
        self.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let c = crate::colour::mul_vec(&m, [p[0] as f64, p[1] as f64, p[2] as f64]);
                [
                    linear_to_srgb8(c[0] as f32),
                    linear_to_srgb8(c[1] as f32),
                    linear_to_srgb8(c[2] as f32),
                    255,
                ]
            })
            .collect()
    }

    fn map_rgb(&self, mut f: impl FnMut([f32; 3], u32, u32) -> [f32; 3]) -> Self {
        let mut out = self.clone();
        for y in 0..self.height {
            for x in 0..self.width {
                let i = ((y * self.width + x) * 4) as usize;
                let c = f([out.rgba[i], out.rgba[i + 1], out.rgba[i + 2]], x, y);
                out.rgba[i..i + 3].copy_from_slice(&c);
            }
        }
        out
    }
}

pub fn srgb8_to_linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn linear_to_srgb8(l: f32) -> u8 {
    let x = if l.is_nan() { 0.0 } else { l.clamp(0.0, 1.0) };
    let s = if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// Runs one node on the CPU (at full resolution), limited by its mask (`plan`) if it has one.
pub fn apply_node(
    node: &Node,
    plan: Option<&MaskPlan>,
    image: &LinearImage,
    lens: Option<&graft_lens::Correction>,
) -> LinearImage {
    let out = mix_over(image, apply_kind(node, image, lens), node_mix(node));
    let Some(plan) = plan else {
        return out;
    };
    let coverage = MaskCoverage::new(plan, image, 1.0);
    let mut blended = out;
    for y in 0..image.height {
        for x in 0..image.width {
            let i = ((y * image.width + x) * 4) as usize;
            let input = [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2]];
            let m = coverage.at(x, y, input);
            for c in 0..3 {
                blended.rgba[i + c] = input[c] + (blended.rgba[i + c] - input[c]) * m;
            }
        }
    }
    blended
}

/// The mask itself, as the viewer shows it: grey, display-encoded so its value reads as grey
/// level (`m^2.2` in linear light); no mask (turned off) shows white. Mirrors
/// `shaders/nodes/mask_view.wgsl`.
pub fn mask_view(plan: Option<&MaskPlan>, image: &LinearImage) -> LinearImage {
    let Some(plan) = plan else {
        return image.map_rgb(|_, _, _| [1.0; 3]);
    };
    let coverage = MaskCoverage::new(plan, image, 1.0);
    image.map_rgb(|c, x, y| {
        let g = coverage.at(x, y, c).powf(2.2);
        [g, g, g]
    })
}

/// A mask plan ready to read per pixel: a single source evaluated as the kernels do, or a
/// tree's values.
enum MaskCoverage {
    Single(MaskEval, (u32, u32)),
    Values(Vec<u32>, u32),
}

impl MaskCoverage {
    fn new(plan: &MaskPlan, image: &LinearImage, detail: f32) -> Self {
        let size = (image.width, image.height);
        match plan {
            MaskPlan::Source(node) => MaskCoverage::Single(MaskEval::new(Some(node), size), size),
            _ => MaskCoverage::Values(plan.evaluate(image, detail), image.width),
        }
    }

    fn at(&self, x: u32, y: u32, input: [f32; 3]) -> f32 {
        match self {
            MaskCoverage::Single(eval, size) => eval.coverage(x, y, *size, input),
            MaskCoverage::Values(v, w) => v[(y * w + x) as usize] as f32 / RASTER_ONE as f32,
        }
    }
}

fn apply_kind(
    node: &Node,
    image: &LinearImage,
    lens: Option<&graft_lens::Correction>,
) -> LinearImage {
    let size = (image.width, image.height);
    let p = &node.params;
    match node.kind {
        NodeKind::WhiteBalance => {
            let k = WhiteBalance::new(p);
            image.map_rgb(|c, _, _| k.apply(c))
        }
        NodeKind::Vibrance => {
            let k = Vibrance::new(p);
            image.map_rgb(|c, _, _| k.apply(c))
        }
        NodeKind::ColourMixer => {
            let k = ColourMixer::new(p);
            image.map_rgb(|c, _, _| k.apply(c))
        }
        NodeKind::BlackWhite => {
            let k = BlackWhite::new(p);
            image.map_rgb(|c, _, _| k.apply(c))
        }
        NodeKind::ColourGrading => {
            let k = ColourGrading::new(p);
            image.map_rgb(|c, _, _| k.apply(c))
        }
        NodeKind::Vignette => {
            let k = Vignette::new(p);
            image.map_rgb(|c, x, y| k.apply(c, x, y, size))
        }
        NodeKind::Sharpen => Sharpen::new(p, 1.0).apply(image),
        NodeKind::Burn => {
            let k = Burn::new(p);
            image.map_rgb(|c, x, y| k.apply(c, x, y, size))
        }
        NodeKind::Crop => CropNode::new(p, size).apply(image),
        NodeKind::Transform => TransformNode::new(p, size).apply(image),
        NodeKind::Label => LabelNode::new(p, size, None).apply(image),
        NodeKind::Clarity => ClarityNode::new(p, size).apply(image),
        NodeKind::NoiseReduction => NoiseNode::new(p, size, 1.0).apply(image),
        NodeKind::ToneCurve => {
            let k = ToneCurveNode::new(p);
            image.map_rgb(|c, _, _| k.apply(c))
        }
        NodeKind::Grade => {
            let k = Grade::new(p);
            image.map_rgb(|c, _, _| k.apply(c))
        }
        NodeKind::ColourCorrect => {
            let k = ColourCorrect::new(p);
            image.map_rgb(|c, _, _| k.apply(c))
        }
        NodeKind::Reformat => ReformatNode::new(p, size).apply(image),
        // Its second input comes in through `render_cpu_with`; alone it passes through.
        NodeKind::Blend | NodeKind::Switch => image.clone(),
        NodeKind::Film => crate::film::FilmNode::new(p, node.id, size).render(image),
        // Expanded before rendering (`Graph::expanded`); left in, it passes through.
        NodeKind::Preset => image.clone(),
        NodeKind::LinearMask
        | NodeKind::RadialMask
        | NodeKind::LuminanceMask
        | NodeKind::ColourRangeMask
        | NodeKind::BezierMask
        | NodeKind::PaintMask
        | NodeKind::MaskFilter
        | NodeKind::MaskMerge => image.clone(),
        NodeKind::Lens => LensNode::new(&node.params, lens, size).apply(image),
        NodeKind::Exposure => {
            let k = Exposure::new(&node.params);
            image.map_rgb(|c, _, _| k.apply(c))
        }
        NodeKind::Contrast => {
            let k = Contrast::new(&node.params);
            image.map_rgb(|c, _, _| k.apply(c))
        }
        NodeKind::Grain => {
            let k = Grain::new(&node.params, size, node.id);
            image.map_rgb(|c, x, y| k.apply(c, x, y))
        }
        NodeKind::Look => {
            let k = Look::new(&node.params);
            image.map_rgb(|c, _, _| k.apply(c))
        }
        NodeKind::Border => {
            let b = Border::new(&node.params, size);
            let (w, h) = node.kind.output_size(&node.params, size);
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    let inside = x >= b.left
                        && y >= b.top
                        && x - b.left < image.width
                        && y - b.top < image.height;
                    if inside {
                        rgba.extend_from_slice(&image.pixel(x - b.left, y - b.top));
                    } else {
                        let [red, green, blue] = b.colour;
                        rgba.extend_from_slice(&[red, green, blue, 1.0]);
                    }
                }
            }
            LinearImage {
                width: w,
                height: h,
                rgba,
            }
        }
    }
}

/// Runs the path from the photo to `view` on the CPU (disabled nodes are skipped).
pub fn render_cpu(graph: &Graph, view: Option<NodeId>, source: &LinearImage) -> LinearImage {
    render_cpu_with(graph, view, source, None)
}

/// [`render_cpu`] for a photo with a lens profile.
pub fn render_cpu_with(
    graph: &Graph,
    view: Option<NodeId>,
    source: &LinearImage,
    lens: Option<&graft_lens::Correction>,
) -> LinearImage {
    // Preset nodes run as their presets' nodes.
    let flat = graph.expanded();
    let graph: &Graph = &flat;
    // A mask is shown on the image its node reads.
    let viewed_mask = view
        .and_then(|id| graph.node(id))
        .filter(|n| n.kind.is_mask());
    let at = match viewed_mask {
        Some(mask) => graph.mask_target(mask.id).and_then(|t| t.input),
        None => view,
    };
    let image = cpu_image(graph, at, source, lens, &mut HashMap::new());
    match viewed_mask {
        Some(mask) => mask_view(MaskPlan::viewing(graph, mask.id).as_ref(), &image),
        None => image,
    }
}

/// What node `at` outputs (`None`: the photo), with everything above it (both of a Blend's
/// inputs) run once each.
/// `out` mixed over `input` (same size) by `mix` (0..1), in linear light: a node's Mix.
pub fn mix_over(input: &LinearImage, mut out: LinearImage, mix: f32) -> LinearImage {
    if mix < 1.0 {
        for (o, i) in out.rgba.iter_mut().zip(&input.rgba) {
            *o = i + (*o - i) * mix;
        }
    }
    out
}

/// A node's Mix (0..1); 1 for those without one.
pub fn node_mix(node: &Node) -> f32 {
    if node.kind.mixable() {
        (node.params.float(node.kind, "mix") / 100.0) as f32
    } else {
        1.0
    }
}

/// Whether a node's output is its input: turned off, a Blend (or Switch) with nothing merged
/// in, or settings that change nothing (a Lightroom-style chain is mostly tools at zero; they
/// cost nothing; a Switch showing its own column).
pub(crate) fn passes_through(node: &Node) -> bool {
    !node.enabled
        // Expanded before rendering (`Graph::expanded`): one left in renders nothing.
        || node.kind == NodeKind::Preset
        || node.kind.joins() && node.second.is_none()
        || node.kind.is_neutral(&node.params)
}

fn cpu_image(
    graph: &Graph,
    at: Option<NodeId>,
    source: &LinearImage,
    lens: Option<&graft_lens::Correction>,
    memo: &mut HashMap<Option<NodeId>, LinearImage>,
) -> LinearImage {
    if let Some(image) = memo.get(&at) {
        return image.clone();
    }
    let out = match at.and_then(|id| graph.node(id)) {
        None => source.clone(),
        Some(node) => {
            let input = cpu_image(graph, node.input, source, lens, memo);
            match (node.enabled, node.kind, node.second) {
                _ if passes_through(node) => input,
                (true, NodeKind::Label, _) => {
                    let size = (input.width, input.height);
                    let border = graph
                        .border_before(node.id)
                        .map(|b| graft_core::border_widths_of(&b.params, size));
                    let out = LabelNode::new(&node.params, size, border).apply(&input);
                    mix_over(&input, out, node_mix(node))
                }
                (true, NodeKind::Blend, Some(second)) => {
                    let other = cpu_image(graph, Some(second), source, lens, memo);
                    Blend::new(&node.params).apply(&input, &other)
                }
                (true, NodeKind::Switch, Some(second)) => {
                    let other = cpu_image(graph, Some(second), source, lens, memo);
                    Blend::switch(&node.params).apply(&input, &other)
                }
                _ => {
                    let plan = MaskPlan::for_node(graph, node);
                    apply_node(node, plan.as_ref(), &input, lens)
                }
            }
        }
    };
    memo.insert(at, out.clone());
    out
}

// ── Lightroom's tools ───────────────────────────────────────────────────────────────────────

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The chroma plane of the working space (colours of zero luminance), with an orthonormal
/// frame: `e1` towards red, `e2` turned so that angles grow red → yellow → green → aqua →
/// blue → magenta. `centres` are the eight colour bands' angles (red at 0, orange and purple
/// halfway between their neighbours), ascending.
#[derive(Clone, Copy, Debug)]
pub struct ChromaFrame {
    pub e1: [f32; 3],
    pub e2: [f32; 3],
    pub centres: [f32; 8],
    /// Angles of red, yellow, green, aqua, blue, magenta: hues 0, 60 … 300 on the usual wheel.
    anchors: [f64; 6],
}

impl ChromaFrame {
    pub fn get() -> &'static ChromaFrame {
        static FRAME: OnceLock<ChromaFrame> = OnceLock::new();
        FRAME.get_or_init(Self::compute)
    }

    fn compute() -> Self {
        let l = crate::colour::rec2020_luma();
        let plane = |c: [f64; 3]| {
            let y = l[0] * c[0] + l[1] * c[1] + l[2] * c[2];
            [c[0] - y, c[1] - y, c[2] - y]
        };
        let norm = |v: [f64; 3]| {
            let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            [v[0] / n, v[1] / n, v[2] / n]
        };
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let e1 = norm(plane([1.0, 0.0, 0.0]));
        let mut e2 = norm([
            l[1] * e1[2] - l[2] * e1[1],
            l[2] * e1[0] - l[0] * e1[2],
            l[0] * e1[1] - l[1] * e1[0],
        ]);
        let angle = |e2: [f64; 3], c: [f64; 3]| {
            let d = plane(c);
            dot(d, e2)
                .atan2(dot(d, e1))
                .rem_euclid(std::f64::consts::TAU)
        };
        if angle(e2, [0.0, 1.0, 0.0]) > std::f64::consts::PI {
            e2 = e2.map(|v| -v);
        }
        let a = |c| angle(e2, c);
        let anchors = [
            0.0,
            a([1.0, 1.0, 0.0]),
            a([0.0, 1.0, 0.0]),
            a([0.0, 1.0, 1.0]),
            a([0.0, 0.0, 1.0]),
            a([1.0, 0.0, 1.0]),
        ];
        let [r, y, g, aqua, b, m] = anchors;
        let centres = [r, (r + y) / 2.0, y, g, aqua, b, (b + m) / 2.0, m].map(|v| v as f32);
        ChromaFrame {
            e1: e1.map(|v| v as f32),
            e2: e2.map(|v| v as f32),
            centres,
            anchors,
        }
    }

    /// The chroma of `c` in the frame.
    pub fn chroma(&self, c: [f32; 3]) -> [f32; 2] {
        let y = luma(c);
        let d = [c[0] - y, c[1] - y, c[2] - y];
        [dot(d, self.e1), dot(d, self.e2)]
    }

    /// The band at or below `angle` (radians) and how far towards the next one, smoothed.
    /// Mirrors `bands.wgsl`.
    pub fn band(&self, angle: f32) -> (usize, f32) {
        let a = if angle < 0.0 { angle + TAU } else { angle };
        let c = &self.centres;
        let mut i = 7;
        for k in 0..7 {
            if a >= c[k] && a < c[k + 1] {
                i = k;
            }
        }
        let hi = if i < 7 { c[i + 1] } else { TAU };
        (i, smoothstep(0.0, 1.0, (a - c[i]) / (hi - c[i])))
    }

    /// The frame angle of hue `degrees` on the usual wheel (red 0, yellow 60, green 120, aqua
    /// 180, blue 240, magenta 300), between those six linearly.
    pub fn hue_angle(&self, degrees: f64) -> f64 {
        let d = degrees.rem_euclid(360.0) / 60.0;
        let i = (d.floor() as usize).min(5);
        let next = if i == 5 {
            std::f64::consts::TAU
        } else {
            self.anchors[i + 1]
        };
        self.anchors[i] + (next - self.anchors[i]) * (d - i as f64)
    }

    /// e1, e2 and the centres as the shaders' `Params` start (`bands.wgsl`).
    fn uniform_prefix(&self) -> [f32; 16] {
        let mut u = [0.0; 16];
        u[..3].copy_from_slice(&self.e1);
        u[4..7].copy_from_slice(&self.e2);
        u[8..].copy_from_slice(&self.centres);
        u
    }
}

/// A band's value between its two neighbours' settings.
fn band_value(values: &[f32; 8], (i, t): (usize, f32)) -> f32 {
    let (a, b) = (values[i], values[(i + 1) % 8]);
    a + (b - a) * t
}

/// Chroma (relative to luminance) at which a colour counts as fully coloured, for the bands'
/// luminance changes: greys aren't touched.
pub const FULL_CHROMA: f32 = 0.25;

fn chroma_weight(chroma: f32, y: f32) -> f32 {
    smoothstep(0.0, FULL_CHROMA, chroma / y.max(1e-4))
}

/// White Balance v1 (see `shaders/nodes/white_balance.wgsl` and `colour::white_balance`).
#[derive(Clone, Copy, Debug)]
pub struct WhiteBalance {
    pub rows: [[f32; 4]; 3],
}

impl WhiteBalance {
    pub fn new(p: &Params) -> Self {
        let k = NodeKind::WhiteBalance;
        let m = crate::colour::white_balance(p.float(k, "temperature"), p.float(k, "tint"));
        WhiteBalance {
            rows: crate::colour::to_rows(&m),
        }
    }

    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        self.rows.map(|r| r[0] * c[0] + r[1] * c[1] + r[2] * c[2])
    }

    fn uniform(&self) -> Uniform {
        uniform(self.rows.as_flattened())
    }
}

/// The White Balance settings (Temperature, Tint) that turn `colour` (linear working space: a
/// sample of something that should be grey) neutral, as near as their ranges allow, in whole
/// steps: the eyedropper's. A coarse search, then finer ones around the best.
pub fn neutral_balance(colour: [f32; 3]) -> (f64, f64) {
    let cost = |t: f64, n: f64| {
        let rows = crate::colour::to_rows(&crate::colour::white_balance(t, n));
        let c = rows.map(|r| r[0] * colour[0] + r[1] * colour[1] + r[2] * colour[2]);
        let y = luma(c).max(1e-6);
        let (a, b) = ((c[0] - c[1]) / y, (c[2] - c[1]) / y);
        (a * a + b * b) as f64
    };
    let mut best = (0.0, 0.0);
    let mut best_cost = cost(0.0, 0.0);
    let mut search = |centre: (f64, f64), reach: f64, step: f64| {
        let n = (reach / step).round() as i32;
        for i in -n..=n {
            for j in -n..=n {
                let t = (centre.0 + i as f64 * step).clamp(-100.0, 100.0);
                let k = (centre.1 + j as f64 * step).clamp(-100.0, 100.0);
                let c = cost(t, k);
                if c < best_cost {
                    best_cost = c;
                    best = (t, k);
                }
            }
        }
        best
    };
    let mut at = search((0.0, 0.0), 100.0, 10.0);
    at = search(at, 10.0, 2.0);
    at = search(at, 2.0, 0.5);
    (at.0.round(), at.1.round())
}

/// Vibrance v1 (see `shaders/nodes/vibrance.wgsl`): saturation around luminance; Vibrance
/// raises it most where colours are muted.
#[derive(Clone, Copy, Debug)]
pub struct Vibrance {
    pub vibrance: f32,
    pub saturation: f32,
}

impl Vibrance {
    pub fn new(p: &Params) -> Self {
        let k = NodeKind::Vibrance;
        Vibrance {
            vibrance: p.float(k, "vibrance") as f32 / 100.0,
            saturation: p.float(k, "saturation") as f32 / 100.0,
        }
    }

    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let y = luma(c);
        let hi = c[0].max(c[1]).max(c[2]);
        let lo = c[0].min(c[1]).min(c[2]);
        let s = ((hi - lo) / hi.max(1e-6)).clamp(0.0, 1.0);
        let f = ((1.0 + self.vibrance * (1.0 - s) * (1.0 - s)) * (1.0 + self.saturation)).max(0.0);
        c.map(|v| y + (v - y) * f)
    }

    fn uniform(&self) -> Uniform {
        uniform(&[self.vibrance, self.saturation])
    }
}

/// Colour Mixer v1 (see `shaders/nodes/colour_mixer.wgsl`): per colour band, a hue turn (up
/// to ±30°), a saturation change (×0…2) and a luminance change (±1 stop, colours only).
#[derive(Clone, Copy, Debug)]
pub struct ColourMixer {
    pub hue: [f32; 8],
    pub sat: [f32; 8],
    pub lum: [f32; 8],
}

impl ColourMixer {
    pub const HUE_RANGE: f32 = std::f32::consts::PI / 6.0;
    pub const LUM_STOPS: f32 = 1.0;

    pub fn new(p: &Params) -> Self {
        let k = NodeKind::ColourMixer;
        let get = |prefix: &str, scale: f32| {
            BANDS.map(|b| p.float(k, &format!("{prefix}{b}")) as f32 / 100.0 * scale)
        };
        ColourMixer {
            hue: get("hue_", Self::HUE_RANGE),
            sat: get("sat_", 1.0),
            lum: get("lum_", Self::LUM_STOPS),
        }
    }

    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let frame = ChromaFrame::get();
        let y = luma(c);
        let ab = frame.chroma(c);
        let ch = ab[0].hypot(ab[1]);
        // Greys (and NaN) keep their colour.
        if ch.is_nan() || ch <= 1e-7 {
            return c;
        }
        let band = frame.band(ab[1].atan2(ab[0]));
        let shift = band_value(&self.hue, band);
        let sat = band_value(&self.sat, band);
        let lum = band_value(&self.lum, band);
        let (sn, cs) = shift.sin_cos();
        let f = (1.0 + sat).max(0.0);
        let a = (ab[0] * cs - ab[1] * sn) * f;
        let b = (ab[0] * sn + ab[1] * cs) * f;
        let gain = (lum * chroma_weight(ch, y)).exp2();
        [0, 1, 2].map(|i| (y + a * frame.e1[i] + b * frame.e2[i]) * gain)
    }

    fn uniform(&self) -> Uniform {
        let mut u = ChromaFrame::get().uniform_prefix().to_vec();
        u.extend_from_slice(&self.hue);
        u.extend_from_slice(&self.sat);
        u.extend_from_slice(&self.lum);
        uniform(&u)
    }
}

/// Black & White v1 (see `shaders/nodes/black_white.wgsl`): luminance, each colour band
/// brightened or darkened by up to a stop (like filters on black-and-white film).
#[derive(Clone, Copy, Debug)]
pub struct BlackWhite {
    pub weight: [f32; 8],
}

impl BlackWhite {
    pub const STOPS: f32 = 1.0;

    pub fn new(p: &Params) -> Self {
        let k = NodeKind::BlackWhite;
        BlackWhite {
            weight: BANDS.map(|b| p.float(k, b) as f32 / 100.0 * Self::STOPS),
        }
    }

    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let frame = ChromaFrame::get();
        let mut y = luma(c);
        let ab = frame.chroma(c);
        let ch = ab[0].hypot(ab[1]);
        if ch > 1e-7 {
            let k = band_value(&self.weight, frame.band(ab[1].atan2(ab[0])));
            y *= (k * chroma_weight(ch, y)).exp2();
        }
        [y, y, y]
    }

    fn uniform(&self) -> Uniform {
        let mut u = ChromaFrame::get().uniform_prefix().to_vec();
        u.extend_from_slice(&self.weight);
        uniform(&u)
    }
}

/// Colour Grading v1 (see `shaders/nodes/colour_grading.wgsl`): a tint for shadows, midtones
/// and highlights, added in proportion to luminance so luminance stays where it was.
#[derive(Clone, Copy, Debug)]
pub struct ColourGrading {
    /// Chroma added per unit of luminance, for shadows, midtones and highlights.
    pub tints: [[f32; 3]; 3],
    /// Where the regions split (stops from middle grey, after Balance) and how wide the blend.
    pub balance: f32,
    pub width: f32,
}

impl ColourGrading {
    /// Saturation 100 adds chroma of a quarter of the luminance.
    pub const STRENGTH: f64 = 0.25;
    pub const BALANCE_STOPS: f32 = 2.0;
    /// Shadows and highlights centre this many stops below and above middle grey.
    pub const SPLIT: f32 = 1.5;

    pub fn new(p: &Params) -> Self {
        let k = NodeKind::ColourGrading;
        let frame = ChromaFrame::get();
        let tint = |region: &str| {
            let a = frame.hue_angle(p.float(k, &format!("{region}_hue")));
            let s = p.float(k, &format!("{region}_sat")) / 100.0 * Self::STRENGTH;
            let (sn, cs) = a.sin_cos();
            [0, 1, 2].map(|i| ((frame.e1[i] as f64 * cs + frame.e2[i] as f64 * sn) * s) as f32)
        };
        ColourGrading {
            tints: [tint("shadows"), tint("midtones"), tint("highlights")],
            balance: p.float(k, "balance") as f32 / 100.0 * Self::BALANCE_STOPS,
            width: 1.0 + 3.0 * p.float(k, "blending") as f32 / 100.0,
        }
    }

    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let y = luma(c);
        if y.is_nan() || y <= 0.0 {
            return c;
        }
        let x = (y / GREY).log2() - self.balance;
        let h = self.width * 0.5;
        let ws = 1.0 - smoothstep(-h, h, x + Self::SPLIT);
        let wh = smoothstep(-h, h, x - Self::SPLIT);
        let wm = (1.0 - ws - wh).max(0.0);
        let [s, m, hl] = self.tints;
        [0, 1, 2].map(|i| c[i] + y * (ws * s[i] + wm * m[i] + wh * hl[i]))
    }

    fn uniform(&self) -> Uniform {
        let [s, m, h] = self.tints;
        uniform(&[
            s[0],
            s[1],
            s[2],
            0.0,
            m[0],
            m[1],
            m[2],
            0.0,
            h[0],
            h[1],
            h[2],
            0.0,
            self.balance,
            self.width,
            Self::SPLIT,
        ])
    }
}

/// Vignette v1 (see `shaders/nodes/vignette.wgsl`): up to ±2 stops towards the corners.
#[derive(Clone, Copy, Debug)]
pub struct Vignette {
    pub stops: f32,
    /// Where the falloff starts and how long it is (1 is the image's edge midpoints).
    pub start: f32,
    pub width: f32,
    /// −1 (rectangular) … 0 (the image's ellipse) … 1 (a circle).
    pub round: f32,
    pub highlights: f32,
}

impl Vignette {
    pub const STOPS: f32 = 2.0;

    pub fn new(p: &Params) -> Self {
        let k = NodeKind::Vignette;
        let f = |key| p.float(k, key) as f32 / 100.0;
        Vignette {
            stops: f("amount") * Self::STOPS,
            start: 0.15 + 0.85 * f("midpoint"),
            width: (1.2 * f("feather")).max(0.01),
            round: f("roundness"),
            highlights: f("highlights"),
        }
    }

    /// Distance from the centre: 1 at the image's edge midpoints.
    pub fn distance(&self, x: u32, y: u32, (w, h): (u32, u32)) -> f32 {
        let (w, h) = (w as f32, h as f32);
        let mut u = ((x as f32 + 0.5) / w - 0.5) * 2.0;
        let mut v = ((y as f32 + 0.5) / h - 0.5) * 2.0;
        if self.round > 0.0 {
            let aspect = w / h;
            if aspect > 1.0 {
                u *= 1.0 + (aspect - 1.0) * self.round;
            } else {
                v *= 1.0 + (1.0 / aspect - 1.0) * self.round;
            }
        }
        let n = 2.0 + 6.0 * (-self.round).max(0.0);
        (u.abs().powf(n) + v.abs().powf(n)).powf(1.0 / n)
    }

    pub fn apply(&self, c: [f32; 3], x: u32, y: u32, size: (u32, u32)) -> [f32; 3] {
        let v = smoothstep(
            self.start,
            self.start + self.width,
            self.distance(x, y, size),
        );
        let mut k = 1.0;
        if self.stops < 0.0 {
            let l = luma(c).max(1e-6);
            k = 1.0 - self.highlights * smoothstep(0.0, 2.0, (l / GREY).log2());
        }
        scale(c, (self.stops * v * k).exp2())
    }

    fn uniform(&self) -> Uniform {
        uniform(&[
            self.stops,
            self.start,
            self.width,
            self.round,
            self.highlights,
        ])
    }
}

/// Sharpen v1 (see `shaders/nodes/sharpen.wgsl`): unsharp masking of luminance, in stops (so
/// highlights don't get bright halos), on a 7 × 7 grid of taps.
#[derive(Clone, Copy, Debug)]
pub struct Sharpen {
    pub amount: f32,
    /// Blur radius (Gaussian sigma) and tap spacing, pixels of this resolution.
    pub sigma: f32,
    pub spacing: f32,
    pub masking: f32,
}

impl Sharpen {
    /// Below this blur radius (a proxy render's small image) there is nothing to sharpen.
    pub const MIN_SIGMA: f32 = 0.3;
    const EPS: f32 = 1e-4;

    /// `detail`: pixels of the image being rendered per full-resolution pixel.
    pub fn new(p: &Params, detail: f32) -> Self {
        let k = NodeKind::Sharpen;
        let sigma = p.float(k, "radius") as f32 * detail;
        Sharpen {
            amount: p.float(k, "amount") as f32 / 100.0,
            sigma,
            spacing: (sigma * 0.6).max(1.0),
            masking: p.float(k, "masking") as f32 / 100.0,
        }
    }

    pub fn apply(&self, image: &LinearImage) -> LinearImage {
        if self.amount == 0.0 || self.sigma < Self::MIN_SIGMA {
            return image.clone();
        }
        let (w, h) = (image.width as i32, image.height as i32);
        let lum = |x: i32, y: i32| {
            let p = image.pixel(x.clamp(0, w - 1) as u32, y.clamp(0, h - 1) as u32);
            luma([p[0], p[1], p[2]])
        };
        let offsets: Vec<f32> = (-3..=3)
            .map(|k| (k as f32 * self.spacing + 0.5).floor())
            .collect();
        image.map_rgb(|c, x, y| {
            let (x, y) = (x as i32, y as i32);
            let (mut sum, mut total) = (0.0, 0.0);
            for &dy in &offsets {
                for &dx in &offsets {
                    let wt = (-(dx * dx + dy * dy) / (2.0 * self.sigma * self.sigma)).exp();
                    sum += wt * lum(x + dx as i32, y + dy as i32);
                    total += wt;
                }
            }
            let blurred = sum / total;
            let l = luma(c);
            let r = ((l + Self::EPS) / (blurred + Self::EPS))
                .log2()
                .clamp(-1.0, 1.0);
            let g = ((lum(x + 1, y) + Self::EPS) / (lum(x - 1, y) + Self::EPS))
                .log2()
                .abs()
                + ((lum(x, y + 1) + Self::EPS) / (lum(x, y - 1) + Self::EPS))
                    .log2()
                    .abs();
            let m = 1.0 + (smoothstep(0.05, 0.35, g) - 1.0) * self.masking;
            scale(c, (self.amount * r * m).exp2())
        })
    }

    fn uniform(&self) -> Uniform {
        uniform(&[self.amount, self.sigma, self.spacing, self.masking])
    }
}

/// Burn sky v1 (see `shaders/nodes/burn.wgsl`): up to 1.5 stops darker, through a gradient
/// from the top, from the bottom, or towards the corners.
#[derive(Clone, Copy, Debug)]
pub struct Burn {
    pub stops: f32,
    /// 0 from the top, 1 from the bottom, 2 vignette.
    pub shape: u32,
    pub reach: f32,
    pub feather: f32,
}

impl Burn {
    pub const STOPS: f32 = 1.5;

    pub fn new(p: &Params) -> Self {
        let k = NodeKind::Burn;
        Burn {
            stops: -(p.float(k, "amount") as f32) / 100.0 * Self::STOPS,
            shape: match p.choice(k, "shape") {
                "bottom" => 1,
                "vignette" => 2,
                _ => 0,
            },
            reach: p.float(k, "reach") as f32 / 100.0,
            feather: (p.float(k, "feather") as f32 / 100.0 * 0.6).max(0.001),
        }
    }

    pub fn weight(&self, x: u32, y: u32, (w, h): (u32, u32)) -> f32 {
        let t = (y as f32 + 0.5) / h as f32;
        let f = self.feather * 0.5;
        match self.shape {
            0 => 1.0 - smoothstep(self.reach - f, self.reach + f, t),
            1 => 1.0 - smoothstep(self.reach - f, self.reach + f, 1.0 - t),
            _ => {
                let u = ((x as f32 + 0.5) / w as f32 - 0.5) * 2.0;
                let v = (t - 0.5) * 2.0;
                let d = u.hypot(v) / std::f32::consts::SQRT_2;
                smoothstep(1.0 - self.reach - f, 1.0 - self.reach + f, d)
            }
        }
    }

    pub fn apply(&self, c: [f32; 3], x: u32, y: u32, size: (u32, u32)) -> [f32; 3] {
        scale(c, (self.stops * self.weight(x, y, size)).exp2())
    }

    fn uniform(&self) -> Uniform {
        uniform(&[self.stops, self.shape as f32, self.reach, self.feather])
    }
}

/// Crop v1 (see `shaders/nodes/crop.wgsl`): the input read at the affine map of each output
/// pixel (graft_core::crop_geometry), bicubic.
#[derive(Clone, Copy, Debug)]
pub struct CropNode {
    /// Output pixel position → input pixel position.
    pub map: graft_core::Affine,
    pub size: (u32, u32),
}

impl CropNode {
    pub fn new(p: &Params, input: (u32, u32)) -> Self {
        let k = NodeKind::Crop;
        CropNode {
            map: k
                .geometry(p, input)
                .and_then(|g| g.invert())
                .unwrap_or(graft_core::Affine::IDENTITY),
            size: k.output_size(p, input),
        }
    }

    pub fn apply(&self, image: &LinearImage) -> LinearImage {
        let (w, h) = self.size;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                // In f32, as the kernel does.
                let m = self.map.m.map(|r| r.map(|v| v as f32));
                let o = [x as f32 + 0.5, y as f32 + 0.5];
                let px = m[0][0] * o[0] + m[0][1] * o[1] + m[0][2];
                let py = m[1][0] * o[0] + m[1][1] * o[1] + m[1][2];
                // Past the turned photo (Auto-crop off): black.
                let (iw, ih) = (image.width as f32, image.height as f32);
                let c = if px < -0.5 || py < -0.5 || px > iw + 0.5 || py > ih + 0.5 {
                    [0.0; 3]
                } else {
                    bicubic(image, [px, py])
                };
                rgba.extend_from_slice(&[c[0], c[1], c[2], 1.0]);
            }
        }
        LinearImage {
            width: w,
            height: h,
            rgba,
        }
    }

    fn uniform(&self) -> Uniform {
        let m = self.map.m.map(|r| r.map(|v| v as f32));
        uniform(&[
            m[0][0], m[0][1], m[0][2], 0.0, m[1][0], m[1][1], m[1][2], 0.0,
        ])
    }
}

/// Label v1 (see `shaders/nodes/label.wgsl`): a line of text over the image, rasterised at the
/// image's size (`text::rasterise`), in the label's colour and opacity. Placed by its anchor
/// within the image less the margin, or (In the border, after a Border: `border` its sides)
/// in the middle of that border's band, aligned with the photo's edges.
pub struct LabelNode {
    pub colour: [f32; 3],
    pub opacity: f32,
    pub coverage: Option<crate::text::Coverage>,
}

impl LabelNode {
    pub fn new(p: &Params, size: (u32, u32), border: Option<[u32; 4]>) -> Self {
        let k = NodeKind::Label;
        let (w, h) = (size.0 as f32, size.1 as f32);
        let short = w.min(h);
        let px = p.float(k, "size") as f32 / 100.0 * short;
        let margin = p.float(k, "margin") as f32 / 100.0 * short;
        let (ax, ay) = match p.choice(k, "anchor") {
            "top_left" => (0.0, 0.0),
            "top" => (0.5, 0.0),
            "top_right" => (1.0, 0.0),
            "left" => (0.0, 0.5),
            "centre" => (0.5, 0.5),
            "right" => (1.0, 0.5),
            "bottom_left" => (0.0, 1.0),
            "bottom" => (0.5, 1.0),
            _ => (1.0, 1.0),
        };
        let (frame, anchor) = match border.filter(|_| p.bool(k, "in_border")) {
            Some([l, t, r, b]) => {
                let (l, t, r, b) = (l as f32, t as f32, r as f32, b as f32);
                let photo = [l, t, w - r, h - b];
                match (ax, ay) {
                    // The left or right band, in its middle.
                    (0.0, 0.5) => ([0.0, t, l, h - b], (0.5, 0.5)),
                    (1.0, 0.5) => ([w - r, t, w, h - b], (0.5, 0.5)),
                    // The top or bottom band: across with the photo's edges, in its middle.
                    (_, 0.0) => ([photo[0], 0.0, photo[2], t], (ax, 0.5)),
                    (_, 1.0) => ([photo[0], h - b, photo[2], h], (ax, 0.5)),
                    _ => (photo, (0.5, 0.5)),
                }
            }
            None => ([margin, margin, w - margin, h - margin], (ax, ay)),
        };
        let colour = match p.choice(k, "colour") {
            "black" => 0.0,
            "dark" => srgb8_to_linear(64),
            "grey" => srgb8_to_linear(128),
            "light" => srgb8_to_linear(204),
            _ => 1.0,
        };
        LabelNode {
            colour: [colour; 3],
            opacity: (p.float(k, "opacity") / 100.0) as f32,
            coverage: crate::text::rasterise(
                p.text(k, "text"),
                p.text(k, "font"),
                px,
                frame,
                anchor,
                size,
            ),
        }
    }

    /// The image with the text over it.
    pub fn apply(&self, image: &LinearImage) -> LinearImage {
        let mut out = image.clone();
        let Some(c) = &self.coverage else { return out };
        for y in 0..c.height {
            for x in 0..c.width {
                let a = c.alpha[(y * c.width + x) as usize] as f32 / 255.0 * self.opacity;
                let i = (((c.y + y) * image.width + c.x + x) * 4) as usize;
                for ch in 0..3 {
                    let v = out.rgba[i + ch];
                    out.rgba[i + ch] = v + (self.colour[ch] - v) * a;
                }
            }
        }
        out
    }

    pub(crate) fn uniform(&self) -> Uniform {
        let (x, y, w, h) = self.coverage.as_ref().map_or((0.0, 0.0, 0.0, 0.0), |c| {
            (c.x as f32, c.y as f32, c.width as f32, c.height as f32)
        });
        uniform(&[
            self.colour[0],
            self.colour[1],
            self.colour[2],
            self.opacity,
            x,
            y,
            w,
            h,
        ])
    }
}

/// Transform v1 (see `shaders/nodes/transform.wgsl`): output pixels read the input through
/// the inverse of the warp, bicubic; black past the photo.
pub struct TransformNode {
    /// Output pixel position (homogeneous) → input.
    pub map: [[f32; 3]; 3],
}

impl TransformNode {
    pub fn new(p: &Params, size: (u32, u32)) -> Self {
        let m = graft_core::transform_matrix(p, size, true);
        let inv =
            graft_core::invert3(m).unwrap_or([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        TransformNode {
            map: inv.map(|r| r.map(|v| v as f32)),
        }
    }

    pub fn apply(&self, image: &LinearImage) -> LinearImage {
        let (w, h) = (image.width, image.height);
        let m = self.map;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let o = [x as f32 + 0.5, y as f32 + 0.5, 1.0];
                let q = m.map(|r| r[0] * o[0] + r[1] * o[1] + r[2] * o[2]);
                let p = [q[0] / q[2], q[1] / q[2]];
                let outside = q[2] <= 1e-6
                    || p[0] < -0.5
                    || p[1] < -0.5
                    || p[0] > w as f32 + 0.5
                    || p[1] > h as f32 + 0.5;
                let c = if outside { [0.0; 3] } else { bicubic(image, p) };
                rgba.extend_from_slice(&[c[0], c[1], c[2], 1.0]);
            }
        }
        LinearImage {
            width: w,
            height: h,
            rgba,
        }
    }

    fn uniform(&self) -> Uniform {
        let m = self.map;
        uniform(&[
            m[0][0], m[0][1], m[0][2], 0.0, m[1][0], m[1][1], m[1][2], 0.0, m[2][0], m[2][1],
            m[2][2], 0.0,
        ])
    }
}

/// A node input's pyramid on the CPU: level k (k ≥ 1) at index k − 1, each the exact 2 × 2 box
/// average of the one above, stored as half floats as the GPU's levels are. Mirrors
/// `shaders/node_pyramid.wgsl`.
pub fn box_pyramid(image: &LinearImage, levels: u32) -> Vec<LinearImage> {
    let mut out: Vec<LinearImage> = Vec::new();
    for _ in 0..levels {
        let src = out.last().unwrap_or(image);
        let (w, h) = ((src.width / 2).max(1), (src.height / 2).max(1));
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0.0f32; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let p = src.pixel(
                        (2 * x + dx).min(src.width - 1),
                        (2 * y + dy).min(src.height - 1),
                    );
                    for c in 0..4 {
                        sum[c] += p[c];
                    }
                }
                rgba.extend(sum.map(|v| half::f16::from_f32(v * 0.25).to_f32()));
            }
        }
        out.push(LinearImage {
            width: w,
            height: h,
            rgba,
        });
    }
    out
}

/// Level `level` of `pyramid` at input position `p` as a smooth blur: bilinear, then a 3 × 3
/// tent a texel apart. Mirrors `coarse` in `shaders/nodes/pyramid.wgsl`.
pub fn coarse(pyramid: &[LinearImage], level: u32, p: [f32; 2]) -> [f32; 3] {
    let img = &pyramid[level as usize - 1];
    let texel = |x: i32, y: i32| {
        let q = img.pixel(
            x.clamp(0, img.width as i32 - 1) as u32,
            y.clamp(0, img.height as i32 - 1) as u32,
        );
        [q[0], q[1], q[2]]
    };
    let step = (1u32 << level) as f32;
    let bilinear = |p: [f32; 2]| {
        let q = [p[0] / step - 0.5, p[1] / step - 0.5];
        let i = [q[0].floor(), q[1].floor()];
        let f = [q[0] - i[0], q[1] - i[1]];
        let (x, y) = (i[0] as i32, i[1] as i32);
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * t);
        let top = mix(texel(x, y), texel(x + 1, y), f[0]);
        let bottom = mix(texel(x, y + 1), texel(x + 1, y + 1), f[0]);
        mix(top, bottom, f[1])
    };
    let mut sum = [0.0f32; 3];
    for j in -1i32..=1 {
        for i in -1i32..=1 {
            let w = ((2 - i.abs()) * (2 - j.abs())) as f32;
            let s = bilinear([p[0] + i as f32 * step, p[1] + j as f32 * step]);
            for c in 0..3 {
                sum[c] += w * s[c];
            }
        }
    }
    sum.map(|v| v / 16.0)
}

/// The pyramid level whose texels are about `fraction` of the short side, at least 1 and at
/// most `levels`.
fn level_for(input: (u32, u32), fraction: f32, levels: u32) -> u32 {
    let px = input.0.min(input.1) as f32 * fraction;
    (px.max(1.0).log2().round() as u32).clamp(1, levels.max(1))
}

/// How many pyramid levels a node needs built from its input (0: none). Levels stop where the
/// image is down to a few pixels.
pub fn pyramid_levels_for(node: &Node, input: (u32, u32)) -> u32 {
    match node.kind {
        NodeKind::Clarity => ClarityNode::new(&node.params, input).levels(),
        NodeKind::NoiseReduction => NoiseNode::new(&node.params, input, 1.0).levels(),
        _ => 0,
    }
}

fn max_levels(input: (u32, u32)) -> u32 {
    (input.0.min(input.1).max(2) as f32).log2().floor() as u32
}

/// Clarity v1 (see `shaders/nodes/clarity.wgsl`): Texture, Clarity and Dehaze.
#[derive(Clone, Copy, Debug)]
pub struct ClarityNode {
    pub texture: f32,
    pub clarity: f32,
    pub dehaze: f32,
    pub texture_level: u32,
    pub clarity_level: u32,
    pub dehaze_level: u32,
}

impl ClarityNode {
    pub const TEXTURE_SCALE: f32 = 0.0015;
    pub const CLARITY_SCALE: f32 = 0.01;
    pub const DEHAZE_SCALE: f32 = 0.04;
    const EPS: f32 = 1e-5;
    const MID_SPAN: f32 = 2.5;

    pub fn new(p: &Params, input: (u32, u32)) -> Self {
        let k = NodeKind::Clarity;
        let most = max_levels(input);
        ClarityNode {
            texture: p.float(k, "texture") as f32 / 100.0 * 0.6,
            clarity: p.float(k, "clarity") as f32 / 100.0 * 0.7,
            dehaze: p.float(k, "dehaze") as f32 / 100.0,
            texture_level: level_for(input, Self::TEXTURE_SCALE, most),
            clarity_level: level_for(input, Self::CLARITY_SCALE, most),
            dehaze_level: level_for(input, Self::DEHAZE_SCALE, most),
        }
    }

    pub fn levels(&self) -> u32 {
        let mut n = 0;
        if self.texture != 0.0 {
            n = n.max(self.texture_level);
        }
        if self.clarity != 0.0 {
            n = n.max(self.clarity_level);
        }
        if self.dehaze != 0.0 {
            n = n.max(self.dehaze_level);
        }
        n
    }

    pub fn apply(&self, image: &LinearImage) -> LinearImage {
        let pyramid = box_pyramid(image, self.levels());
        image.map_rgb(|px, x, y| {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let yl0 = luma(px);
            let mut c = px;
            if yl0 > Self::EPS {
                let l0 = yl0.log2();
                let mut l = l0;
                if self.texture != 0.0 {
                    let b = luma(coarse(&pyramid, self.texture_level, p)).max(Self::EPS);
                    l += self.texture * (l0 - b.log2()).clamp(-1.0, 1.0);
                }
                if self.clarity != 0.0 {
                    let b = luma(coarse(&pyramid, self.clarity_level, p)).max(Self::EPS);
                    let t = (l0 - GREY.log2()) / Self::MID_SPAN;
                    l += self.clarity * (-0.5 * t * t).exp() * (l0 - b.log2()).clamp(-2.0, 2.0);
                }
                c = scale(c, (l - l0).exp2());
            }
            if self.dehaze != 0.0 {
                let b = coarse(&pyramid, self.dehaze_level, p);
                let yl = luma(b);
                if self.dehaze > 0.0 && yl > Self::EPS {
                    let dark = b[0].min(b[1]).min(b[2]).max(0.0);
                    let veil = (self.dehaze * 0.9 * dark).min(0.8 * yl);
                    c = c.map(|v| (v - veil).max(0.0) * (yl / (yl - veil)));
                } else if self.dehaze < 0.0 {
                    let t = -self.dehaze * 0.6;
                    c = c.map(|v| v + (yl * 1.15 - v) * t);
                }
            }
            c
        })
    }

    fn uniform(&self) -> Uniform {
        uniform(&[
            self.texture,
            self.clarity,
            self.dehaze,
            0.0,
            self.texture_level as f32,
            self.clarity_level as f32,
            self.dehaze_level as f32,
        ])
    }
}

/// Noise Reduction v1 (see `shaders/nodes/noise.wgsl`).
#[derive(Clone, Copy, Debug)]
pub struct NoiseNode {
    pub lum: f32,
    pub sigma_r: f32,
    /// Pixels of this image.
    pub sigma_s: f32,
    pub spacing: f32,
    pub colour: f32,
    pub colour_level: u32,
}

impl NoiseNode {
    pub const COLOUR_SCALE: f32 = 0.002;
    pub const MIN_SIGMA: f32 = 0.4;
    const EPS: f32 = 1e-5;

    /// `detail`: pixels of the image being rendered per full-resolution pixel.
    pub fn new(p: &Params, input: (u32, u32), detail: f32) -> Self {
        let k = NodeKind::NoiseReduction;
        let lum = p.float(k, "luminance") as f32 / 100.0;
        let keep = p.float(k, "detail") as f32 / 100.0;
        let sigma_s = (0.6 + 1.8 * lum) * detail;
        NoiseNode {
            lum,
            sigma_r: (0.004 + 0.05 * lum * lum) * (1.6 - keep),
            sigma_s,
            spacing: (sigma_s * 0.6).max(1.0),
            colour: p.float(k, "colour") as f32 / 100.0,
            colour_level: level_for(input, Self::COLOUR_SCALE, max_levels(input)),
        }
    }

    pub fn levels(&self) -> u32 {
        if self.colour > 0.0 {
            self.colour_level
        } else {
            0
        }
    }

    pub fn apply(&self, image: &LinearImage) -> LinearImage {
        let pyramid = box_pyramid(image, self.levels());
        let (w, h) = (image.width as i32, image.height as i32);
        let offsets: Vec<f32> = (-3..=3)
            .map(|k| (k as f32 * self.spacing + 0.5).floor())
            .collect();
        image.map_rgb(|px, x, y| {
            let mut c = px;
            let y0 = luma(c);
            let mut yl = y0;
            if self.lum > 0.0 && self.sigma_s >= Self::MIN_SIGMA && y0 > Self::EPS {
                let s0 = y0.sqrt();
                let (mut sum, mut total) = (0.0, 0.0);
                for &dy in &offsets {
                    for &dx in &offsets {
                        let q = image.pixel(
                            (x as i32 + dx as i32).clamp(0, w - 1) as u32,
                            (y as i32 + dy as i32).clamp(0, h - 1) as u32,
                        );
                        let s = luma([q[0], q[1], q[2]]).max(0.0).sqrt();
                        let ds = s - s0;
                        let wt = (-(dx * dx + dy * dy) / (2.0 * self.sigma_s * self.sigma_s)
                            - ds * ds / (2.0 * self.sigma_r * self.sigma_r))
                            .exp();
                        sum += wt * s;
                        total += wt;
                    }
                }
                let s1 = sum / total;
                yl = s1 * s1;
                c = scale(c, yl / y0);
            }
            if self.colour > 0.0 && yl > Self::EPS {
                let b = coarse(
                    &pyramid,
                    self.colour_level,
                    [x as f32 + 0.5, y as f32 + 0.5],
                );
                let yb = luma(b);
                if yb > Self::EPS {
                    let edge = (yl / yb).log2();
                    let wt = self.colour * (-edge * edge / (2.0 * 0.25)).exp();
                    c = [0, 1, 2].map(|i| yl * (c[i] / yl + (b[i] / yb - c[i] / yl) * wt));
                }
            }
            c
        })
    }

    fn uniform(&self) -> Uniform {
        uniform(&[
            self.lum,
            self.sigma_r,
            self.sigma_s,
            self.spacing,
            self.colour,
            self.colour_level as f32,
        ])
    }
}

/// Reformat v1 (see `shaders/nodes/reformat.wgsl`): resamples the input to the format with a
/// Catmull-Rom filter widened by the reduction (so a downscale averages every input pixel
/// under it instead of skipping), held within the range of the nearest input pixels (no
/// overshoot); a padded output fills past the photo with the pad colour, the photo's edge
/// anti-aliased.
#[derive(Clone, Copy, Debug)]
pub struct ReformatNode {
    /// Where the photo's top-left lands in the output, and its extent there (output pixels).
    pub offset: [f32; 2],
    pub extent: [f32; 2],
    /// Input pixels per output pixel.
    pub inv_scale: f32,
    /// The filter's widening: input pixels per filter unit (at least 1).
    pub support: f32,
    pub pad: bool,
    pub pad_value: f32,
    pub size: (u32, u32),
}

/// Catmull-Rom's cubic.
fn catmull_rom_weight(t: f32) -> f32 {
    let a = t.abs();
    if a < 1.0 {
        (1.5 * a - 2.5) * a * a + 1.0
    } else if a < 2.0 {
        ((-0.5 * a + 2.5) * a - 4.0) * a + 2.0
    } else {
        0.0
    }
}

impl ReformatNode {
    pub fn new(p: &Params, input: (u32, u32)) -> Self {
        let g = graft_core::reformat_geometry(p, input);
        let inv_scale = (1.0 / g.scale) as f32;
        ReformatNode {
            offset: [g.offset.0 as f32, g.offset.1 as f32],
            extent: [
                (input.0 as f64 * g.scale) as f32,
                (input.1 as f64 * g.scale) as f32,
            ],
            inv_scale,
            support: inv_scale.max(1.0),
            pad: g.pad,
            pad_value: if p.choice(NodeKind::Reformat, "colour") == "black" {
                0.0
            } else {
                1.0
            },
            size: g.size,
        }
    }

    /// The output pixel at (x, y).
    fn pixel(&self, image: &LinearImage, x: u32, y: u32) -> [f32; 3] {
        let o = [x as f32 + 0.5, y as f32 + 0.5];
        let p = [
            (o[0] - self.offset[0]) * self.inv_scale,
            (o[1] - self.offset[1]) * self.inv_scale,
        ];
        let f = self.support;
        let (w, h) = (image.width as i32, image.height as i32);
        let lo = [
            (p[0] - 2.0 * f).floor() as i32,
            (p[1] - 2.0 * f).floor() as i32,
        ];
        let hi = [
            (p[0] + 2.0 * f).ceil() as i32,
            (p[1] + 2.0 * f).ceil() as i32,
        ];
        let mut sum = [0.0f32; 3];
        let mut total = 0.0f32;
        let mut least = [f32::MAX; 3];
        let mut most = [f32::MIN; 3];
        for iy in lo[1]..=hi[1] {
            let dy = iy as f32 + 0.5 - p[1];
            let wy = catmull_rom_weight(dy / f);
            if wy == 0.0 {
                continue;
            }
            for ix in lo[0]..=hi[0] {
                let dx = ix as f32 + 0.5 - p[0];
                let wx = catmull_rom_weight(dx / f);
                if wx == 0.0 {
                    continue;
                }
                let c = image.pixel(ix.clamp(0, w - 1) as u32, iy.clamp(0, h - 1) as u32);
                let wt = wx * wy;
                total += wt;
                for k in 0..3 {
                    sum[k] += c[k] * wt;
                }
                if dx.abs() < f && dy.abs() < f {
                    for k in 0..3 {
                        least[k] = least[k].min(c[k]);
                        most[k] = most[k].max(c[k]);
                    }
                }
            }
        }
        let mut c = [0, 1, 2].map(|k| (sum[k] / total).clamp(least[k], most[k]));
        if self.pad {
            let cover = |o: f32, start: f32, extent: f32| {
                ((o + 0.5).min(start + extent) - (o - 0.5).max(start)).clamp(0.0, 1.0)
            };
            let m = cover(o[0], self.offset[0], self.extent[0])
                * cover(o[1], self.offset[1], self.extent[1]);
            c = c.map(|v| self.pad_value + (v - self.pad_value) * m);
        }
        c
    }

    pub fn apply(&self, image: &LinearImage) -> LinearImage {
        let (w, h) = self.size;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let c = self.pixel(image, x, y);
                rgba.extend_from_slice(&[c[0], c[1], c[2], 1.0]);
            }
        }
        LinearImage {
            width: w,
            height: h,
            rgba,
        }
    }

    fn uniform(&self) -> Uniform {
        uniform(&[
            self.offset[0],
            self.offset[1],
            self.inv_scale,
            self.support,
            self.pad as u32 as f32,
            self.pad_value,
            self.extent[0],
            self.extent[1],
        ])
    }
}

/// Grade v1 (see `shaders/nodes/grade.wgsl`): Nuke's Grade. Each channel goes through
/// `a·v + b` (the black and white points to lift and gain, times multiply, plus offset), then
/// gamma on positive values, then the clamps.
#[derive(Clone, Copy, Debug)]
pub struct Grade {
    pub a: f32,
    pub b: f32,
    pub inv_gamma: f32,
    pub black_clamp: bool,
    pub white_clamp: bool,
}

impl Grade {
    pub fn new(p: &Params) -> Self {
        let k = NodeKind::Grade;
        let f = |key| p.float(k, key);
        let span = f("whitepoint") - f("blackpoint");
        let span = if span.abs() < 1e-6 {
            1e-6f64.copysign(span)
        } else {
            span
        };
        let a = f("multiply") * (f("gain") - f("lift")) / span;
        Grade {
            a: a as f32,
            b: (f("offset") + f("lift") - a * f("blackpoint")) as f32,
            inv_gamma: (1.0 / f("gamma")) as f32,
            black_clamp: p.bool(k, "black_clamp"),
            white_clamp: p.bool(k, "white_clamp"),
        }
    }

    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        c.map(|v| {
            let mut v = self.a * v + self.b;
            if self.inv_gamma != 1.0 && v > 0.0 {
                v = v.powf(self.inv_gamma);
            }
            if self.black_clamp {
                v = v.max(0.0);
            }
            if self.white_clamp {
                v = v.min(1.0);
            }
            v
        })
    }

    fn uniform(&self) -> Uniform {
        uniform(&[
            self.a,
            self.b,
            self.inv_gamma,
            self.black_clamp as u32 as f32,
            self.white_clamp as u32 as f32,
        ])
    }
}

/// Colour Correct v1 (see `shaders/nodes/colour_correct.wgsl`): Nuke's ColorCorrect. Each
/// range (0 master, 1 shadows, 2 midtones, 3 highlights) applies saturation (around
/// luminance), contrast (a power around middle grey), gamma, gain and offset, in that order.
/// The master comes first; the shadows, midtones and highlights corrections then mix by the
/// input's luminance: shadows fade out by 0.09, highlights fade in from 0.5 to 1 (Nuke's
/// default ranges), midtones are the rest.
#[derive(Clone, Copy, Debug)]
pub struct ColourCorrect {
    pub saturation: [f32; 4],
    pub contrast: [f32; 4],
    pub inv_gamma: [f32; 4],
    pub gain: [f32; 4],
    pub offset: [f32; 4],
}

impl ColourCorrect {
    pub const RANGES: [&'static str; 4] = ["master", "shadows", "midtones", "highlights"];
    pub const SHADOWS_END: f32 = 0.09;
    pub const HIGHLIGHTS: (f32, f32) = (0.5, 1.0);

    pub fn new(p: &Params) -> Self {
        let k = NodeKind::ColourCorrect;
        let get = |what: &str| Self::RANGES.map(|r| p.float(k, &format!("{r}_{what}")) as f32);
        ColourCorrect {
            saturation: get("saturation"),
            contrast: get("contrast"),
            inv_gamma: get("gamma").map(|g| 1.0 / g),
            gain: get("gain"),
            offset: get("offset"),
        }
    }

    fn correct(&self, c: [f32; 3], r: usize) -> [f32; 3] {
        let y = luma(c);
        let mut c = c.map(|v| y + (v - y) * self.saturation[r]);
        if self.contrast[r] != 1.0 {
            c = c.map(|v| {
                if v > 0.0 {
                    GREY * (v / GREY).powf(self.contrast[r])
                } else {
                    v
                }
            });
        }
        if self.inv_gamma[r] != 1.0 {
            c = c.map(|v| {
                if v > 0.0 {
                    v.powf(self.inv_gamma[r])
                } else {
                    v
                }
            });
        }
        c.map(|v| v * self.gain[r] + self.offset[r])
    }

    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let l = luma(c);
        let x = self.correct(c, 0);
        let s = 1.0 - smoothstep(0.0, Self::SHADOWS_END, l);
        let h = smoothstep(Self::HIGHLIGHTS.0, Self::HIGHLIGHTS.1, l);
        let m = (1.0 - s - h).max(0.0);
        let (cs, cm, ch) = (self.correct(x, 1), self.correct(x, 2), self.correct(x, 3));
        [0, 1, 2].map(|i| s * cs[i] + m * cm[i] + h * ch[i])
    }

    fn uniform(&self) -> Uniform {
        let mut v = Vec::with_capacity(20);
        for a in [
            self.saturation,
            self.contrast,
            self.inv_gamma,
            self.gain,
            self.offset,
        ] {
            v.extend_from_slice(&a);
        }
        uniform(&v)
    }
}

/// Tone Curve v1 (see `shaders/nodes/tone_curve.wgsl`): the curve (graft_core::curve_at) on
/// luminance^(1/2.2), at 33 knots.
#[derive(Clone, Copy, Debug)]
pub struct ToneCurveNode {
    pub knots: [f32; 33],
    pub slope: f32,
}

impl ToneCurveNode {
    pub fn new(p: &Params) -> Self {
        let points = p.points(NodeKind::ToneCurve, "points");
        let knots: [f32; 33] = std::array::from_fn(|i| curve_at(&points, i as f64 / 32.0) as f32);
        ToneCurveNode {
            knots,
            slope: (knots[32] - knots[31]) * 32.0,
        }
    }

    fn curve(&self, x: f32) -> f32 {
        if x >= 1.0 {
            return self.knots[32] + (x - 1.0) * self.slope;
        }
        let t = x.max(0.0) * 32.0;
        let i = (t as usize).min(31);
        self.knots[i] + (self.knots[i + 1] - self.knots[i]) * (t - i as f32)
    }

    pub fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        let y = luma(c);
        if y.is_nan() || y <= 0.0 {
            return c;
        }
        let y2 = self.curve(y.powf(1.0 / 2.2)).max(0.0).powf(2.2);
        scale(c, y2 / y)
    }

    fn uniform(&self) -> Uniform {
        let mut u = [0.0f32; 37];
        u[..33].copy_from_slice(&self.knots);
        u[36] = self.slope;
        uniform(&u)
    }
}

// ── Masks ───────────────────────────────────────────────────────────────────────────────────

/// A mask ready to evaluate on the CPU: its shape and, for drawn masks, its raster.
pub struct MaskEval {
    pub shape: MaskShape,
    raster: Vec<u32>,
}

impl MaskEval {
    pub fn new(mask: Option<&Node>, size: (u32, u32)) -> Self {
        let shape = MaskShape::new(mask);
        let raster = match mask.and_then(|m| m.shape.as_ref()) {
            Some(drawn) if shape.kind == 4 => rasterise(drawn, mask_feather(mask), size),
            _ => Vec::new(),
        };
        MaskEval { shape, raster }
    }

    pub fn coverage(&self, x: u32, y: u32, size: (u32, u32), input: [f32; 3]) -> f32 {
        if self.shape.kind == 4 {
            let m = self.raster[(y * size.0 + x) as usize] as f32 / RASTER_ONE as f32;
            return if self.shape.invert { 1.0 - m } else { m };
        }
        self.shape.coverage(x, y, size, input)
    }
}

/// A drawn mask's value is stored as u32 in 0..=RASTER_ONE (see `mask_raster.wgsl`).
pub const RASTER_ONE: u32 = 65535;

/// A mask value in 0..1 as stored (rounded to the nearest step).
pub fn mask_store(v: f32) -> u32 {
    (v.clamp(0.0, 1.0) * RASTER_ONE as f32 + 0.5) as u32
}

/// How a node's mask is made from the mask nodes under its mask input (see
/// `Graph::mask_column`). Turned-off filters and merges pass the mask above them through; a
/// turned-off mask that makes one turns its column off: for the node's own column, its mask
/// (the node applies everywhere), for a Merge's side, the merge.
#[derive(Clone, Debug)]
pub enum MaskPlan<'a> {
    /// A mask that makes one: evaluated as the node's kernel runs (`MaskShape`), or, in a
    /// tree, into the tree's buffer.
    Source(&'a Node),
    /// A Mask Filter on the mask above it.
    Filter(&'a Node, Box<MaskPlan<'a>>),
    /// A Merge of the mask above it with its side mask (`None`: none, or off).
    Merge(&'a Node, Box<MaskPlan<'a>>, Option<Box<MaskPlan<'a>>>),
    /// A node's several masks, combined as their union (two or more).
    Union(Vec<MaskPlan<'a>>),
}

impl<'a> MaskPlan<'a> {
    /// The plan of `node`'s masks (the union of those that are on), if any is on.
    pub fn for_node(graph: &'a Graph, node: &Node) -> Option<MaskPlan<'a>> {
        let mut plans: Vec<MaskPlan<'a>> = node
            .masks
            .iter()
            .filter_map(|m| Self::column(graph, *m, false))
            .collect();
        match plans.len() {
            0 => None,
            1 => plans.pop(),
            _ => Some(MaskPlan::Union(plans)),
        }
    }

    /// What the eye on mask node `id` shows: its own output, as if it were on.
    pub fn viewing(graph: &'a Graph, id: NodeId) -> Option<MaskPlan<'a>> {
        Self::column(graph, id, true)
    }

    fn column(graph: &'a Graph, bottom: NodeId, force: bool) -> Option<MaskPlan<'a>> {
        let node = graph.node(bottom)?;
        let on = node.enabled || force;
        if node.kind.is_mask_source() {
            return on.then_some(MaskPlan::Source(node));
        }
        let above = Self::column(graph, node.input?, false)?;
        if !on {
            return Some(above);
        }
        match node.kind {
            NodeKind::MaskFilter => Some(MaskPlan::Filter(node, Box::new(above))),
            NodeKind::MaskMerge => {
                let side = node
                    .masks
                    .first()
                    .and_then(|m| Self::column(graph, *m, false))
                    .map(Box::new);
                Some(MaskPlan::Merge(node, Box::new(above), side))
            }
            _ => None,
        }
    }

    /// The mask's values (0..=RASTER_ONE) at every pixel of `image` (whose luminance the
    /// Luminance Range reads); `detail` is the image's pixels per full-resolution pixel (the
    /// filter's sizes are full-resolution pixels). Mirrors `shaders/mask_ops.wgsl`.
    pub fn evaluate(&self, image: &LinearImage, detail: f32) -> Vec<u32> {
        let size = (image.width, image.height);
        match self {
            MaskPlan::Source(node) => {
                let eval = MaskEval::new(Some(node), size);
                let mut out = Vec::with_capacity((size.0 * size.1) as usize);
                for y in 0..size.1 {
                    for x in 0..size.0 {
                        let p = image.pixel(x, y);
                        out.push(mask_store(eval.coverage(x, y, size, [p[0], p[1], p[2]])));
                    }
                }
                out
            }
            MaskPlan::Filter(node, above) => {
                let mut v = above.evaluate(image, detail);
                let f = MaskFilterOp::new(node, detail);
                for pass in f.morph_passes() {
                    v = morph(&v, size, pass);
                }
                if let Some(blur) = f.blur() {
                    v = blur_mask(&v, size, blur);
                }
                if f.invert {
                    for m in &mut v {
                        *m = RASTER_ONE - *m;
                    }
                }
                v
            }
            MaskPlan::Merge(node, above, side) => {
                let mut a = above.evaluate(image, detail);
                if let Some(side) = side {
                    let b = side.evaluate(image, detail);
                    let op = MergeOp::new(node);
                    for (a, b) in a.iter_mut().zip(&b) {
                        *a = op.apply(*a, *b);
                    }
                }
                a
            }
            MaskPlan::Union(plans) => {
                let mut out = plans[0].evaluate(image, detail);
                for plan in &plans[1..] {
                    for (a, b) in out.iter_mut().zip(plan.evaluate(image, detail)) {
                        *a = (*a).max(b);
                    }
                }
                out
            }
        }
    }
}

/// A Mask Filter's settings in this image's pixels.
#[derive(Clone, Copy, Debug)]
pub struct MaskFilterOp {
    /// Positive grows, negative shrinks (pixels).
    pub dilate: f32,
    /// The blur's Gaussian sigma (pixels): half its radius.
    pub sigma: f32,
    pub invert: bool,
}

/// One 1-D max (dilate) or min (erode) pass along `dir`, `reach` pixels each way (a fraction
/// blends in the next pixel).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MorphPass {
    pub dir: (i32, i32),
    pub reach: f32,
    pub grow: bool,
}

impl MaskFilterOp {
    pub fn new(node: &Node, detail: f32) -> Self {
        let k = NodeKind::MaskFilter;
        let p = &node.params;
        MaskFilterOp {
            dilate: p.float(k, "dilate") as f32 * detail,
            sigma: p.float(k, "blur") as f32 * detail * 0.5,
            invert: p.bool(k, "invert"),
        }
    }

    /// Dilating (or eroding) by a regular octagon close to a disc of radius |dilate|: a
    /// square (along x, then y) grown by a diamond (along both diagonals).
    pub fn morph_passes(&self) -> Vec<MorphPass> {
        let r = self.dilate.abs();
        if r < 0.01 {
            return Vec::new();
        }
        let grow = self.dilate > 0.0;
        let square = r * (std::f32::consts::SQRT_2 - 1.0);
        let diagonal = r * (2.0 - std::f32::consts::SQRT_2) * 0.5;
        [
            ((1, 0), square),
            ((0, 1), square),
            ((1, 1), diagonal),
            ((1, -1), diagonal),
        ]
        .into_iter()
        .filter(|(_, reach)| *reach > 0.0)
        .map(|(dir, reach)| MorphPass { dir, reach, grow })
        .collect()
    }

    /// The blur, if there is one: its sigma and the pyramid level it runs at.
    pub fn blur(&self) -> Option<BlurPlan> {
        (self.sigma >= 0.25).then(|| BlurPlan::new(self.sigma))
    }
}

/// A Gaussian blur of a mask: at `level` of a 2 × 2 box pyramid (so the kernel stays short),
/// with `sigma` there, then back up to full size, bilinear.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlurPlan {
    pub level: u32,
    pub sigma: f32,
}

impl BlurPlan {
    /// Largest sigma blurred without reducing first.
    pub const MAX_SIGMA: f32 = 4.0;

    pub fn new(sigma: f32) -> Self {
        let mut level = 0;
        while sigma / (1u32 << level) as f32 > Self::MAX_SIGMA && level < 10 {
            level += 1;
        }
        BlurPlan {
            level,
            sigma: sigma / (1u32 << level) as f32,
        }
    }

    /// Taps each side of the centre.
    pub fn radius(&self) -> i32 {
        (self.sigma * 3.0).ceil() as i32
    }
}

/// One morphology pass (`shaders/mask_ops.wgsl`, `morph`).
pub fn morph(src: &[u32], (w, h): (u32, u32), pass: MorphPass) -> Vec<u32> {
    let whole = pass.reach.floor() as i32;
    let frac = pass.reach - whole as f32;
    let pick = |a: u32, b: u32| if pass.grow { a.max(b) } else { a.min(b) };
    let at = |x: i32, y: i32| -> Option<u32> {
        (x >= 0 && y >= 0 && x < w as i32 && y < h as i32)
            .then(|| src[(y as u32 * w + x as u32) as usize])
    };
    let mut out = Vec::with_capacity(src.len());
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let mut best = src[(y as u32 * w + x as u32) as usize];
            for k in 1..=whole {
                for s in [-1, 1] {
                    if let Some(v) = at(x + s * k * pass.dir.0, y + s * k * pass.dir.1) {
                        best = pick(best, v);
                    }
                }
            }
            if frac > 0.0 {
                let mut next = best;
                for s in [-1, 1] {
                    let k = whole + 1;
                    if let Some(v) = at(x + s * k * pass.dir.0, y + s * k * pass.dir.1) {
                        next = pick(next, v);
                    }
                }
                best = (best as f32 + (next as f32 - best as f32) * frac + 0.5) as u32;
            }
            out.push(best);
        }
    }
    out
}

/// Half the size, each value the mean of a 2 × 2 block (`down`).
fn mask_down(src: &[u32], (w, h): (u32, u32)) -> (Vec<u32>, (u32, u32)) {
    let (dw, dh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = Vec::with_capacity((dw * dh) as usize);
    for y in 0..dh {
        for x in 0..dw {
            let mut sum = 0.0f32;
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (sx, sy) = ((2 * x + dx).min(w - 1), (2 * y + dy).min(h - 1));
                sum += src[(sy * w + sx) as usize] as f32;
            }
            out.push((sum * 0.25 + 0.5) as u32);
        }
    }
    (out, (dw, dh))
}

/// One direction of a Gaussian (`gauss`), edges extended.
fn mask_gauss(
    src: &[u32],
    (w, h): (u32, u32),
    dir: (i32, i32),
    sigma: f32,
    radius: i32,
) -> Vec<u32> {
    let mut out = Vec::with_capacity(src.len());
    let k = -0.5 / (sigma * sigma);
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let mut sum = 0.0f32;
            let mut total = 0.0f32;
            for j in -radius..=radius {
                let sx = (x + j * dir.0).clamp(0, w as i32 - 1);
                let sy = (y + j * dir.1).clamp(0, h as i32 - 1);
                let wt = ((j * j) as f32 * k).exp();
                sum += src[(sy as u32 * w + sx as u32) as usize] as f32 * wt;
                total += wt;
            }
            out.push((sum / total + 0.5) as u32);
        }
    }
    out
}

/// Back up to `to` from a smaller `from`, bilinear on pixel centres (`up`).
fn mask_up(src: &[u32], from: (u32, u32), to: (u32, u32)) -> Vec<u32> {
    let scale = (from.0 as f32 / to.0 as f32, from.1 as f32 / to.1 as f32);
    let get = |x: i32, y: i32| {
        let x = x.clamp(0, from.0 as i32 - 1) as u32;
        let y = y.clamp(0, from.1 as i32 - 1) as u32;
        src[(y * from.0 + x) as usize] as f32
    };
    let mut out = Vec::with_capacity((to.0 * to.1) as usize);
    for y in 0..to.1 {
        for x in 0..to.0 {
            let px = (x as f32 + 0.5) * scale.0 - 0.5;
            let py = (y as f32 + 0.5) * scale.1 - 0.5;
            let (x0, y0) = (px.floor(), py.floor());
            let (fx, fy) = (px - x0, py - y0);
            let (x0, y0) = (x0 as i32, y0 as i32);
            let top = get(x0, y0) + (get(x0 + 1, y0) - get(x0, y0)) * fx;
            let bottom = get(x0, y0 + 1) + (get(x0 + 1, y0 + 1) - get(x0, y0 + 1)) * fx;
            out.push((top + (bottom - top) * fy + 0.5) as u32);
        }
    }
    out
}

/// A Mask Filter's blur.
pub fn blur_mask(src: &[u32], size: (u32, u32), plan: BlurPlan) -> Vec<u32> {
    let mut levels = vec![(src.to_vec(), size)];
    for _ in 0..plan.level {
        let (v, s) = levels.last().unwrap();
        levels.push(mask_down(v, *s));
    }
    let (v, s) = levels.pop().unwrap();
    let r = plan.radius();
    let v = mask_gauss(&v, s, (1, 0), plan.sigma, r);
    let v = mask_gauss(&v, s, (0, 1), plan.sigma, r);
    if plan.level == 0 {
        v
    } else {
        mask_up(&v, s, size)
    }
}

/// A Merge's operation on stored values (`merge`): `a` the mask above, `b` the side's.
#[derive(Clone, Copy, Debug)]
pub struct MergeOp {
    /// 0 union, 1 add, 2 subtract, 3 intersect, 4 multiply, 5 difference.
    pub op: u32,
    pub mix: f32,
}

impl MergeOp {
    pub fn new(node: &Node) -> Self {
        let k = NodeKind::MaskMerge;
        let op = match node.params.choice(k, "operation") {
            "add" => 1,
            "subtract" => 2,
            "intersect" => 3,
            "multiply" => 4,
            "difference" => 5,
            _ => 0,
        };
        MergeOp {
            op,
            mix: node.params.float(k, "mix") as f32 / 100.0,
        }
    }

    pub fn apply(&self, a: u32, b: u32) -> u32 {
        let one = RASTER_ONE as f32;
        let (a, b) = (a as f32 / one, b as f32 / one);
        let m = match self.op {
            1 => (a + b).min(1.0),
            2 => a * (1.0 - b),
            3 => a.min(b),
            4 => a * b,
            5 => (a - b).abs(),
            _ => a.max(b),
        };
        mask_store(a + (m - a) * self.mix)
    }
}

/// Segments per Bézier curve when it is flattened.
pub const BEZIER_STEPS: usize = 12;
/// Segments per piece of a paint stroke (each piece is rasterised over its own box).
pub const STROKE_PIECE: usize = 16;

/// A Bezier mask's feather (fraction of the image's short side): Feather 100 is a fifth.
fn mask_feather(mask: Option<&Node>) -> f32 {
    match mask {
        Some(m) if m.kind == NodeKind::BezierMask => {
            m.params.float(m.kind, "feather") as f32 / 100.0 * 0.2
        }
        _ => 0.0,
    }
}

/// The Bézier path as a closed polygon, in pixels of a `size` image (fewer than 3 points:
/// none).
pub fn bezier_polygon(points: &[BezierPoint], (w, h): (u32, u32)) -> Vec<[f32; 2]> {
    if points.len() < 3 {
        return Vec::new();
    }
    let px = |p: [f32; 2]| [p[0] * w as f32, p[1] * h as f32];
    let mut out = Vec::with_capacity(points.len() * BEZIER_STEPS);
    for i in 0..points.len() {
        let (a, b) = (&points[i], &points[(i + 1) % points.len()]);
        let p0 = a.at;
        let p1 = [a.at[0] + a.after[0], a.at[1] + a.after[1]];
        let p2 = [b.at[0] + b.before[0], b.at[1] + b.before[1]];
        let p3 = b.at;
        let straight = a.after == [0.0, 0.0] && b.before == [0.0, 0.0];
        let steps = if straight { 1 } else { BEZIER_STEPS };
        for k in 0..steps {
            let t = k as f32 / steps as f32;
            let u = 1.0 - t;
            let c = [
                u * u * u * p0[0]
                    + 3.0 * u * u * t * p1[0]
                    + 3.0 * u * t * t * p2[0]
                    + t * t * t * p3[0],
                u * u * u * p0[1]
                    + 3.0 * u * u * t * p1[1]
                    + 3.0 * u * t * t * p2[1]
                    + t * t * t * p3[1],
            ];
            out.push(px(c));
        }
    }
    out
}

/// A piece of a paint stroke, ready to rasterise: points in pixels, its brush, and the box
/// of pixels it can touch.
#[derive(Clone, Debug, PartialEq)]
pub struct StrokePiece {
    pub points: Vec<[f32; 2]>,
    pub radius: f32,
    /// Where the edge starts to soften (radius × hardness, at least a pixel inside).
    pub inner: f32,
    pub opacity: f32,
    pub erase: bool,
    /// First pixel and size of the box.
    pub base: (u32, u32),
    pub extent: (u32, u32),
}

/// The strokes, cut into pieces of at most [`STROKE_PIECE`] segments (sharing their end
/// points), in pixels of a `size` image.
pub fn stroke_pieces(strokes: &[graft_core::Stroke], (w, h): (u32, u32)) -> Vec<StrokePiece> {
    let short = w.min(h) as f32;
    let mut out = Vec::new();
    for s in strokes {
        if s.points.is_empty() {
            continue;
        }
        let pts: Vec<[f32; 2]> = s
            .points
            .iter()
            .map(|p| [p[0] * w as f32, p[1] * h as f32])
            .collect();
        let radius = (s.radius * short).max(0.5);
        let inner = (radius * s.hardness).min(radius - 0.5).max(0.0);
        let mut start = 0;
        loop {
            let end = (start + STROKE_PIECE).min(pts.len() - 1);
            let piece = pts[start..=end].to_vec();
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in &piece {
                x0 = x0.min(p[0]);
                y0 = y0.min(p[1]);
                x1 = x1.max(p[0]);
                y1 = y1.max(p[1]);
            }
            let bx0 = (x0 - radius - 1.0).floor().clamp(0.0, w as f32) as u32;
            let by0 = (y0 - radius - 1.0).floor().clamp(0.0, h as f32) as u32;
            let bx1 = (x1 + radius + 1.0).ceil().clamp(0.0, w as f32) as u32;
            let by1 = (y1 + radius + 1.0).ceil().clamp(0.0, h as f32) as u32;
            if bx1 > bx0 && by1 > by0 {
                out.push(StrokePiece {
                    points: piece,
                    radius,
                    inner,
                    opacity: s.opacity.clamp(0.0, 1.0),
                    erase: s.erase,
                    base: (bx0, by0),
                    extent: (bx1 - bx0, by1 - by0),
                });
            }
            if end + 1 >= pts.len() {
                break;
            }
            start = end;
        }
    }
    out
}

fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let ap = [p[0] - a[0], p[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if len2 > 0.0 {
        ((ap[0] * ab[0] + ap[1] * ab[1]) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (ap[0] - ab[0] * t).hypot(ap[1] - ab[1] * t)
}

/// Rasterises a drawn mask at `size` (values 0..=RASTER_ONE), as `mask_raster.wgsl` does.
/// `feather` is the Bezier mask's soft edge, a fraction of the short side.
pub fn rasterise(shape: &Shape, feather: f32, (w, h): (u32, u32)) -> Vec<u32> {
    let mut out = vec![0u32; (w * h) as usize];
    let quantise = |v: f32| (v.clamp(0.0, 1.0) * RASTER_ONE as f32).round() as u32;
    match shape {
        Shape::Bezier(points) => {
            let poly = bezier_polygon(points, (w, h));
            if poly.is_empty() {
                return out;
            }
            let half = (feather * w.min(h) as f32 * 0.5).max(0.5);
            for y in 0..h {
                for x in 0..w {
                    let p = [x as f32 + 0.5, y as f32 + 0.5];
                    let mut d = f32::MAX;
                    let mut inside = false;
                    for i in 0..poly.len() {
                        let a = poly[i];
                        let b = poly[(i + 1) % poly.len()];
                        d = d.min(segment_distance(p, a, b));
                        if (a[1] > p[1]) != (b[1] > p[1])
                            && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0])
                        {
                            inside = !inside;
                        }
                    }
                    let s = if inside { d } else { -d };
                    out[(y * w + x) as usize] = quantise(smoothstep(-half, half, s));
                }
            }
        }
        Shape::Paint(strokes) => {
            for piece in stroke_pieces(strokes, (w, h)) {
                for y in piece.base.1..piece.base.1 + piece.extent.1 {
                    for x in piece.base.0..piece.base.0 + piece.extent.0 {
                        let p = [x as f32 + 0.5, y as f32 + 0.5];
                        let mut d = f32::MAX;
                        if piece.points.len() == 1 {
                            d = segment_distance(p, piece.points[0], piece.points[0]);
                        }
                        for seg in piece.points.windows(2) {
                            d = d.min(segment_distance(p, seg[0], seg[1]));
                        }
                        let c = 1.0 - smoothstep(piece.inner, piece.radius, d);
                        let q = quantise(c * piece.opacity);
                        let m = &mut out[(y * w + x) as usize];
                        *m = if piece.erase {
                            (*m).min(RASTER_ONE - q)
                        } else {
                            (*m).max(q)
                        };
                    }
                }
            }
        }
    }
    out
}

/// The relative chroma (chroma over luminance) Min Saturation 100 asks for.
pub const COLOUR_RANGE_CHROMA: f32 = 0.5;

/// How much colour `input` (linear) is in a Colour Range's hues and saturation (kind 5).
/// Mirrors `colour_range` in `shaders/nodes/common.wgsl`, which builds the same frame.
fn colour_range(m: &MaskShape, input: [f32; 3]) -> f32 {
    let frame = ChromaFrame::get();
    let [u, v] = frame.chroma(input);
    let y = luma(input).max(1e-4);
    let chroma = u.hypot(v) / y;
    let angle = v.atan2(u);
    let (mid, half) = ((m.a + m.b) * 0.5, (m.b - m.a) * 0.5);
    let delta = (angle - mid + PI).rem_euclid(TAU) - PI;
    let hue = 1.0 - smoothstep(half, half + m.c.max(1e-3), delta.abs());
    let sat = smoothstep(m.d - m.e - 1e-3, m.d + m.e, chroma);
    hue * sat
}

/// A node's mask, as the kernels evaluate it (see `coverage` in `shaders/nodes/common.wgsl`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaskShape {
    /// 0 none, 1 linear gradient, 2 radial gradient, 3 luminance range, 4 drawn (Bezier,
    /// Paint: the raster), 5 colour range.
    pub kind: u32,
    pub invert: bool,
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
}

impl MaskShape {
    /// No mask (or a disabled one): `None`.
    pub fn new(mask: Option<&Node>) -> Self {
        let Some(node) = mask else {
            return MaskShape::default();
        };
        let p = &node.params;
        let k = node.kind;
        let f = |key| p.float(k, key) as f32 / 100.0;
        let invert = p.bool(k, "invert");
        match k {
            NodeKind::LinearMask => {
                let (sn, cs) = (p.float(k, "angle") as f32).to_radians().sin_cos();
                MaskShape {
                    kind: 1,
                    invert,
                    a: sn,
                    b: -cs,
                    c: f("position"),
                    d: f("feather"),
                    e: 0.0,
                }
            }
            NodeKind::RadialMask => MaskShape {
                kind: 2,
                invert,
                a: f("x"),
                b: f("y"),
                c: f("width"),
                d: f("height"),
                e: f("feather"),
            },
            NodeKind::LuminanceMask => MaskShape {
                kind: 3,
                invert,
                a: f("low"),
                b: f("high"),
                c: f("smoothness"),
                d: 0.0,
                e: 0.0,
            },
            NodeKind::BezierMask | NodeKind::PaintMask => MaskShape {
                kind: 4,
                invert,
                ..MaskShape::default()
            },
            NodeKind::ColourRangeMask => {
                // The hues as angles of the chroma frame (`ChromaFrame`), from `lo` round to
                // `hi`; smoothness widens both the hues (up to 60° either side) and the
                // saturation edge.
                let frame = ChromaFrame::get();
                let (hue, range) = (p.float(k, "hue"), p.float(k, "range"));
                let (lo, hi) = if range >= 180.0 {
                    (0.0, std::f64::consts::TAU)
                } else {
                    let lo = frame.hue_angle(hue - range);
                    let hi = frame.hue_angle(hue + range);
                    (
                        lo,
                        if hi <= lo {
                            hi + std::f64::consts::TAU
                        } else {
                            hi
                        },
                    )
                };
                let smooth = f("smoothness");
                MaskShape {
                    kind: 5,
                    invert,
                    a: lo as f32,
                    b: hi as f32,
                    c: smooth * std::f32::consts::FRAC_PI_3,
                    d: f("saturation") * COLOUR_RANGE_CHROMA,
                    e: smooth * 0.5 * COLOUR_RANGE_CHROMA,
                }
            }
            _ => MaskShape::default(),
        }
    }

    /// How much of the node's result shows at pixel (x, y) of a `size` image whose input there
    /// is `input`.
    pub fn coverage(&self, x: u32, y: u32, (w, h): (u32, u32), input: [f32; 3]) -> f32 {
        if self.kind == 0 {
            return 1.0;
        }
        let size = [w as f32, h as f32];
        let p = [x as f32 + 0.5, y as f32 + 0.5];
        let mut m = match self.kind {
            1 => {
                let n = [self.a, self.b];
                let half = n[0].abs() * size[0] * 0.5 + n[1].abs() * size[1] * 0.5;
                let s = (p[0] - size[0] * 0.5) * n[0] + (p[1] - size[1] * 0.5) * n[1];
                let line = half * (1.0 - 2.0 * self.c);
                let f = (self.d * 2.0 * half).max(1.0);
                smoothstep(line - f * 0.5, line + f * 0.5, s)
            }
            2 => {
                let rx = (self.c * size[0] * 0.5).max(0.5);
                let ry = (self.d * size[1] * 0.5).max(0.5);
                let r = ((p[0] - self.a * size[0]) / rx).hypot((p[1] - self.b * size[1]) / ry);
                1.0 - smoothstep((1.0 - self.e).min(0.9999), 1.0, r)
            }
            5 => colour_range(self, input),
            _ => {
                let l = luma(input).clamp(1e-8, 1.0).powf(1.0 / 2.2);
                let s = (self.c * 0.5).max(1e-3);
                smoothstep(self.a - s, self.a, l) * (1.0 - smoothstep(self.b, self.b + s, l))
            }
        };
        if self.invert {
            m = 1.0 - m;
        }
        m
    }

    /// The `Mask` uniform of `common.wgsl`, with the node's Mix (0..1).
    pub fn uniform(&self, mix: f32) -> [f32; 8] {
        [
            self.kind as f32,
            if self.invert { 1.0 } else { 0.0 },
            self.a,
            self.b,
            self.c,
            self.d,
            self.e,
            mix,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(c: f64, response: &str) -> Contrast {
        Contrast::new(
            &Params::with(&[("contrast", c.into()), ("response", response.into())])
                .complete(NodeKind::Contrast)
                .unwrap(),
        )
    }

    #[test]
    fn the_eyedropper_finds_the_neutral_balance() {
        // A grey seen through a cast (a white balance's): the balance found makes it grey.
        for (t, n) in [(-40.0, 25.0), (35.0, -10.0), (0.0, 0.0)] {
            let cast = WhiteBalance::new(
                &Params::with(&[("temperature", t.into()), ("tint", n.into())])
                    .complete(NodeKind::WhiteBalance)
                    .unwrap(),
            )
            .apply([0.2, 0.2, 0.2]);
            let (ft, fnt) = neutral_balance(cast);
            let fixed = WhiteBalance::new(
                &Params::with(&[("temperature", ft.into()), ("tint", fnt.into())])
                    .complete(NodeKind::WhiteBalance)
                    .unwrap(),
            )
            .apply(cast);
            let y = luma(fixed);
            for c in fixed {
                assert!(
                    (c - y).abs() / y < 0.03,
                    "{t} {n}: {fixed:?} from ({ft}, {fnt})"
                );
            }
        }
        assert_eq!(neutral_balance([0.3, 0.3, 0.3]), (0.0, 0.0));
    }

    /// Nodes whose settings change nothing are skipped (`passes_through`): running them must
    /// give the image back, whatever their other settings.
    #[test]
    fn neutral_nodes_change_nothing() {
        use NodeKind::*;
        use graft_core::Value;
        let (w, h) = (40u32, 28u32);
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
                rgba.extend([u * 2.5, v * v, (1.0 - u) * v * 1.5 + 0.01, 1.0]);
            }
        }
        let image = LinearImage {
            width: w,
            height: h,
            rgba,
        };
        let cases: Vec<(NodeKind, Vec<(&str, Value)>)> = vec![
            (WhiteBalance, vec![]),
            (Exposure, vec![]),
            (Contrast, vec![("response", "soft".into())]),
            (Contrast, vec![("response", "linear".into())]),
            (Clarity, vec![]),
            (Vibrance, vec![]),
            (ColourMixer, vec![]),
            (
                ColourGrading,
                vec![
                    ("balance", 40.0.into()),
                    ("blending", 90.0.into()),
                    ("shadows_hue", 10.0.into()),
                ],
            ),
            (
                ToneCurve,
                vec![(
                    "points",
                    Value::Points(vec![[0.0, 0.0], [0.4, 0.4], [1.0, 1.0]]),
                )],
            ),
            (
                Sharpen,
                vec![
                    ("amount", 0.0.into()),
                    ("radius", 2.5.into()),
                    ("masking", 30.0.into()),
                ],
            ),
            (
                Vignette,
                vec![
                    ("amount", 0.0.into()),
                    ("highlights", 50.0.into()),
                    ("roundness", 30.0.into()),
                ],
            ),
            (Grain, vec![("amount", 0.0.into()), ("size", 80.0.into())]),
            (Burn, vec![("amount", 0.0.into()), ("reach", 70.0.into())]),
            (
                NoiseReduction,
                vec![("colour", 0.0.into()), ("detail", 80.0.into())],
            ),
            (Crop, vec![("x", 50.0.into()), ("y", (-30.0).into())]),
            (Transform, vec![]),
            (Label, vec![("anchor", "centre".into())]),
            (
                Label,
                vec![("text", "Hidden".into()), ("opacity", 0.0.into())],
            ),
            (
                Border,
                ["top", "right", "bottom", "left"]
                    .map(|side| (side, 0.0.into()))
                    .to_vec(),
            ),
            (Grade, vec![]),
            (ColourCorrect, vec![]),
            // No film, on a picture.
            (
                Film,
                vec![("stock", "none".into()), ("input", "display".into())],
            ),
            // Showing its own column.
            (Switch, vec![("input", "column".into())]),
        ];
        for (kind, values) in &cases {
            let graph = Graph::chain(&[(*kind, Params::with(values))]).unwrap();
            let node = &graph.nodes()[0];
            assert!(kind.is_neutral(&node.params), "{kind:?} {values:?}");
            if *kind == Film {
                continue; // Nothing of its own to run (a stock's is no identity).
            }
            let out = apply_kind(node, &image, None);
            assert_eq!((out.width, out.height), (w, h), "{kind:?}");
            for (a, b) in out.rgba.iter().zip(&image.rgba) {
                assert!(
                    (a - b).abs() <= 1e-4 * b.abs().max(1.0),
                    "{kind:?}: {a} != {b}"
                );
            }
        }
        // Every kind neutral at its defaults is checked above.
        for kind in NodeKind::ALL {
            if kind.is_neutral(&Params::defaults(kind)) {
                assert!(cases.iter().any(|(k, _)| *k == kind), "{kind:?} untested");
            }
        }
    }

    #[test]
    fn neutral_settings_are_identity() {
        let e = Exposure::new(&Params::defaults(NodeKind::Exposure));
        let c = Contrast::new(&Params::defaults(NodeKind::Contrast));
        for v in [0.0, 0.001, 0.18, 0.5, 1.0, 4.0] {
            let px = [v, v * 0.5, v * 0.25];
            let near = |a: [f32; 3]| (0..3).all(|i| (a[i] - px[i]).abs() <= 1e-6 * px[i].max(1.0));
            assert!(near(e.apply(px)), "exposure {v}");
            assert!(near(c.apply(px)), "contrast {v}");
        }
    }

    #[test]
    fn contrast_pivots_on_grey_and_stays_monotonic() {
        for response in ["film", "linear", "soft"] {
            for amount in [-100.0, -40.0, 15.0, 100.0] {
                let k = contrast(amount, response);
                assert!(k.curve(0.0).abs() < 1e-6, "{response} {amount}: grey moved");
                let mut last = f32::NEG_INFINITY;
                for i in -1200..=600 {
                    let out = k.curve(i as f32 / 100.0);
                    assert!(out > last, "{response} {amount}: not increasing at {i}");
                    last = out;
                }
            }
        }
        // Film compresses the extremes compared with Linear.
        let (film, linear) = (contrast(60.0, "film"), contrast(60.0, "linear"));
        assert!(film.curve(4.0) < linear.curve(4.0));
        assert!(film.curve(-6.0) > linear.curve(-6.0));
    }

    #[test]
    fn shadows_highlights_and_whites_blacks_stay_monotonic() {
        for (sh, hl) in [(100.0, 100.0), (-100.0, -100.0), (100.0, -100.0)] {
            let k = Contrast::new(
                &Params::with(&[("shadows", sh.into()), ("highlights", hl.into())])
                    .complete(NodeKind::Contrast)
                    .unwrap(),
            );
            let mut last = f32::NEG_INFINITY;
            for i in -1200..=600 {
                let out = k.curve(i as f32 / 100.0);
                assert!(out > last, "sh {sh} hl {hl}: not increasing at {i}");
                last = out;
            }
        }
        for (whites, blacks) in [(100.0, 100.0), (-100.0, -100.0)] {
            let k = Exposure::new(
                &Params::with(&[("whites", whites.into()), ("blacks", blacks.into())])
                    .complete(NodeKind::Exposure)
                    .unwrap(),
            );
            let mut last = f32::NEG_INFINITY;
            for i in 1..=4000 {
                let v = i as f32 / 1000.0;
                let out = k.apply([v, v, v])[0];
                assert!(
                    out > last,
                    "whites {whites} blacks {blacks}: not increasing at {v}"
                );
                last = out;
            }
        }
    }

    #[test]
    fn look_curve_constraints() {
        for (contrast, white) in [
            (0.0, 3.5),
            (-100.0, 3.5),
            (100.0, 3.5),
            (0.0, 1.5),
            (0.0, 8.0),
            (-100.0, 1.0),
        ] {
            let p = Params::with(&[("contrast", contrast.into()), ("white", white.into())])
                .complete(NodeKind::Look)
                .unwrap();
            let k = Look::new(&p);
            let y = |x: f32| k.apply([x, x, x])[0];
            assert!(
                (y(0.18) - 0.18).abs() < 1e-3,
                "{contrast} {white}: grey -> {}",
                y(0.18)
            );
            let xw = 0.18 * (white as f32).exp2();
            assert!(y(xw) > 0.995, "{contrast} {white}: white -> {}", y(xw));
            assert_eq!(y(xw * 4.0), 1.0);
            assert_eq!(y(0.0), 0.0);
            let mut last = -1.0;
            for i in 0..2000 {
                let v = y(i as f32 / 400.0);
                assert!(v >= last, "{contrast} {white}: not monotonic at {i}");
                last = v;
            }
            // Slope at grey (log-log) is the contrast setting, when the white point allows it.
            if white >= 3.0 {
                let (a, b) = (y(0.18 * 1.01), y(0.18 / 1.01));
                let slope = (a / b).ln() / (1.01f32 * 1.01).ln();
                let want = (Look::SLOPE * (contrast / 100.0 * Look::CONTRAST_STOPS).exp2()) as f32;
                assert!(
                    (slope - want).abs() < 0.03,
                    "{contrast} {white}: slope {slope} vs {want}"
                );
            }
        }
    }

    #[test]
    fn look_keeps_hue_order_and_neutrals() {
        let k = Look::new(&Params::defaults(NodeKind::Look));
        let grey = k.apply([0.4, 0.4, 0.4]);
        assert!(grey[0] == grey[1] && grey[1] == grey[2]);
        // The middle channel keeps its relative position.
        let c = [0.9f32, 0.5, 0.1];
        let o = k.apply(c);
        let t_in = (c[1] - c[2]) / (c[0] - c[2]);
        let t_out = (o[1] - o[2]) / (o[0] - o[2]);
        assert!((t_in - t_out).abs() < 1e-4, "{t_in} vs {t_out}");
        let none = Look::new(
            &Params::with(&[("curve", "none".into())])
                .complete(NodeKind::Look)
                .unwrap(),
        );
        assert_eq!(none.apply([2.0, -0.5, 0.3]), [2.0, -0.5, 0.3]);
    }

    #[test]
    fn grain_noise_statistics() {
        let p = Params::defaults(NodeKind::Grain);
        let g = Grain::new(&p, (4000, 4000), NodeId(1));
        let n: Vec<f32> = (0..400)
            .flat_map(|y| (0..400).map(move |x| (x, y)))
            .map(|(x, y)| g.noise(x * 3, y * 3))
            .collect();
        let mean = n.iter().sum::<f32>() / n.len() as f32;
        let std = (n.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n.len() as f32).sqrt();
        assert!(mean.abs() < 0.05, "mean {mean}");
        assert!((std - 1.0).abs() < 0.15, "std {std}");
        // Deterministic per node, different between nodes.
        let other = Grain::new(&p, (4000, 4000), NodeId(2));
        assert_eq!(g.noise(17, 5), g.noise(17, 5));
        assert_ne!(g.noise(17, 5), other.noise(17, 5));
        // Same field at half resolution: pixel (x, y) at 2000² samples the lattice where
        // (2x + 0.5, 2y + 0.5) does at 4000², up to the half-pixel offset.
        let half = Grain::new(&p, (2000, 2000), NodeId(1));
        assert!((half.cell * 2.0 - g.cell).abs() < 1e-3);
    }
}
