//! The Tone Curve's interpolation: a monotone cubic through the points (Fritsch–Carlson), so
//! the curve never overshoots between points. Used by the renderer and by the curve editor.

/// The curve through `points` (sorted by x, x from 0 to 1) at `x` (clamped to 0..1).
pub fn curve_at(points: &[[f64; 2]], x: f64) -> f64 {
    let p = distinct(points);
    match p.len() {
        0 => x,
        1 => p[0][1],
        _ => {
            let m = tangents(&p);
            let x = x.clamp(p[0][0], p[p.len() - 1][0]);
            let k = p
                .windows(2)
                .position(|w| x <= w[1][0])
                .unwrap_or(p.len() - 2);
            let (a, b) = (p[k], p[k + 1]);
            let h = b[0] - a[0];
            let t = (x - a[0]) / h;
            let (t2, t3) = (t * t, t * t * t);
            (2.0 * t3 - 3.0 * t2 + 1.0) * a[1]
                + (t3 - 2.0 * t2 + t) * h * m[k]
                + (-2.0 * t3 + 3.0 * t2) * b[1]
                + (t3 - t2) * h * m[k + 1]
        }
    }
}

/// The points with distinct x (the later of two at the same x wins).
fn distinct(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    for &p in points {
        match out.last_mut() {
            Some(last) if (p[0] - last[0]).abs() < 1e-6 => *last = p,
            _ => out.push(p),
        }
    }
    out
}

/// Fritsch–Carlson tangents.
fn tangents(p: &[[f64; 2]]) -> Vec<f64> {
    let n = p.len();
    let d: Vec<f64> = p
        .windows(2)
        .map(|w| (w[1][1] - w[0][1]) / (w[1][0] - w[0][0]))
        .collect();
    let mut m = vec![0.0; n];
    m[0] = d[0];
    m[n - 1] = d[n - 2];
    for k in 1..n - 1 {
        m[k] = if d[k - 1] * d[k] <= 0.0 {
            0.0
        } else {
            (d[k - 1] + d[k]) / 2.0
        };
    }
    for k in 0..n - 1 {
        if d[k] == 0.0 {
            m[k] = 0.0;
            m[k + 1] = 0.0;
            continue;
        }
        let (a, b) = (m[k] / d[k], m[k + 1] / d[k]);
        let s = a * a + b * b;
        if s > 9.0 {
            let t = 3.0 / s.sqrt();
            m[k] = t * a * d[k];
            m[k + 1] = t * b * d[k];
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_line_and_points_hit() {
        let line = [[0.0, 0.0], [1.0, 1.0]];
        for x in [0.0, 0.25, 0.7, 1.0] {
            assert!((curve_at(&line, x) - x).abs() < 1e-12);
        }
        let s = [[0.0, 0.0], [0.25, 0.15], [0.75, 0.85], [1.0, 1.0]];
        for p in s {
            assert!((curve_at(&s, p[0]) - p[1]).abs() < 1e-12);
        }
        // Monotone data stays monotone (no overshoot).
        let mut last = -1.0;
        for i in 0..=100 {
            let y = curve_at(&s, i as f64 / 100.0);
            assert!(y >= last && (0.0..=1.0).contains(&y), "{y}");
            last = y;
        }
    }
}
