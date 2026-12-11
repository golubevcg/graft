//! Interface size. Slint lays the window out in logical pixels at its scale factor. Graft uses
//! the system's factor, but never less than what shows the screen's short side as
//! [`DESIGN_SHORT_SIDE`] logical pixels: a 4K screen at 100% gets 1.5, so the interface is as
//! large as on a 1440p screen. The user's own size (Ctrl+= / Ctrl+- / Ctrl+0, remembered)
//! multiplies that.
//!
//! On Windows the factor is known before the window opens (the primary screen) and goes to
//! Slint through `SLINT_SCALE_FACTOR`, so the first frame is already right. After that, and on
//! other systems, it is set on the window directly when its screen or the user's size changes.

use graft_display::Metrics;
use slint::platform::WindowEvent;
use slint::winit_030::WinitWindowAccessor;

/// Logical pixels on the screen's short side the layout is made for, at most.
pub const DESIGN_SHORT_SIDE: f64 = 1440.0;
/// The user's size: the change per key press and its range.
pub const SIZE_STEP: f64 = 1.1;
pub const SIZE_RANGE: (f64, f64) = (0.6, 2.0);

/// The scale factor for `screen` before the user's size.
pub fn automatic(screen: Metrics) -> f64 {
    let short = screen.size.0.min(screen.size.1) as f64;
    screen.scale.max(short / DESIGN_SHORT_SIDE)
}

/// The scale factor for `screen` and the user's `size`, in whole percent.
pub fn scale(screen: Metrics, size: f64) -> f32 {
    ((automatic(screen) * size * 100.0).round() / 100.0) as f32
}

/// The user's size after `step` presses (+1 larger, -1 smaller, 0 back to 100%).
pub fn step_size(size: f64, step: i32) -> f64 {
    if step == 0 {
        return 1.0;
    }
    let (lo, hi) = SIZE_RANGE;
    ((size * SIZE_STEP.powi(step)).clamp(lo, hi) * 100.0).round() / 100.0
}

/// Before the window exists: hands Slint the factor for the primary screen. Returns it, or
/// `None` when it can't be known yet or `SLINT_SCALE_FACTOR` was set by hand (which then wins).
pub fn preset(size: f64) -> Option<f32> {
    if std::env::var_os("SLINT_SCALE_FACTOR").is_some() {
        return None;
    }
    let factor = scale(graft_display::primary_metrics()?, size);
    // SAFETY: called first thing in `main`, before any other thread exists.
    unsafe { std::env::set_var("SLINT_SCALE_FACTOR", factor.to_string()) };
    Some(factor)
}

/// The screen the window is on.
pub fn screen_of(window: &slint::Window) -> Option<Metrics> {
    window
        .with_winit_window(|w| {
            let monitor = w.current_monitor()?;
            let size = monitor.size();
            Some(Metrics {
                size: (size.width, size.height),
                scale: monitor.scale_factor(),
            })
        })
        .flatten()
}

/// Sets the window's scale factor, keeping its size on screen; `false` if it already had it.
pub fn apply(window: &slint::Window, factor: f32) -> bool {
    if (window.scale_factor() - factor).abs() < 1e-3 {
        return false;
    }
    let physical = window.size();
    // The resize below reconfigures the window's surface (see `gpu_gate`).
    crate::gpu_gate::close();
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: factor,
    });
    window.dispatch_event(WindowEvent::Resized {
        size: physical.to_logical(factor),
    });
    window.request_redraw();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(w: u32, h: u32, scale: f64) -> Metrics {
        Metrics {
            size: (w, h),
            scale,
        }
    }

    #[test]
    fn large_screens_get_at_least_the_design_size() {
        assert_eq!(scale(screen(3840, 2160, 1.0), 1.0), 1.5);
        assert_eq!(scale(screen(3840, 2160, 1.25), 1.0), 1.5);
        assert_eq!(scale(screen(3840, 2160, 2.0), 1.0), 2.0);
        // Portrait: the short side counts.
        assert_eq!(scale(screen(2160, 3840, 1.0), 1.0), 1.5);
        // Screens up to the design size keep the system's factor.
        assert_eq!(scale(screen(2560, 1440, 1.0), 1.0), 1.0);
        assert_eq!(scale(screen(1920, 1080, 1.0), 1.0), 1.0);
        assert_eq!(scale(screen(3024, 1964, 2.0), 1.0), 2.0);
        // The user's size multiplies it.
        assert_eq!(scale(screen(3840, 2160, 1.0), 1.1), 1.65);
    }

    #[test]
    fn size_steps_return_exactly_and_stay_in_range() {
        assert_eq!(step_size(1.0, 1), 1.1);
        assert_eq!(step_size(step_size(1.0, -1), 1), 1.0);
        assert_eq!(step_size(1.7, 0), 1.0);
        let mut s = 1.0;
        for _ in 0..20 {
            s = step_size(s, 1);
        }
        assert_eq!(s, SIZE_RANGE.1);
        for _ in 0..40 {
            s = step_size(s, -1);
        }
        assert_eq!(s, SIZE_RANGE.0);
    }
}
