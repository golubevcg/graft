//! Lens corrections from the lensfun database.
//!
//! - **Database:** lensfun's camera and lens data (CC BY-SA 3.0), vendored in `lensfun/` and
//!   embedded in the app (see `lensfun/VENDORED.md`). lensfun's library code is not used.
//! - **Matching:** the camera by make and model; the lens by comparing the words and numbers
//!   of its name (focal lengths and apertures must agree exactly), among lenses that fit the
//!   camera's mount. Fixed-lens cameras get their own lens.
//! - **Models**, as lensfun defines them, for rectilinear lenses:
//!   - distortion (ptlens, poly3, poly5): `r_d = r_u · P(r_u)`, `r` in units of half the
//!     calibration sensor's short side;
//!   - colour fringes, lateral chromatic aberration (linear, poly3): red and blue are read at
//!     `r_c = r_g · (v + c r_g + b r_g²)`;
//!   - vignetting (PA): `C_d = C_s / (1 + k1 r² + k2 r⁴ + k3 r⁶)`, `r` in units of half the
//!     calibration sensor's diagonal.
//!
//!   Physical millimetres on the sensor tie the photo to the calibration, so a full-frame
//!   calibration also corrects a crop-sensor photo. Coefficients are interpolated between the
//!   measured focal lengths (and apertures, for vignetting); a shot more than 10% outside the
//!   measured focal range isn't corrected.
//! - **Applying** ([`Kernel`]): every output pixel reads the input at its distorted position
//!   (red and blue a little further in or out), and the result is scaled so the corrected
//!   image fills the frame without empty corners. The GPU kernel
//!   (`graft-render/shaders/nodes/lens.wgsl`) mirrors [`Kernel::sources`] and [`Kernel::gain`].

mod db;

use std::collections::HashSet;
use std::sync::OnceLock;

pub use db::{Camera, Database, Lens, Mount, Projection, Vignetting};

mod files {
    include!(concat!(env!("OUT_DIR"), "/db_files.rs"));
}

/// Diagonal of a 36 × 24 mm sensor (crop factor 1).
const FULL_FRAME_DIAGONAL: f32 = 43.266_617;

/// What the camera recorded about the shot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shot {
    pub make: String,
    pub model: String,
    pub lens: String,
    pub lens_make: String,
    /// Millimetres (0 if unknown).
    pub focal: f32,
    /// 35 mm equivalent (0 if unknown).
    pub focal_35mm: f32,
    /// f-number (0 if unknown).
    pub aperture: f32,
}

/// A lens's corrections for one shot: coefficients interpolated for its focal length and
/// aperture, and the geometry linking the photo to the calibration.
#[derive(Clone, Debug, PartialEq)]
pub struct Correction {
    /// The lens, for display: "Sony FE 16-35mm f/2.8 GM".
    pub lens: String,
    /// Distortion factor polynomial, coefficients of r⁰…r⁴.
    pub distortion: Option<[f32; 5]>,
    /// Red and blue fringe factors, (v, c, b).
    pub tca: Option<[[f32; 3]; 2]>,
    /// PA vignetting k1, k2, k3.
    pub vignetting: Option<[f32; 3]>,
    /// The photo's sensor diagonal, and the units of the models, in millimetres.
    pub diagonal_mm: f32,
    pub distortion_unit_mm: f32,
    pub vignetting_unit_mm: f32,
}

/// How much of each correction to apply, 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Amounts {
    pub distortion: f32,
    pub fringing: f32,
    pub vignetting: f32,
}

impl Database {
    /// The vendored database, parsed on first use (about 5 MB of XML).
    pub fn embedded() -> &'static Database {
        static DB: OnceLock<Database> = OnceLock::new();
        DB.get_or_init(|| Database::parse(files::FILES.iter().map(|(_, text)| *text)))
    }

    /// The camera body with this make and model (as LibRaw or EXIF report them).
    pub fn camera(&self, make: &str, model: &str) -> Option<&Camera> {
        let (make, model) = (squash(make), squash(model));
        if model.is_empty() {
            return None;
        }
        self.cameras.iter().find(|c| {
            let maker = c
                .makers
                .iter()
                .map(|m| squash(m))
                .any(|m| !make.is_empty() && (m == make || m.starts_with(&make)));
            let named = c
                .models
                .iter()
                .map(|m| squash(m))
                .any(|m| m == model || (!make.is_empty() && m == format!("{make}{model}")));
            maker && named
        })
    }

    /// Mounts whose lenses fit `mount` (itself, and what it adapts).
    fn fitting<'a>(&'a self, mount: &'a str) -> Vec<&'a str> {
        let mut out = vec![mount];
        for m in self.mounts.iter().filter(|m| m.name == mount) {
            out.extend(m.compat.iter().map(String::as_str));
        }
        out
    }

    /// The lens the shot was taken with, if the database knows it.
    pub fn find_lens(&self, shot: &Shot) -> Option<&Lens> {
        let camera = self.camera(&shot.make, &shot.model);
        let lens_words = tokens(&shot.lens);
        let ignored = self.ignored_words();
        let wanted: Vec<&String> = lens_words
            .iter()
            .filter(|t| !ignored.contains(t.as_str()))
            .collect();

        // A fixed-lens camera: its own mount's lens.
        if let Some(camera) = camera {
            let own: Vec<&Lens> = self
                .lenses
                .iter()
                .filter(|l| l.mounts.contains(&camera.mount))
                .filter(|l| l.projection == Projection::Rectilinear)
                .collect();
            let fixed = !self.mounts.iter().any(|m| m.name == camera.mount);
            if fixed && own.len() == 1 {
                return Some(own[0]);
            }
        }
        if wanted.is_empty() {
            return None;
        }

        let fits: Option<Vec<&str>> = camera.map(|c| self.fitting(&c.mount));
        let maker_words: HashSet<String> = [&shot.lens_make, &shot.make]
            .iter()
            .flat_map(|s| tokens(s))
            .collect();
        let mut best: Option<(f32, bool, &Lens)> = None;
        for lens in &self.lenses {
            if lens.projection != Projection::Rectilinear {
                continue;
            }
            if let Some(fits) = &fits
                && !lens.mounts.iter().any(|m| fits.contains(&m.as_str()))
            {
                continue;
            }
            let score = lens
                .models
                .iter()
                .filter_map(|model| {
                    let theirs: Vec<String> = tokens(model)
                        .into_iter()
                        .filter(|t| !ignored.contains(t.as_str()))
                        .collect();
                    name_score(&wanted, &theirs)
                })
                .fold(0.0f32, f32::max);
            if score < 0.5 {
                continue;
            }
            let same_maker = lens
                .makers
                .iter()
                .flat_map(|m| tokens(m))
                .any(|t| maker_words.contains(&t));
            let better = match best {
                None => true,
                Some((s, m, _)) => {
                    score > s + 1e-6 || ((score - s).abs() <= 1e-6 && same_maker && !m)
                }
            };
            if better {
                best = Some((score, same_maker, lens));
            }
        }
        best.map(|(_, _, lens)| lens)
    }

    /// Words that don't tell lenses apart: maker names (photos and the database spell them
    /// differently, if at all), units and the f in f/2.8.
    fn ignored_words(&self) -> &HashSet<String> {
        static WORDS: OnceLock<HashSet<String>> = OnceLock::new();
        WORDS.get_or_init(|| {
            let mut words: HashSet<String> = ["mm", "f", "lens"].map(String::from).into();
            for makers in self
                .cameras
                .iter()
                .map(|c| &c.makers)
                .chain(self.lenses.iter().map(|l| &l.makers))
            {
                for maker in makers {
                    words.extend(tokens(maker).into_iter().filter(|t| !is_number(t)));
                }
            }
            // Maker words that are also lens-line names.
            for keep in ["zeiss", "zuiko", "nikkor"] {
                words.remove(keep);
            }
            words
        })
    }

    /// The corrections for the shot, if its lens is known and calibrated at its focal length.
    pub fn correction(&self, shot: &Shot) -> Option<Correction> {
        let lens = self.find_lens(shot)?;
        let camera = self.camera(&shot.make, &shot.model);
        let crop = camera
            .map(|c| c.crop)
            .filter(|c| *c > 0.0)
            .or_else(|| {
                (shot.focal > 0.0 && shot.focal_35mm > 0.0).then(|| shot.focal_35mm / shot.focal)
            })
            .unwrap_or(lens.crop);
        let focal = shot.focal;
        let distortion = interpolate(&lens.distortion, focal);
        let tca = interpolate(&lens.tca, focal);
        let vignetting = vignetting(&lens.vignetting, focal, shot.aperture);
        if distortion.is_none() && tca.is_none() && vignetting.is_none() {
            return None;
        }
        Some(Correction {
            lens: display_name(lens),
            distortion,
            tca,
            vignetting,
            diagonal_mm: FULL_FRAME_DIAGONAL / crop,
            distortion_unit_mm: FULL_FRAME_DIAGONAL / lens.crop / lens.aspect.hypot(1.0) / 2.0,
            vignetting_unit_mm: FULL_FRAME_DIAGONAL / lens.crop / 2.0,
        })
    }
}

fn display_name(lens: &Lens) -> String {
    let model = lens.models.first().cloned().unwrap_or_default();
    // The shortest maker name ("Ricoh", not "Ricoh Imaging Company, Ltd."), unless the model
    // already starts with the maker's name.
    let first_word = |s: &str| s.split_whitespace().next().unwrap_or("").to_lowercase();
    match lens.makers.iter().min_by_key(|m| m.len()) {
        Some(maker) if first_word(maker) != first_word(&model) => format!("{maker} {model}"),
        _ => model,
    }
}

/// Lower-case alphanumerics only: "ILCE-7M3" → "ilce7m3".
fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Lower-case words and numbers, split where letters meet digits: "XF35mmF2.8 R WR" →
/// ["xf", "35", "mm", "f", "2.8", "r", "wr"].
fn tokens(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().flat_map(|c| c.to_lowercase()).collect();
    let mut out = Vec::new();
    let mut current = String::new();
    let mut digits = false;
    for (i, &c) in chars.iter().enumerate() {
        let decimal = c == '.'
            && digits
            && !current.is_empty()
            && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
        let is_digit = c.is_ascii_digit() || decimal;
        let is_word = c.is_alphanumeric() && !c.is_ascii_digit();
        if !is_digit && !is_word {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            continue;
        }
        if !current.is_empty() && is_digit != digits {
            out.push(std::mem::take(&mut current));
        }
        digits = is_digit;
        current.push(c);
    }
    if !current.is_empty() {
        out.push(current);
    }
    // "35mmF2": the unit runs into the f-number.
    out.into_iter()
        .flat_map(|t| match t.strip_prefix("mm") {
            Some(rest) if !rest.is_empty() && !is_number(rest) => {
                vec!["mm".to_string(), rest.to_string()]
            }
            _ => vec![t],
        })
        .collect()
}

fn is_number(t: &str) -> bool {
    t.parse::<f32>().is_ok()
}

/// Words that mark a different version of an otherwise identically named lens.
const VERSIONS: [&str; 7] = ["ii", "iii", "iv", "mk", "mkii", "mkiii", "mark"];

/// How well two lens names (as significant words) agree, 0..1, or `None` if they can't be
/// the same lens: their numbers (focal lengths, apertures) and version marks must agree.
fn name_score(ours: &[&String], theirs: &[String]) -> Option<f32> {
    let numbers = |words: &mut dyn Iterator<Item = &str>| -> Vec<f32> {
        let mut v: Vec<f32> = words.filter_map(|w| w.parse().ok()).collect();
        v.sort_by(f32::total_cmp);
        v.dedup();
        v
    };
    let a = numbers(&mut ours.iter().map(|s| s.as_str()));
    let b = numbers(&mut theirs.iter().map(|s| s.as_str()));
    if a.len() != b.len() || a.iter().zip(&b).any(|(x, y)| (x - y).abs() > 1e-3) || a.is_empty() {
        return None;
    }
    let ours: HashSet<&str> = ours.iter().map(|s| s.as_str()).collect();
    let theirs: HashSet<&str> = theirs.iter().map(|s| s.as_str()).collect();
    for v in VERSIONS {
        if ours.contains(v) != theirs.contains(v) {
            return None;
        }
    }
    let common = ours.intersection(&theirs).count() as f32;
    let all = ours.union(&theirs).count() as f32;
    Some(common / all)
}

/// Linear interpolation of per-focal-length coefficients. `None` when there are none, or the
/// focal length is unknown with several, or it's more than 10% outside the measured range.
fn interpolate<T: Copy + Lerp>(entries: &[(f32, T)], focal: f32) -> Option<T> {
    let (first, last) = (entries.first()?, entries.last()?);
    if focal <= 0.0 {
        return (entries.len() == 1).then_some(first.1);
    }
    if focal < first.0 * 0.9 || focal > last.0 * 1.1 {
        return None;
    }
    if focal <= first.0 {
        return Some(first.1);
    }
    if focal >= last.0 {
        return Some(last.1);
    }
    let i = entries.iter().position(|e| e.0 >= focal)?;
    let (a, b) = (entries[i - 1], entries[i]);
    let t = if b.0 > a.0 {
        (focal - a.0) / (b.0 - a.0)
    } else {
        0.0
    };
    Some(T::lerp(a.1, b.1, t))
}

trait Lerp {
    fn lerp(a: Self, b: Self, t: f32) -> Self;
}

impl Lerp for [f32; 5] {
    fn lerp(a: Self, b: Self, t: f32) -> Self {
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    }
}

impl Lerp for [[f32; 3]; 2] {
    fn lerp(a: Self, b: Self, t: f32) -> Self {
        std::array::from_fn(|c| std::array::from_fn(|i| a[c][i] + (b[c][i] - a[c][i]) * t))
    }
}

/// Vignetting at a focal length and aperture: at each measured focal length, interpolated in
/// stops between the nearest apertures (at the farthest focus distance measured, since the
/// distance isn't known), then linearly between focal lengths.
fn vignetting(entries: &[Vignetting], focal: f32, aperture: f32) -> Option<[f32; 3]> {
    if entries.is_empty() {
        return None;
    }
    let mut focals: Vec<f32> = entries.iter().map(|e| e.focal).collect();
    focals.sort_by(f32::total_cmp);
    focals.dedup();
    let at_focal = |f: f32| -> Option<[f32; 3]> {
        // Farthest distance per aperture.
        let mut by_aperture: Vec<&Vignetting> = Vec::new();
        for e in entries.iter().filter(|e| e.focal == f) {
            match by_aperture.iter_mut().find(|v| v.aperture == e.aperture) {
                Some(v) if v.distance < e.distance => *v = e,
                Some(_) => {}
                None => by_aperture.push(e),
            }
        }
        by_aperture.sort_by(|a, b| a.aperture.total_cmp(&b.aperture));
        let stops = |a: f32| a.max(0.5).log2();
        let points: Vec<(f32, [f32; 5])> = by_aperture
            .iter()
            .map(|v| (stops(v.aperture), [v.k[0], v.k[1], v.k[2], 0.0, 0.0]))
            .collect();
        let target = if aperture > 0.0 {
            stops(aperture)
        } else {
            points.first()?.0
        };
        let clamped = target.clamp(points.first()?.0, points.last()?.0);
        // Apertures are interpolated without the 10% rule (they are clamped instead).
        let k = interpolate(&points, clamped).or(Some(points.last()?.1))?;
        Some([k[0], k[1], k[2]])
    };
    let per_focal: Vec<(f32, [f32; 5])> = focals
        .iter()
        .filter_map(|&f| at_focal(f).map(|k| (f, [k[0], k[1], k[2], 0.0, 0.0])))
        .collect();
    let k = interpolate(&per_focal, focal)?;
    Some([k[0], k[1], k[2]])
}

/// The per-pixel correction for one image size (see [`Correction::kernel`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kernel {
    /// The image diagonal in distortion units and in vignetting units.
    pub diagonal_d: f32,
    pub diagonal_v: f32,
    /// Output → undistorted scale that fills the frame (1 without geometric correction).
    pub zoom: f32,
    /// False when nothing moves (only vignetting): pixels are read in place, not resampled.
    pub resample: bool,
    pub distortion: [f32; 5],
    pub red: [f32; 3],
    pub blue: [f32; 3],
    pub vignetting: [f32; 3],
}

impl Kernel {
    pub const IDENTITY: Kernel = Kernel {
        diagonal_d: 1.0,
        diagonal_v: 1.0,
        zoom: 1.0,
        resample: false,
        distortion: [1.0, 0.0, 0.0, 0.0, 0.0],
        red: [1.0, 0.0, 0.0],
        blue: [1.0, 0.0, 0.0],
        vignetting: [0.0; 3],
    };

    /// Where the output pixel at (x, y) (pixel centres at +0.5) reads red, green and blue in
    /// an input of `size`, in the same coordinates.
    pub fn sources(&self, size: (u32, u32), x: f32, y: f32) -> [[f32; 2]; 3] {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let unit = self.diagonal_d / w.hypot(h);
        let q = [(x - w / 2.0) * self.zoom, (y - h / 2.0) * self.zoom];
        let ru = q[0].hypot(q[1]) * unit;
        let d = &self.distortion;
        let f = d[0] + ru * (d[1] + ru * (d[2] + ru * (d[3] + ru * d[4])));
        let g = [q[0] * f, q[1] * f];
        let rg = g[0].hypot(g[1]) * unit;
        let fringe = |k: &[f32; 3]| k[0] + rg * (k[1] + rg * k[2]);
        let (fr, fb) = (fringe(&self.red), fringe(&self.blue));
        let at = |s: f32| [w / 2.0 + g[0] * s, h / 2.0 + g[1] * s];
        [at(fr), at(1.0), at(fb)]
    }

    /// The vignetting gain for input position `p` in an input of `size`.
    pub fn gain(&self, size: (u32, u32), p: [f32; 2]) -> f32 {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let r = (p[0] - w / 2.0).hypot(p[1] - h / 2.0) * self.diagonal_v / w.hypot(h);
        let r2 = r * r;
        let k = &self.vignetting;
        1.0 / (1.0 + r2 * (k[0] + r2 * (k[1] + r2 * k[2]))).max(0.05)
    }

    /// The GPU uniform (see `nodes/lens.wgsl`): 24 floats.
    pub fn uniform(&self) -> [f32; 24] {
        let d = self.distortion;
        [
            self.diagonal_d,
            self.diagonal_v,
            self.zoom,
            if self.resample { 1.0 } else { 0.0 },
            d[0],
            d[1],
            d[2],
            d[3],
            d[4],
            0.0,
            0.0,
            0.0,
            self.red[0],
            self.red[1],
            self.red[2],
            0.0,
            self.blue[0],
            self.blue[1],
            self.blue[2],
            0.0,
            self.vignetting[0],
            self.vignetting[1],
            self.vignetting[2],
            0.0,
        ]
    }
}

impl Correction {
    /// The per-pixel correction for an image of `size` (the photo, or a pyramid level of it).
    pub fn kernel(&self, size: (u32, u32), amounts: Amounts) -> Kernel {
        let a = |v: f32| v.clamp(0.0, 1.0);
        let identity = Kernel::IDENTITY;
        let distortion = match self.distortion {
            Some(p) if amounts.distortion > 0.0 => std::array::from_fn(|i| {
                identity.distortion[i] + (p[i] - identity.distortion[i]) * a(amounts.distortion)
            }),
            _ => identity.distortion,
        };
        let fringe = |k: [f32; 3]| {
            [
                1.0 + (k[0] - 1.0) * a(amounts.fringing),
                k[1] * a(amounts.fringing),
                k[2] * a(amounts.fringing),
            ]
        };
        let (red, blue) = match self.tca {
            Some([r, b]) if amounts.fringing > 0.0 => (fringe(r), fringe(b)),
            _ => (identity.red, identity.blue),
        };
        let vignetting = self
            .vignetting
            .map_or([0.0; 3], |k| k.map(|v| v * a(amounts.vignetting)));
        let mut kernel = Kernel {
            diagonal_d: self.diagonal_mm / self.distortion_unit_mm,
            diagonal_v: self.diagonal_mm / self.vignetting_unit_mm,
            zoom: 1.0,
            resample: distortion != identity.distortion
                || red != identity.red
                || blue != identity.blue,
            distortion,
            red,
            blue,
            vignetting,
        };
        if kernel.resample {
            kernel.zoom = autoscale(&kernel, size);
        }
        kernel
    }
}

/// The largest zoom at which every output pixel along the frame's edges (for all three
/// colours) reads inside the input: the corrected image fills the frame, nothing empty shows.
fn autoscale(kernel: &Kernel, size: (u32, u32)) -> f32 {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let samples = 64;
    let mut edge = Vec::with_capacity(samples * 4);
    for i in 0..samples {
        let t = i as f32 / (samples - 1) as f32;
        let (x, y) = (0.5 + t * (w - 1.0), 0.5 + t * (h - 1.0));
        edge.extend([[x, 0.5], [x, h - 0.5], [0.5, y], [w - 0.5, y]]);
    }
    let inside = |zoom: f32| {
        let k = Kernel { zoom, ..*kernel };
        edge.iter().all(|p| {
            k.sources(size, p[0], p[1]).iter().all(|s| {
                s[0] >= 0.5 - 1e-3
                    && s[0] <= w - 0.5 + 1e-3
                    && s[1] >= 0.5 - 1e-3
                    && s[1] <= h - 0.5 + 1e-3
            })
        })
    };
    let (mut lo, mut hi) = (0.25f32, 4.0f32);
    if !inside(lo) {
        return lo;
    }
    if inside(hi) {
        return hi;
    }
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if inside(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(make: &str, model: &str, lens: &str, focal: f32, aperture: f32) -> Shot {
        Shot {
            make: make.into(),
            model: model.into(),
            lens: lens.into(),
            focal,
            aperture,
            ..Default::default()
        }
    }

    #[test]
    fn words_and_numbers() {
        assert_eq!(
            tokens("XF35mmF2.8 R WR"),
            ["xf", "35", "mm", "f", "2.8", "r", "wr"]
        );
        assert_eq!(
            tokens("M.12-40mm F2.8"),
            ["m", "12", "40", "mm", "f", "2.8"]
        );
        assert_eq!(tokens("f/4.0"), ["f", "4.0"]);
    }

    #[test]
    fn database_parses() {
        let db = Database::embedded();
        assert!(db.cameras.len() > 1000, "{} cameras", db.cameras.len());
        assert!(db.lenses.len() > 1500, "{} lenses", db.lenses.len());
        assert!(db.mounts.len() > 50);
    }

    #[test]
    fn cameras_match_libraw_names() {
        let db = Database::embedded();
        for (make, model, crop) in [
            ("Sony", "ILCE-7M3", 1.0),
            ("Nikon", "Z 6", 1.0),
            ("Canon", "EOS R6", 1.0),
            ("Fujifilm", "X-T3", 1.53),
            ("Olympus", "E-M1MarkIII", 2.0),
            ("Panasonic", "DC-G9", 2.0),
            ("Ricoh", "GR III", 1.53),
        ] {
            let c = db
                .camera(make, model)
                .unwrap_or_else(|| panic!("{make} {model}"));
            assert!((c.crop - crop).abs() < 0.05, "{make} {model}: {}", c.crop);
        }
        assert!(
            db.camera("Ricoh", "GR IIIx").unwrap().mount
                != db.camera("Ricoh", "GR III").unwrap().mount
        );
    }

    #[test]
    fn lenses_match_exif_names() {
        let db = Database::embedded();
        for (make, model, lens, want) in [
            (
                "Sony",
                "ILCE-7M3",
                "FE 16-35mm F2.8 GM",
                "FE 16-35mm f/2.8 GM",
            ),
            (
                "Nikon",
                "Z 6",
                "NIKON NIKKOR Z 24-70mm f/4 S",
                "Nikkor Z 24-70mm f/4 S",
            ),
            (
                "Fujifilm",
                "X-T3",
                "FUJIFILM XF35mmF2 R WR",
                "XF35mmF2 R WR",
            ),
            (
                "Canon",
                "EOS R6",
                "RF70-200mm F2.8 L IS USM",
                "Canon RF 70-200mm F2.8L IS USM",
            ),
            (
                "Olympus",
                "E-M1MarkIII",
                "OLYMPUS M.12-40mm F2.8",
                "Olympus M.Zuiko Digital ED 12-40mm f/2.8 Pro",
            ),
        ] {
            let found = db
                .find_lens(&shot(make, model, lens, 0.0, 0.0))
                .unwrap_or_else(|| panic!("{lens}: no match"));
            assert_eq!(found.models[0], want, "{lens}");
        }
        // A different focal range or version is not the same lens.
        assert!(
            db.find_lens(&shot("Sony", "ILCE-7M3", "FE 16-35mm F4 GM", 0.0, 0.0))
                .is_none_or(|l| l.models[0] != "FE 16-35mm f/2.8 GM")
        );
        assert!(
            db.find_lens(&shot("Sony", "ILCE-7M3", "FE 24-70mm F2.8 GM II", 0.0, 0.0))
                .is_none_or(|l| !l.models[0].ends_with("GM"))
        );
        // Unknown names don't match anything.
        assert!(
            db.find_lens(&shot("Sony", "ILCE-7M3", "Mystery 33mm F1.1", 0.0, 0.0))
                .is_none()
        );
    }

    #[test]
    fn correction_for_a_zoom_interpolates_and_checks_the_range() {
        let db = Database::embedded();
        let c = db
            .correction(&shot("Sony", "ILCE-7M3", "FE 16-35mm F2.8 GM", 32.0, 5.6))
            .expect("calibrated");
        assert!(c.distortion.is_some() && c.vignetting.is_some());
        assert_eq!(c.lens, "Sony FE 16-35mm f/2.8 GM");
        // Full frame: the photo's diagonal is the calibration's.
        assert!((c.diagonal_mm - FULL_FRAME_DIAGONAL).abs() < 1e-3);
        // Far outside the lens's range: no correction.
        assert!(
            db.correction(&shot("Sony", "ILCE-7M3", "FE 16-35mm F2.8 GM", 200.0, 5.6))
                .is_none()
        );
    }

    #[test]
    fn kernel_fills_the_frame_and_is_identity_without_corrections() {
        let size = (600, 400);
        // Barrel distortion (ptlens b < 0): the corrected image is zoomed so its edges just
        // touch the input's.
        let c = Correction {
            lens: "test".into(),
            distortion: Some([1.0 + 0.02, 0.0, -0.02, 0.0, 0.0]),
            tca: None,
            vignetting: None,
            diagonal_mm: FULL_FRAME_DIAGONAL,
            distortion_unit_mm: 12.0,
            vignetting_unit_mm: FULL_FRAME_DIAGONAL / 2.0,
        };
        let k = c.kernel(
            size,
            Amounts {
                distortion: 1.0,
                fringing: 1.0,
                vignetting: 1.0,
            },
        );
        assert!(k.resample);
        // Every edge pixel reads inside; zooming 1% further would read outside somewhere.
        assert!((0.9..1.1).contains(&k.zoom), "{}", k.zoom);
        let wider = Kernel {
            zoom: k.zoom * 1.01,
            ..k
        };
        let outside = |k: &Kernel| {
            [
                [0.5, 200.0],
                [599.5, 200.0],
                [300.0, 0.5],
                [300.0, 399.5],
                [0.5, 0.5],
            ]
            .iter()
            .any(|p| {
                let s = k.sources(size, p[0], p[1])[1];
                s[0] < 0.49 || s[0] > 599.51 || s[1] < 0.49 || s[1] > 399.51
            })
        };
        assert!(!outside(&k) && outside(&wider));
        // The centre doesn't move.
        let s = k.sources(size, 300.0, 200.0);
        assert!(
            s.iter()
                .all(|p| (p[0] - 300.0).abs() < 1e-3 && (p[1] - 200.0).abs() < 1e-3)
        );
        // Amounts at zero: nothing moves.
        let none = c.kernel(
            size,
            Amounts {
                distortion: 0.0,
                fringing: 0.0,
                vignetting: 0.0,
            },
        );
        assert!(!none.resample);
        assert_eq!(none.zoom, 1.0);
        assert_eq!(none.sources(size, 10.5, 20.5)[1], [10.5, 20.5]);
        assert_eq!(none.gain(size, [0.5, 0.5]), 1.0);
    }

    #[test]
    fn vignetting_brightens_the_corners() {
        let db = Database::embedded();
        let c = db
            .correction(&shot("Sony", "ILCE-7M3", "FE 16-35mm F2.8 GM", 16.0, 2.8))
            .unwrap();
        let k = c.kernel(
            (6000, 4000),
            Amounts {
                distortion: 1.0,
                fringing: 1.0,
                vignetting: 1.0,
            },
        );
        let corner = k.gain((6000, 4000), [0.0, 0.0]);
        let centre = k.gain((6000, 4000), [3000.0, 2000.0]);
        assert_eq!(centre, 1.0);
        // A wide zoom wide open loses well over a stop in the corners.
        assert!(corner > 1.5, "{corner}");
    }
}
