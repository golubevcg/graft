//! Keeps the engine's GPU submissions out of the way while the window reconfigures its surface.
//!
//! The engine and Slint share one device and queue. wgpu's `Surface::configure` (a resize)
//! waits for the GPU to go idle and fails, fatally by default, if another thread submits
//! meanwhile: the render thread does, at any time. So a resize closes
//! [`graft_render::SUBMIT_GATE`] (the engine's submissions wait) before Slint takes it, and the
//! gate opens again once the next frame is drawn (Slint reconfigures as it takes the resize,
//! and again if that frame finds the surface out of date), or after [`MAX_CLOSED`] if no frame
//! comes (a minimised window). At start it is closed from before the window exists until its
//! first frame (the surface is first configured as the window is made, just as the engine
//! uploads and renders the first photo).
//!
//! UI thread only. The engine never submits from this thread, so holding the gate here can't
//! block it on itself.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, RwLockWriteGuard};
use std::time::Duration;

use graft_render::wgpu;
use slint::ComponentHandle;

/// How long the gate stays closed when no frame is drawn after a resize.
const MAX_CLOSED: Duration = Duration::from_millis(250);

thread_local! {
    static CLOSED: RefCell<Option<RwLockWriteGuard<'static, ()>>> = const { RefCell::new(None) };
    /// Counts closings, so a fallback timer only opens the gate its own closing shut.
    static ROUND: Cell<u64> = const { Cell::new(0) };
    /// Closed until the window's first frame: no fallback opens it.
    static FIRST: Cell<bool> = const { Cell::new(false) };
}

fn shut() {
    CLOSED.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_none() {
            *c = Some(
                graft_render::SUBMIT_GATE
                    .write()
                    .unwrap_or_else(|e| e.into_inner()),
            );
        }
    });
}

/// Closes the gate before the window exists, until its first frame is drawn.
pub fn close_until_drawn() {
    shut();
    FIRST.set(true);
}

/// Closes the gate (if open) until the next frame is drawn: the engine's submissions wait.
pub fn close() {
    shut();
    if FIRST.get() {
        return;
    }
    let round = ROUND.with(|r| {
        r.set(r.get() + 1);
        r.get()
    });
    slint::Timer::single_shot(MAX_CLOSED, move || {
        if ROUND.with(Cell::get) == round {
            open();
        }
    });
}

/// Opens the gate (a frame was drawn).
pub fn open() {
    FIRST.set(false);
    let guard = CLOSED.with(|c| c.borrow_mut().take());
    drop(guard);
}

/// The safety net: an error wgpu raises on the shared device. A surface reconfiguration that
/// still met a submission (one Slint makes on its own, a frame finding the surface out of
/// date) is logged and done again, behind the gate; any other error is fatal, as wgpu has it
/// by default.
pub fn error_handler() -> Arc<dyn wgpu::UncapturedErrorHandler> {
    Arc::new(|error: wgpu::Error| {
        // wgpu-core's `ConfigureSurfaceError::GpuWaitTimeout`, as wgpu words it.
        if let wgpu::Error::Validation { description, .. } = &error
            && description.contains("Surface::configure")
            && description.contains("come idle")
        {
            eprintln!(
                "[graft] the window's surface met an engine submission while resizing; again"
            );
            let _ = slint::invoke_from_event_loop(reconfigure);
            return;
        }
        panic!("wgpu error: {error}\n");
    })
}

/// Has the window take its own size again (its surface reconfigured), behind the gate.
fn reconfigure() {
    let Some(app) = crate::app_handle() else {
        return;
    };
    close();
    let window = app.window();
    let size = window.size().to_logical(window.scale_factor());
    window.dispatch_event(slint::platform::WindowEvent::Resized { size });
    window.request_redraw();
}
