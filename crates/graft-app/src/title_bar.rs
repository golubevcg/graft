//! The window's title bar (docs/UI_SPEC.md, "Title bar"). On Windows the window has no native
//! frame: the app draws its own bar (icon, name, menus, the window buttons), Slint moves and
//! resizes the window (`drag_window`, the resize border), and a window subclass answers the
//! system's hit test over the maximise button, so Windows 11 shows its snap layouts there.
//! Elsewhere (and with "Use system title bar") the native frame stays.

use std::sync::atomic::{AtomicU32, Ordering};

use slint::ComponentHandle;
use slint::winit_030::WinitWindowAccessor;

use crate::AppWindow;

/// Whether this platform draws its own title bar unless asked not to.
pub fn custom_available() -> bool {
    cfg!(target_os = "windows")
}

/// The bar's height and a window button's width (logical px, as `app.slint` draws them).
#[cfg(target_os = "windows")]
const BAR: f32 = 32.0;
#[cfg(target_os = "windows")]
const BUTTON: f32 = 46.0;

/// The interface's scale (logical → physical px), for the hit test (f32 bits).
static SCALE: AtomicU32 = AtomicU32::new(0x3F80_0000);

/// Tells the hit test the interface's scale (at start, and when it changes).
pub fn set_scale(scale: f32) {
    SCALE.store(scale.to_bits(), Ordering::Relaxed);
}

/// A drag on the bar's empty part: the system moves the window (snapping to screen edges).
pub fn drag(app: &AppWindow) {
    app.window().with_winit_window(|w| {
        let _ = w.drag_window();
    });
}

pub fn toggle_maximised(app: &AppWindow) {
    let maximised = is_maximised(app);
    app.window()
        .with_winit_window(|w| w.set_maximized(!maximised));
}

/// Whether the window is maximised, as the system has it (Aero snap, a double-click on the
/// bar, Win+Up): on Windows asked of the window itself, as winit's flag lags behind.
pub fn is_maximised(app: &AppWindow) -> bool {
    #[cfg(target_os = "windows")]
    if let Some(zoomed) = windows::is_zoomed(app) {
        return zoomed;
    }
    app.window()
        .with_winit_window(|w| w.is_maximized())
        .unwrap_or(false)
}

pub fn minimise(app: &AppWindow) {
    app.window().set_minimized(true);
}

/// The window over the whole screen (the taskbar too), or back as it was. On macOS at once,
/// without the slide to a space of its own: F may be held for a glance.
pub fn set_full(app: &AppWindow, on: bool) {
    #[cfg(target_os = "macos")]
    app.window().with_winit_window(|w| {
        use slint::winit_030::winit::platform::macos::WindowExtMacOS;
        w.set_simple_fullscreen(on);
    });
    #[cfg(not(target_os = "macos"))]
    app.window().set_fullscreen(on);
    #[cfg(target_os = "windows")]
    windows::set_full(app, on);
}

/// Once the window is up: on Windows, the snap layouts' hit test (custom bar), Windows 11's
/// rounded corners, or (native bar) the dark title bar.
pub fn install(app: &AppWindow, custom: bool) {
    #[cfg(target_os = "windows")]
    windows::install(app, custom);
    #[cfg(not(target_os = "windows"))]
    let _ = (app, custom);
}

/// A window that doesn't fit the usable part of its screen (its first size, 1440 × 900, on a
/// small screen or at a large scale) is maximised, and one that fits but runs past the screen's
/// edge (or under the taskbar) is moved inside it: the bottom strip is never cut off. Windows
/// only; elsewhere the system places the window.
pub fn fit_to_screen(app: &AppWindow) {
    #[cfg(target_os = "windows")]
    windows::fit_to_screen(app);
    #[cfg(not(target_os = "windows"))]
    let _ = app;
}

#[cfg(target_os = "windows")]
mod windows {
    use super::*;
    use std::sync::atomic::AtomicBool;

    use slint::winit_030::winit;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{
        DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
        DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindowRect, HTMAXBUTTON, IsZoomed, SW_MAXIMIZE, SW_RESTORE,
        SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, ShowWindow, WM_NCHITTEST,
        WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE,
    };

    pub fn install(app: &AppWindow, custom: bool) {
        if !custom {
            // The native bar, dark like the app.
            app.window()
                .with_winit_window(|w| w.set_theme(Some(winit::window::Theme::Dark)));
            return;
        }
        let Some(hwnd) = hwnd(app) else { return };
        corners(hwnd, DWMWCP_ROUND);
        CUSTOM.store(true, Ordering::Relaxed);
        // SAFETY: `hwnd` is this process's live window, owned by winit for the app's lifetime;
        // the subclass goes with it.
        unsafe { SetWindowSubclass(hwnd, Some(subclass), 1, 0) };
    }

    /// The app draws its own bar (`install`): its window's corners are its to round.
    static CUSTOM: AtomicBool = AtomicBool::new(false);

    /// The window is full screen: no bar, and so no maximise button to hit.
    static FULL: AtomicBool = AtomicBool::new(false);

    /// Full screen, the corners are square and there is no maximise button.
    pub fn set_full(app: &AppWindow, on: bool) {
        FULL.store(on, Ordering::Relaxed);
        if CUSTOM.load(Ordering::Relaxed)
            && let Some(hwnd) = hwnd(app)
        {
            corners(hwnd, if on { DWMWCP_DONOTROUND } else { DWMWCP_ROUND });
        }
    }

    fn corners(hwnd: HWND, how: DWM_WINDOW_CORNER_PREFERENCE) {
        // SAFETY: the app's live window, and a value of the size given.
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                &how as *const _ as *const _,
                std::mem::size_of_val(&how) as u32,
            );
        }
    }

    fn hwnd(app: &AppWindow) -> Option<HWND> {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        app.window().with_winit_window(|w| {
            let handle = w.window_handle().ok()?;
            match handle.as_raw() {
                RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
                _ => None,
            }
        })?
    }

    pub fn fit_to_screen(app: &AppWindow) {
        let Some(hwnd) = hwnd(app) else { return };
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: the app's live window, a valid rectangle and a zeroed, sized MONITORINFO.
        unsafe {
            if IsZoomed(hwnd) != 0 || GetWindowRect(hwnd, &mut r) == 0 {
                return;
            }
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return;
            }
            let work = info.rcWork;
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            if w > work.right - work.left || h > work.bottom - work.top {
                ShowWindow(hwnd, SW_MAXIMIZE);
                return;
            }
            let x = r.left.clamp(work.left, work.right - w);
            let y = r.top.clamp(work.top, work.bottom - h);
            if (x, y) != (r.left, r.top) {
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    pub fn is_zoomed(app: &AppWindow) -> Option<bool> {
        let hwnd = hwnd(app)?;
        // SAFETY: the app's live window.
        Some(unsafe { IsZoomed(hwnd) } != 0)
    }

    /// Whether client point `p` (physical px) is over the maximise button: the bar's second
    /// button from the right, below the resize border unless maximised.
    fn over_maximise(hwnd: HWND, p: POINT) -> bool {
        if FULL.load(Ordering::Relaxed) {
            return false;
        }
        let scale = f32::from_bits(SCALE.load(Ordering::Relaxed));
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: a valid window and rectangle.
        unsafe { GetClientRect(hwnd, &mut r) };
        let (x, y) = (p.x as f32, p.y as f32);
        let right = r.right as f32 - BUTTON * scale;
        let left = right - BUTTON * scale;
        // SAFETY: a valid window.
        let top = if unsafe { IsZoomed(hwnd) } != 0 {
            0.0
        } else {
            6.0 * scale
        };
        x >= left && x < right && y >= top && y < BAR * scale
    }

    fn hot(on: bool) {
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = crate::app_handle() {
                app.set_maximise_hot(on);
            }
        });
    }

    unsafe extern "system" fn subclass(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        match msg {
            WM_NCHITTEST => {
                let mut p = POINT {
                    x: (lparam & 0xFFFF) as i16 as i32,
                    y: ((lparam >> 16) & 0xFFFF) as i16 as i32,
                };
                // SAFETY: a valid window and point.
                unsafe { ScreenToClient(hwnd, &mut p) };
                if over_maximise(hwnd, p) {
                    return HTMAXBUTTON as LRESULT;
                }
            }
            WM_NCMOUSEMOVE if wparam == HTMAXBUTTON as usize => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: a valid, filled structure.
                unsafe { TrackMouseEvent(&mut track) };
                hot(true);
                return 0;
            }
            WM_NCMOUSELEAVE => hot(false),
            // The button is ours: the system mustn't press its own (invisible) one.
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wparam == HTMAXBUTTON as usize => {
                return 0;
            }
            WM_NCLBUTTONUP if wparam == HTMAXBUTTON as usize => {
                // SAFETY: a valid window.
                unsafe {
                    ShowWindow(
                        hwnd,
                        if IsZoomed(hwnd) != 0 {
                            SW_RESTORE
                        } else {
                            SW_MAXIMIZE
                        },
                    )
                };
                hot(false);
                return 0;
            }
            _ => {}
        }
        // SAFETY: passing the message on, as received.
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }
}
