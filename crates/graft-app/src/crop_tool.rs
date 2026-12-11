//! The crop tool (docs/PRODUCT.md, "Crop & Level"): while the Crop node is open, the viewer
//! shows the whole turned photo (the node rendered with [`preview`] settings), and the crop's
//! frame is edited on it: handles, moving, straightening. Positions are the preview's pixels
//! (the turned photo's bounding box, at the working resolution).

use graft_core::{NodeKind, Params, Value, crop_geometry, crop_ratio, crop_settings};

/// What a press on the preview takes hold of (the UI works it out from the pointer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Outside,
    Inside,
    Nw,
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
}

impl Zone {
    /// The UI's number (`crop-zone` in app.slint).
    pub fn from_index(i: i32) -> Zone {
        use Zone::*;
        [Outside, Inside, Nw, N, Ne, E, Se, S, Sw, W]
            .get(usize::try_from(i).unwrap_or(0))
            .copied()
            .unwrap_or(Outside)
    }

    /// The edges it moves: left, top, right, bottom.
    fn edges(self) -> [bool; 4] {
        use Zone::*;
        match self {
            Nw => [true, true, false, false],
            N => [false, true, false, false],
            Ne => [false, true, true, false],
            E => [false, false, true, false],
            Se => [false, false, true, true],
            S => [false, false, false, true],
            Sw => [true, false, false, true],
            W => [true, false, false, false],
            Outside | Inside => [false; 4],
        }
    }
}

fn angle(params: &Params) -> f64 {
    params.float(NodeKind::Crop, "angle").to_radians()
}

/// The turned photo's bounding box (pixels): the preview's size.
pub fn bounds(params: &Params, input: (u32, u32)) -> (f64, f64) {
    let a = angle(params);
    let (w, h) = (input.0 as f64, input.1 as f64);
    let (c, s) = (a.cos().abs(), a.sin().abs());
    (w * c + h * s, w * s + h * c)
}

/// The settings that render the whole turned photo: no Auto-crop, the bounding box's aspect,
/// nothing cropped away.
pub fn preview(params: &Params, input: (u32, u32)) -> Params {
    let (bw, bh) = bounds(params, input);
    let mut p = params.clone();
    for (k, v) in [
        ("aspect", Value::from("custom")),
        ("ratio", (bw / bh).into()),
        ("constrain", false.into()),
        ("zoom", 100.0.into()),
        ("x", 0.0.into()),
        ("y", 0.0.into()),
    ] {
        p = with(&p, k, v);
    }
    p
}

fn with(params: &Params, key: &str, value: Value) -> Params {
    let mut values: Vec<(&str, Value)> = params.iter().map(|(k, v)| (k, v.clone())).collect();
    values.retain(|(k, _)| *k != key);
    values.push((key, value));
    Params::with(&values)
}

/// The crop's frame on the preview: left, top, right, bottom.
pub fn frame(params: &Params, input: (u32, u32)) -> [f64; 4] {
    let (bw, bh) = bounds(params, input);
    let g = crop_geometry(params, input);
    let (cx, cy) = (bw / 2.0 + g.offset.0, bh / 2.0 + g.offset.1);
    let (w, h) = (g.size.0 as f64, g.size.1 as f64);
    [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0]
}

/// The frame `start`, dragged at `zone` from `from` to `to`: moved, or its edges following
/// the pointer (no smaller than `min` either way); with `lock` (width over height) the
/// aspect holds, the corner opposite (or the middle of the edge opposite) staying put.
pub fn drag(
    start: [f64; 4],
    zone: Zone,
    from: (f64, f64),
    to: (f64, f64),
    lock: Option<f64>,
    min: f64,
) -> [f64; 4] {
    let [x0, y0, x1, y1] = start;
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if zone == Zone::Inside {
        return [x0 + dx, y0 + dy, x1 + dx, y1 + dy];
    }
    let [l, t, r, b] = zone.edges();
    if !(l || t || r || b) {
        return start;
    }
    // Free: each moved edge follows the pointer.
    let mut f = start;
    if l {
        f[0] = (x0 + dx).min(x1 - min);
    }
    if r {
        f[2] = (x1 + dx).max(x0 + min);
    }
    if t {
        f[1] = (y0 + dy).min(y1 - min);
    }
    if b {
        f[3] = (y1 + dy).max(y0 + min);
    }
    let Some(ratio) = lock else { return f };
    let (w, h) = (f[2] - f[0], f[3] - f[1]);
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    match (l || r, t || b) {
        // A corner: the larger change wins, the other follows; the opposite corner stays.
        (true, true) => {
            let (w, h) = if w / h > ratio {
                (w, w / ratio)
            } else {
                (h * ratio, h)
            };
            let x = if l { [x1 - w, x1] } else { [x0, x0 + w] };
            let y = if t { [y1 - h, y1] } else { [y0, y0 + h] };
            [x[0], y[0], x[1], y[1]]
        }
        // A side: the other dimension follows about the middle.
        (true, false) => {
            let h = w / ratio;
            [f[0], cy - h / 2.0, f[2], cy + h / 2.0]
        }
        _ => {
            let w = h * ratio;
            [cx - w / 2.0, f[1], cx + w / 2.0, f[3]]
        }
    }
}

/// The settings that give frame `f` (on the preview): its size and place; unlocked, an aspect
/// that changed becomes Custom with its ratio. Clamped as the settings are (the frame shown
/// afterwards is always a valid one).
pub fn settings(params: &Params, input: (u32, u32), f: [f64; 4]) -> Vec<(&'static str, Value)> {
    let k = NodeKind::Crop;
    let (bw, bh) = bounds(params, input);
    let (w, h) = (f[2] - f[0], f[3] - f[1]);
    let current = crop_ratio(params, input);
    let mut out = Vec::new();
    if !params.bool(k, "lock") && ((w / h) / current - 1.0).abs() >= 1e-3 {
        out.push(("aspect", Value::from("custom")));
        out.push(("ratio", (w / h).into()));
    }
    let offset = (
        (f[0] + f[2]) / 2.0 - bw / 2.0,
        (f[1] + f[3]) / 2.0 - bh / 2.0,
    );
    let mut target = params.clone();
    for (key, value) in &out {
        target = with(&target, key, value.clone());
    }
    let (zoom, x, y) = crop_settings(&target, input, offset, h);
    // A crop from version 1 moves as today's once edited here.
    out.push(("room", "photo".into()));
    out.extend([("zoom", zoom.into()), ("x", x.into()), ("y", y.into())]);
    out
}

/// The angle (degrees) that levels a line drawn from `a` to `b` on the preview (or makes it
/// vertical, if it is nearer that), from the current `angle`; within Crop's ±45°.
pub fn level(angle: f64, a: (f64, f64), b: (f64, f64)) -> f64 {
    let mut tilt = (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
    // A line has no direction: within (−90, 90].
    if tilt > 90.0 {
        tilt -= 180.0;
    } else if tilt <= -90.0 {
        tilt += 180.0;
    }
    if tilt.abs() > 45.0 {
        tilt -= 90.0 * tilt.signum();
    }
    (angle + tilt).clamp(-45.0, 45.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crop(values: &[(&str, Value)]) -> Params {
        Params::with(values).complete(NodeKind::Crop).unwrap()
    }

    #[test]
    fn the_preview_is_the_whole_turned_photo() {
        let p = crop(&[("angle", 10.0.into()), ("aspect", "1:1".into())]);
        let input = (3000, 2000);
        let (bw, bh) = bounds(&p, input);
        let size = NodeKind::Crop.output_size(&preview(&p, input), input);
        assert!((size.0 as f64 - bw).abs() <= 1.0 && (size.1 as f64 - bh).abs() <= 1.0);
        // The frame sits inside it, square, centred.
        let [x0, y0, x1, y1] = frame(&p, input);
        assert!(x0 > 0.0 && y0 > 0.0 && x1 < bw && y1 < bh);
        assert!(((x1 - x0) - (y1 - y0)).abs() <= 1.0);
        assert!(((x0 + x1) / 2.0 - bw / 2.0).abs() < 1e-9);
    }

    #[test]
    fn handles_move_edges_and_keep_a_locked_aspect() {
        let start = [100.0, 100.0, 300.0, 200.0];
        // Inside: moves.
        assert_eq!(
            drag(start, Zone::Inside, (0.0, 0.0), (10.0, -5.0), None, 10.0),
            [110.0, 95.0, 310.0, 195.0]
        );
        // A free corner: both edges follow.
        assert_eq!(
            drag(start, Zone::Se, (300.0, 200.0), (350.0, 210.0), None, 10.0),
            [100.0, 100.0, 350.0, 210.0]
        );
        // Locked 2:1: the larger change wins, the top-left corner stays.
        assert_eq!(
            drag(
                start,
                Zone::Se,
                (300.0, 200.0),
                (350.0, 210.0),
                Some(2.0),
                10.0
            ),
            [100.0, 100.0, 350.0, 225.0]
        );
        // A locked side: the other dimension about the middle.
        assert_eq!(
            drag(
                start,
                Zone::E,
                (300.0, 150.0),
                (400.0, 150.0),
                Some(2.0),
                10.0
            ),
            [100.0, 75.0, 400.0, 225.0]
        );
        // Never smaller than the minimum, nor turned inside out.
        let shrunk = drag(start, Zone::W, (100.0, 150.0), (900.0, 150.0), None, 10.0);
        assert_eq!(shrunk[0], 290.0);
    }

    #[test]
    fn a_dragged_frame_becomes_settings() {
        let input = (3000, 2000);
        let p = crop(&[("lock", false.into())]);
        // A free frame, the photo's left half: Custom 0.75, against the left edge.
        let s = settings(&p, input, [0.0, 0.0, 1500.0, 2000.0]);
        let value = |k: &str| s.iter().find(|(key, _)| *key == k).map(|(_, v)| v.clone());
        assert_eq!(value("aspect"), Some("custom".into()));
        assert_eq!(value("ratio"), Some(Value::Float(0.75)));
        assert_eq!(value("x"), Some(Value::Float(-100.0)));
        assert_eq!(value("room"), Some("photo".into()));
        // A smaller one, near the left edge.
        let s = settings(&p, input, [0.0, 500.0, 750.0, 1500.0]);
        let value = |k: &str| s.iter().find(|(key, _)| *key == k).map(|(_, v)| v.clone());
        assert_eq!(value("x"), Some(Value::Float(-100.0)));
        assert_eq!(value("zoom"), Some(Value::Float(200.0)));
        // Locked: the aspect stays, the frame is the largest of it.
        let locked = crop(&[]);
        let s = settings(&locked, input, [0.0, 0.0, 1500.0, 2000.0]);
        assert!(s.iter().all(|(k, _)| *k != "aspect"));
    }

    #[test]
    fn a_line_on_the_horizon_levels_it() {
        // Down to the right by 3°: turn back by 3° (the angle grows), from 1°.
        let b = (100.0, 100.0 * 3.0f64.to_radians().tan());
        assert!((level(1.0, (0.0, 0.0), b) - 4.0).abs() < 1e-9);
        // Drawn right to left: the same line.
        assert!((level(1.0, b, (0.0, 0.0)) - 4.0).abs() < 1e-9);
        // Nearly vertical: made vertical.
        let v = (100.0 * 2.0f64.to_radians().tan(), 100.0);
        assert!((level(0.0, (0.0, 0.0), v) + 2.0).abs() < 1e-9);
        assert_eq!(level(40.0, (0.0, 0.0), (100.0, 30.0)), 45.0);
    }
}
