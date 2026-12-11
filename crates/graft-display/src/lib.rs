//! The ICC profile of the screen a window is on, from the operating system.
//!
//! - **Windows:** the profile Windows colour management assigns to the window's monitor
//!   (`GetICMProfileW` on the window's device context).
//! - **macOS:** the display's colour space (`CGDisplayCopyColorSpace`), as ICC data.
//! - **Linux:** colord (the colour daemon GNOME and KDE use) over D-Bus: the default profile
//!   of the display device for the window's output, X11 or Wayland.
//!
//! Without one, the caller assumes sRGB. The app checks again only when the window moves to
//! another screen ([`Screen`] changes), since each lookup talks to the system.
//!
//! Also the primary screen's size and scale before any window exists ([`primary_metrics`]),
//! so the app can size its interface from the first frame.

/// Which screen a window is on, as each platform identifies it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Screen {
    /// The window (`HWND`) and the monitor it's on (`HMONITOR`, to notice moves).
    Windows { hwnd: isize, monitor: isize },
    /// The display (`CGDirectDisplayID`).
    MacOs { display: u32 },
    /// The output's name ("DP-1", "eDP-1"…), as X11 and Wayland report it.
    Linux { output: String },
}

/// A screen's ICC profile.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// Where it came from, for the log: a file path, or the display.
    pub source: String,
    pub icc: Vec<u8>,
}

/// A screen's size and the system's interface scale on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// Physical pixels.
    pub size: (u32, u32),
    /// The system's scale factor there (1.0: 96 dpi on Windows).
    pub scale: f64,
}

/// The primary screen, before any window exists. Windows only: elsewhere `None`, and the app
/// reads the window's own screen once it is open.
pub fn primary_metrics() -> Option<Metrics> {
    #[cfg(windows)]
    return windows::primary_metrics();
    #[cfg(not(windows))]
    None
}

/// The screen's profile, if the system has one for it.
pub fn profile(screen: &Screen) -> Option<Profile> {
    match screen {
        #[cfg(windows)]
        Screen::Windows { hwnd, .. } => windows::profile(*hwnd),
        #[cfg(target_os = "macos")]
        Screen::MacOs { display } => macos::profile(*display),
        #[cfg(target_os = "linux")]
        Screen::Linux { output } => linux::profile(output),
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
    use windows_sys::Win32::UI::ColorSystem::GetICMProfileW;

    pub fn profile(hwnd: isize) -> Option<super::Profile> {
        // SAFETY: `hwnd` is the caller's live window; the DC is released before returning,
        // and `len` tells the call how large the buffer is.
        let path = unsafe {
            let hwnd = hwnd as HWND;
            let hdc = GetDC(hwnd);
            if hdc.is_null() {
                return None;
            }
            // Long enough for any path (the size query alone isn't reliable on every driver).
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = GetICMProfileW(hdc, &mut len, buf.as_mut_ptr()) != 0;
            ReleaseDC(hwnd, hdc);
            if !ok {
                return None;
            }
            let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..end])
        };
        let icc = std::fs::read(&path).ok()?;
        Some(super::Profile { source: path, icc })
    }

    pub fn primary_metrics() -> Option<super::Metrics> {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
        };
        use windows_sys::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
            SetThreadDpiAwarenessContext,
        };
        // SAFETY: plain queries with valid out-pointers. Per-monitor awareness (this thread
        // only, restored after) makes them report physical pixels and the real DPI.
        unsafe {
            let previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            let (mut dpi, mut dpi_y) = (0u32, 0u32);
            let ok = !monitor.is_null()
                && GetMonitorInfoW(monitor, &mut info) != 0
                && GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) >= 0;
            if !previous.is_null() {
                SetThreadDpiAwarenessContext(previous);
            }
            let r = info.rcMonitor;
            (ok && dpi > 0 && r.right > r.left && r.bottom > r.top).then(|| super::Metrics {
                size: ((r.right - r.left) as u32, (r.bottom - r.top) as u32),
                scale: dpi as f64 / 96.0,
            })
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;

    type CFTypeRef = *const c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGDisplayCopyColorSpace(display: u32) -> CFTypeRef;
        fn CGColorSpaceCopyICCData(space: CFTypeRef) -> CFTypeRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFDataGetLength(data: CFTypeRef) -> isize;
        fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
        fn CFRelease(object: CFTypeRef);
    }

    pub fn profile(display: u32) -> Option<super::Profile> {
        // SAFETY: Core Foundation "Copy" functions return owned references (or null), which
        // are released here after their bytes are copied.
        unsafe {
            let space = CGDisplayCopyColorSpace(display);
            if space.is_null() {
                return None;
            }
            let data = CGColorSpaceCopyICCData(space);
            CFRelease(space);
            if data.is_null() {
                return None;
            }
            let len = CFDataGetLength(data).max(0) as usize;
            let ptr = CFDataGetBytePtr(data);
            let icc = if ptr.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(ptr, len).to_vec()
            };
            CFRelease(data);
            (!icc.is_empty()).then(|| super::Profile {
                source: format!("display {display}"),
                icc,
            })
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;

    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::OwnedObjectPath;

    const SERVICE: &str = "org.freedesktop.ColorManager";

    fn proxy<'a>(conn: &Connection, path: &'a str, interface: &'a str) -> Option<Proxy<'a>> {
        Proxy::new(conn, SERVICE, path, interface).ok()
    }

    /// The default profile of colord's display device for `output`; the only display device
    /// if none names it.
    pub fn profile(output: &str) -> Option<super::Profile> {
        let conn = Connection::system().ok()?;
        let manager = proxy(&conn, "/org/freedesktop/ColorManager", SERVICE)?;
        let devices: Vec<OwnedObjectPath> = manager.call("GetDevicesByKind", &("display",)).ok()?;
        let mut all: Vec<(String, Vec<OwnedObjectPath>)> = Vec::new();
        for path in &devices {
            let Some(device) = proxy(&conn, path.as_str(), "org.freedesktop.ColorManager.Device")
            else {
                continue;
            };
            let metadata: HashMap<String, String> =
                device.get_property("Metadata").unwrap_or_default();
            let name = metadata.get("XRANDR_name").cloned().unwrap_or_default();
            if let Ok(profiles) = device.get_property::<Vec<OwnedObjectPath>>("Profiles") {
                all.push((name, profiles));
            }
        }
        let profiles = match all.iter().find(|(name, _)| name == output) {
            Some((_, p)) => p,
            None if all.len() == 1 => &all[0].1,
            None => return None,
        };
        let first = profiles.first()?;
        let profile = proxy(
            &conn,
            first.as_str(),
            "org.freedesktop.ColorManager.Profile",
        )?;
        let filename: String = profile.get_property("Filename").ok()?;
        let icc = std::fs::read(&filename).ok()?;
        Some(super::Profile {
            source: filename,
            icc,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_platforms_screens_have_no_profile() {
        #[cfg(not(target_os = "macos"))]
        assert_eq!(profile(&Screen::MacOs { display: 0 }), None);
        #[cfg(not(target_os = "linux"))]
        assert_eq!(
            profile(&Screen::Linux {
                output: "DP-1".into()
            }),
            None
        );
    }

    #[test]
    fn primary_screen_is_plausible() {
        let Some(m) = primary_metrics() else { return };
        assert!(m.size.0 >= 320 && m.size.1 >= 240, "{m:?}");
        assert!((0.5..=8.0).contains(&m.scale), "{m:?}");
    }
}
