//! Viewer zoom and pan: where the photo sits in the viewer area.
//!
//! All sizes are physical pixels. "Output" pixels are the viewed node's output at full working
//! resolution, so 100% zoom (scale 1) shows one output pixel per screen pixel.
//!
//! Fit keeps the photo fitted as the viewer changes size. Otherwise the photo goes where it is
//! zoomed and panned (smaller than fitted too, to make room for the nodes), as long as a strip
//! of it stays on screen.

use graft_render::ViewTransform;

/// Margin around a fitted photo, in physical pixels at scale factor 1.
pub const FIT_MARGIN: f64 = 16.0;
/// Most zoom allowed (output pixels shown 16× larger).
pub const MAX_SCALE: f64 = 16.0;
/// Zoom change per scroll notch.
pub const SCROLL_STEP: f64 = 1.25;
/// Least zoom, relative to fitted.
pub const MIN_FIT: f64 = 0.1;
/// At least this much of the photo stays on screen (or half of it, if it's smaller).
pub const KEEP: f64 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    /// The whole photo fitted into the viewer, with a margin.
    Fit,
    /// `scale` screen pixels per output pixel, with the output point at `center` (in 0..1 of
    /// the output's size) in the middle of the viewer.
    At { scale: f64, center: (f64, f64) },
}

/// The viewer geometry a transform is computed for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Viewer area, physical pixels.
    pub viewer: (u32, u32),
    /// Fit margin, physical pixels.
    pub margin: f64,
    /// Kept free under a fitted photo (the photo toolbar's place), physical pixels.
    pub room: f64,
}

impl Viewport {
    pub fn fit_scale(&self, output: (u32, u32)) -> f64 {
        let w = (self.viewer.0 as f64 - 2.0 * self.margin).max(1.0);
        let h = (self.viewer.1 as f64 - 2.0 * self.margin - self.room).max(1.0);
        (w / output.0 as f64).min(h / output.1 as f64)
    }

    /// Where the output appears in the viewer for `zoom`.
    pub fn transform(&self, zoom: Zoom, output: (u32, u32)) -> ViewTransform {
        let (vw, vh) = (self.viewer.0 as f64, self.viewer.1 as f64);
        let (ow, oh) = (output.0 as f64, output.1 as f64);
        let (scale, center) = match zoom {
            Zoom::Fit => (self.fit_scale(output), (0.5, 0.5)),
            Zoom::At { scale, center } => (scale, center),
        };
        // Fitted, the photo is centred above the room kept under it.
        let vh_fit = match zoom {
            Zoom::Fit => (vh - self.room).max(1.0),
            Zoom::At { .. } => vh,
        };
        // One axis: the output coordinate at the viewer's left/top edge, with `c` in the
        // middle; a strip of the photo kept on screen. Whole screen pixels, so 100% and other
        // integer zooms land exactly on the pixel grid.
        let axis = |view: f64, out: f64, c: f64| {
            let shown = view / scale;
            let keep = KEEP.min(out * scale / 2.0) / scale;
            let origin = (c * out - shown / 2.0).clamp(keep - shown, out - keep);
            (origin * scale).round() / scale
        };
        ViewTransform {
            origin: (axis(vw, ow, center.0), axis(vh_fit, oh, center.1)),
            scale: (scale, scale),
        }
    }

    /// The photo's rectangle on screen, clipped to the viewer: (x, y, w, h), physical pixels.
    pub fn photo_rect(&self, t: &ViewTransform, output: (u32, u32)) -> (f64, f64, f64, f64) {
        let x0 = (-t.origin.0 * t.scale.0).max(0.0);
        let y0 = (-t.origin.1 * t.scale.1).max(0.0);
        let x1 = ((output.0 as f64 - t.origin.0) * t.scale.0).min(self.viewer.0 as f64);
        let y1 = ((output.1 as f64 - t.origin.1) * t.scale.1).min(self.viewer.1 as f64);
        (x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }

    /// Click on the photo: from fit, zoom to 100% keeping the clicked point under the cursor;
    /// when zoomed, back to fit.
    pub fn click(&self, zoom: Zoom, output: (u32, u32), cursor: (f64, f64)) -> Zoom {
        match zoom {
            Zoom::Fit => self.zoom_about(zoom, output, cursor, 1.0),
            Zoom::At { .. } => Zoom::Fit,
        }
    }

    /// Scroll over the photo: zoom in (`notches` > 0) or out around the cursor, down to a
    /// tenth of fitted. Arriving at the fitted size snaps back to fit.
    pub fn scroll(&self, zoom: Zoom, output: (u32, u32), cursor: (f64, f64), notches: f64) -> Zoom {
        let current = self.transform(zoom, output).scale.0;
        let fit = self.fit_scale(output);
        let target = (current * SCROLL_STEP.powf(notches)).clamp(fit * MIN_FIT, MAX_SCALE);
        if (target / fit - 1.0).abs() < 0.02 {
            return Zoom::Fit;
        }
        self.zoom_about(zoom, output, cursor, target)
    }

    /// Drag (a middle drag at any zoom, a plain one when zoomed): move the photo by `delta`
    /// screen pixels.
    pub fn pan(&self, zoom: Zoom, output: (u32, u32), delta: (f64, f64)) -> Zoom {
        let scale = match zoom {
            Zoom::At { scale, .. } => scale,
            Zoom::Fit => self.fit_scale(output),
        };
        let t = self.transform(zoom, output);
        let center_px = |origin: f64, view: f64, d: f64| origin + (view / 2.0 - d) / scale;
        let center = (
            center_px(t.origin.0, self.viewer.0 as f64, delta.0) / output.0 as f64,
            center_px(t.origin.1, self.viewer.1 as f64, delta.1) / output.1 as f64,
        );
        // Store the clamped centre, so dragging past an edge doesn't build up slack.
        let t = self.transform(Zoom::At { scale, center }, output);
        Zoom::At {
            scale,
            center: self.center_of(&t, output),
        }
    }

    /// The zoom that shows a photo of output size `to` as `zoom` shows one of size `from`: the
    /// same part of it, as large on screen. Two of one size match pixel for pixel; of different
    /// sizes, the scale is taken relative to fitted, except that 100% and 200% stay just that
    /// (what they are for is judging pixels).
    pub fn linked(&self, zoom: Zoom, from: (u32, u32), to: (u32, u32)) -> Zoom {
        match zoom {
            Zoom::At { scale, center } if from != to && scale != 1.0 && scale != 2.0 => Zoom::At {
                scale: scale * self.fit_scale(to) / self.fit_scale(from),
                center,
            },
            z => z,
        }
    }

    /// Zooms to `scale` keeping the output point under `cursor` where it is.
    fn zoom_about(&self, zoom: Zoom, output: (u32, u32), cursor: (f64, f64), scale: f64) -> Zoom {
        let t = self.transform(zoom, output);
        let point = (
            t.origin.0 + cursor.0 / t.scale.0,
            t.origin.1 + cursor.1 / t.scale.1,
        );
        let origin = (point.0 - cursor.0 / scale, point.1 - cursor.1 / scale);
        let center = (
            (origin.0 + self.viewer.0 as f64 / (2.0 * scale)) / output.0 as f64,
            (origin.1 + self.viewer.1 as f64 / (2.0 * scale)) / output.1 as f64,
        );
        let t = self.transform(Zoom::At { scale, center }, output);
        Zoom::At {
            scale,
            center: self.center_of(&t, output),
        }
    }

    fn center_of(&self, t: &ViewTransform, output: (u32, u32)) -> (f64, f64) {
        (
            (t.origin.0 + self.viewer.0 as f64 / (2.0 * t.scale.0)) / output.0 as f64,
            (t.origin.1 + self.viewer.1 as f64 / (2.0 * t.scale.1)) / output.1 as f64,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: Viewport = Viewport {
        viewer: (1000, 800),
        margin: 16.0,
        room: 0.0,
    };
    const OUT: (u32, u32) = (4000, 5000);

    #[test]
    fn fit_keeps_the_toolbars_room_free() {
        let v = Viewport { room: 40.0, ..V };
        let out = (4000, 3000);
        let t = v.transform(Zoom::Fit, out);
        let (_, y, _, h) = v.photo_rect(&t, out);
        // 800 − 32 − 40 tall at most; centred in the 760 above the room.
        assert!(h <= 728.5, "{h}");
        assert!(((y + h / 2.0) - 380.0).abs() <= 1.0, "{y} {h}");
        // Panning from there doesn't make it jump.
        let panned = v.pan(Zoom::Fit, out, (0.0, 0.0));
        let t2 = v.transform(panned, out);
        assert!((t2.origin.1 - t.origin.1).abs() * t.scale.1 < 1.0);
    }

    #[test]
    fn fit_centres_with_margin() {
        let t = V.transform(Zoom::Fit, OUT);
        let s = (800.0 - 32.0) / 5000.0;
        assert!((t.scale.0 - s).abs() < 1e-12);
        let (x, y, w, h) = V.photo_rect(&t, OUT);
        assert!((y - 16.0).abs() < 1.0 && (h - 768.0).abs() < 1.0, "{y} {h}");
        assert!((x + w / 2.0 - 500.0).abs() < 1.0, "centred: {x} {w}");
    }

    #[test]
    fn click_zooms_to_100_percent_under_the_cursor() {
        let fit = V.transform(Zoom::Fit, OUT);
        let cursor = (600.0, 300.0);
        let point = (
            fit.origin.0 + cursor.0 / fit.scale.0,
            fit.origin.1 + cursor.1 / fit.scale.1,
        );
        let z = V.click(Zoom::Fit, OUT, cursor);
        let t = V.transform(z, OUT);
        assert_eq!(t.scale, (1.0, 1.0));
        // The same output point is (within a pixel) still under the cursor.
        let now = (t.origin.0 + cursor.0, t.origin.1 + cursor.1);
        assert!((now.0 - point.0).abs() <= 1.0 && (now.1 - point.1).abs() <= 1.0);
        // Whole pixels at 100%.
        assert_eq!(t.origin.0.fract(), 0.0);
        assert_eq!(V.click(z, OUT, cursor), Zoom::Fit);
    }

    #[test]
    fn panned_photo_keeps_a_strip_on_screen() {
        let corner = V.click(Zoom::Fit, OUT, (0.0, 0.0));
        // Pan far right/down: the photo's far edge stops KEEP pixels inside the viewer, with
        // no slack building up.
        let mut z = corner;
        for _ in 0..50 {
            z = V.pan(z, OUT, (-500.0, -500.0));
        }
        let t = V.transform(z, OUT);
        assert_eq!(t.origin, (4000.0 - KEEP, 5000.0 - KEEP));
        let back = V.pan(z, OUT, (100.0, 0.0));
        assert_eq!(V.transform(back, OUT).origin.0, 4000.0 - KEEP - 100.0);
    }

    #[test]
    fn middle_drag_moves_a_fitted_photo() {
        let fit = V.transform(Zoom::Fit, OUT);
        let z = V.pan(Zoom::Fit, OUT, (-120.0, 40.0));
        let t = V.transform(z, OUT);
        assert_eq!(t.scale, fit.scale);
        let moved = (
            (fit.origin.0 - t.origin.0) * t.scale.0,
            (fit.origin.1 - t.origin.1) * t.scale.1,
        );
        assert!(
            (moved.0 + 120.0).abs() <= 1.0 && (moved.1 - 40.0).abs() <= 1.0,
            "{moved:?}"
        );
    }

    #[test]
    fn linked_photos_show_the_same_part() {
        let small = (2000, 2500);
        assert_eq!(V.linked(Zoom::Fit, OUT, small), Zoom::Fit);
        let z = V.scroll(Zoom::Fit, OUT, (300.0, 200.0), 3.0);
        assert_eq!(V.linked(z, OUT, OUT), z);
        // Half the size, twice the scale: the photos sit in the same place on screen.
        let linked = V.linked(z, OUT, small);
        let (a, b) = (V.transform(z, OUT), V.transform(linked, small));
        assert!((b.scale.0 / a.scale.0 - 2.0).abs() < 1e-9);
        let (ra, rb) = (V.photo_rect(&a, OUT), V.photo_rect(&b, small));
        assert!((ra.0 - rb.0).abs() <= 1.0 && (ra.2 - rb.2).abs() <= 1.0);
        // And back.
        let Zoom::At { scale, .. } = V.linked(linked, small, OUT) else {
            panic!("fitted");
        };
        assert!((scale - a.scale.0).abs() < 1e-9);
        // 100% is 100% on both.
        let full = V.click(Zoom::Fit, OUT, (500.0, 400.0));
        assert_eq!(V.linked(full, OUT, small), full);
    }

    #[test]
    fn scroll_zooms_out_below_fit_and_snaps_back() {
        let cursor = (500.0, 400.0);
        let fit = V.fit_scale(OUT);
        let z = V.scroll(Zoom::Fit, OUT, cursor, 3.0);
        let s = V.transform(z, OUT).scale.0;
        assert!((s - fit * SCROLL_STEP.powi(3)).abs() < 1e-9);
        assert_eq!(V.scroll(z, OUT, cursor, -3.0), Zoom::Fit);
        // Smaller than fitted, down to a tenth.
        let small = V.scroll(Zoom::Fit, OUT, cursor, -2.0);
        let s = V.transform(small, OUT).scale.0;
        assert!((s - fit / SCROLL_STEP.powi(2)).abs() < 1e-9, "{s}");
        assert_eq!(V.scroll(small, OUT, cursor, 2.0), Zoom::Fit);
        let least = V.scroll(Zoom::Fit, OUT, cursor, -100.0);
        assert!((V.transform(least, OUT).scale.0 - fit * MIN_FIT).abs() < 1e-9);
        let max = V.scroll(z, OUT, cursor, 100.0);
        assert_eq!(V.transform(max, OUT).scale.0, MAX_SCALE);
    }
}
