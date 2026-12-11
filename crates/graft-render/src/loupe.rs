//! The loupe: a rounded square over the viewer that shows the viewed output magnified, plainly
//! in the middle and bending a little near its edge, like a loupe's glass. This module works
//! out where it goes and what it shows; the renderer
//! draws it into a small texture of its own (`shaders/loupe.wgsl`) from the viewed node's
//! cached output, so moving it never re-renders the photo.
//!
//! All positions are display pixels: the viewer texture's, physical.

use crate::ViewTransform;

/// How much the loupe magnifies: relative to the viewer, or 1:1 (one pixel of the
/// full-resolution output per screen pixel).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LoupeZoom {
    X1_5,
    #[default]
    X2,
    X4,
    Actual,
}

impl LoupeZoom {
    /// In order, from the weakest.
    pub const ALL: [LoupeZoom; 4] = [
        LoupeZoom::X1_5,
        LoupeZoom::X2,
        LoupeZoom::X4,
        LoupeZoom::Actual,
    ];

    /// "1.5×", "2×", "4×" or "1:1".
    pub fn label(self) -> &'static str {
        match self {
            LoupeZoom::X1_5 => "1.5×",
            LoupeZoom::X2 => "2×",
            LoupeZoom::X4 => "4×",
            LoupeZoom::Actual => "1:1",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|z| *z == self).expect("listed")
    }

    /// `by` steps stronger (positive) or weaker (negative), stopping at the ends (the wheel).
    pub fn step(self, by: i32) -> LoupeZoom {
        let i = (self.index() as i32 + by).clamp(0, Self::ALL.len() as i32 - 1);
        Self::ALL[i as usize]
    }

    /// Loupe pixels per viewer pixel, for a viewer showing `scale` display pixels per output
    /// pixel.
    pub fn magnification(self, scale: f64) -> f64 {
        match self {
            LoupeZoom::X1_5 => 1.5,
            LoupeZoom::X2 => 2.0,
            LoupeZoom::X4 => 4.0,
            LoupeZoom::Actual => 1.0 / scale,
        }
    }

    /// The faint centre crosshair shows at the strong zooms.
    pub fn crosshair(self) -> bool {
        matches!(self, LoupeZoom::X4 | LoupeZoom::Actual)
    }
}

/// The loupe as the UI asks for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loupe {
    /// Where it looks (the pointer, eased by the UI), display pixels.
    pub focus: (f64, f64),
    /// Display pixels per logical pixel (the interface scale); the sizes below are logical.
    pub scale: f64,
    pub zoom: LoupeZoom,
    /// Side of the square, logical pixels ([`Loupe::SIZE`] unless resized; kept within
    /// [`Loupe::MIN_SIZE`]..[`Loupe::MAX_SIZE`]).
    pub size: f64,
}

impl Loupe {
    /// Side of the square at first, the sides it can be resized to, and its corner radius,
    /// logical pixels.
    pub const SIZE: f64 = 220.0;
    pub const MIN_SIZE: f64 = 120.0;
    pub const MAX_SIZE: f64 = 640.0;
    pub const RADIUS: f64 = 20.0;
    /// Room around the square for its shadow (0 6 16 px), logical pixels.
    pub const MARGIN: f64 = 32.0;
    /// The edge's bend: within EDGE_WIDTH logical pixels of the edge, pixels look up to
    /// EDGE_BULGE further out than plain magnification (the shader's `bulge`).
    pub const EDGE_WIDTH: f64 = 26.0;
    pub const EDGE_BULGE: f64 = 0.3;

    /// Side of the square, whole display pixels.
    pub fn side(&self) -> f64 {
        (self.size.clamp(Self::MIN_SIZE, Self::MAX_SIZE) * self.scale).round()
    }

    /// The shadow's room on each side, whole display pixels.
    pub fn margin(&self) -> f64 {
        (Self::MARGIN * self.scale).ceil()
    }

    /// Side of the loupe's texture (square plus shadow), display pixels.
    pub fn texture_size(&self) -> u32 {
        (self.side() + 2.0 * self.margin()) as u32
    }

    /// How much further out than plain magnification the loupe pixel at `offset` (display
    /// pixels from the square's centre) looks.
    fn bulge(&self, offset: (f64, f64)) -> f64 {
        let half = self.side() / 2.0;
        let r = Self::RADIUS * self.scale;
        let q = (offset.0.abs() - half + r, offset.1.abs() - half + r);
        let outside = q.0.max(0.0).hypot(q.1.max(0.0)) + q.0.max(q.1).min(0.0) - r;
        let edge = Self::EDGE_WIDTH * self.scale;
        let x = (-outside / edge).clamp(0.0, 1.0);
        let t = 1.0 - x * x * (3.0 - 2.0 * x);
        1.0 + Self::EDGE_BULGE * t * t
    }

    /// The offset from the square's centre whose pixel shows what would be `plain` from it
    /// without the bend. Along a ray from the centre, offset × bend only grows, so a bisection
    /// finds it.
    fn unbend(&self, plain: (f64, f64)) -> (f64, f64) {
        let len = plain.0.hypot(plain.1);
        if len == 0.0 {
            return (0.0, 0.0);
        }
        let dir = (plain.0 / len, plain.1 / len);
        let (mut lo, mut hi) = (len / (1.0 + Self::EDGE_BULGE), len);
        for _ in 0..50 {
            let mid = (lo + hi) / 2.0;
            if mid * self.bulge((dir.0 * mid, dir.1 * mid)) < len {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let s = (lo + hi) / 2.0;
        (dir.0 * s, dir.1 * s)
    }
}

/// Where the loupe is drawn and what it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoupePlacement {
    /// The square's top-left, whole display pixels.
    pub frame: (f64, f64),
    /// The loupe texture's top-left (the square less the shadow's margin).
    pub texture: (f64, f64),
    /// The viewer position shown at the square's centre.
    pub centre: (f64, f64),
    /// Loupe pixels per viewer pixel.
    pub magnification: f64,
    /// The focus point in the texture (the crosshair), texture pixels.
    pub cross: (f64, f64),
    pub zoom: LoupeZoom,
}

/// Places `loupe` over a `display`-pixel viewer that shows an `output`-pixel image through
/// `transform`. The square stays inside the visible part of the photo, and what it shows stays
/// inside the image, so it never shows the background: near an edge the focus point moves off
/// the square's centre instead.
pub fn place(
    loupe: &Loupe,
    transform: ViewTransform,
    output: (u32, u32),
    display: (u32, u32),
) -> LoupePlacement {
    let side = loupe.side();
    let margin = loupe.margin();
    let z = loupe.zoom.magnification(transform.scale.0);
    // `v` kept within [lo + half, hi - half], or the middle when that is empty.
    let within = |v: f64, (lo, hi): (f64, f64), half: f64| {
        if hi - lo >= 2.0 * half {
            v.clamp(lo + half, hi - half)
        } else {
            (lo + hi) / 2.0
        }
    };
    let image = |axis: usize| {
        let (origin, scale, size) = match axis {
            0 => (transform.origin.0, transform.scale.0, output.0),
            _ => (transform.origin.1, transform.scale.1, output.1),
        };
        (-origin * scale, (size as f64 - origin) * scale)
    };
    let visible = |axis: usize, size: u32| {
        let (lo, hi) = image(axis);
        (lo.max(0.0), hi.min(size as f64))
    };
    let frame = (
        (within(loupe.focus.0, visible(0, display.0), side / 2.0) - side / 2.0).round(),
        (within(loupe.focus.1, visible(1, display.1), side / 2.0) - side / 2.0).round(),
    );
    // The edge looks furthest out: keep that inside the image too.
    let reach = side * (1.0 + Loupe::EDGE_BULGE) / (2.0 * z);
    let mut centre = (
        within(loupe.focus.0, image(0), reach),
        within(loupe.focus.1, image(1), reach),
    );
    if loupe.zoom == LoupeZoom::Actual {
        // Loupe pixel centres on output pixel centres, so 1:1 is crisp.
        let snap = |c: f64, origin: f64, scale: f64| {
            let first = (origin + c / scale - side / 2.0).round();
            (first + side / 2.0 - origin) * scale
        };
        centre = (
            snap(centre.0, transform.origin.0, transform.scale.0),
            snap(centre.1, transform.origin.1, transform.scale.1),
        );
    }
    let texture = (frame.0 - margin, frame.1 - margin);
    // The focus point where the square shows it, bend included.
    let half = side / 2.0;
    let edge = half * (1.0 + Loupe::EDGE_BULGE);
    let plain = (
        ((loupe.focus.0 - centre.0) * z).clamp(-edge, edge),
        ((loupe.focus.1 - centre.1) * z).clamp(-edge, edge),
    );
    let (ax, ay) = loupe.unbend(plain);
    let at = (ax.clamp(-half, half), ay.clamp(-half, half));
    LoupePlacement {
        frame,
        texture,
        centre,
        magnification: z,
        cross: (margin + half + at.0, margin + half + at.1),
        zoom: loupe.zoom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1000 × 800 output fitted at half size into a 600 × 500 viewer, centred.
    fn fitted() -> (ViewTransform, (u32, u32), (u32, u32)) {
        let t = ViewTransform {
            origin: (-100.0, -100.0),
            scale: (0.5, 0.5),
        };
        (t, (1000, 800), (600, 500))
    }

    fn loupe(focus: (f64, f64), zoom: LoupeZoom) -> Loupe {
        Loupe {
            focus,
            scale: 0.5,
            zoom,
            size: Loupe::SIZE,
        }
    }

    #[test]
    fn zoom_steps() {
        assert_eq!(LoupeZoom::default(), LoupeZoom::X2);
        assert_eq!(LoupeZoom::X2.step(1), LoupeZoom::X4);
        assert_eq!(LoupeZoom::Actual.step(1), LoupeZoom::Actual);
        assert_eq!(LoupeZoom::X1_5.step(-1), LoupeZoom::X1_5);
        let labels: Vec<_> = LoupeZoom::ALL.iter().map(|z| z.label()).collect();
        assert_eq!(labels, ["1.5×", "2×", "4×", "1:1"]);
        assert!(!LoupeZoom::X2.crosshair() && LoupeZoom::X4.crosshair());
    }

    #[test]
    fn centred_on_the_focus_away_from_the_edges() {
        let (t, output, display) = fitted();
        // The photo covers display x 50..550, y 50..450; the square is 110 px.
        let p = place(&loupe((300.0, 250.0), LoupeZoom::X2), t, output, display);
        assert_eq!(p.frame, (245.0, 195.0));
        assert_eq!(p.texture, (229.0, 179.0));
        assert_eq!(p.centre, (300.0, 250.0));
        assert_eq!(p.magnification, 2.0);
        assert_eq!(p.cross, (71.0, 71.0));
    }

    #[test]
    fn resized_it_stays_square_round_its_focus() {
        let (t, output, display) = fitted();
        let sized = |size: f64| Loupe {
            size,
            ..loupe((300.0, 250.0), LoupeZoom::X2)
        };
        // 300 logical px at scale 0.5: a 150 px square, still centred on the focus, its
        // texture the square and the shadow's room.
        let big = sized(300.0);
        let p = place(&big, t, output, display);
        assert_eq!(big.side(), 150.0);
        assert_eq!(big.texture_size(), 150 + 2 * 16);
        assert_eq!(p.frame, (225.0, 175.0));
        assert_eq!(p.centre, (300.0, 250.0));
        // Kept within its limits.
        assert_eq!(sized(10.0).side(), Loupe::MIN_SIZE / 2.0);
        assert_eq!(sized(5000.0).side(), Loupe::MAX_SIZE / 2.0);
        // The biggest (320 px here) still fits inside the photo, round the focus.
        let p = place(&sized(Loupe::MAX_SIZE), t, output, display);
        assert_eq!(p.frame, (300.0 - 160.0, 250.0 - 160.0));
    }

    #[test]
    fn stays_inside_the_photo_at_its_edges() {
        let (t, output, display) = fitted();
        let p = place(&loupe((52.0, 448.0), LoupeZoom::X2), t, output, display);
        // The square fits in the photo, against its lower-left corner.
        assert_eq!(p.frame, (50.0, 340.0));
        // It shows the corner itself, not beyond: 55 viewer px at 2×, more at the bent edge.
        let reach = 27.5 * (1.0 + Loupe::EDGE_BULGE);
        assert_eq!(p.centre, (50.0 + reach, 450.0 - reach));
        // The focus point sits off-centre, near the corner, where the bent edge shows it.
        let l = loupe((52.0, 448.0), LoupeZoom::X2);
        let at = (p.cross.0 - 16.0 - 55.0, p.cross.1 - 16.0 - 55.0);
        let k = l.bulge(at);
        let shown = (p.centre.0 + at.0 * k / 2.0, p.centre.1 + at.1 * k / 2.0);
        assert!(
            (shown.0 - 52.0).abs() < 1e-6 && (shown.1 - 448.0).abs() < 1e-6,
            "{shown:?}"
        );
        assert!(at.0 > -55.0 && at.1 < 55.0, "inside the square: {at:?}");
        assert!(at.0 < -40.0 && at.1 > 40.0, "{at:?}");
    }

    #[test]
    fn plain_in_the_middle_bent_at_the_edge() {
        let l = loupe((0.0, 0.0), LoupeZoom::X2);
        // 110 px square at scale 0.5: the bend reaches 13 px in.
        assert_eq!(l.bulge((0.0, 0.0)), 1.0);
        assert_eq!(l.bulge((55.0 - 13.0, 0.0)), 1.0);
        assert!((l.bulge((55.0, 0.0)) - 1.3).abs() < 1e-9);
        let mid = l.bulge((55.0 - 6.5, 0.0));
        assert!(mid > 1.0 && mid < 1.3, "{mid}");
        // Unbending finds the pixel that shows a plain offset.
        let at = l.unbend((60.0, 0.0));
        assert!(
            (at.0 * l.bulge(at) - 60.0).abs() < 1e-6 && at.0 < 55.0,
            "{at:?}"
        );
    }

    #[test]
    fn actual_size_shows_output_pixels_one_to_one() {
        let (t, output, display) = fitted();
        let p = place(
            &loupe((300.3, 250.0), LoupeZoom::Actual),
            t,
            output,
            display,
        );
        assert_eq!(p.magnification, 2.0);
        // The square's first pixel starts on a whole output pixel.
        let first = t.origin.0 + p.centre.0 / t.scale.0 - 110.0 / 2.0;
        assert_eq!(first.fract(), 0.0);
    }
}
