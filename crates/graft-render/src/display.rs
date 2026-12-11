//! The display transform: linear Rec.2020 → the screen's colour space.
//!
//! A matrix to the display's primaries (with chromatic adaptation, if its white isn't D65)
//! followed by its tone curve, one lookup table per channel. Built from the display's ICC
//! profile with moxcms; sRGB when there is none. Only matrix/shaper profiles (nearly all
//! display profiles) are supported; others fall back to sRGB.

use std::sync::Arc;

use moxcms::{ColorProfile, DataColorSpace};

use crate::colour::{self, Mat3};

#[derive(Clone, Debug)]
pub struct DisplayTransform {
    /// The profile's name, e.g. "sRGB" or "DELL U2723QE".
    pub name: String,
    /// Linear Rec.2020 → linear display RGB.
    pub matrix: Mat3,
    /// Encoding curve per channel, [`Self::LUT_SIZE`] samples over 0..1 each (R, then G, then
    /// B), linear display RGB → display values.
    pub lut: Arc<Vec<f32>>,
}

impl DisplayTransform {
    pub const LUT_SIZE: usize = 4096;

    pub fn srgb() -> Self {
        let curve = |x: f32| {
            if x <= 0.003_130_8 {
                x * 12.92
            } else {
                1.055 * x.powf(1.0 / 2.4) - 0.055
            }
        };
        let one: Vec<f32> = (0..Self::LUT_SIZE)
            .map(|i| curve(i as f32 / (Self::LUT_SIZE - 1) as f32))
            .collect();
        DisplayTransform {
            name: "sRGB".into(),
            matrix: colour::rec2020_to_srgb(),
            lut: Arc::new([one.clone(), one.clone(), one].concat()),
        }
    }

    /// From a display's ICC profile.
    pub fn from_icc(bytes: &[u8]) -> Result<Self, String> {
        let display = ColorProfile::new_from_slice(bytes).map_err(|e| format!("{e:?}"))?;
        if display.color_space != DataColorSpace::Rgb || !display.is_matrix_shaper() {
            return Err("not a matrix/shaper RGB profile".into());
        }
        let name = profile_name(&display).unwrap_or_else(|| "display profile".into());
        // Linear Rec.2020 → linear display RGB through the profile connection space (both
        // profiles' colorants are adapted to D50 there, so white stays white).
        let matrix = ColorProfile::new_bt2020().transform_matrix(&display).v;

        // The encoding curve per channel: invert the profile's (encoded → linear) curve.
        let n = Self::LUT_SIZE;
        let mut lut = vec![0f32; 3 * n];
        let trcs = [&display.red_trc, &display.green_trc, &display.blue_trc];
        for (c, trc) in trcs.into_iter().enumerate() {
            let trc = trc.as_ref().ok_or("the profile has no tone curve")?;
            let eval = trc.make_linear_evaluator().map_err(|e| format!("{e:?}"))?;
            let decode = |x: f32| eval.evaluate_value(x);
            for i in 0..n {
                let target = i as f32 / (n - 1) as f32;
                // decode() rises from 0 to 1: bisect for decode(x) = target.
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..30 {
                    let mid = (lo + hi) / 2.0;
                    if decode(mid) < target {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                lut[c * n + i] = ((lo + hi) / 2.0).clamp(0.0, 1.0);
            }
        }
        Ok(DisplayTransform {
            name,
            matrix,
            lut: Arc::new(lut),
        })
    }
}

fn profile_name(profile: &ColorProfile) -> Option<String> {
    let text = match profile.description.as_ref()? {
        moxcms::ProfileText::PlainString(s) => s.clone(),
        moxcms::ProfileText::Localizable(l) => l.first()?.value.clone(),
        moxcms::ProfileText::Description(d) => d.ascii_string.clone(),
    };
    let text = text.trim_matches(char::from(0)).trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &Mat3, b: &Mat3, tol: f64) -> bool {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(x, y)| (x - y).abs() < tol)
    }

    #[test]
    fn srgb_profile_matches_the_built_in_transform() {
        let srgb = DisplayTransform::srgb();
        let icc = ColorProfile::new_srgb().encode().unwrap();
        let from_icc = DisplayTransform::from_icc(&icc).unwrap();
        assert!(
            close(&from_icc.matrix, &srgb.matrix, 2e-3),
            "{:?}",
            from_icc.matrix
        );
        let worst = from_icc
            .lut
            .iter()
            .zip(srgb.lut.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(worst < 2e-3, "curve differs by {worst}");
    }

    #[test]
    fn display_p3_is_wider_than_srgb() {
        let p3 =
            DisplayTransform::from_icc(&ColorProfile::new_display_p3().encode().unwrap()).unwrap();
        assert_eq!(p3.name, "Display P3");
        // Pure sRGB red in Rec.2020 sits inside P3: no negative components there.
        let red = colour::mul_vec(&colour::srgb_to_rec2020(), [1.0, 0.0, 0.0]);
        let in_p3 = colour::mul_vec(&p3.matrix, red);
        assert!(
            in_p3.iter().all(|v| *v > -1e-3) && in_p3[0] < 1.0,
            "{in_p3:?}"
        );
        // White stays white.
        let w = colour::mul_vec(&p3.matrix, [1.0, 1.0, 1.0]);
        assert!(w.iter().all(|v| (v - 1.0).abs() < 2e-3), "{w:?}");
        assert!(DisplayTransform::from_icc(b"nonsense").is_err());
    }
}
