//! Colour spaces: the working space, primaries matrices and camera colour.
//!
//! **Working space: linear Rec.2020 (BT.2020 primaries, D65 white).** Every source is converted
//! into it on the way in, every node runs in it, and the display transform converts out of it.
//! It is wide enough for what cameras capture without the negative-value trouble of even wider
//! spaces (darktable uses the same default).

pub type Mat3 = [[f64; 3]; 3];

/// CIE xy chromaticities of a set of RGB primaries and their white point.
struct Primaries {
    r: (f64, f64),
    g: (f64, f64),
    b: (f64, f64),
    white: (f64, f64),
}

const D65: (f64, f64) = (0.3127, 0.3290);

const SRGB: Primaries = Primaries {
    r: (0.64, 0.33),
    g: (0.30, 0.60),
    b: (0.15, 0.06),
    white: D65,
};

const REC2020: Primaries = Primaries {
    r: (0.708, 0.292),
    g: (0.170, 0.797),
    b: (0.131, 0.046),
    white: D65,
};

/// RGB → XYZ for the given primaries (columns are the primaries' XYZ, scaled so white has
/// Y = 1).
fn rgb_to_xyz(p: &Primaries) -> Mat3 {
    let xyz = |(x, y): (f64, f64)| [x / y, 1.0, (1.0 - x - y) / y];
    let (r, g, b) = (xyz(p.r), xyz(p.g), xyz(p.b));
    let m = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let w = xyz(p.white);
    let s = mul_vec(&invert(&m).expect("primaries are independent"), w);
    let mut out = m;
    for row in &mut out {
        for (c, v) in row.iter_mut().enumerate() {
            *v *= s[c];
        }
    }
    out
}

/// Display P3 (DCI-P3 primaries, D65 white).
const DISPLAY_P3: Primaries = Primaries {
    r: (0.680, 0.320),
    g: (0.265, 0.690),
    b: (0.150, 0.060),
    white: D65,
};

/// Adobe RGB (1998).
const ADOBE_RGB: Primaries = Primaries {
    r: (0.64, 0.33),
    g: (0.21, 0.71),
    b: (0.15, 0.06),
    white: D65,
};

/// Linear Rec.2020 → linear Display P3.
pub fn rec2020_to_display_p3() -> Mat3 {
    mul(
        &invert(&rgb_to_xyz(&DISPLAY_P3)).unwrap(),
        &rgb_to_xyz(&REC2020),
    )
}

/// Linear Rec.2020 → linear Adobe RGB (1998).
pub fn rec2020_to_adobe_rgb() -> Mat3 {
    mul(
        &invert(&rgb_to_xyz(&ADOBE_RGB)).unwrap(),
        &rgb_to_xyz(&REC2020),
    )
}

/// Linear Rec.2020 → XYZ (D65).
pub fn rec2020_to_xyz() -> Mat3 {
    rgb_to_xyz(&REC2020)
}

/// Linear sRGB → linear Rec.2020.
pub fn srgb_to_rec2020() -> Mat3 {
    mul(&invert(&rgb_to_xyz(&REC2020)).unwrap(), &rgb_to_xyz(&SRGB))
}

/// Linear Rec.2020 → linear sRGB (values outside sRGB come out below 0 or above 1).
pub fn rec2020_to_srgb() -> Mat3 {
    invert(&srgb_to_rec2020()).unwrap()
}

/// Luminance weights of the working space (the Y row of Rec.2020 → XYZ).
pub fn rec2020_luma() -> [f64; 3] {
    rec2020_to_xyz()[1]
}

/// White-balanced camera RGB → linear Rec.2020.
///
/// `cam_xyz` is the camera's XYZ (D65) → camera RGB matrix (Adobe DNG ColorMatrix style). As in
/// dcraw, the rows of Rec.2020 → camera are normalised so that white maps to (1, 1, 1): white
/// balance then makes neutral greys neutral, and the inverse takes camera RGB to Rec.2020.
/// Without `cam_xyz`, `rgb_cam` (camera → linear sRGB, already normalised) is used.
pub fn camera_to_rec2020(cam_xyz: Option<[[f32; 3]; 3]>, rgb_cam: [[f32; 3]; 3]) -> Mat3 {
    if let Some(cx) = cam_xyz {
        let cam_xyz: Mat3 = cx.map(|r| r.map(|v| v as f64));
        let mut cam_rgb = mul(&cam_xyz, &rec2020_to_xyz());
        for row in &mut cam_rgb {
            let sum: f64 = row.iter().sum();
            if sum.abs() > 1e-9 {
                row.iter_mut().for_each(|v| *v /= sum);
            }
        }
        if let Some(inv) = invert(&cam_rgb) {
            return inv;
        }
    }
    let rgb_cam: Mat3 = rgb_cam.map(|r| r.map(|v| v as f64));
    let known = rgb_cam.iter().flatten().any(|v| *v != 0.0);
    let rgb_cam = if known { rgb_cam } else { IDENTITY };
    mul(&srgb_to_rec2020(), &rgb_cam)
}

pub const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Bradford cone responses (XYZ → LMS), for white-point adaptation.
const BRADFORD: Mat3 = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];

/// CIE 1960 (u, v) of the Planckian locus at `t` kelvin (Krystek 1985; 1000–15000 K).
fn planck_uv(t: f64) -> (f64, f64) {
    let u = (0.860_117_757 + 1.541_182_54e-4 * t + 1.286_412_12e-7 * t * t)
        / (1.0 + 8.424_202_35e-4 * t + 7.081_451_63e-7 * t * t);
    let v = (0.317_398_726 + 4.228_062_45e-5 * t + 4.204_816_91e-8 * t * t)
        / (1.0 - 2.897_418_16e-5 * t + 1.614_560_53e-7 * t * t);
    (u, v)
}

/// White balance in the working space, as Lightroom's relative Temperature and Tint (±100):
/// a Bradford adaptation from the light the photo is taken to be lit by, to D65. That light is
/// D65 moved along the Planckian locus by `temperature` mired (+100 warms the photo, as for a
/// light of about 15000 K; −100 cools it, as for about 3900 K) and across it by `tint` × 0.0002
/// in uv (+100 adds magenta). Zero for both is the identity.
pub fn white_balance(temperature: f64, tint: f64) -> Mat3 {
    const D65_MIRED: f64 = 1e6 / 6504.0;
    let kelvin = (1e6 / (D65_MIRED - temperature)).clamp(1000.0, 15000.0);
    let (u0, v0) = planck_uv(6504.0);
    let (u1, v1) = planck_uv(kelvin);
    // Across the locus at `kelvin`, towards green (higher v).
    let (u2, v2) = planck_uv(kelvin * 1.001);
    let (tu, tv) = (u2 - u1, v2 - v1);
    let len = tu.hypot(tv);
    let (mut nu, mut nv) = (-tv / len, tu / len);
    if nv < 0.0 {
        (nu, nv) = (-nu, -nv);
    }
    // Tint +: the light was greener, so the correction adds magenta.
    let duv = tint * 0.0002;
    let d65 = {
        let (x, y) = D65;
        let d = -2.0 * x + 12.0 * y + 3.0;
        (4.0 * x / d, 6.0 * y / d)
    };
    let (u, v) = (d65.0 + u1 - u0 + duv * nu, d65.1 + v1 - v0 + duv * nv);
    let d = 2.0 * u - 8.0 * v + 4.0;
    let (x, y) = (3.0 * u / d, 2.0 * v / d);
    let xyz = |(x, y): (f64, f64)| [x / y, 1.0, (1.0 - x - y) / y];
    let (from, to) = (
        mul_vec(&BRADFORD, xyz((x, y))),
        mul_vec(&BRADFORD, xyz(D65)),
    );
    let scale = [
        [to[0] / from[0], 0.0, 0.0],
        [0.0, to[1] / from[1], 0.0],
        [0.0, 0.0, to[2] / from[2]],
    ];
    let cat = mul(
        &invert(&BRADFORD).expect("invertible"),
        &mul(&scale, &BRADFORD),
    );
    let to_xyz = rec2020_to_xyz();
    mul(&invert(&to_xyz).expect("invertible"), &mul(&cat, &to_xyz))
}

pub fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

pub fn mul_vec(m: &Mat3, v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

pub fn invert(m: &Mat3) -> Option<Mat3> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det.abs() < 1e-12 {
        return None;
    }
    let c =
        |r0: usize, c0: usize, r1: usize, c1: usize| m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0];
    Some([
        [
            c(1, 1, 2, 2) / det,
            -c(0, 1, 2, 2) / det,
            c(0, 1, 1, 2) / det,
        ],
        [
            -c(1, 0, 2, 2) / det,
            c(0, 0, 2, 2) / det,
            -c(0, 0, 1, 2) / det,
        ],
        [
            c(1, 0, 2, 1) / det,
            -c(0, 0, 2, 1) / det,
            c(0, 0, 1, 1) / det,
        ],
    ])
}

/// A 3 × 3 matrix as three padded rows, the layout of a WGSL `mat3x3`-like uniform
/// (`array<vec4<f32>, 3>`).
pub fn to_rows(m: &Mat3) -> [[f32; 4]; 3] {
    m.map(|r| [r[0] as f32, r[1] as f32, r[2] as f32, 0.0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_balance_warms_cools_and_rests_at_identity() {
        assert!(close(&white_balance(0.0, 0.0), &IDENTITY, 1e-9));
        let grey = [0.18, 0.18, 0.18];
        let warm = mul_vec(&white_balance(60.0, 0.0), grey);
        let cool = mul_vec(&white_balance(-60.0, 0.0), grey);
        assert!(warm[0] > warm[2] * 1.15, "warmer: {warm:?}");
        assert!(cool[2] > cool[0] * 1.15, "cooler: {cool:?}");
        let magenta = mul_vec(&white_balance(0.0, 60.0), grey);
        assert!(
            magenta[1] < magenta[0] && magenta[1] < magenta[2],
            "{magenta:?}"
        );
        // Luminance stays about the same.
        let y = |c: [f64; 3]| (0..3).map(|i| rec2020_luma()[i] * c[i]).sum::<f64>();
        assert!(
            (y(warm) / y(grey) - 1.0).abs() < 0.05,
            "{}",
            y(warm) / y(grey)
        );
    }

    fn close(a: &Mat3, b: &Mat3, tol: f64) -> bool {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(x, y)| (x - y).abs() < tol)
    }

    #[test]
    fn standard_matrices() {
        // ITU-R BT.2087 sRGB/BT.709 → BT.2020.
        let expected = [
            [0.6274, 0.3293, 0.0433],
            [0.0691, 0.9195, 0.0114],
            [0.0164, 0.0880, 0.8956],
        ];
        assert!(
            close(&srgb_to_rec2020(), &expected, 1e-3),
            "{:?}",
            srgb_to_rec2020()
        );
        let y = rec2020_luma();
        assert!(
            (y[0] - 0.2627).abs() < 1e-3
                && (y[1] - 0.6780).abs() < 1e-3
                && (y[2] - 0.0593).abs() < 1e-3
        );
        assert!(close(
            &mul(&srgb_to_rec2020(), &rec2020_to_srgb()),
            &IDENTITY,
            1e-12
        ));
        // White stays white.
        let w = mul_vec(&srgb_to_rec2020(), [1.0, 1.0, 1.0]);
        assert!(w.iter().all(|v| (v - 1.0).abs() < 1e-9));
    }

    #[test]
    fn camera_matrix_keeps_white_neutral() {
        // Canon EOS 5D Mark II's Adobe ColorMatrix (XYZ → camera, ×10000 in dcraw's table).
        let cam_xyz = [
            [0.4716, 0.0603, -0.0830],
            [-0.7798, 1.5474, 0.2480],
            [-0.1496, 0.1937, 0.6651],
        ];
        let m = camera_to_rec2020(Some(cam_xyz), [[0.0; 3]; 3]);
        let white = mul_vec(&m, [1.0, 1.0, 1.0]);
        assert!(white.iter().all(|v| (v - 1.0).abs() < 1e-6), "{white:?}");
        // Without a camera matrix: LibRaw's camera → sRGB, carried into Rec.2020.
        let fallback = camera_to_rec2020(None, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        assert!(close(&fallback, &srgb_to_rec2020(), 1e-12));
    }
}
