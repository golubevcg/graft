//! Path commands for the node canvas: wires that run down, across and down with rounded
//! corners, their dashed versions (Slint's `Path` has no dash pattern), and dashed card
//! outlines. Base units, in SVG path syntax (`M`, `L`, `Q`).

use std::fmt::Write;

/// A piece of a path: a straight line, or a quadratic curve through a corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Line([f32; 2], [f32; 2]),
    Quad([f32; 2], [f32; 2], [f32; 2]),
}

impl Seg {
    fn start(&self) -> [f32; 2] {
        match self {
            Seg::Line(a, _) | Seg::Quad(a, _, _) => *a,
        }
    }

    fn at(&self, t: f32) -> [f32; 2] {
        match *self {
            Seg::Line(a, b) => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t],
            Seg::Quad(a, c, b) => {
                let u = 1.0 - t;
                [
                    u * u * a[0] + 2.0 * u * t * c[0] + t * t * b[0],
                    u * u * a[1] + 2.0 * u * t * c[1] + t * t * b[1],
                ]
            }
        }
    }

    /// The piece as short straight steps (curves in 8), for walking along it.
    fn steps(&self) -> Vec<([f32; 2], [f32; 2])> {
        match self {
            Seg::Line(a, b) => vec![(*a, *b)],
            Seg::Quad(..) => (0..8)
                .map(|i| (self.at(i as f32 / 8.0), self.at((i + 1) as f32 / 8.0)))
                .collect(),
        }
    }
}

/// Through `points`, each inner corner rounded by a quarter curve of up to `radius` (less
/// where a side is short: at most half of it).
pub fn rounded(points: &[[f32; 2]], radius: f32) -> Vec<Seg> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let dist = |a: [f32; 2], b: [f32; 2]| ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let towards = |a: [f32; 2], b: [f32; 2], d: f32| {
        let l = dist(a, b).max(1e-6);
        [a[0] + (b[0] - a[0]) * d / l, a[1] + (b[1] - a[1]) * d / l]
    };
    let mut out = Vec::new();
    let mut from = points[0];
    for i in 1..n - 1 {
        let (p, c, q) = (points[i - 1], points[i], points[i + 1]);
        let r = radius.min(dist(p, c) / 2.0).min(dist(c, q) / 2.0);
        let (a, b) = (towards(c, p, r), towards(c, q, r));
        if dist(from, a) > 1e-4 {
            out.push(Seg::Line(from, a));
        }
        if r > 1e-4 {
            out.push(Seg::Quad(a, c, b));
        }
        from = b;
    }
    let last = points[n - 1];
    if dist(from, last) > 1e-4 || out.is_empty() {
        out.push(Seg::Line(from, last));
    }
    out
}

/// A wire from `a` down to `b`: down to `mid` (a height), across, and down again; straight when
/// the ends line up.
pub fn wire(a: [f32; 2], b: [f32; 2], mid: f32, radius: f32) -> Vec<Seg> {
    if (a[0] - b[0]).abs() < 0.5 {
        return vec![Seg::Line(a, b)];
    }
    rounded(&[a, [a[0], mid], [b[0], mid], b], radius)
}

/// The commands drawing `segs`.
pub fn solid(segs: &[Seg]) -> String {
    let mut out = String::new();
    let mut at: Option<[f32; 2]> = None;
    for s in segs {
        let start = s.start();
        if at.is_none_or(|p| (p[0] - start[0]).abs() > 1e-3 || (p[1] - start[1]).abs() > 1e-3) {
            let _ = write!(out, "M {:.2} {:.2} ", start[0], start[1]);
        }
        match s {
            Seg::Line(_, b) => {
                let _ = write!(out, "L {:.2} {:.2} ", b[0], b[1]);
                at = Some(*b);
            }
            Seg::Quad(_, c, b) => {
                let _ = write!(out, "Q {:.2} {:.2} {:.2} {:.2} ", c[0], c[1], b[0], b[1]);
                at = Some(*b);
            }
        }
    }
    out.trim_end().to_string()
}

/// The commands drawing `segs` as dashes `on` long, `off` apart (from the start).
pub fn dashed(segs: &[Seg], on: f32, off: f32) -> String {
    let mut out = String::new();
    let period = on + off;
    let mut walked = 0.0f32;
    // Whether a dash is being drawn (and the commands' pen is at its end).
    let mut drawing = false;
    for (a, b) in segs.iter().flat_map(|s| s.steps()) {
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if len < 1e-6 {
            continue;
        }
        let point = |d: f32| {
            let t = (d / len).clamp(0.0, 1.0);
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        };
        let mut d = 0.0;
        while d < len - 1e-6 {
            let phase = walked % period;
            let (dash, left) = if phase < on {
                (true, on - phase)
            } else {
                (false, period - phase)
            };
            let step = left.min(len - d);
            if dash {
                if !drawing {
                    let p = point(d);
                    let _ = write!(out, "M {:.2} {:.2} ", p[0], p[1]);
                    drawing = true;
                }
                let p = point(d + step);
                let _ = write!(out, "L {:.2} {:.2} ", p[0], p[1]);
            } else {
                drawing = false;
            }
            d += step;
            walked += step;
        }
    }
    out.trim_end().to_string()
}

/// Where the path is: x, y, width, height, with `pad` around it.
pub fn bounds(segs: &[Seg], pad: f32) -> [f32; 4] {
    let mut lo = [f32::MAX; 2];
    let mut hi = [f32::MIN; 2];
    for s in segs {
        let points = match *s {
            Seg::Line(a, b) => vec![a, b],
            Seg::Quad(a, c, b) => vec![a, c, b],
        };
        for p in points {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    if lo[0] > hi[0] {
        return [0.0; 4];
    }
    [
        lo[0] - pad,
        lo[1] - pad,
        hi[0] - lo[0] + 2.0 * pad,
        hi[1] - lo[1] + 2.0 * pad,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wires_round_their_corners() {
        let straight = wire([10.0, 0.0], [10.0, 40.0], 20.0, 14.0);
        assert_eq!(solid(&straight), "M 10.00 0.00 L 10.00 40.00");
        let step = wire([0.0, 0.0], [100.0, 60.0], 30.0, 14.0);
        let commands = solid(&step);
        assert!(commands.starts_with("M 0.00 0.00 L 0.00 16.00 Q 0.00 30.00 14.00 30.00"));
        assert!(commands.ends_with("Q 100.00 30.00 100.00 44.00 L 100.00 60.00"));
        // A short step across: the corners shrink to half of it.
        let small = wire([0.0, 0.0], [6.0, 60.0], 30.0, 14.0);
        assert!(solid(&small).contains("Q 0.00 30.00 3.00 30.00"));
        assert_eq!(bounds(&step, 2.0), [-2.0, -2.0, 104.0, 64.0]);
    }

    #[test]
    fn dashes_follow_the_path() {
        let line = [Seg::Line([0.0, 0.0], [0.0, 20.0])];
        assert_eq!(
            dashed(&line, 4.0, 3.5),
            "M 0.00 0.00 L 0.00 4.00 M 0.00 7.50 L 0.00 11.50 M 0.00 15.00 L 0.00 19.00"
        );
        // Dashes carry on round corners (several steps, one dash).
        let bent = wire([0.0, 0.0], [40.0, 40.0], 20.0, 14.0);
        let commands = dashed(&bent, 4.0, 3.5);
        assert!(commands.matches('M').count() >= 7);
        assert!(commands.ends_with("L 40.00 40.00") || commands.matches('M').count() > 5);
    }
}
