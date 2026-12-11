//! The screen's ICC profile, for a colour-managed viewer (see the graft-display crate).
//!
//! `GRAFT_DISPLAY_PROFILE=<file.icc>` overrides it (testing, or a profile the system doesn't
//! know).

use graft_display::Screen;
use graft_render::DisplayTransform;
use slint::winit_030::WinitWindowAccessor;

/// The screen the window is on, as the platform identifies it.
pub fn screen(window: &slint::Window) -> Option<Screen> {
    window.with_winit_window(screen_of).flatten()
}

#[cfg(windows)]
fn screen_of(w: &slint::winit_030::winit::window::Window) -> Option<Screen> {
    use slint::winit_030::winit::platform::windows::MonitorHandleExtWindows;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let hwnd = match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => h.hwnd.get(),
        _ => return None,
    };
    let monitor = w.current_monitor().map_or(0, |m| m.hmonitor());
    Some(Screen::Windows { hwnd, monitor })
}

#[cfg(target_os = "macos")]
fn screen_of(w: &slint::winit_030::winit::window::Window) -> Option<Screen> {
    use slint::winit_030::winit::platform::macos::MonitorHandleExtMacOS;
    let display = w.current_monitor()?.native_id();
    Some(Screen::MacOs { display })
}

#[cfg(all(unix, not(target_os = "macos")))]
fn screen_of(w: &slint::winit_030::winit::window::Window) -> Option<Screen> {
    let output = w.current_monitor()?.name()?;
    Some(Screen::Linux { output })
}

/// The display transform for `screen`, and where its profile came from (`None`: sRGB).
pub fn transform(screen: Option<&Screen>) -> (Option<String>, DisplayTransform) {
    let profile = match std::env::var_os("GRAFT_DISPLAY_PROFILE") {
        Some(path) => match std::fs::read(&path) {
            Ok(icc) => Some(graft_display::Profile {
                source: path.to_string_lossy().into_owned(),
                icc,
            }),
            Err(e) => {
                eprintln!("[graft] display profile {}: {e}", path.to_string_lossy());
                None
            }
        },
        None => screen.and_then(graft_display::profile),
    };
    let Some(profile) = profile else {
        return (None, DisplayTransform::srgb());
    };
    match DisplayTransform::from_icc(&profile.icc) {
        Ok(t) => (Some(profile.source), t),
        Err(e) => {
            eprintln!(
                "[graft] display profile {} not usable ({e}); assuming sRGB",
                profile.source
            );
            (None, DisplayTransform::srgb())
        }
    }
}
