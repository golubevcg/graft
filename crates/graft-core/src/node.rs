//! Node types and their settings schema (the node catalog).
//!
//! The schema is the single source of truth for every setting: the UI builds its rows from it,
//! loading validates against it and the renderer reads values through it. Keys are part of the
//! file format; labels are only for display.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::film;

/// The operation a node performs.
///
/// Mask kinds ([`NodeKind::is_mask`]) don't sit in the chain: each feeds one node's mask
/// input, and limits where that node applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    /// Lens corrections from the lens's profile: distortion, colour fringes, vignetting.
    Lens,
    Exposure,
    Contrast,
    Grain,
    /// Tone / Look: maps scene-linear light to the display range (see docs/ARCHITECTURE.md).
    Look,
    Border,
    /// Temperature and tint (Lightroom's Basic › White Balance).
    WhiteBalance,
    /// Vibrance and saturation (Lightroom's Basic › Presence).
    Vibrance,
    /// Hue, saturation and luminance of eight colour bands (Lightroom's Color Mixer / HSL).
    ColourMixer,
    /// Monochrome with a mix of the colour bands (Lightroom's B&W mix).
    BlackWhite,
    /// Tints for shadows, midtones and highlights (Lightroom's Color Grading).
    ColourGrading,
    /// Darkens (or lightens) towards the corners (Lightroom's Effects › Vignette).
    Vignette,
    /// Unsharp masking on luminance (Lightroom's Detail › Sharpening).
    Sharpen,
    /// Darkens the sky (a gradient from the top) like burning in a print (the mockup's node).
    Burn,
    /// Mask: a straight gradient.
    LinearMask,
    /// Mask: an ellipse with a soft edge.
    RadialMask,
    /// Mask: a range of brightness of the masked node's input.
    LuminanceMask,
    /// Mask: a range of hues (and enough saturation) of the masked node's input.
    ColourRangeMask,
    /// Mask: a closed Bézier path drawn on the photo, with a soft edge.
    BezierMask,
    /// Mask: brush strokes painted on the photo.
    PaintMask,
    /// Straightens and crops (Lightroom's Crop & Straighten). Changes the image's size.
    Crop,
    /// Perspective, rotation, aspect, scale and offset (Lightroom's Transform): a projective
    /// warp about the middle; the size stays.
    Transform,
    /// Text on the image (a caption, a signature), in a corner, the middle, or a border's
    /// band; drawn at the image's own resolution.
    Label,
    /// Local contrast at three scales: Texture, Clarity, Dehaze (Lightroom's Presence).
    Clarity,
    /// Luminance and colour noise (Lightroom's Detail › Noise Reduction).
    NoiseReduction,
    /// A point curve on brightness (Lightroom's Tone Curve).
    ToneCurve,
    /// Nuke's Grade: black and white points, lift, gain, multiply, offset, gamma.
    Grade,
    /// Nuke's ColorCorrect: saturation, contrast, gamma, gain and offset, overall and for the
    /// shadows, midtones and highlights.
    ColourCorrect,
    /// Resizes to a format: a preset (Instagram, 4K, print…) or an aspect and long edge,
    /// cropped to fill or padded (Nuke's Reformat with Lightroom's export sizes). Changes the
    /// image's size, and so the export's.
    Reformat,
    /// Mask: dilates or erodes, blurs and inverts the mask above it (Nuke's Dilate, Blur and
    /// Invert in one).
    MaskFilter,
    /// Mask: combines the mask above it with a second mask from its side input (union,
    /// subtract, intersect…), like Nuke's Merge on mattes.
    MaskMerge,
    /// Blends two images: the column it is in (its input) and a branch merged back in (its
    /// `second` input), by Mix. Made by merging a branch, not from the add-node menu.
    Blend,
    /// Shows one of two images, whichever is chosen: the column it is in (its input) or a
    /// branch merged back in (its `second` input, stretched over the column's image like
    /// Blend's). Made from a branch's end, like Blend.
    Switch,
    /// A film stock, developed and printed: scene light → negative → paper → scan (see
    /// `film`). Like Look, it maps the scene to the display range.
    Film,
    /// A preset inside the chain: the preset's graph (`Node::preset`) run on its input as one
    /// step, mixed over it by Mix (see `Graph::expanded`).
    Preset,
}

impl NodeKind {
    pub const ALL: [NodeKind; 35] = [
        NodeKind::Lens,
        NodeKind::Exposure,
        NodeKind::Contrast,
        NodeKind::Grain,
        NodeKind::Look,
        NodeKind::Border,
        NodeKind::WhiteBalance,
        NodeKind::Vibrance,
        NodeKind::ColourMixer,
        NodeKind::BlackWhite,
        NodeKind::ColourGrading,
        NodeKind::Vignette,
        NodeKind::Sharpen,
        NodeKind::Burn,
        NodeKind::LinearMask,
        NodeKind::RadialMask,
        NodeKind::LuminanceMask,
        NodeKind::ColourRangeMask,
        NodeKind::BezierMask,
        NodeKind::PaintMask,
        NodeKind::Crop,
        NodeKind::Transform,
        NodeKind::Label,
        NodeKind::Clarity,
        NodeKind::NoiseReduction,
        NodeKind::ToneCurve,
        NodeKind::Grade,
        NodeKind::ColourCorrect,
        NodeKind::Reformat,
        NodeKind::MaskFilter,
        NodeKind::MaskMerge,
        NodeKind::Blend,
        NodeKind::Switch,
        NodeKind::Film,
        NodeKind::Preset,
    ];

    /// What can be added to the chain, in the add-node menu's order (Lightroom's panel order).
    pub const ADDABLE: [NodeKind; 24] = [
        NodeKind::Lens,
        NodeKind::Crop,
        NodeKind::Transform,
        NodeKind::WhiteBalance,
        NodeKind::Exposure,
        NodeKind::Contrast,
        NodeKind::ToneCurve,
        NodeKind::Clarity,
        NodeKind::Vibrance,
        NodeKind::ColourMixer,
        NodeKind::BlackWhite,
        NodeKind::ColourGrading,
        NodeKind::Grade,
        NodeKind::ColourCorrect,
        NodeKind::Sharpen,
        NodeKind::NoiseReduction,
        NodeKind::Burn,
        NodeKind::Vignette,
        NodeKind::Grain,
        NodeKind::Film,
        NodeKind::Look,
        NodeKind::Border,
        NodeKind::Label,
        NodeKind::Reformat,
    ];

    /// The masks that make a mask (the New mask menu, in its order): each starts a column of
    /// mask nodes.
    pub const MASKS: [NodeKind; 6] = [
        NodeKind::PaintMask,
        NodeKind::LinearMask,
        NodeKind::RadialMask,
        NodeKind::LuminanceMask,
        NodeKind::ColourRangeMask,
        NodeKind::BezierMask,
    ];

    /// The masks that work on the mask above them (added below a mask node).
    pub const MASK_OPS: [NodeKind; 2] = [NodeKind::MaskFilter, NodeKind::MaskMerge];

    pub fn spec(self) -> &'static NodeSpec {
        match self {
            NodeKind::Lens => &LENS,
            NodeKind::Exposure => &EXPOSURE,
            NodeKind::Contrast => &CONTRAST,
            NodeKind::Grain => &GRAIN,
            NodeKind::Look => &LOOK,
            NodeKind::Border => &BORDER,
            NodeKind::WhiteBalance => &WHITE_BALANCE,
            NodeKind::Vibrance => &VIBRANCE,
            NodeKind::ColourMixer => &COLOUR_MIXER,
            NodeKind::BlackWhite => &BLACK_WHITE,
            NodeKind::ColourGrading => &COLOUR_GRADING,
            NodeKind::Vignette => &VIGNETTE,
            NodeKind::Sharpen => &SHARPEN,
            NodeKind::Burn => &BURN,
            NodeKind::LinearMask => &LINEAR_MASK,
            NodeKind::RadialMask => &RADIAL_MASK,
            NodeKind::LuminanceMask => &LUMINANCE_MASK,
            NodeKind::ColourRangeMask => &COLOUR_RANGE_MASK,
            NodeKind::BezierMask => &BEZIER_MASK,
            NodeKind::PaintMask => &PAINT_MASK,
            NodeKind::Crop => &CROP,
            NodeKind::Transform => &TRANSFORM,
            NodeKind::Label => &LABEL,
            NodeKind::Clarity => &CLARITY,
            NodeKind::NoiseReduction => &NOISE_REDUCTION,
            NodeKind::ToneCurve => &TONE_CURVE,
            NodeKind::Grade => &GRADE,
            NodeKind::ColourCorrect => &COLOUR_CORRECT,
            NodeKind::Reformat => &REFORMAT,
            NodeKind::MaskFilter => &MASK_FILTER,
            NodeKind::MaskMerge => &MASK_MERGE,
            NodeKind::Blend => &BLEND,
            NodeKind::Switch => &SWITCH,
            NodeKind::Film => &FILM,
            NodeKind::Preset => &PRESET,
        }
    }

    /// Whether it is drawn on the photo (a [`Shape`](crate::Shape) holds its geometry).
    pub fn is_drawn(self) -> bool {
        matches!(self, NodeKind::BezierMask | NodeKind::PaintMask)
    }

    pub fn is_mask(self) -> bool {
        Self::MASKS.contains(&self) || Self::MASK_OPS.contains(&self)
    }

    /// A mask that makes a mask from nothing (the top of a column of masks).
    pub fn is_mask_source(self) -> bool {
        Self::MASKS.contains(&self)
    }

    /// Whether it takes a branch merged back in as its second input (Blend, Switch).
    pub fn joins(self) -> bool {
        matches!(self, NodeKind::Blend | NodeKind::Switch)
    }

    /// Whether this node takes a mask (its `mask` input): chain nodes that keep the image's
    /// size, which the mask limits, and Merge, whose side input it is. Not Blend or Switch
    /// (their second input is an image).
    pub fn maskable(self) -> bool {
        self == NodeKind::MaskMerge
            || !self.is_mask()
                && !matches!(
                    self,
                    NodeKind::Border
                        | NodeKind::Crop
                        | NodeKind::Transform
                        | NodeKind::Label
                        | NodeKind::Reformat
                        | NodeKind::Blend
                        | NodeKind::Switch
                )
    }

    /// Settings saved by version `from` of this node in the current version's terms, so they
    /// render exactly as they did (no photo size needed).
    pub fn upgrade(self, from: u32, params: &Params) -> Result<Params, String> {
        let spec = self.spec();
        if from == spec.version {
            return Ok(params.clone());
        }
        match (self, from) {
            // One width: on every side a share of the short side (even), or of each side's own
            // dimension.
            (NodeKind::Border, 1) => {
                let width = match params.get("width") {
                    Some(Value::Float(v)) => *v,
                    _ => 2.5,
                };
                let even = !matches!(params.get("even"), Some(Value::Bool(false)));
                let mut out = Params::with(&[
                    ("top", width.into()),
                    ("right", width.into()),
                    ("bottom", width.into()),
                    ("left", width.into()),
                    ("preset", if even { "even" } else { "custom" }.into()),
                    ("measure", if even { "short" } else { "each" }.into()),
                ]);
                if let Some(colour) = params.get("colour") {
                    out.insert("colour".into(), colour.clone());
                }
                Ok(out)
            }
            // Same settings (Zoom's range grew), moving only within the largest frame as it
            // did; the new ones' defaults keep it inside the turned photo, with the aspect from
            // the list.
            (NodeKind::Crop, 1) => {
                let mut out = params.clone();
                out.insert("room".into(), "max".into());
                Ok(out)
            }
            _ => Err(format!(
                "{} version {from} can't be read by this build",
                spec.label
            )),
        }
    }

    /// The other settings a change of `key` to `value` brings along: Border's presets set its
    /// sides, a side moves the others while they're linked, and the preset follows the sides;
    /// a film stock brings its paper.
    pub fn follow_ups(
        self,
        params: &Params,
        key: &str,
        value: &Value,
    ) -> Vec<(&'static str, Value)> {
        const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
        match (self, key, value) {
            (NodeKind::Film, "stock", Value::Choice(id)) => {
                vec![("paper", film::stock(id).paper.as_str().into())]
            }
            (NodeKind::Border, "preset", Value::Choice(id)) => {
                border_preset(id, params.float(self, "top"))
                    .map(|sides| {
                        SIDES
                            .iter()
                            .zip(sides)
                            .map(|(k, v)| (*k, Value::Float(v)))
                            .collect()
                    })
                    .unwrap_or_default()
            }
            (NodeKind::Border, side, Value::Float(v)) if SIDES.contains(&side) => {
                let linked = params.bool(self, "link");
                let mut out: Vec<(&'static str, Value)> = Vec::new();
                if linked {
                    out.extend(
                        SIDES
                            .iter()
                            .filter(|k| **k != side)
                            .map(|k| (*k, Value::Float(*v))),
                    );
                }
                let sides: Vec<f64> = SIDES
                    .iter()
                    .map(|k| {
                        if *k == side || linked {
                            *v
                        } else {
                            params.float(self, k)
                        }
                    })
                    .collect();
                let preset = if sides.iter().all(|s| *s == sides[0]) {
                    "even"
                } else {
                    "custom"
                };
                out.push(("preset", preset.into()));
                out
            }
            _ => Vec::new(),
        }
    }

    /// Whether this node has Mix (its output blended with its input, in linear light): every
    /// image node that keeps the image's size (not Crop, Border, Reformat), but Blend, whose
    /// own Mix it is, and Switch, which shows one image or the other.
    pub fn mixable(self) -> bool {
        !self.is_mask()
            && !matches!(
                self,
                NodeKind::Border
                    | NodeKind::Crop
                    | NodeKind::Reformat
                    | NodeKind::Blend
                    | NodeKind::Switch
            )
    }

    /// Whether these settings leave the image exactly as it is, so the node can be skipped: a
    /// Lightroom-style chain is mostly tools at zero. Only for kinds whose zero is a true
    /// identity (not Look, Lens, Black & White…). Grade's black clamp is on at rest and only
    /// there for what grading pushes below black.
    pub fn is_neutral(self, params: &Params) -> bool {
        let zero = |keys: &[&str]| keys.iter().all(|k| params.float(self, k) == 0.0);
        // Mixed in at 0: only its input shows.
        if self.mixable() && params.float(self, "mix") == 0.0 {
            return true;
        }
        match self {
            NodeKind::WhiteBalance => zero(&["temperature", "tint"]),
            NodeKind::Exposure => zero(&["ev", "whites", "blacks"]),
            NodeKind::Contrast => zero(&["contrast", "shadows", "highlights"]),
            NodeKind::Clarity => zero(&["texture", "clarity", "dehaze"]),
            NodeKind::Vibrance => zero(&["vibrance", "saturation"]),
            NodeKind::ColourMixer => self
                .spec()
                .params()
                .filter(|p| p.key != "mix")
                .all(|p| params.float(self, p.key) == 0.0),
            NodeKind::ColourGrading => zero(&["shadows_sat", "midtones_sat", "highlights_sat"]),
            NodeKind::ToneCurve => params.points(self, "points").iter().all(|[x, y]| x == y),
            NodeKind::Sharpen | NodeKind::Vignette | NodeKind::Grain | NodeKind::Burn => {
                zero(&["amount"])
            }
            NodeKind::NoiseReduction => zero(&["luminance", "colour"]),
            NodeKind::Crop => {
                zero(&["angle"])
                    && params.choice(self, "aspect") == "original"
                    && params.float(self, "zoom") == 100.0
            }
            NodeKind::Transform => {
                zero(&["vertical", "horizontal", "rotate", "aspect", "x", "y"])
                    && params.float(self, "scale") == 100.0
            }
            NodeKind::Label => params.text(self, "text").trim().is_empty() || zero(&["opacity"]),
            NodeKind::Border => zero(&["top", "right", "bottom", "left"]),
            NodeKind::Grade => {
                zero(&["blackpoint", "lift", "offset"])
                    && ["whitepoint", "gain", "multiply", "gamma"]
                        .iter()
                        .all(|k| params.float(self, k) == 1.0)
                    && !params.bool(self, "white_clamp")
            }
            NodeKind::ColourCorrect => self
                .spec()
                .params()
                .filter(|p| p.key != "mix")
                .all(|p| params.get(p.key) == Some(&p.default_value())),
            // No film on a picture (on scene light it is the standard curve).
            NodeKind::Film => {
                params.choice(self, "stock") == film::NO_FILM
                    && params.choice(self, "input") == "display"
            }
            // Showing its own column: its input.
            NodeKind::Switch => params.choice(self, "input") == "column",
            _ => false,
        }
    }

    /// Whether setting `key` applies with these settings (the others are hidden): Reformat's
    /// aspect and long edge only for a custom size, its pad colour only when padding.
    pub fn shows(self, params: &Params, key: &str) -> bool {
        match (self, key) {
            (NodeKind::Reformat, "aspect" | "long_edge") => {
                params.choice(self, "preset") == "custom"
            }
            (NodeKind::Reformat, "colour") => params.choice(self, "fit") == "pad",
            // Edited on the photo.
            (NodeKind::Crop, "zoom" | "x" | "y" | "ratio" | "room") => false,
            (NodeKind::Border, "measure") => params.choice(self, "measure") != "short",
            // A colour print is filtered; a black-and-white one (either stock or paper) has a
            // grade.
            (NodeKind::Film, "input") => false,
            // No film: nothing to expose, grain or print.
            (NodeKind::Film, key) if params.choice(self, "stock") == film::NO_FILM => {
                key == "stock"
            }
            // What the camera's part is of the exposure (see `presets::Start`).
            (NodeKind::Exposure, "camera" | "camera_guess") => false,
            // A black-and-white stock's grain has no colour.
            (NodeKind::Film, "grain_colour") => {
                !film::stock(params.choice(self, "stock")).is_mono()
            }
            (NodeKind::Film, "cyan" | "magenta" | "yellow" | "grade") => {
                let mono = film::stock(params.choice(self, "stock")).is_mono()
                    || film::paper(params.choice(self, "paper")).is_mono();
                (key == "grade") == mono
            }
            _ => true,
        }
    }

    /// Size of this node's output for an input of `input` pixels.
    ///
    /// Only Border changes the size: it adds the border around the image (the photo itself is
    /// never resampled). With "Even on all sides" every side gets `width %` of the short edge;
    /// otherwise left/right get `width %` of the width and top/bottom `width %` of the height,
    /// which keeps the aspect ratio.
    pub fn output_size(self, params: &Params, input: (u32, u32)) -> (u32, u32) {
        match self {
            NodeKind::Border => {
                let [l, t, r, b] = border_widths(params, input);
                (input.0 + l + r, input.1 + t + b)
            }
            NodeKind::Crop => crop_geometry(params, input).size,
            NodeKind::Reformat => reformat_geometry(params, input).size,
            _ => input,
        }
    }

    /// How this node moves pixels: input pixel coordinates → output pixel coordinates (pixel
    /// centres at +0.5). `None`: it doesn't.
    pub fn geometry(self, params: &Params, input: (u32, u32)) -> Option<Affine> {
        match self {
            NodeKind::Border => {
                let [l, t, ..] = border_widths(params, input);
                Some(Affine::translate(l as f64, t as f64))
            }
            NodeKind::Crop => {
                let g = crop_geometry(params, input);
                // output = R(−angle)·(input − input centre) − offset + output centre
                let (s, c) = (-g.angle).sin_cos();
                let (ci, co) = (
                    (input.0 as f64 / 2.0, input.1 as f64 / 2.0),
                    (g.size.0 as f64 / 2.0, g.size.1 as f64 / 2.0),
                );
                let rotate = Affine {
                    m: [[c, -s, 0.0], [s, c, 0.0]],
                };
                Some(
                    Affine::translate(-ci.0, -ci.1)
                        .then(&rotate)
                        .then(&Affine::translate(co.0 - g.offset.0, co.1 - g.offset.1)),
                )
            }
            // Its affine part (exact without perspective): drawn masks after it follow that.
            NodeKind::Transform => {
                let m = transform_matrix(params, input, false);
                Some(Affine { m: [m[0], m[1]] })
            }
            NodeKind::Reformat => {
                let g = reformat_geometry(params, input);
                Some(Affine {
                    m: [[g.scale, 0.0, g.offset.0], [0.0, g.scale, g.offset.1]],
                })
            }
            _ => None,
        }
    }
}

/// A 2-D affine map: `x' = m[0]·(x, y, 1)`, `y' = m[1]·(x, y, 1)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub m: [[f64; 3]; 2],
}

impl Affine {
    pub const IDENTITY: Affine = Affine {
        m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    };

    pub fn translate(x: f64, y: f64) -> Self {
        Affine {
            m: [[1.0, 0.0, x], [0.0, 1.0, y]],
        }
    }

    pub fn apply(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let m = &self.m;
        (
            m[0][0] * x + m[0][1] * y + m[0][2],
            m[1][0] * x + m[1][1] * y + m[1][2],
        )
    }

    /// This map, then `next`.
    pub fn then(&self, next: &Affine) -> Affine {
        let (a, b) = (&next.m, &self.m);
        Affine {
            m: [
                [
                    a[0][0] * b[0][0] + a[0][1] * b[1][0],
                    a[0][0] * b[0][1] + a[0][1] * b[1][1],
                    a[0][0] * b[0][2] + a[0][1] * b[1][2] + a[0][2],
                ],
                [
                    a[1][0] * b[0][0] + a[1][1] * b[1][0],
                    a[1][0] * b[0][1] + a[1][1] * b[1][1],
                    a[1][0] * b[0][2] + a[1][1] * b[1][2] + a[1][2],
                ],
            ],
        }
    }

    pub fn invert(&self) -> Option<Affine> {
        let m = &self.m;
        let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        if det.abs() < 1e-12 {
            return None;
        }
        let (a, b, c, d) = (m[1][1] / det, -m[0][1] / det, -m[1][0] / det, m[0][0] / det);
        Some(Affine {
            m: [
                [a, b, -(a * m[0][2] + b * m[1][2])],
                [c, d, -(c * m[0][2] + d * m[1][2])],
            ],
        })
    }
}

/// Where Crop takes its output from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropGeometry {
    /// The output's size, pixels.
    pub size: (u32, u32),
    /// How far the photo is turned, radians (positive: anticlockwise on screen, negative:
    /// clockwise).
    pub angle: f64,
    /// The crop's middle from the photo's middle, in the crop's own axes, pixels.
    pub offset: (f64, f64),
}

/// Crop's aspect (width over height) for an input of `input` pixels.
pub fn crop_ratio(params: &Params, input: (u32, u32)) -> f64 {
    let k = NodeKind::Crop;
    match params.choice(k, "aspect") {
        "custom" => params.float(k, "ratio"),
        id => aspect_ratio(id).unwrap_or(input.0 as f64 / input.1.max(1) as f64),
    }
}

/// The largest crop of aspect `ratio` (its height, pixels) for an input of `input` pixels turned
/// by `angle`: inside the turned photo when constrained (no corner empty), else inside the
/// turned photo's bounding box.
pub fn crop_most(ratio: f64, angle: f64, constrain: bool, input: (u32, u32)) -> f64 {
    let (w, h) = (input.0 as f64, input.1 as f64);
    let (c, s) = (angle.cos().abs(), angle.sin().abs());
    if constrain {
        (w / (ratio * c + s)).min(h / (ratio * s + c))
    } else {
        ((w * c + h * s) / ratio).min(w * s + h * c)
    }
}

/// How far a `size` frame can move from the photo's middle along `dir` (a multiple of it) and
/// stay inside the photo (`input` pixels, turned by `angle`): no corner empty. 0 if it doesn't
/// fit at all; unbounded for no direction.
fn crop_reach(dir: (f64, f64), size: (f64, f64), angle: f64, input: (u32, u32)) -> f64 {
    let (s, c) = angle.sin_cos();
    // Turned frame → photo (about its middle): R(angle).
    let turn = |p: (f64, f64)| (c * p.0 - s * p.1, s * p.0 + c * p.1);
    let half = (input.0 as f64 / 2.0, input.1 as f64 / 2.0);
    let u = turn(dir);
    let mut t = f64::INFINITY;
    for corner in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let v = turn((corner.0 * size.0 / 2.0, corner.1 * size.1 / 2.0));
        for (u, v, limit) in [(u.0, v.0, half.0), (u.1, v.1, half.1)] {
            // |t·u + v| ≤ limit.
            if u > 1e-12 {
                t = t.min((limit - v) / u);
            } else if u < -1e-12 {
                t = t.min((limit + v) / -u);
            } else if v.abs() > limit + 1e-6 {
                return 0.0;
            }
        }
    }
    t.max(0.0)
}

/// Crop's frame for an input of `input` pixels: the largest rectangle of the chosen aspect
/// that fits inside the turned photo (with Auto-crop, so no corner is ever empty; without, its
/// bounding box), made smaller by Zoom and moved by Horizontal and Vertical, as far as it still
/// fits (±100: against the photo's edge). A frame is valid whatever the settings. (Crops from
/// version 1 move only within the largest frame: Room "max".)
pub fn crop_geometry(params: &Params, input: (u32, u32)) -> CropGeometry {
    let k = NodeKind::Crop;
    let angle = params.float(k, "angle").to_radians();
    let ratio = crop_ratio(params, input);
    let constrain = params.bool(k, "constrain");
    let most = crop_most(ratio, angle, constrain, input);
    let zoom = params.float(k, "zoom") / 100.0;
    let (cw, ch) = (ratio * most / zoom, most / zoom);
    let (rx, ry) = crop_room(params, input, (cw, ch), ratio * most, most);
    let mut offset = (
        params.float(k, "x") / 100.0 * rx,
        params.float(k, "y") / 100.0 * ry,
    );
    // Both ways at once may leave a corner: back along the way to where it fits.
    if constrain && params.choice(k, "room") == "photo" {
        let t = crop_reach(offset, (cw, ch), angle, input).min(1.0);
        offset = (offset.0 * t, offset.1 * t);
    }
    CropGeometry {
        size: (cw.round().max(1.0) as u32, ch.round().max(1.0) as u32),
        angle,
        offset,
    }
}

/// How far a `size` frame can move each way: within the turned photo (Auto-crop), its bounding
/// box, or (version 1 crops) the largest frame (`most_w` × `most_h`).
fn crop_room(
    params: &Params,
    input: (u32, u32),
    size: (f64, f64),
    most_w: f64,
    most_h: f64,
) -> (f64, f64) {
    let k = NodeKind::Crop;
    let angle = params.float(k, "angle").to_radians();
    if params.choice(k, "room") == "max" {
        return ((most_w - size.0) / 2.0, (most_h - size.1) / 2.0);
    }
    if params.bool(k, "constrain") {
        (
            crop_reach((1.0, 0.0), size, angle, input),
            crop_reach((0.0, 1.0), size, angle, input),
        )
    } else {
        let (w, h) = (input.0 as f64, input.1 as f64);
        let (c, s) = (angle.cos().abs(), angle.sin().abs());
        (
            ((w * c + h * s - size.0) / 2.0).max(0.0),
            ((w * s + h * c - size.1) / 2.0).max(0.0),
        )
    }
}

/// Crop's hidden settings (Zoom %, Horizontal, Vertical) for a frame `height` pixels tall, its
/// middle `offset` pixels from the photo's (in the turned frame), with `params`' aspect, angle
/// and Auto-crop, on an input of `input` pixels: the inverse of [`crop_geometry`] (as a crop
/// of today's, Room "photo"), clamped so the frame stays valid (no larger than the largest of
/// its aspect, no further than the photo's edge).
pub fn crop_settings(
    params: &Params,
    input: (u32, u32),
    offset: (f64, f64),
    height: f64,
) -> (f64, f64, f64) {
    let k = NodeKind::Crop;
    let angle = params.float(k, "angle").to_radians();
    let ratio = crop_ratio(params, input);
    let most = crop_most(ratio, angle, params.bool(k, "constrain"), input);
    let zoom = (most / height.max(1e-9)).clamp(1.0, 20.0);
    let (cw, ch) = (ratio * most / zoom, most / zoom);
    let mut photo = params.clone();
    photo.insert("room".into(), "photo".into());
    let (rx, ry) = crop_room(&photo, input, (cw, ch), ratio * most, most);
    let along = |o: f64, r: f64| {
        if r > 1e-9 {
            (o / r * 100.0).clamp(-100.0, 100.0)
        } else {
            0.0
        }
    };
    (zoom * 100.0, along(offset.0, rx), along(offset.1, ry))
}

/// A 3 × 3 matrix product, `a` after `b`.
fn mat3(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

/// The inverse of a 3 × 3 matrix (`None`: singular).
pub fn invert3(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c =
        |r0: usize, r1: usize, c0: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    let cof = [
        [c(1, 2, 1, 2), -c(1, 2, 0, 2), c(1, 2, 0, 1)],
        [-c(0, 2, 1, 2), c(0, 2, 0, 2), -c(0, 2, 0, 1)],
        [c(0, 1, 1, 2), -c(0, 1, 0, 2), c(0, 1, 0, 1)],
    ];
    let det = m[0][0] * cof[0][0] + m[0][1] * cof[0][1] + m[0][2] * cof[0][2];
    if det.abs() < 1e-12 {
        return None;
    }
    // The adjugate (cofactors transposed) over the determinant.
    Some(std::array::from_fn(|i| {
        std::array::from_fn(|j| cof[j][i] / det)
    }))
}

/// Transform's warp for a `size` image: input pixel → output pixel (homogeneous; pixel
/// centres at +0.5), without the perspective if not `perspective`. About the middle, in units
/// of half the long side: perspective (Vertical: positive widens the top; Horizontal: positive
/// widens the left), then Rotate (positive anticlockwise, as Crop's angle), Aspect (positive
/// stretches across), Scale, then the offset (X, Y: ±100 = half the width, height).
pub fn transform_matrix(params: &Params, size: (u32, u32), perspective: bool) -> [[f64; 3]; 3] {
    let k = NodeKind::Transform;
    let f = |key: &str| params.float(k, key);
    let (w, h) = (size.0 as f64, size.1 as f64);
    let half = w.max(h) / 2.0;
    let to_unit = [
        [1.0 / half, 0.0, -w / 2.0 / half],
        [0.0, 1.0 / half, -h / 2.0 / half],
        [0.0, 0.0, 1.0],
    ];
    let from_unit = [[half, 0.0, w / 2.0], [0.0, half, h / 2.0], [0.0, 0.0, 1.0]];
    let (ph, pv) = if perspective {
        (f("horizontal") / 100.0 * 0.4, f("vertical") / 100.0 * 0.4)
    } else {
        (0.0, 0.0)
    };
    let keystone = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [ph, pv, 1.0]];
    let (s, c) = f("rotate").to_radians().sin_cos();
    let rotate = [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]];
    let stretch = 2f64.powf(f("aspect") / 200.0);
    let scale = f("scale") / 100.0;
    let resize = [
        [scale * stretch, 0.0, 0.0],
        [0.0, scale / stretch, 0.0],
        [0.0, 0.0, 1.0],
    ];
    let shift = [
        [1.0, 0.0, f("x") / 100.0 * w / 2.0 / half],
        [0.0, 1.0, f("y") / 100.0 * h / 2.0 / half],
        [0.0, 0.0, 1.0],
    ];
    let unit = mat3(shift, mat3(resize, mat3(rotate, keystone)));
    mat3(from_unit, mat3(unit, to_unit))
}

/// Width over height of an aspect choice ("4:5"); `None` for "original".
pub fn aspect_ratio(id: &str) -> Option<f64> {
    let (a, b) = id.split_once(':')?;
    Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?)
}

/// Crop's aspects: Reformat's, plus Custom (whatever the handles make it).
static CROP_ASPECTS: [Choice; 14] = [
    Choice {
        id: "original",
        label: "Original",
    },
    Choice {
        id: "custom",
        label: "Custom",
    },
    Choice {
        id: "1:1",
        label: "1 : 1",
    },
    Choice {
        id: "4:5",
        label: "4 : 5",
    },
    Choice {
        id: "5:4",
        label: "5 : 4",
    },
    Choice {
        id: "2:3",
        label: "2 : 3",
    },
    Choice {
        id: "3:2",
        label: "3 : 2",
    },
    Choice {
        id: "3:4",
        label: "3 : 4",
    },
    Choice {
        id: "4:3",
        label: "4 : 3",
    },
    Choice {
        id: "9:16",
        label: "9 : 16",
    },
    Choice {
        id: "16:9",
        label: "16 : 9",
    },
    Choice {
        id: "10:16",
        label: "10 : 16",
    },
    Choice {
        id: "16:10",
        label: "16 : 10",
    },
    Choice {
        id: "1.91:1",
        label: "1.91 : 1",
    },
];

/// The aspects Crop and Reformat offer (ids are "w:h").
static ASPECTS: [Choice; 13] = [
    Choice {
        id: "original",
        label: "Original",
    },
    Choice {
        id: "1:1",
        label: "1 : 1",
    },
    Choice {
        id: "4:5",
        label: "4 : 5",
    },
    Choice {
        id: "5:4",
        label: "5 : 4",
    },
    Choice {
        id: "2:3",
        label: "2 : 3",
    },
    Choice {
        id: "3:2",
        label: "3 : 2",
    },
    Choice {
        id: "3:4",
        label: "3 : 4",
    },
    Choice {
        id: "4:3",
        label: "4 : 3",
    },
    Choice {
        id: "9:16",
        label: "9 : 16",
    },
    Choice {
        id: "16:9",
        label: "16 : 9",
    },
    Choice {
        id: "10:16",
        label: "10 : 16",
    },
    Choice {
        id: "16:10",
        label: "16 : 10",
    },
    Choice {
        id: "1.91:1",
        label: "1.91 : 1",
    },
];

/// Reformat's presets: an exact size (width, height), or a long edge at the photo's aspect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FormatSize {
    Exact(u32, u32),
    LongEdge(u32),
}

/// Reformat's presets (ids and sizes; the labels are the setting's). "custom" isn't one.
pub const FORMATS: [(&str, FormatSize); 11] = [
    ("instagram_portrait", FormatSize::Exact(1080, 1350)),
    ("instagram_square", FormatSize::Exact(1080, 1080)),
    ("instagram_landscape", FormatSize::Exact(1080, 566)),
    ("story", FormatSize::Exact(1080, 1920)),
    ("facebook", FormatSize::LongEdge(2048)),
    ("x", FormatSize::Exact(1600, 900)),
    ("pinterest", FormatSize::Exact(1000, 1500)),
    ("uhd", FormatSize::Exact(3840, 2160)),
    ("full_hd", FormatSize::Exact(1920, 1080)),
    ("a4", FormatSize::Exact(2480, 3508)),
    ("print_8x10", FormatSize::Exact(2400, 3000)),
];

/// Where Reformat puts the photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReformatGeometry {
    /// The output's size, pixels.
    pub size: (u32, u32),
    /// Output pixels per input pixel.
    pub scale: f64,
    /// Where the scaled photo's top-left lands in the output (negative: cropped off).
    pub offset: (f64, f64),
    /// Padded (the output shows past the photo's edges) rather than cropped.
    pub pad: bool,
}

/// Reformat's frame for an input of `input` pixels: the format's size; the photo scaled to
/// fill it (cropping the rest) or to fit inside it (padding the rest), placed by Horizontal and
/// Vertical (−100: the left or top edge, 100: the right or bottom).
pub fn reformat_geometry(params: &Params, input: (u32, u32)) -> ReformatGeometry {
    let k = NodeKind::Reformat;
    let (w, h) = (input.0.max(1) as f64, input.1.max(1) as f64);
    let long_edge = |edge: f64, ratio: f64| {
        let edge = edge.round().max(1.0);
        let short = |v: f64| v.round().max(1.0) as u32;
        if ratio >= 1.0 {
            (edge as u32, short(edge / ratio))
        } else {
            (short(edge * ratio), edge as u32)
        }
    };
    let preset = params.choice(k, "preset");
    let size = match FORMATS.iter().find(|(id, _)| *id == preset) {
        Some((_, FormatSize::Exact(fw, fh))) => (*fw, *fh),
        Some((_, FormatSize::LongEdge(edge))) => long_edge(*edge as f64, w / h),
        None => long_edge(
            params.float(k, "long_edge"),
            aspect_ratio(params.choice(k, "aspect")).unwrap_or(w / h),
        ),
    };
    let pad = params.choice(k, "fit") == "pad";
    let (fw, fh) = (size.0 as f64, size.1 as f64);
    let scale = if pad {
        (fw / w).min(fh / h)
    } else {
        (fw / w).max(fh / h)
    };
    let room = (fw - w * scale, fh - h * scale);
    let at = |room: f64, key: &str| room * (1.0 + params.float(k, key) / 100.0) / 2.0;
    ReformatGeometry {
        size,
        scale,
        offset: (at(room.0, "x"), at(room.1, "y")),
        pad,
    }
}

/// Border width in pixels, (left/right, top/bottom), for an input of `input` pixels.
pub fn border_widths(params: &Params, (w, h): (u32, u32)) -> [u32; 4] {
    let k = NodeKind::Border;
    let each = params.choice(k, "measure") == "each";
    let px = |key: &str, edge: u32| {
        let of = if each { edge } else { w.min(h) };
        (params.float(k, key) / 100.0 * of as f64).round().max(0.0) as u32
    };
    [px("left", w), px("top", h), px("right", w), px("bottom", h)]
}

/// A Border's sides (left, top, right, bottom, pixels) on the image it made, `output` pixels:
/// within a pixel of [`border_widths`] on its input (worked back from the output's size).
pub fn border_widths_of(params: &Params, output: (u32, u32)) -> [u32; 4] {
    let k = NodeKind::Border;
    let p = |key: &str| params.float(k, key) / 100.0;
    let (across, down) = (1.0 + p("left") + p("right"), 1.0 + p("top") + p("bottom"));
    let (w, h) = (output.0 as f64, output.1 as f64);
    let input = if params.choice(k, "measure") == "each" {
        (w / across, h / down)
    } else {
        // The short side S: the width, or the height, whichever is consistent.
        let s = (w / across).min(h / down);
        let s = if w - s * (across - 1.0) <= h - s * (down - 1.0) {
            w / across
        } else {
            h / down
        };
        (w - s * (across - 1.0), h - s * (down - 1.0))
    };
    border_widths(
        params,
        (
            input.0.round().max(1.0) as u32,
            input.1.round().max(1.0) as u32,
        ),
    )
}

/// Border's presets: top, right, bottom, left (% of the short side); Even keeps the top's.
fn border_preset(id: &str, top: f64) -> Option<[f64; 4]> {
    match id {
        "even" => Some([top; 4]),
        "gallery" => Some([6.0, 6.0, 9.0, 6.0]),
        "polaroid" => Some([6.0, 6.0, 24.0, 6.0]),
        _ => None,
    }
}

/// Static description of a node type.
#[derive(Debug)]
pub struct NodeSpec {
    pub kind: NodeKind,
    pub label: &'static str,
    /// 16 × 16 SVG path (1.5 px stroke, round caps), from the approved mockup.
    pub icon: &'static str,
    /// Current version of the node's maths. Saved with each node so old edits keep rendering
    /// the same after the engine changes.
    pub version: u32,
    pub sections: &'static [Section],
}

impl NodeSpec {
    /// Every setting: its sections', then Mix on a node that has it (see `NodeKind::mixable`).
    pub fn params(&self) -> impl Iterator<Item = &'static ParamSpec> + use<> {
        let sections: &'static [Section] = self.sections;
        let mix: &'static [ParamSpec] = if self.kind.mixable() {
            std::slice::from_ref(&MIX)
        } else {
            &[]
        };
        sections.iter().flat_map(|s| s.params.iter()).chain(mix)
    }

    pub fn param(&self, key: &str) -> Option<&'static ParamSpec> {
        self.params().find(|p| p.key == key)
    }
}

/// A titled group of settings inside an expanded node.
#[derive(Debug)]
pub struct Section {
    pub title: &'static str,
    pub params: &'static [ParamSpec],
}

impl Section {
    /// The checkbox that switches the section on and off: its first setting, when that is a
    /// checkbox named as the section (Film's Halation, Grain, Print). It sits on the title line
    /// and, off, dims the section's other settings.
    pub fn switch(&self) -> Option<&'static ParamSpec> {
        self.params
            .first()
            .filter(|p| matches!(p.kind, ParamKind::Bool { .. }) && p.label == self.title)
    }
}

#[derive(Debug)]
pub struct ParamSpec {
    /// Stable key, used in saved files.
    pub key: &'static str,
    pub label: &'static str,
    pub kind: ParamKind,
}

#[derive(Debug)]
pub enum ParamKind {
    /// A slider plus number field. Values are clamped to `min..=max` but not quantised to
    /// `step` (typed values and the value ladder can be finer).
    Float {
        min: f64,
        max: f64,
        step: f64,
        default: f64,
        /// The slider's fill starts at the default and snaps to it (a factor whose neutral
        /// value is 1, say), rather than from zero and snapping to the middle.
        pivot: bool,
    },
    /// A dropdown.
    Choice {
        options: &'static [Choice],
        default: &'static str,
    },
    /// A checkbox.
    Bool { default: bool },
    /// A curve through points (x, y in 0..1, x increasing, from x 0 to x 1), edited on a
    /// graph. The default is the straight line.
    Curve,
    /// Text, typed in a field.
    Text { default: &'static str },
    /// A font family's name, chosen from the fonts there are (the renderer's list).
    Font { default: &'static str },
}

/// Most points a curve can have.
pub const CURVE_POINTS: usize = 16;

#[derive(Debug)]
pub struct Choice {
    /// Stable id, used in saved files.
    pub id: &'static str,
    pub label: &'static str,
}

impl ParamSpec {
    pub fn default_value(&self) -> Value {
        match self.kind {
            ParamKind::Float { default, .. } => Value::Float(default),
            ParamKind::Choice { default, .. } => Value::Choice(default.to_string()),
            ParamKind::Bool { default } => Value::Bool(default),
            ParamKind::Curve => Value::Points(vec![[0.0, 0.0], [1.0, 1.0]]),
            ParamKind::Text { default } | ParamKind::Font { default } => {
                Value::Text(default.to_string())
            }
        }
    }

    /// Checks a value's type and clamps floats into range.
    pub fn check(&self, value: &Value) -> Result<Value, String> {
        match (&self.kind, value) {
            (ParamKind::Float { min, max, .. }, Value::Float(v)) if v.is_finite() => {
                Ok(Value::Float(v.clamp(*min, *max)))
            }
            (ParamKind::Float { .. }, Value::Float(v)) => {
                Err(format!("{}: {v} is not a finite number", self.key))
            }
            (ParamKind::Choice { options, .. }, Value::Choice(id)) => {
                if options.iter().any(|o| o.id == id) {
                    Ok(value.clone())
                } else {
                    let ids: Vec<_> = options.iter().map(|o| o.id).collect();
                    Err(format!(
                        "{}: unknown option {id:?} (expected one of {ids:?})",
                        self.key
                    ))
                }
            }
            (ParamKind::Bool { .. }, Value::Bool(_)) => Ok(value.clone()),
            // A file stores text as a plain string, which reads back as a choice's id.
            (
                ParamKind::Text { .. } | ParamKind::Font { .. },
                Value::Text(s) | Value::Choice(s),
            ) => Ok(Value::Text(s.chars().take(500).collect())),
            (ParamKind::Curve, Value::Points(points)) => {
                if points.len() < 2 || points.len() > CURVE_POINTS {
                    return Err(format!(
                        "{}: a curve has 2 to {CURVE_POINTS} points",
                        self.key
                    ));
                }
                if points.iter().flatten().any(|v| !v.is_finite()) {
                    return Err(format!("{}: not a finite point", self.key));
                }
                // In the square, in order, ends at the left and right edges.
                let mut p: Vec<[f64; 2]> = points
                    .iter()
                    .map(|q| [q[0].clamp(0.0, 1.0), q[1].clamp(0.0, 1.0)])
                    .collect();
                p.sort_by(|a, b| a[0].total_cmp(&b[0]));
                let last = p.len() - 1;
                p[0][0] = 0.0;
                p[last][0] = 1.0;
                Ok(Value::Points(p))
            }
            _ => Err(format!("{}: wrong type {value:?}", self.key)),
        }
    }
}

/// One setting's value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Bool(bool),
    Float(f64),
    /// Id of a [`Choice`].
    Choice(String),
    /// A curve's points.
    Points(Vec<[f64; 2]>),
    /// Text (saved as a plain string: it reads back as a `Choice`, which checking turns into
    /// `Text`).
    Text(String),
}

/// A node's settings, keyed by [`ParamSpec::key`]. Always complete once inside a graph.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Params(BTreeMap<String, Value>);

impl Params {
    /// Every setting of `kind` at its default.
    pub fn defaults(kind: NodeKind) -> Self {
        Params(
            kind.spec()
                .params()
                .map(|p| (p.key.to_string(), p.default_value()))
                .collect(),
        )
    }

    /// Partial settings, for building graphs in code: `Params::with(&[("ev", 0.5.into())])`.
    pub fn with(values: &[(&str, Value)]) -> Self {
        Params(
            values
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// A float setting, falling back to the schema default.
    pub fn float(&self, kind: NodeKind, key: &str) -> f64 {
        match self.0.get(key) {
            Some(Value::Float(v)) => *v,
            _ => match kind.spec().param(key).map(|p| &p.kind) {
                Some(ParamKind::Float { default, .. }) => *default,
                _ => panic!("{kind:?} has no float setting {key:?}"),
            },
        }
    }

    /// A choice setting's id, falling back to the schema default.
    pub fn choice(&self, kind: NodeKind, key: &str) -> &str {
        match self.0.get(key) {
            Some(Value::Choice(id)) => id,
            _ => match kind.spec().param(key).map(|p| &p.kind) {
                Some(ParamKind::Choice { default, .. }) => default,
                _ => panic!("{kind:?} has no choice setting {key:?}"),
            },
        }
    }

    /// A curve setting's points, falling back to the schema default.
    pub fn points(&self, kind: NodeKind, key: &str) -> Vec<[f64; 2]> {
        match self.0.get(key) {
            Some(Value::Points(p)) => p.clone(),
            _ => match kind.spec().param(key).map(|p| &p.kind) {
                Some(ParamKind::Curve) => vec![[0.0, 0.0], [1.0, 1.0]],
                _ => panic!("{kind:?} has no curve setting {key:?}"),
            },
        }
    }

    /// A text setting (text, a font's name), falling back to the schema default.
    pub fn text(&self, kind: NodeKind, key: &str) -> &str {
        match self.0.get(key) {
            Some(Value::Text(s) | Value::Choice(s)) => s,
            _ => match kind.spec().param(key).map(|p| &p.kind) {
                Some(ParamKind::Text { default } | ParamKind::Font { default }) => default,
                _ => panic!("{kind:?} has no text setting {key:?}"),
            },
        }
    }

    /// A bool setting, falling back to the schema default.
    pub fn bool(&self, kind: NodeKind, key: &str) -> bool {
        match self.0.get(key) {
            Some(Value::Bool(v)) => *v,
            _ => match kind.spec().param(key).map(|p| &p.kind) {
                Some(ParamKind::Bool { default }) => *default,
                _ => panic!("{kind:?} has no bool setting {key:?}"),
            },
        }
    }

    pub(crate) fn insert(&mut self, key: String, value: Value) -> Option<Value> {
        self.0.insert(key, value)
    }

    /// Validates against `kind`'s schema: fills missing settings with defaults, clamps floats,
    /// and rejects unknown keys or wrong types.
    pub fn complete(&self, kind: NodeKind) -> Result<Params, String> {
        let spec = kind.spec();
        if let Some(unknown) = self.0.keys().find(|k| spec.param(k).is_none()) {
            return Err(format!("{} has no setting {unknown:?}", spec.label));
        }
        let mut out = Params::default();
        for p in spec.params() {
            let value = match self.0.get(p.key) {
                Some(v) => p.check(v)?,
                None => p.default_value(),
            };
            out.0.insert(p.key.to_string(), value);
        }
        Ok(out)
    }
}

impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Float(v)
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}

impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Choice(v.to_string())
    }
}

const fn slider(
    key: &'static str,
    label: &'static str,
    min: f64,
    max: f64,
    step: f64,
    default: f64,
) -> ParamSpec {
    ParamSpec {
        key,
        label,
        kind: ParamKind::Float {
            min,
            max,
            step,
            default,
            pivot: false,
        },
    }
}

/// Every mixable node's last setting: how much of its result shows over its input (0: none,
/// the node is skipped; 100: all of it).
static MIX: ParamSpec = slider("mix", "Mix", 0.0, 100.0, 1.0, 100.0);

/// A slider whose neutral value is its default (see `ParamKind::Float::pivot`).
const fn factor(
    key: &'static str,
    label: &'static str,
    min: f64,
    max: f64,
    step: f64,
    default: f64,
) -> ParamSpec {
    ParamSpec {
        key,
        label,
        kind: ParamKind::Float {
            min,
            max,
            step,
            default,
            pivot: true,
        },
    }
}

const fn checkbox(key: &'static str, label: &'static str, default: bool) -> ParamSpec {
    ParamSpec {
        key,
        label,
        kind: ParamKind::Bool { default },
    }
}

// The catalog, from docs/PRODUCT.md and `catalog()` in reference/editor-mockup.dc.html.

static LENS: NodeSpec = NodeSpec {
    kind: NodeKind::Lens,
    label: "Lens",
    // A convex lens on its optical axis.
    icon: "M8 2.5c2 1.6 2 9.4 0 11c-2-1.6-2-9.4 0-11z M1.5 8h3.5 M11 8h3.5",
    version: 1,
    sections: &[Section {
        // The UI shows the matched lens here instead.
        title: "Profile",
        params: &[
            slider("distortion", "Distortion", 0.0, 100.0, 1.0, 100.0),
            slider("fringing", "Fringing", 0.0, 100.0, 1.0, 100.0),
            slider("vignetting", "Vignetting", 0.0, 100.0, 1.0, 100.0),
        ],
    }],
};

static EXPOSURE: NodeSpec = NodeSpec {
    kind: NodeKind::Exposure,
    label: "Exposure",
    icon: "M8 5a3 3 0 1 1 0 6a3 3 0 1 1 0-6 M8 1v1.5 M8 13.5V15 M1 8h1.5 M13.5 8H15 M3 3l1 1 M12 12l1 1 M3 13l1-1 M12 4l1-1",
    version: 1,
    sections: &[Section {
        title: "Exposure",
        params: &[
            slider("ev", "Exposure", -3.0, 3.0, 0.05, 0.0),
            slider("whites", "Whites", -100.0, 100.0, 1.0, 0.0),
            slider("blacks", "Blacks", -100.0, 100.0, 1.0, 0.0),
            // Not shown: how much of `ev` is the camera's part on a RAW photo (stops), and
            // whether that is a guess until the photo is measured (see `presets::Start`).
            slider("camera", "Camera's part", -2.0, 2.0, 0.05, 0.7),
            checkbox("camera_guess", "Camera's part not measured", false),
        ],
    }],
};

static CONTRAST: NodeSpec = NodeSpec {
    kind: NodeKind::Contrast,
    label: "Contrast",
    icon: "M8 2a6 6 0 1 1 0 12a6 6 0 1 1 0-12 M8 2v12",
    version: 1,
    sections: &[
        Section {
            title: "Tone",
            params: &[
                slider("contrast", "Contrast", -100.0, 100.0, 1.0, 0.0),
                slider("shadows", "Shadows", -100.0, 100.0, 1.0, 0.0),
                slider("highlights", "Highlights", -100.0, 100.0, 1.0, 0.0),
            ],
        },
        Section {
            title: "Curve",
            params: &[ParamSpec {
                key: "response",
                label: "Response",
                kind: ParamKind::Choice {
                    options: &[
                        Choice {
                            id: "film",
                            label: "Film",
                        },
                        Choice {
                            id: "linear",
                            label: "Linear",
                        },
                        Choice {
                            id: "soft",
                            label: "Soft",
                        },
                    ],
                    default: "film",
                },
            }],
        },
    ],
};

static GRAIN: NodeSpec = NodeSpec {
    kind: NodeKind::Grain,
    label: "Grain",
    // The mockup's dot grid ("M4 4h.01 …") as tiny circles: zero-length strokes don't render
    // in every vector renderer.
    icon: "M3.75 4a0.25 0.25 0 1 0 0.5 0a0.25 0.25 0 1 0 -0.5 0 M7.75 4a0.25 0.25 0 1 0 0.5 0a0.25 0.25 0 1 0 -0.5 0 M11.75 4a0.25 0.25 0 1 0 0.5 0a0.25 0.25 0 1 0 -0.5 0 M5.75 8a0.25 0.25 0 1 0 0.5 0a0.25 0.25 0 1 0 -0.5 0 M9.75 8a0.25 0.25 0 1 0 0.5 0a0.25 0.25 0 1 0 -0.5 0 M3.75 12a0.25 0.25 0 1 0 0.5 0a0.25 0.25 0 1 0 -0.5 0 M7.75 12a0.25 0.25 0 1 0 0.5 0a0.25 0.25 0 1 0 -0.5 0 M11.75 12a0.25 0.25 0 1 0 0.5 0a0.25 0.25 0 1 0 -0.5 0",
    version: 1,
    sections: &[Section {
        title: "Grain",
        params: &[
            slider("amount", "Amount", 0.0, 100.0, 1.0, 20.0),
            slider("size", "Size", 0.0, 100.0, 1.0, 40.0),
            slider("roughness", "Roughness", 0.0, 100.0, 1.0, 50.0),
        ],
    }],
};

/// Film: the stock and format, how it was exposed and developed, then halation, grain and the
/// print. Its Stock and Paper menus come from the stock files, so the spec is built once, on
/// first use.
static FILM: LazyLock<NodeSpec> = LazyLock::new(|| {
    fn leak<T>(v: Vec<T>) -> &'static [T] {
        Box::leak(v.into_boxed_slice())
    }
    let stocks = leak(
        std::iter::once(Choice {
            id: film::NO_FILM,
            label: "None",
        })
        .chain(film::stocks().iter().map(|s| Choice {
            id: s.id.as_str(),
            label: s.label.as_str(),
        }))
        .collect(),
    );
    let papers = leak(
        film::papers()
            .iter()
            .map(|p| Choice {
                id: p.id.as_str(),
                label: p.label.as_str(),
            })
            .collect(),
    );
    let formats = leak(
        film::FORMATS
            .iter()
            .map(|(id, label, _)| Choice { id, label })
            .collect(),
    );
    let choice = |key, label, options: &'static [Choice]| ParamSpec {
        key,
        label,
        kind: ParamKind::Choice {
            options,
            default: options[0].id,
        },
    };
    NodeSpec {
        kind: NodeKind::Film,
        label: "Film",
        // A strip of film: its frame and the sprocket holes along both edges.
        icon: "M2.5 2h11v12h-11z M2.5 4.5h11 M2.5 11.5h11 M5.5 2v2.5 M8 2v2.5 M10.5 2v2.5 M5.5 11.5v2.5 M8 11.5v2.5 M10.5 11.5v2.5",
        version: 1,
        sections: leak(vec![
            Section {
                title: "Film",
                params: leak(vec![
                    // A new Film is a film: the first stock, not None.
                    ParamSpec {
                        key: "stock",
                        label: "Stock",
                        kind: ParamKind::Choice {
                            options: stocks,
                            default: film::stocks()[0].id.as_str(),
                        },
                    },
                    choice("format", "Format", formats),
                    // Not shown: set when Film is added, from the photo.
                    choice("input", "Input", &FILM_INPUT),
                ]),
            },
            Section {
                title: "Exposure",
                params: &FILM_EXPOSURE,
            },
            Section {
                title: "Halation",
                params: &FILM_HALATION,
            },
            Section {
                title: "Grain",
                params: &FILM_GRAIN,
            },
            Section {
                title: "Print",
                params: leak(vec![
                    checkbox("print", "Print", true),
                    choice("paper", "Paper", papers),
                    // "Exposure" under the Print title: "Print exposure" is longer than the label column.
                    slider("print_exposure", "Exposure", -3.0, 3.0, 0.1, 0.0),
                    slider("cyan", "Cyan", -20.0, 20.0, 0.5, 0.0),
                    slider("magenta", "Magenta", -20.0, 20.0, 0.5, 0.0),
                    slider("yellow", "Yellow", -20.0, 20.0, 0.5, 0.0),
                    slider("grade", "Grade", 0.0, 5.0, 0.5, 2.0),
                    slider("bloom", "Bloom", 0.0, 100.0, 1.0, 0.0),
                ]),
            },
        ]),
    }
});

/// Film exposure in stops over the scene (the print is balanced back to grey, so it moves
/// the scene along the film's curve rather than brightening it); Push/Pull in stops.
/// What the input is: scene light (a raw photo's), or display-referred (a JPEG's: the camera's
/// curve already in it, taken back before the film sees it).
static FILM_INPUT: [Choice; 2] = [
    Choice {
        id: "scene",
        label: "Scene light",
    },
    Choice {
        id: "display",
        label: "Display",
    },
];
static FILM_EXPOSURE: [ParamSpec; 2] = [
    slider("exposure", "Film exposure", -3.0, 3.0, 0.1, 0.0),
    slider("push", "Push/Pull", -2.0, 3.0, 1.0, 0.0),
];

/// 50: the stock's own strength (0 to twice it) and radius (half to twice it).
static FILM_HALATION: [ParamSpec; 3] = [
    checkbox("halation", "Halation", true),
    slider("halation_amount", "Amount", 0.0, 100.0, 1.0, 50.0),
    slider("halation_radius", "Radius", 0.0, 100.0, 1.0, 50.0),
];

/// 50: the stock's own grain; Colour 0 is monochrome grain, 100 independent per layer.
static FILM_GRAIN: [ParamSpec; 4] = [
    checkbox("grain", "Grain", true),
    slider("grain_amount", "Amount", 0.0, 100.0, 1.0, 50.0),
    slider("grain_size", "Size", 0.0, 100.0, 1.0, 50.0),
    slider("grain_colour", "Colour", 0.0, 100.0, 1.0, 50.0),
];

static LOOK: NodeSpec = NodeSpec {
    kind: NodeKind::Look,
    label: "Look",
    icon: "M2.5 13.5C7.5 13.5 8.5 2.5 13.5 2.5 M2 14.5h12",
    version: 1,
    sections: &[Section {
        title: "Tone curve",
        params: &[
            ParamSpec {
                key: "curve",
                label: "Curve",
                kind: ParamKind::Choice {
                    options: &[
                        Choice {
                            id: "sigmoid",
                            label: "Sigmoid",
                        },
                        Choice {
                            id: "none",
                            label: "None",
                        },
                    ],
                    default: "sigmoid",
                },
            },
            slider("contrast", "Contrast", -100.0, 100.0, 1.0, 0.0),
            slider("white", "White (EV)", 1.0, 10.0, 0.1, 3.2),
        ],
    }],
};

static BORDER: NodeSpec = NodeSpec {
    kind: NodeKind::Border,
    label: "Border",
    icon: "M2 2h12v12H2z M5 5h6v6H5z",
    // 2: a size per side (version 1: one width, even or per dimension; see `upgrade`).
    version: 2,
    sections: &[Section {
        title: "Border",
        params: &[
            ParamSpec {
                key: "preset",
                label: "Preset",
                kind: ParamKind::Choice {
                    options: &[
                        Choice {
                            id: "even",
                            label: "Even",
                        },
                        Choice {
                            id: "gallery",
                            label: "Gallery",
                        },
                        Choice {
                            id: "polaroid",
                            label: "Polaroid-ish",
                        },
                        Choice {
                            id: "custom",
                            label: "Custom",
                        },
                    ],
                    default: "even",
                },
            },
            slider("top", "Top %", 0.0, 30.0, 0.5, 2.5),
            slider("right", "Right %", 0.0, 30.0, 0.5, 2.5),
            slider("bottom", "Bottom %", 0.0, 30.0, 0.5, 2.5),
            slider("left", "Left %", 0.0, 30.0, 0.5, 2.5),
            checkbox("link", "Link all sides", true),
            ParamSpec {
                key: "colour",
                label: "Colour",
                kind: ParamKind::Choice {
                    options: &[
                        Choice {
                            id: "white",
                            label: "White",
                        },
                        Choice {
                            id: "warm",
                            label: "Warm white",
                        },
                        Choice {
                            id: "black",
                            label: "Black",
                        },
                    ],
                    default: "white",
                },
            },
            // What the sizes are a share of: the short side (always, for new borders), or for
            // borders from version 1 that weren't even, each side's own dimension.
            ParamSpec {
                key: "measure",
                label: "Sizes of",
                kind: ParamKind::Choice {
                    options: &[
                        Choice {
                            id: "short",
                            label: "Short side",
                        },
                        Choice {
                            id: "each",
                            label: "Each side",
                        },
                    ],
                    default: "short",
                },
            },
        ],
    }],
};

// ── Lightroom's tools (docs/PRODUCT.md) ─────────────────────────────────────────────────────

static WHITE_BALANCE: NodeSpec = NodeSpec {
    kind: NodeKind::WhiteBalance,
    label: "White Balance",
    // A thermometer.
    icon: "M8 2a1.5 1.5 0 0 1 1.5 1.5v6a3 3 0 1 1-3 0v-6A1.5 1.5 0 0 1 8 2z M8 8v3.5",
    version: 1,
    sections: &[Section {
        title: "White balance",
        params: &[
            slider("temperature", "Temperature", -100.0, 100.0, 1.0, 0.0),
            slider("tint", "Tint", -100.0, 100.0, 1.0, 0.0),
        ],
    }],
};

static VIBRANCE: NodeSpec = NodeSpec {
    kind: NodeKind::Vibrance,
    label: "Vibrance",
    // A drop.
    icon: "M8 2c2.6 3.3 4 5.4 4 7.5a4 4 0 0 1-8 0C4 7.4 5.4 5.3 8 2z",
    version: 1,
    sections: &[Section {
        title: "Presence",
        params: &[
            slider("vibrance", "Vibrance", -100.0, 100.0, 1.0, 0.0),
            slider("saturation", "Saturation", -100.0, 100.0, 1.0, 0.0),
        ],
    }],
};

/// The eight colour bands of the Colour Mixer and Black & White, in hue order.
pub const BANDS: [&str; 8] = [
    "red", "orange", "yellow", "green", "aqua", "blue", "purple", "magenta",
];

macro_rules! band_sliders {
    ($prefix:literal) => {
        &[
            slider(concat!($prefix, "red"), "Red", -100.0, 100.0, 1.0, 0.0),
            slider(
                concat!($prefix, "orange"),
                "Orange",
                -100.0,
                100.0,
                1.0,
                0.0,
            ),
            slider(
                concat!($prefix, "yellow"),
                "Yellow",
                -100.0,
                100.0,
                1.0,
                0.0,
            ),
            slider(concat!($prefix, "green"), "Green", -100.0, 100.0, 1.0, 0.0),
            slider(concat!($prefix, "aqua"), "Aqua", -100.0, 100.0, 1.0, 0.0),
            slider(concat!($prefix, "blue"), "Blue", -100.0, 100.0, 1.0, 0.0),
            slider(
                concat!($prefix, "purple"),
                "Purple",
                -100.0,
                100.0,
                1.0,
                0.0,
            ),
            slider(
                concat!($prefix, "magenta"),
                "Magenta",
                -100.0,
                100.0,
                1.0,
                0.0,
            ),
        ]
    };
}

static COLOUR_MIXER: NodeSpec = NodeSpec {
    kind: NodeKind::ColourMixer,
    label: "Colour Mixer",
    // Three overlapping circles.
    icon: "M8 2a3 3 0 1 1 0 6a3 3 0 1 1 0-6 M5.5 7a3 3 0 1 1 0 6a3 3 0 1 1 0-6 M10.5 7a3 3 0 1 1 0 6a3 3 0 1 1 0-6",
    version: 1,
    sections: &[
        Section {
            title: "Hue",
            params: band_sliders!("hue_"),
        },
        Section {
            title: "Saturation",
            params: band_sliders!("sat_"),
        },
        Section {
            title: "Luminance",
            params: band_sliders!("lum_"),
        },
    ],
};

static BLACK_WHITE: NodeSpec = NodeSpec {
    kind: NodeKind::BlackWhite,
    label: "Black & White",
    // A circle, half hatched.
    icon: "M8 2a6 6 0 1 1 0 12a6 6 0 1 1 0-12 M8 2v12 M8 5h4.9 M8 8h6 M8 11h4.9",
    version: 1,
    sections: &[Section {
        title: "Mix",
        params: band_sliders!(""),
    }],
};

static COLOUR_GRADING: NodeSpec = NodeSpec {
    kind: NodeKind::ColourGrading,
    label: "Colour Grading",
    // A colour wheel with its puck.
    icon: "M8 2a6 6 0 1 1 0 12a6 6 0 1 1 0-12 M10 4.8a1.2 1.2 0 1 1 0 2.4a1.2 1.2 0 1 1 0-2.4",
    version: 1,
    sections: &[
        Section {
            title: "Shadows",
            params: &[
                slider("shadows_hue", "Hue", 0.0, 360.0, 1.0, 220.0),
                slider("shadows_sat", "Saturation", 0.0, 100.0, 1.0, 0.0),
            ],
        },
        Section {
            title: "Midtones",
            params: &[
                slider("midtones_hue", "Hue", 0.0, 360.0, 1.0, 30.0),
                slider("midtones_sat", "Saturation", 0.0, 100.0, 1.0, 0.0),
            ],
        },
        Section {
            title: "Highlights",
            params: &[
                slider("highlights_hue", "Hue", 0.0, 360.0, 1.0, 45.0),
                slider("highlights_sat", "Saturation", 0.0, 100.0, 1.0, 0.0),
            ],
        },
        Section {
            title: "Blend",
            params: &[
                slider("balance", "Balance", -100.0, 100.0, 1.0, 0.0),
                slider("blending", "Blending", 0.0, 100.0, 1.0, 50.0),
            ],
        },
    ],
};

static VIGNETTE: NodeSpec = NodeSpec {
    kind: NodeKind::Vignette,
    label: "Vignette",
    // A frame with an ellipse in it.
    icon: "M2 3h12v10H2z M8 5c2.4 0 4 1.3 4 3s-1.6 3-4 3s-4-1.3-4-3s1.6-3 4-3z",
    version: 1,
    sections: &[Section {
        title: "Vignette",
        params: &[
            slider("amount", "Amount", -100.0, 100.0, 1.0, -25.0),
            slider("midpoint", "Midpoint", 0.0, 100.0, 1.0, 50.0),
            slider("roundness", "Roundness", -100.0, 100.0, 1.0, 0.0),
            slider("feather", "Feather", 0.0, 100.0, 1.0, 50.0),
            slider("highlights", "Highlights", 0.0, 100.0, 1.0, 0.0),
        ],
    }],
};

static SHARPEN: NodeSpec = NodeSpec {
    kind: NodeKind::Sharpen,
    label: "Sharpen",
    // A sharp point.
    icon: "M8 2.5l5.5 11h-11z M8 7v3.5",
    version: 1,
    sections: &[Section {
        title: "Sharpening",
        params: &[
            slider("amount", "Amount", 0.0, 150.0, 1.0, 40.0),
            slider("radius", "Radius", 0.5, 3.0, 0.1, 1.0),
            slider("masking", "Masking", 0.0, 100.0, 1.0, 0.0),
        ],
    }],
};

static BURN: NodeSpec = NodeSpec {
    kind: NodeKind::Burn,
    label: "Burn sky",
    icon: "M2 3h12 M2 6h12 M2 9h8 M2 12h4",
    version: 1,
    sections: &[
        Section {
            title: "Burn",
            params: &[slider("amount", "Amount", 0.0, 100.0, 1.0, 30.0)],
        },
        Section {
            title: "Mask",
            params: &[
                ParamSpec {
                    key: "shape",
                    label: "Shape",
                    kind: ParamKind::Choice {
                        options: &[
                            Choice {
                                id: "top",
                                label: "From top",
                            },
                            Choice {
                                id: "bottom",
                                label: "From bottom",
                            },
                            Choice {
                                id: "vignette",
                                label: "Vignette",
                            },
                        ],
                        default: "top",
                    },
                },
                slider("reach", "Reach %", 10.0, 100.0, 1.0, 42.0),
                slider("feather", "Feather", 0.0, 100.0, 1.0, 60.0),
            ],
        },
    ],
};

static CROP: NodeSpec = NodeSpec {
    kind: NodeKind::Crop,
    label: "Crop & Level",
    // Crop marks.
    icon: "M4 1.5v10.5h10.5 M1.5 4h10.5v10.5",
    // 2: a free (custom) aspect, the lock, and empty corners allowed (version 1 always kept
    // the crop inside the turned photo, with an aspect from the list).
    version: 2,
    sections: &[
        Section {
            title: "Straighten",
            params: &[slider("angle", "Angle", -45.0, 45.0, 0.1, 0.0)],
        },
        Section {
            title: "Crop",
            params: &[
                ParamSpec {
                    key: "aspect",
                    label: "Aspect",
                    kind: ParamKind::Choice {
                        options: &CROP_ASPECTS,
                        default: "original",
                    },
                },
                checkbox("lock", "Lock aspect", true),
                checkbox("constrain", "Auto-crop (no empty corners)", true),
                // Edited on the photo (hidden): the crop's size, as how many times smaller
                // than the largest of its aspect, its place within the room that leaves, and
                // a custom aspect's width over height.
                slider("zoom", "Zoom %", 100.0, 2000.0, 1.0, 100.0),
                slider("x", "Horizontal", -100.0, 100.0, 1.0, 0.0),
                slider("y", "Vertical", -100.0, 100.0, 1.0, 0.0),
                slider("ratio", "Ratio", 0.1, 10.0, 0.001, 1.0),
                // Where it can move: anywhere it fits in the photo, or (crops from version 1)
                // only within the largest frame of its aspect.
                ParamSpec {
                    key: "room",
                    label: "Room",
                    kind: ParamKind::Choice {
                        options: &[
                            Choice {
                                id: "photo",
                                label: "Photo",
                            },
                            Choice {
                                id: "max",
                                label: "Largest frame",
                            },
                        ],
                        default: "photo",
                    },
                },
            ],
        },
    ],
};

static TRANSFORM: NodeSpec = NodeSpec {
    kind: NodeKind::Transform,
    label: "Transform",
    // A frame in perspective.
    icon: "M4 2.5h8l2 11h-12z M8 2.5v11",
    version: 1,
    sections: &[
        Section {
            title: "Perspective",
            params: &[
                slider("vertical", "Vertical", -100.0, 100.0, 1.0, 0.0),
                slider("horizontal", "Horizontal", -100.0, 100.0, 1.0, 0.0),
            ],
        },
        Section {
            title: "Transform",
            params: &[
                slider("rotate", "Rotate", -10.0, 10.0, 0.1, 0.0),
                slider("aspect", "Aspect", -100.0, 100.0, 1.0, 0.0),
                factor("scale", "Scale %", 50.0, 150.0, 1.0, 100.0),
                slider("x", "X offset", -100.0, 100.0, 1.0, 0.0),
                slider("y", "Y offset", -100.0, 100.0, 1.0, 0.0),
            ],
        },
    ],
};

static LABEL: NodeSpec = NodeSpec {
    kind: NodeKind::Label,
    label: "Label",
    // A capital T.
    icon: "M3 3.5h10 M8 3.5v10 M6 13.5h4",
    version: 1,
    sections: &[
        Section {
            title: "Text",
            params: &[
                ParamSpec {
                    key: "text",
                    label: "Text",
                    kind: ParamKind::Text { default: "" },
                },
                ParamSpec {
                    key: "font",
                    label: "Font",
                    kind: ParamKind::Font {
                        default: "IBM Plex Sans",
                    },
                },
                slider("size", "Size %", 0.5, 20.0, 0.1, 3.0),
                ParamSpec {
                    key: "colour",
                    label: "Colour",
                    kind: ParamKind::Choice {
                        options: &[
                            Choice {
                                id: "white",
                                label: "White",
                            },
                            Choice {
                                id: "light",
                                label: "Light grey",
                            },
                            Choice {
                                id: "grey",
                                label: "Grey",
                            },
                            Choice {
                                id: "dark",
                                label: "Dark grey",
                            },
                            Choice {
                                id: "black",
                                label: "Black",
                            },
                        ],
                        default: "white",
                    },
                },
                slider("opacity", "Opacity", 0.0, 100.0, 1.0, 100.0),
            ],
        },
        Section {
            title: "Place",
            params: &[
                ParamSpec {
                    key: "anchor",
                    label: "Anchor",
                    kind: ParamKind::Choice {
                        options: &[
                            Choice {
                                id: "top_left",
                                label: "Top left",
                            },
                            Choice {
                                id: "top",
                                label: "Top",
                            },
                            Choice {
                                id: "top_right",
                                label: "Top right",
                            },
                            Choice {
                                id: "left",
                                label: "Left",
                            },
                            Choice {
                                id: "centre",
                                label: "Centre",
                            },
                            Choice {
                                id: "right",
                                label: "Right",
                            },
                            Choice {
                                id: "bottom_left",
                                label: "Bottom left",
                            },
                            Choice {
                                id: "bottom",
                                label: "Bottom",
                            },
                            Choice {
                                id: "bottom_right",
                                label: "Bottom right",
                            },
                        ],
                        default: "bottom_right",
                    },
                },
                slider("margin", "Margin %", 0.0, 20.0, 0.5, 3.0),
                checkbox("in_border", "In the border", false),
            ],
        },
    ],
};

static CLARITY: NodeSpec = NodeSpec {
    kind: NodeKind::Clarity,
    label: "Clarity",
    // A four-point star.
    icon: "M8 2l1.6 4.4L14 8l-4.4 1.6L8 14l-1.6-4.4L2 8l4.4-1.6z",
    version: 1,
    sections: &[Section {
        title: "Presence",
        params: &[
            slider("texture", "Texture", -100.0, 100.0, 1.0, 0.0),
            slider("clarity", "Clarity", -100.0, 100.0, 1.0, 0.0),
            slider("dehaze", "Dehaze", -100.0, 100.0, 1.0, 0.0),
        ],
    }],
};

static NOISE_REDUCTION: NodeSpec = NodeSpec {
    kind: NodeKind::NoiseReduction,
    label: "Noise Reduction",
    // A wave, smoothed.
    icon: "M2 9c1.5-3 3-3 4.5 0s3 3 4.5 0c.7-1.4 1.6-2 3-2",
    version: 1,
    sections: &[
        Section {
            title: "Luminance",
            params: &[
                slider("luminance", "Amount", 0.0, 100.0, 1.0, 0.0),
                slider("detail", "Detail", 0.0, 100.0, 1.0, 50.0),
            ],
        },
        Section {
            title: "Colour",
            params: &[slider("colour", "Amount", 0.0, 100.0, 1.0, 25.0)],
        },
    ],
};

static MASK_FILTER: NodeSpec = NodeSpec {
    kind: NodeKind::MaskFilter,
    label: "Mask Filter",
    // A shape and its soft halo.
    icon: "M5 8a3 3 0 1 0 6 0a3 3 0 1 0-6 0 M8 1.5v1.5 M8 13v1.5 M1.5 8H3 M13 8h1.5 M3.4 3.4l1 1 M11.6 11.6l1 1 M3.4 12.6l1-1 M11.6 4.4l1-1",
    version: 1,
    sections: &[Section {
        title: "Filter",
        params: &[
            slider("dilate", "Dilate px", -250.0, 250.0, 0.5, 0.0),
            slider("blur", "Blur px", 0.0, 250.0, 0.5, 0.0),
            checkbox("invert", "Invert", false),
        ],
    }],
};

static MASK_MERGE: NodeSpec = NodeSpec {
    kind: NodeKind::MaskMerge,
    label: "Merge",
    // Two overlapping shapes.
    icon: "M2 8a3.8 3.8 0 1 0 7.6 0a3.8 3.8 0 1 0-7.6 0 M6.4 8a3.8 3.8 0 1 0 7.6 0a3.8 3.8 0 1 0-7.6 0",
    version: 1,
    sections: &[Section {
        title: "Merge",
        params: &[
            ParamSpec {
                key: "operation",
                label: "Operation",
                kind: ParamKind::Choice {
                    options: &[
                        Choice {
                            id: "union",
                            label: "Union",
                        },
                        Choice {
                            id: "add",
                            label: "Add",
                        },
                        Choice {
                            id: "subtract",
                            label: "Subtract",
                        },
                        Choice {
                            id: "intersect",
                            label: "Intersect",
                        },
                        Choice {
                            id: "multiply",
                            label: "Multiply",
                        },
                        Choice {
                            id: "difference",
                            label: "Difference",
                        },
                    ],
                    default: "union",
                },
            },
            slider("mix", "Mix", 0.0, 100.0, 1.0, 100.0),
        ],
    }],
};

static BLEND: NodeSpec = NodeSpec {
    kind: NodeKind::Blend,
    label: "Blend",
    // Two lines joining into one.
    icon: "M4 2v3.5c0 2.5 4 2.5 4 5V14 M12 2v3.5c0 2.5-4 2.5-4 5",
    version: 1,
    sections: &[Section {
        title: "Blend",
        // 0: the column only, 100: the branch only.
        params: &[slider("mix", "Mix", 0.0, 100.0, 1.0, 50.0)],
    }],
};

static SWITCH: NodeSpec = NodeSpec {
    kind: NodeKind::Switch,
    label: "Switch",
    // Two inputs, the output joined to one of them.
    icon: "M4 2v2.5 M12 2v2.5 M8 14v-4.5 M8 9.5L4 4.5",
    version: 1,
    sections: &[Section {
        title: "Switch",
        params: &[ParamSpec {
            key: "input",
            label: "Show",
            kind: ParamKind::Choice {
                options: &[
                    Choice {
                        id: "column",
                        label: "This column",
                    },
                    Choice {
                        id: "branch",
                        label: "Branch",
                    },
                ],
                default: "column",
            },
        }],
    }],
};

static PRESET: NodeSpec = NodeSpec {
    kind: NodeKind::Preset,
    label: "Preset",
    // Stacked layers: a whole edit in one.
    icon: "M8 2.5l5.5 2.8L8 8.1L2.5 5.3z M2.5 8.2L8 11l5.5-2.8 M2.5 11L8 13.8l5.5-2.8",
    version: 1,
    // Its preset is the node's own (`Node::preset`), chosen in a picker; Mix only.
    sections: &[],
};

static REFORMAT: NodeSpec = NodeSpec {
    kind: NodeKind::Reformat,
    label: "Reformat",
    // A frame with an arrow out of its corner.
    icon: "M2 4.5h9v9H2z M7 9l6.5-6.5 M9.5 2.5h4v4",
    version: 1,
    sections: &[
        Section {
            title: "Format",
            params: &[
                ParamSpec {
                    key: "preset",
                    label: "Preset",
                    kind: ParamKind::Choice {
                        options: &[
                            Choice {
                                id: "custom",
                                label: "Custom",
                            },
                            Choice {
                                id: "instagram_portrait",
                                label: "Instagram 4:5",
                            },
                            Choice {
                                id: "instagram_square",
                                label: "Instagram 1:1",
                            },
                            Choice {
                                id: "instagram_landscape",
                                label: "Instagram 1.91:1",
                            },
                            Choice {
                                id: "story",
                                label: "Story, Reels 9:16",
                            },
                            Choice {
                                id: "facebook",
                                label: "Facebook",
                            },
                            Choice {
                                id: "x",
                                label: "X 16:9",
                            },
                            Choice {
                                id: "pinterest",
                                label: "Pinterest 2:3",
                            },
                            Choice {
                                id: "uhd",
                                label: "4K UHD",
                            },
                            Choice {
                                id: "full_hd",
                                label: "Full HD",
                            },
                            Choice {
                                id: "a4",
                                label: "A4, 300 dpi",
                            },
                            Choice {
                                id: "print_8x10",
                                label: "8 × 10 in, 300 dpi",
                            },
                        ],
                        default: "custom",
                    },
                },
                ParamSpec {
                    key: "aspect",
                    label: "Aspect",
                    kind: ParamKind::Choice {
                        options: &ASPECTS,
                        default: "original",
                    },
                },
                slider("long_edge", "Long edge", 64.0, 12000.0, 1.0, 2048.0),
            ],
        },
        Section {
            title: "Fit",
            params: &[
                ParamSpec {
                    key: "fit",
                    label: "Fit",
                    kind: ParamKind::Choice {
                        options: &[
                            Choice {
                                id: "crop",
                                label: "Crop to fill",
                            },
                            Choice {
                                id: "pad",
                                label: "Pad",
                            },
                        ],
                        default: "crop",
                    },
                },
                ParamSpec {
                    key: "colour",
                    label: "Colour",
                    kind: ParamKind::Choice {
                        options: &[
                            Choice {
                                id: "white",
                                label: "White",
                            },
                            Choice {
                                id: "black",
                                label: "Black",
                            },
                        ],
                        default: "white",
                    },
                },
                slider("x", "Horizontal", -100.0, 100.0, 1.0, 0.0),
                slider("y", "Vertical", -100.0, 100.0, 1.0, 0.0),
            ],
        },
    ],
};

static GRADE: NodeSpec = NodeSpec {
    kind: NodeKind::Grade,
    label: "Grade",
    // Levels: three sliders.
    icon: "M2 4h12 M2 8h12 M2 12h12 M5 2.5v3 M10.5 6.5v3 M7 10.5v3",
    version: 1,
    sections: &[
        Section {
            title: "Range",
            params: &[
                factor("blackpoint", "Blackpoint", -1.0, 1.0, 0.001, 0.0),
                factor("whitepoint", "Whitepoint", 0.0, 4.0, 0.001, 1.0),
            ],
        },
        Section {
            title: "Grade",
            params: &[
                factor("lift", "Lift", -1.0, 1.0, 0.001, 0.0),
                factor("gain", "Gain", 0.0, 4.0, 0.001, 1.0),
                factor("multiply", "Multiply", 0.0, 4.0, 0.001, 1.0),
                factor("offset", "Offset", -1.0, 1.0, 0.001, 0.0),
                factor("gamma", "Gamma", 0.2, 5.0, 0.001, 1.0),
                checkbox("black_clamp", "Black clamp", true),
                checkbox("white_clamp", "White clamp", false),
            ],
        },
    ],
};

/// Colour Correct's settings for one range (its keys start with the range's name).
macro_rules! correct_range {
    ($range:literal) => {
        &[
            factor(
                concat!($range, "_saturation"),
                "Saturation",
                0.0,
                4.0,
                0.001,
                1.0,
            ),
            factor(
                concat!($range, "_contrast"),
                "Contrast",
                0.0,
                4.0,
                0.001,
                1.0,
            ),
            factor(concat!($range, "_gamma"), "Gamma", 0.2, 5.0, 0.001, 1.0),
            factor(concat!($range, "_gain"), "Gain", 0.0, 4.0, 0.001, 1.0),
            factor(concat!($range, "_offset"), "Offset", -1.0, 1.0, 0.001, 0.0),
        ]
    };
}

static COLOUR_CORRECT: NodeSpec = NodeSpec {
    kind: NodeKind::ColourCorrect,
    label: "Colour Correct",
    // Three overlapping lights.
    icon: "M3 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0 M7 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0 M5 9.5a3 3 0 1 0 6 0a3 3 0 1 0-6 0",
    version: 1,
    sections: &[
        Section {
            title: "Master",
            params: correct_range!("master"),
        },
        Section {
            title: "Shadows",
            params: correct_range!("shadows"),
        },
        Section {
            title: "Midtones",
            params: correct_range!("midtones"),
        },
        Section {
            title: "Highlights",
            params: correct_range!("highlights"),
        },
    ],
};

static TONE_CURVE: NodeSpec = NodeSpec {
    kind: NodeKind::ToneCurve,
    label: "Tone Curve",
    // A curve in its graph.
    icon: "M2.5 13.5C5 13.5 6 8 8 8s3-5.5 5.5-5.5 M2 2v12h12",
    version: 1,
    sections: &[Section {
        title: "Point Curve",
        params: &[ParamSpec {
            key: "points",
            label: "Luma",
            kind: ParamKind::Curve,
        }],
    }],
};

// ── Masks ───────────────────────────────────────────────────────────────────────────────────

const INVERT: ParamSpec = ParamSpec {
    key: "invert",
    label: "Invert",
    kind: ParamKind::Bool { default: false },
};

static LINEAR_MASK: NodeSpec = NodeSpec {
    kind: NodeKind::LinearMask,
    label: "Linear Gradient",
    // A frame with a soft horizon.
    icon: "M2 2h12v12H2z M2 6h12 M2 8.5h12",
    version: 1,
    sections: &[Section {
        title: "Gradient",
        params: &[
            slider("angle", "Angle", -180.0, 180.0, 1.0, 0.0),
            slider("position", "Position %", 0.0, 100.0, 1.0, 40.0),
            slider("feather", "Feather", 0.0, 100.0, 1.0, 30.0),
            INVERT,
        ],
    }],
};

static RADIAL_MASK: NodeSpec = NodeSpec {
    kind: NodeKind::RadialMask,
    label: "Radial Gradient",
    // An ellipse in an ellipse.
    icon: "M8 2.5c3.3 0 6 2.5 6 5.5s-2.7 5.5-6 5.5s-6-2.5-6-5.5s2.7-5.5 6-5.5z M8 6c1.4 0 2.5.9 2.5 2s-1.1 2-2.5 2s-2.5-.9-2.5-2s1.1-2 2.5-2z",
    version: 1,
    sections: &[Section {
        title: "Ellipse",
        params: &[
            slider("x", "Centre X %", 0.0, 100.0, 1.0, 50.0),
            slider("y", "Centre Y %", 0.0, 100.0, 1.0, 50.0),
            slider("width", "Width %", 1.0, 150.0, 1.0, 60.0),
            slider("height", "Height %", 1.0, 150.0, 1.0, 60.0),
            slider("feather", "Feather", 0.0, 100.0, 1.0, 50.0),
            INVERT,
        ],
    }],
};

static LUMINANCE_MASK: NodeSpec = NodeSpec {
    kind: NodeKind::LuminanceMask,
    label: "Luminance Range",
    // A rising sun.
    icon: "M2 12.5h12 M4.5 12.5a3.5 3.5 0 0 1 7 0 M8 3.5v2 M3.8 5.8l1.3 1.3 M12.2 5.8l-1.3 1.3",
    version: 1,
    sections: &[Section {
        title: "Range",
        params: &[
            slider("low", "Low", 0.0, 100.0, 1.0, 50.0),
            slider("high", "High", 0.0, 100.0, 1.0, 100.0),
            slider("smoothness", "Smoothness", 0.0, 100.0, 1.0, 30.0),
            INVERT,
        ],
    }],
};

static COLOUR_RANGE_MASK: NodeSpec = NodeSpec {
    kind: NodeKind::ColourRangeMask,
    label: "Colour Range",
    // A colour wheel with one slice taken.
    icon: "M8 2a6 6 0 1 0 6 6H8z M10 1.5a4.5 4.5 0 0 1 4.5 4.5H10z",
    version: 1,
    sections: &[Section {
        title: "Range",
        params: &[
            slider("hue", "Hue", 0.0, 360.0, 1.0, 210.0),
            slider("range", "Range ±", 1.0, 180.0, 1.0, 30.0),
            slider("saturation", "Min saturation", 0.0, 100.0, 1.0, 10.0),
            slider("smoothness", "Smoothness", 0.0, 100.0, 1.0, 30.0),
            INVERT,
        ],
    }],
};

static BEZIER_MASK: NodeSpec = NodeSpec {
    kind: NodeKind::BezierMask,
    label: "Bezier Mask",
    // A pen nib on a curve.
    icon: "M2 13C4 6 8 4 14 3 M2.5 13.5h.01 M13.5 2.5h.01 M5 8.5l3 3",
    version: 1,
    sections: &[Section {
        title: "Shape",
        params: &[slider("feather", "Feather", 0.0, 100.0, 1.0, 10.0), INVERT],
    }],
};

static PAINT_MASK: NodeSpec = NodeSpec {
    kind: NodeKind::PaintMask,
    label: "Paint Mask",
    // A brush.
    icon: "M13.5 2.5l-6 6 M7.5 8.5c-1.5-.5-3 .5-3 2c0 1.5-1 2.5-2 3c2.5.5 5 0 5.5-2.5z",
    version: 1,
    sections: &[
        Section {
            title: "Brush",
            params: &[
                slider("size", "Size", 1.0, 100.0, 1.0, 10.0),
                slider("hardness", "Hardness", 0.0, 100.0, 1.0, 50.0),
                slider("opacity", "Opacity", 1.0, 100.0, 1.0, 100.0),
                ParamSpec {
                    key: "erase",
                    label: "Erase (or hold Alt)",
                    kind: ParamKind::Bool { default: false },
                },
            ],
        },
        Section {
            title: "Mask",
            params: &[INVERT],
        },
    ],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reformat_presets_and_sizes() {
        let k = NodeKind::Reformat;
        let ParamKind::Choice { options, .. } = &k.spec().param("preset").unwrap().kind else {
            panic!("preset is a choice");
        };
        // Every preset but Custom has a size, and every size a preset.
        assert_eq!(options.len(), FORMATS.len() + 1);
        for (id, _) in FORMATS {
            assert!(options.iter().any(|o| o.id == id), "{id}");
        }
        let with = |values: &[(&str, Value)]| {
            let mut p = Params::defaults(k);
            for (key, v) in values {
                p.0.insert(key.to_string(), v.clone());
            }
            p
        };
        // Instagram portrait from a 3:2 landscape photo: cropped to fill, centred.
        let g = reformat_geometry(
            &with(&[("preset", "instagram_portrait".into())]),
            (6000, 4000),
        );
        assert_eq!(g.size, (1080, 1350));
        assert!((g.scale - 1350.0 / 4000.0).abs() < 1e-12);
        assert!((g.offset.0 - (1080.0 - 6000.0 * g.scale) / 2.0).abs() < 1e-9);
        assert_eq!(g.offset.1, 0.0);
        // Padded instead, pushed to the top.
        let g = reformat_geometry(
            &with(&[
                ("preset", "instagram_portrait".into()),
                ("fit", "pad".into()),
                ("y", (-100.0).into()),
            ]),
            (6000, 4000),
        );
        assert!((g.scale - 1080.0 / 6000.0).abs() < 1e-12);
        assert_eq!(g.offset, (0.0, 0.0));
        // Custom: a long edge at the photo's aspect, or another aspect.
        let g = reformat_geometry(&with(&[("long_edge", 1600.0.into())]), (3000, 2000));
        assert_eq!(g.size, (1600, 1067));
        let g = reformat_geometry(
            &with(&[("long_edge", 1600.0.into()), ("aspect", "16:10".into())]),
            (2000, 3000),
        );
        assert_eq!(g.size, (1600, 1000));
        assert_eq!(aspect_ratio("1.91:1"), Some(1.91));
        assert_eq!(aspect_ratio("original"), None);
        // Facebook: the long edge at the photo's own aspect.
        let g = reformat_geometry(&with(&[("preset", "facebook".into())]), (4000, 6000));
        assert_eq!(g.size, (1365, 2048));
        // Hidden settings.
        let p = with(&[("preset", "uhd".into())]);
        assert!(!k.shows(&p, "long_edge") && !k.shows(&p, "colour") && k.shows(&p, "fit"));
        assert!(k.shows(&with(&[("fit", "pad".into())]), "colour"));
    }

    #[test]
    fn kinds_listed_once() {
        for kind in NodeKind::ALL {
            assert_eq!(kind.spec().kind, kind);
            // Blend and Switch come from merging a branch, not from a menu; a Preset node from
            // the presets' picker (Add node › Preset…).
            let menus = NodeKind::ADDABLE.contains(&kind) as u32
                + kind.is_mask() as u32
                + kind.joins() as u32
                + (kind == NodeKind::Preset) as u32;
            assert_eq!(menus, 1, "{kind:?} is in exactly one menu");
        }
        assert_eq!(
            serde_json::to_string(&NodeKind::WhiteBalance).unwrap(),
            "\"white_balance\""
        );
        assert_eq!(serde_json::to_string(&NodeKind::Lens).unwrap(), "\"lens\"");
    }

    #[test]
    fn defaults_are_complete_and_valid() {
        for kind in NodeKind::ALL {
            let defaults = Params::defaults(kind);
            assert_eq!(defaults.complete(kind).unwrap(), defaults, "{kind:?}");
            for p in kind.spec().params() {
                assert!(defaults.get(p.key).is_some(), "{kind:?}.{}", p.key);
            }
        }
    }

    #[test]
    fn complete_fills_clamps_and_rejects() {
        let p = Params::with(&[("ev", 5.0.into())])
            .complete(NodeKind::Exposure)
            .unwrap();
        assert_eq!(p.float(NodeKind::Exposure, "ev"), 3.0);
        assert_eq!(p.float(NodeKind::Exposure, "whites"), 0.0);
        assert!(
            Params::with(&[("gamma", 1.0.into())])
                .complete(NodeKind::Exposure)
                .is_err()
        );
        assert!(
            Params::with(&[("ev", true.into())])
                .complete(NodeKind::Exposure)
                .is_err()
        );
        assert!(
            Params::with(&[("response", "sepia".into())])
                .complete(NodeKind::Contrast)
                .is_err()
        );
        assert!(
            Params::with(&[("ev", f64::NAN.into())])
                .complete(NodeKind::Exposure)
                .is_err()
        );
    }

    #[test]
    fn crop_fits_inside_the_turned_photo() {
        let size = (4000, 3000);
        // At rest: the whole photo.
        let id = Params::defaults(NodeKind::Crop);
        assert_eq!(crop_geometry(&id, size).size, size);
        let g = NodeKind::Crop.geometry(&id, size).unwrap();
        let p = g.apply((123.5, 456.5));
        assert!(
            (p.0 - 123.5).abs() < 1e-9 && (p.1 - 456.5).abs() < 1e-9,
            "{p:?}"
        );
        // Turned 10°, square: every corner of the crop lands inside the photo.
        let p = Params::with(&[("angle", 10.0.into()), ("aspect", "1:1".into())])
            .complete(NodeKind::Crop)
            .unwrap();
        let c = crop_geometry(&p, size);
        assert_eq!(c.size.0, c.size.1);
        let back = NodeKind::Crop.geometry(&p, size).unwrap().invert().unwrap();
        for corner in [(0.0, 0.0), (c.size.0 as f64, 0.0), (0.0, c.size.1 as f64)] {
            let q = back.apply(corner);
            assert!(
                q.0 >= -1.0 && q.0 <= 4001.0 && q.1 >= -1.0 && q.1 <= 3001.0,
                "{q:?}"
            );
        }
        // Moved to the far right at 200%: still inside.
        let p = Params::with(&[("zoom", 200.0.into()), ("x", 100.0.into())])
            .complete(NodeKind::Crop)
            .unwrap();
        let back = NodeKind::Crop.geometry(&p, size).unwrap().invert().unwrap();
        let right = back.apply((2000.0, 750.0));
        assert!((right.0 - 4000.0).abs() < 1.0, "{right:?}");
    }

    #[test]
    fn curves_are_checked_and_tidied() {
        let spec = NodeKind::ToneCurve.spec().param("points").unwrap();
        let tidy = spec
            .check(&Value::Points(vec![[0.7, 0.9], [0.1, 0.0], [0.4, 0.5]]))
            .unwrap();
        assert_eq!(
            tidy,
            Value::Points(vec![[0.0, 0.0], [0.4, 0.5], [1.0, 0.9]])
        );
        assert!(spec.check(&Value::Points(vec![[0.5, 0.5]])).is_err());
        assert!(spec.check(&Value::Float(1.0)).is_err());
        assert_eq!(
            Params::defaults(NodeKind::ToneCurve).points(NodeKind::ToneCurve, "points"),
            vec![[0.0, 0.0], [1.0, 1.0]]
        );
    }

    /// A node as an older build saved it.
    fn saved(kind: NodeKind, version: u32, params: &[(&str, Value)]) -> crate::Graph {
        crate::Graph::from_nodes(vec![crate::Node {
            id: crate::NodeId(1),
            kind,
            version,
            enabled: true,
            input: None,
            masks: Vec::new(),
            second: None,
            branch: false,
            params: Params::with(params),
            shape: None,
            name: None,
            preset: None,
        }])
        .unwrap()
    }

    #[test]
    fn older_borders_and_crops_upgrade_exactly() {
        // Border 1, not even: 4 % of each side's own dimension.
        let g = saved(
            NodeKind::Border,
            1,
            &[
                ("width", 4.0.into()),
                ("even", false.into()),
                ("colour", "black".into()),
            ],
        );
        let n = &g.nodes()[0];
        assert_eq!(n.version, 2);
        assert_eq!(border_widths(&n.params, (4000, 5000)), [160, 200, 160, 200]);
        assert_eq!(n.params.choice(NodeKind::Border, "colour"), "black");
        assert!(
            NodeKind::Border.shows(&n.params, "measure"),
            "the old way shows"
        );
        // Even (the default then): a share of the short side, as now.
        let g = saved(NodeKind::Border, 1, &[("width", 3.0.into())]);
        let n = &g.nodes()[0];
        assert_eq!(border_widths(&n.params, (4000, 5000)), [120; 4]);
        assert_eq!(n.params.choice(NodeKind::Border, "preset"), "even");
        assert!(!NodeKind::Border.shows(&n.params, "measure"));
        // Crop 1: the same frame (always inside the turned photo, the aspect from the list).
        let v1 = [
            ("angle", 5.0.into()),
            ("aspect", "4:5".into()),
            ("zoom", 150.0.into()),
            ("x", 20.0.into()),
            ("y", (-10.0).into()),
        ];
        let g = saved(NodeKind::Crop, 1, &v1);
        let n = &g.nodes()[0];
        assert_eq!(n.version, 2);
        let got = crop_geometry(&n.params, (3000, 2000));
        // Version 1's formula.
        let (w, h, r, a) = (3000.0f64, 2000.0f64, 0.8f64, 5.0f64.to_radians());
        let most = (w / (r * a.cos() + a.sin())).min(h / (r * a.sin() + a.cos()));
        let (cw, ch) = (r * most / 1.5, most / 1.5);
        assert_eq!(got.size, (cw.round() as u32, ch.round() as u32));
        assert!((got.offset.0 - 0.2 * (r * most - cw) / 2.0).abs() < 1e-9);
        assert!((got.offset.1 + 0.1 * (most - ch) / 2.0).abs() < 1e-9);
        // Nothing reads a version it doesn't know.
        assert!(NodeKind::Exposure.upgrade(0, &Params::default()).is_err());
    }

    #[test]
    fn border_presets_and_linked_sides() {
        let p = Params::defaults(NodeKind::Border);
        let side = |f: &[(&str, Value)], k: &str| {
            f.iter().find(|(key, _)| *key == k).map(|(_, v)| v.clone())
        };
        let gallery = NodeKind::Border.follow_ups(&p, "preset", &"gallery".into());
        assert_eq!(side(&gallery, "bottom"), Some(Value::Float(9.0)));
        assert_eq!(side(&gallery, "top"), Some(Value::Float(6.0)));
        // Linked (the default): one side moves them all, and that is Even.
        let linked = NodeKind::Border.follow_ups(&p, "left", &Value::Float(5.0));
        assert_eq!(side(&linked, "right"), Some(Value::Float(5.0)));
        assert_eq!(side(&linked, "preset"), Some("even".into()));
        // Unlinked: only that side; Custom.
        let mut free = p.clone();
        free.insert("link".into(), false.into());
        let one = NodeKind::Border.follow_ups(&free, "bottom", &Value::Float(12.0));
        assert_eq!(side(&one, "top"), None);
        assert_eq!(side(&one, "preset"), Some("custom".into()));
        assert!(
            NodeKind::Border
                .follow_ups(&p, "colour", &"black".into())
                .is_empty()
        );
    }

    #[test]
    fn crop_settings_invert_the_geometry() {
        let input = (3000, 2000);
        for (constrain, angle) in [(true, 0.0), (true, 7.0), (false, -12.0)] {
            let base = Params::with(&[
                ("constrain", constrain.into()),
                ("angle", angle.into()),
                ("aspect", "4:5".into()),
            ])
            .complete(NodeKind::Crop)
            .unwrap();
            let a = angle.to_radians();
            let most = crop_most(0.8, a, constrain, input);
            // A frame that fits: back to the same frame.
            let (h, off) = (most * 0.6, (most * 0.05, -most * 0.1));
            let (zoom, x, y) = crop_settings(&base, input, off, h);
            let mut p = base.clone();
            p.insert("zoom".into(), zoom.into());
            p.insert("x".into(), x.into());
            p.insert("y".into(), y.into());
            let g = crop_geometry(&p, input);
            assert!((g.size.1 as f64 - h).abs() <= 1.0, "{constrain} {angle}");
            assert!((g.offset.0 - off.0).abs() < 1e-6 && (g.offset.1 - off.1).abs() < 1e-6);
            // Too large: the largest (level, narrower than the photo, it can still slide to
            // its edge; turned, its corners touch the photo's).
            let (zoom, _, y) = crop_settings(&base, input, (most, 0.0), most * 2.0);
            assert_eq!(zoom, 100.0);
            assert_eq!(y, 0.0, "as tall as it can be: no room up or down");
            // Pushed past the edge: against it.
            let (_, x, _) = crop_settings(&base, input, (3.0 * most, 0.0), most / 2.0);
            assert_eq!(x, 100.0);
        }
    }

    #[test]
    fn a_frame_reaches_the_photo_edge_and_never_leaves_it() {
        // A portrait crop on a landscape photo can go all the way to its left edge.
        let input = (3000, 2000);
        let p = Params::with(&[
            ("aspect", "3:4".into()),
            ("zoom", 200.0.into()),
            ("x", (-100.0).into()),
        ])
        .complete(NodeKind::Crop)
        .unwrap();
        let g = crop_geometry(&p, input);
        assert_eq!(g.size, (750, 1000));
        assert!(
            (g.offset.0 + (3000.0 - 750.0) / 2.0).abs() < 1e-6,
            "{:?}",
            g.offset
        );
        // Turned, pushed into a corner both ways: every corner still inside the photo.
        for angle in [3.0, -9.0, 20.0] {
            let mut q = p.clone();
            q.insert("angle".into(), angle.into());
            q.insert("x".into(), 100.0.into());
            q.insert("y".into(), (-100.0).into());
            let g = crop_geometry(&q, input);
            let geometry = NodeKind::Crop
                .geometry(&q, input)
                .unwrap()
                .invert()
                .unwrap();
            for (x, y) in [
                (0.0, 0.0),
                (g.size.0 as f64, 0.0),
                (0.0, g.size.1 as f64),
                (g.size.0 as f64, g.size.1 as f64),
            ] {
                let (px, py) = geometry.apply((x, y));
                assert!(
                    (-1.0..=3001.0).contains(&px) && (-1.0..=2001.0).contains(&py),
                    "{angle}: corner ({x}, {y}) at ({px}, {py})"
                );
            }
        }
        // Version 1 crops keep their room (inside the largest frame).
        let mut old = p.clone();
        old.insert("room".into(), "max".into());
        let g = crop_geometry(&old, input);
        assert!((g.offset.0 + (1500.0 - 750.0) / 2.0).abs() < 1e-6);
    }

    #[test]
    fn transform_warps_about_the_middle() {
        let params =
            |values: &[(&str, Value)]| Params::with(values).complete(NodeKind::Transform).unwrap();
        let apply = |m: [[f64; 3]; 3], (x, y): (f64, f64)| {
            let w = m[2][0] * x + m[2][1] * y + m[2][2];
            (
                (m[0][0] * x + m[0][1] * y + m[0][2]) / w,
                (m[1][0] * x + m[1][1] * y + m[1][2]) / w,
            )
        };
        let size = (3000, 2000);
        // At rest: nothing moves, and it changes nothing.
        let rest = params(&[]);
        assert!(NodeKind::Transform.is_neutral(&rest));
        assert_eq!(
            apply(transform_matrix(&rest, size, true), (10.0, 20.0)),
            (10.0, 20.0)
        );
        // Vertical: the top widens, the bottom narrows, the middle stays.
        let v = transform_matrix(&params(&[("vertical", 50.0.into())]), size, true);
        let middle = apply(v, (1500.0, 1000.0));
        assert!((middle.0 - 1500.0).abs() < 1e-9 && (middle.1 - 1000.0).abs() < 1e-9);
        let top = (apply(v, (3000.0, 0.0)).0 - apply(v, (0.0, 0.0)).0).abs();
        let bottom = (apply(v, (3000.0, 2000.0)).0 - apply(v, (0.0, 2000.0)).0).abs();
        assert!(top > 3000.0 && bottom < 3000.0, "{top} {bottom}");
        // Offset: +100 X moves it half the width.
        let x = transform_matrix(&params(&[("x", 100.0.into())]), size, true);
        assert!((apply(x, (1500.0, 1000.0)).0 - 3000.0).abs() < 1e-9);
        // The inverse undoes it.
        let all = params(&[
            ("vertical", 30.0.into()),
            ("horizontal", (-20.0).into()),
            ("rotate", 4.0.into()),
            ("aspect", 25.0.into()),
            ("scale", 110.0.into()),
        ]);
        let m = transform_matrix(&all, size, true);
        let back = apply(invert3(m).unwrap(), apply(m, (700.0, 300.0)));
        assert!((back.0 - 700.0).abs() < 1e-6 && (back.1 - 300.0).abs() < 1e-6);
        assert!(!NodeKind::Transform.maskable());
    }

    #[test]
    fn labels_keep_their_text_and_find_the_border_they_sit_in() {
        // Text is a plain string in the file, and reads back as text.
        let p = Params::with(&[("text", "Southbank, 2026".into())])
            .complete(NodeKind::Label)
            .unwrap();
        assert_eq!(p.text(NodeKind::Label, "text"), "Southbank, 2026");
        assert_eq!(p.get("text"), Some(&Value::Text("Southbank, 2026".into())));
        let json = serde_json::to_string(&p).unwrap();
        let back: Params = serde_json::from_str(&json).unwrap();
        assert_eq!(back.complete(NodeKind::Label).unwrap(), p);
        assert_eq!(p.text(NodeKind::Label, "font"), "IBM Plex Sans");
        // Empty, or see-through: it changes nothing.
        assert!(NodeKind::Label.is_neutral(&Params::defaults(NodeKind::Label)));
        assert!(!NodeKind::Label.is_neutral(&p));
        // A Border's sides, worked back from the image it made.
        for (sides, input) in [
            ([2.0, 3.0, 4.0, 15.0], (3000, 2000)),
            ([5.0; 4], (2000, 3000)),
        ] {
            let b = Params::with(&[
                ("left", sides[0].into()),
                ("top", sides[1].into()),
                ("right", sides[2].into()),
                ("bottom", sides[3].into()),
            ])
            .complete(NodeKind::Border)
            .unwrap();
            let out = NodeKind::Border.output_size(&b, input);
            let (want, got) = (border_widths(&b, input), border_widths_of(&b, out));
            for i in 0..4 {
                assert!(want[i].abs_diff(got[i]) <= 1, "{want:?} {got:?}");
            }
        }
    }

    #[test]
    fn mix_is_on_every_node_that_keeps_the_size() {
        for kind in NodeKind::ALL {
            let expected = !kind.is_mask()
                && !matches!(
                    kind,
                    NodeKind::Crop
                        | NodeKind::Border
                        | NodeKind::Reformat
                        | NodeKind::Blend
                        | NodeKind::Switch
                );
            assert_eq!(kind.mixable(), expected, "{kind:?}");
            if expected {
                assert_eq!(Params::defaults(kind).float(kind, "mix"), 100.0, "{kind:?}");
            }
        }
        // Not on Crop (it changes the size).
        assert!(NodeKind::Crop.spec().param("mix").is_none());
        // Defaults complete it to 100; a file without it loads at 100.
        let p = Params::with(&[("ev", 0.5.into())])
            .complete(NodeKind::Exposure)
            .unwrap();
        assert_eq!(p.float(NodeKind::Exposure, "mix"), 100.0);
        // At 0 a node changes nothing; Blend's Mix is its own (50).
        let off = Params::with(&[("ev", 0.5.into()), ("mix", 0.0.into())])
            .complete(NodeKind::Exposure)
            .unwrap();
        assert!(NodeKind::Exposure.is_neutral(&off));
        assert_eq!(
            Params::defaults(NodeKind::Blend).float(NodeKind::Blend, "mix"),
            50.0
        );
    }

    #[test]
    fn crops_without_auto_crop_reach_the_corners() {
        let params = |constrain: bool, angle: f64| {
            Params::with(&[("constrain", constrain.into()), ("angle", angle.into())])
                .complete(NodeKind::Crop)
                .unwrap()
        };
        // Level, both are the whole photo.
        assert_eq!(
            crop_geometry(&params(true, 0.0), (3000, 2000)).size,
            (3000, 2000)
        );
        assert_eq!(
            crop_geometry(&params(false, 0.0), (3000, 2000)).size,
            (3000, 2000)
        );
        // Turned, Auto-crop shrinks inside the photo; without, the frame takes the turned
        // photo's whole bounding box (aspect kept).
        let inside = crop_geometry(&params(true, 10.0), (3000, 2000)).size;
        let around = crop_geometry(&params(false, 10.0), (3000, 2000)).size;
        assert!(inside.0 < 3000 && around.0 > 3000, "{inside:?} {around:?}");
        // A custom aspect is its ratio.
        let custom = Params::with(&[("aspect", "custom".into()), ("ratio", 2.0.into())])
            .complete(NodeKind::Crop)
            .unwrap();
        assert_eq!(crop_geometry(&custom, (3000, 2000)).size, (3000, 1500));
        assert!(!NodeKind::Crop.shows(&custom, "zoom"));
    }

    #[test]
    fn border_output_size() {
        let even = Params::defaults(NodeKind::Border); // 2.5 % of the short side, each side
        // 2.5 % of the 4000 px short edge = 100 px on every side.
        assert_eq!(
            NodeKind::Border.output_size(&even, (4000, 5000)),
            (4200, 5200)
        );
        // Per side: 1 % left, 2 top, 3 right, 10 bottom, of the short side.
        let sides = Params::with(&[
            ("left", 1.0.into()),
            ("top", 2.0.into()),
            ("right", 3.0.into()),
            ("bottom", 10.0.into()),
        ])
        .complete(NodeKind::Border)
        .unwrap();
        assert_eq!(border_widths(&sides, (4000, 5000)), [40, 80, 120, 400]);
        assert_eq!(
            NodeKind::Border.output_size(&sides, (4000, 5000)),
            (4160, 5480)
        );
        let geometry = NodeKind::Border.geometry(&sides, (4000, 5000)).unwrap();
        assert_eq!(geometry.apply((0.0, 0.0)), (40.0, 80.0));
        let none = Params::with(&[
            ("top", 0.0.into()),
            ("right", 0.0.into()),
            ("bottom", 0.0.into()),
            ("left", 0.0.into()),
        ])
        .complete(NodeKind::Border)
        .unwrap();
        assert_eq!(NodeKind::Border.output_size(&none, (31, 17)), (31, 17));
        assert_eq!(
            NodeKind::Grain.output_size(&Params::defaults(NodeKind::Grain), (31, 17)),
            (31, 17)
        );
    }
}
