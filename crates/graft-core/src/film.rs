//! Film stocks and papers for the Film node.
//!
//! Every stock and paper is a data file (`film/stocks/*.json`, `film/papers/*.json`), compiled
//! in: the code has no per-stock numbers. Names are descriptive (no brand names). The renderer
//! reads the curves through [`stock`] and [`paper`]; the node's Stock and Paper menus are built
//! from the same lists.
//!
//! Units: exposure is scene-linear light, middle grey 0.18; densities are base-10 (optical
//! density); curves are in log10 exposure.

use std::sync::LazyLock;

use serde::Deserialize;

/// A film stock: how its layers turn light into density.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stock {
    /// Stable id, saved in files.
    pub id: String,
    /// Shown in the Stock menu.
    pub label: String,
    /// Shown in the node's summary.
    pub short: String,
    pub about: String,
    /// The paper it prints on by default (a [`Paper`] id).
    pub paper: String,
    /// Scene light (working RGB) → each layer's exposure, one row per layer (red-, green-,
    /// blue-sensitive; one row for a black-and-white stock). Rows sum to 1, so grey exposes
    /// every layer alike.
    pub sensitivity: Vec<[f64; 3]>,
    /// Each layer's characteristic curve (one per sensitivity row).
    pub layers: Vec<Layer>,
    /// Interlayer effects in density (colour stocks): each layer's density above base is this
    /// mix of all three. Rows sum to 1 (greys stay grey); negative off-diagonals saturate.
    #[serde(default = "identity")]
    pub interlayer: [[f64; 3]; 3],
    /// The filtration it is meant to print with, added to the printer's grey balance (log10
    /// printer light: red, green, blue; +0.01 is 1 CC of cyan, magenta, yellow): the stock's
    /// own tint.
    pub print_bias: [f64; 3],
    pub push: Push,
    pub halation: Halation,
    pub grain: Grain,
    pub edge: Edge,
}

/// A layer's characteristic curve: log exposure → density, with a toe, a straight section of
/// slope `gamma` and a soft shoulder that never clips:
///
/// `u = s · softplus((x − x_toe) / s)`, `v = gamma · u`, `D = base + v / (1 + (v / range)^n)^(1/n)`
/// with `x_toe` `toe` stops below grey, `s` the toe's softness and `n` the shoulder's.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    /// Base plus fog: the density of unexposed film (colour negatives' orange mask).
    pub base: f64,
    pub gamma: f64,
    /// Where the toe is, in stops below middle grey.
    pub toe: f64,
    /// The toe's softness, in log10 exposure.
    pub toe_softness: f64,
    /// Density above base the shoulder levels off at.
    pub range: f64,
    /// The shoulder's hardness (higher: straighter for longer, then a quicker turn).
    pub shoulder: f64,
}

/// Push and pull processing, per stop.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Push {
    /// Gamma gained per stop pushed (fraction).
    pub gamma: f64,
    /// Gamma lost per stop pulled (fraction).
    pub pull_gamma: f64,
    /// Speed gained by the longer development, in stops per stop pushed.
    pub speed: f64,
    /// Fog density added per stop pushed.
    pub fog: f64,
}

/// Light scattered back from the film base into the emulsion around bright areas.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Halation {
    /// Relative exposure it adds to each layer (red first: it reaches the red layer most).
    pub tint: [f64; 3],
    pub strength: f64,
    /// Spread on the film, in millimetres.
    pub radius_mm: f64,
    /// Where it starts, in stops above middle grey.
    pub threshold: f64,
}

/// The stock's grain.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grain {
    /// Clump size on the film, in micrometres.
    pub size_um: f64,
    /// RMS granularity × 1000: the density's standard deviation through a 48 µm aperture at
    /// density 1 above base (the way data sheets measure it).
    pub rms: f64,
    /// How independent the layers' grain is (0: monochrome grain).
    pub colour: f64,
    /// Each layer's clump size relative to `size_um`.
    pub layer_size: [f64; 3],
}

/// Development edge effects: local contrast from developer exhaustion and inhibitors.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    pub strength: f64,
    pub radius_mm: f64,
}

/// A printing paper. Colour papers have three layers (cyan, magenta, yellow dye, exposed by
/// red, green and blue light); black-and-white papers one.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paper {
    pub id: String,
    pub label: String,
    pub about: String,
    /// Paper white's density, per display channel.
    pub base: [f64; 3],
    /// Each layer's curve, log10 exposure → density above base (the toe at exposure 1).
    pub layers: Vec<PaperLayer>,
    /// Colour papers: unwanted dye absorptions, as a mix in density (rows sum to 1).
    #[serde(default = "identity")]
    pub crosstalk: [[f64; 3]; 3],
    /// Black-and-white papers: sensitivity to the printer light's red, green, blue.
    #[serde(default = "even")]
    pub sensitivity: [f64; 3],
    /// Black-and-white papers: the image tone, as each display channel's share of the density.
    #[serde(default = "ones")]
    pub tone: [f64; 3],
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperLayer {
    pub gamma: f64,
    pub toe_softness: f64,
    pub range: f64,
    pub shoulder: f64,
}

impl Stock {
    pub fn is_mono(&self) -> bool {
        self.layers.len() == 1
    }
}

impl Paper {
    pub fn is_mono(&self) -> bool {
        self.layers.len() == 1
    }
}

fn identity() -> [[f64; 3]; 3] {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
}

fn even() -> [f64; 3] {
    [1.0 / 3.0; 3]
}

fn ones() -> [f64; 3] {
    [1.0; 3]
}

/// Film formats: id, label, the frame's long side in millimetres (the photo's long side maps
/// onto it; halation and grain are sized on the film).
pub const FORMATS: [(&str, &str, f64); 3] = [
    ("35mm", "35mm", 36.0),
    ("120", "120 (6×7)", 70.0),
    ("4x5", "4×5", 127.0),
];

/// The long side of format `id` in millimetres (35 mm for an unknown one).
pub fn format_mm(id: &str) -> f64 {
    FORMATS
        .iter()
        .find(|f| f.0 == id)
        .map_or(FORMATS[0].2, |f| f.2)
}

const STOCK_FILES: [&str; 5] = [
    include_str!("../film/stocks/warm-portrait-400.json"),
    include_str!("../film/stocks/neutral-fine-160.json"),
    include_str!("../film/stocks/tungsten-cine-500.json"),
    include_str!("../film/stocks/vivid-slide-100.json"),
    include_str!("../film/stocks/mono-400.json"),
];

const PAPER_FILES: [&str; 3] = [
    include_str!("../film/papers/colour-glossy.json"),
    include_str!("../film/papers/fibre-neutral.json"),
    include_str!("../film/papers/fibre-warm.json"),
];

static STOCKS: LazyLock<Vec<Stock>> = LazyLock::new(|| {
    STOCK_FILES
        .iter()
        .map(|s| serde_json::from_str(s).unwrap_or_else(|e| panic!("film stock file: {e}")))
        .collect()
});

static PAPERS: LazyLock<Vec<Paper>> = LazyLock::new(|| {
    PAPER_FILES
        .iter()
        .map(|s| serde_json::from_str(s).unwrap_or_else(|e| panic!("film paper file: {e}")))
        .collect()
});

/// Film's Stock for no film at all: scene light gets the standard curve (a Look's), a picture
/// stays as it is.
pub const NO_FILM: &str = "none";

/// Every stock, in menu order (the first is the default).
pub fn stocks() -> &'static [Stock] {
    &STOCKS
}

/// Every paper, in menu order.
pub fn papers() -> &'static [Paper] {
    &PAPERS
}

/// Stock `id` (the first for an unknown one).
pub fn stock(id: &str) -> &'static Stock {
    stocks().iter().find(|s| s.id == id).unwrap_or(&stocks()[0])
}

/// Paper `id` (the first for an unknown one).
pub fn paper(id: &str) -> &'static Paper {
    papers().iter().find(|p| p.id == id).unwrap_or(&papers()[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_complete_and_consistent() {
        let mut ids: Vec<&str> = stocks().iter().map(|s| s.id.as_str()).collect();
        ids.extend(papers().iter().map(|p| p.id.as_str()));
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "ids are unique");
        let sums_to_one = |row: &[f64; 3]| (row.iter().sum::<f64>() - 1.0).abs() < 1e-9;
        for s in stocks() {
            assert!(matches!(s.layers.len(), 1 | 3), "{}", s.id);
            assert_eq!(s.sensitivity.len(), s.layers.len(), "{}", s.id);
            assert!(s.sensitivity.iter().all(sums_to_one), "{}", s.id);
            assert!(s.interlayer.iter().all(sums_to_one), "{}", s.id);
            assert!(papers().iter().any(|p| p.id == s.paper), "{}", s.id);
            for l in &s.layers {
                assert!(l.gamma > 0.0 && l.toe_softness > 0.0, "{}", s.id);
                assert!(
                    l.range > 0.0 && l.shoulder > 0.0 && l.base >= 0.0,
                    "{}",
                    s.id
                );
            }
            assert!(!s.short.is_empty() && !s.label.is_empty(), "{}", s.id);
        }
        for p in papers() {
            assert!(matches!(p.layers.len(), 1 | 3), "{}", p.id);
            assert!(p.crosstalk.iter().all(sums_to_one), "{}", p.id);
            assert!(p.layers.iter().all(|l| l.gamma > 0.0 && l.range > 0.0));
        }
    }
}
