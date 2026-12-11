//! Automated slider drag for latency measurement (`graft --bench`).
//!
//! It drags the first slider of the first node (Exposure), which must be expanded (it is at
//! startup). Every node below it re-runs on each step, as a proxy.
//!
//! A background thread timestamps each synthetic input and posts it to the event loop, where it
//! is dispatched as a real pointer event to the window. It then runs through the slider's own
//! TouchArea and `edited` callback. The timestamp is taken *before* the event is queued, so time
//! the UI thread spends blocked (vsync, frame acquire) counts toward the latency, just as it
//! would for a real mouse event.
//!
//! Phases: warm-up drag (discarded), continuous drag at 250 Hz, then isolated single steps
//! ~100 ms apart (the latency of one change when idle).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition};

use crate::AppWindow;

type FinishFn = Box<dyn FnOnce(&AppWindow)>;

thread_local! {
    static INPUT: Cell<Option<(Instant, &'static str)>> = const { Cell::new(None) };
    static DISPATCHED: RefCell<BTreeMap<&'static str, u32>> = Default::default();
    static FINISH: RefCell<Option<FinishFn>> = const { RefCell::new(None) };
    static DRAG: Cell<(u32, (u32, u32))> = const { Cell::new((0, (0, 0))) };
}

/// Records the resolution proxy renders ran at (for the report).
pub fn note_drag_render(level: u32, size: (u32, u32)) {
    DRAG.with(|d| d.set((level, size)));
}

pub fn drag_level() -> u32 {
    DRAG.with(|d| d.get().0)
}

pub fn drag_size() -> (u32, u32) {
    DRAG.with(|d| d.get().1)
}

/// Number of synthetic pointer events dispatched per phase.
pub fn dispatched(phase: &str) -> u32 {
    DISPATCHED.with(|d| d.borrow().get(phase).copied().unwrap_or(0))
}

/// Time and phase of the synthetic input being dispatched right now, if any.
pub fn current_input() -> Option<(Instant, &'static str)> {
    INPUT.with(|c| c.get())
}

struct Phase {
    name: &'static str,
    events: u32,
    interval: Duration,
    /// Extra random delay up to this much, so isolated steps don't lock to vsync phase.
    jitter: Duration,
}

const PHASES: &[Phase] = &[
    Phase {
        name: "warmup",
        events: 250,
        interval: Duration::from_millis(4),
        jitter: Duration::ZERO,
    },
    Phase {
        name: "drag 250 Hz",
        events: 1500,
        interval: Duration::from_millis(4),
        jitter: Duration::ZERO,
    },
    Phase {
        name: "isolated steps",
        events: 60,
        interval: Duration::from_millis(100),
        jitter: Duration::from_millis(17),
    },
];

pub fn phase_names() -> impl Iterator<Item = &'static str> {
    PHASES.iter().map(|p| p.name).filter(|n| *n != "warmup")
}

/// Starts the bench thread. Call on the UI thread; `finish` runs there once all inputs have
/// been sent and their frames have had time to complete.
pub fn start(app: slint::Weak<AppWindow>, finish: impl FnOnce(&AppWindow) + 'static) {
    FINISH.with(|f| *f.borrow_mut() = Some(Box::new(finish)));
    std::thread::Builder::new()
        .name("bench input".into())
        .spawn(move || run(app))
        .expect("spawn bench thread");
}

fn run(app: slint::Weak<AppWindow>) {
    // Let the window appear and settle.
    std::thread::sleep(Duration::from_millis(1500));

    let post = |phase: &'static str, at: Instant, event: Event| {
        let _ = app.upgrade_in_event_loop(move |app| {
            let (x, y, w, h) = (
                app.get_bench_slider_x(),
                app.get_bench_slider_y(),
                app.get_bench_slider_width(),
                app.get_bench_slider_height(),
            );
            let position = LogicalPosition::new(x + w * event.fraction(), y + h / 2.0);
            let event = match event {
                Event::Press(_) => WindowEvent::PointerPressed {
                    position,
                    button: PointerEventButton::Left,
                },
                Event::Move(_) => WindowEvent::PointerMoved { position },
                Event::Release(_) => WindowEvent::PointerReleased {
                    position,
                    button: PointerEventButton::Left,
                },
            };
            INPUT.with(|c| c.set(Some((at, phase))));
            DISPATCHED.with(|d| *d.borrow_mut().entry(phase).or_default() += 1);
            app.window().dispatch_event(event);
            INPUT.with(|c| c.set(None));
        });
    };

    // Triangle wave over 5%..95% of the slider, 1/40 of the travel per event (~2 px).
    let fraction = |i: u32| {
        let t = (i % 80) as f32 / 40.0;
        let tri = if t <= 1.0 { t } else { 2.0 - t };
        0.05 + 0.9 * tri
    };

    let mut rng = 0x2545_f491_4f6c_dd1du64;
    let mut i = 0u32;
    post(PHASES[0].name, Instant::now(), Event::Press(fraction(0)));
    for phase in PHASES {
        let mut next = Instant::now();
        for _ in 0..phase.events {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            let jitter = phase.jitter.mul_f64((rng % 1000) as f64 / 1000.0);
            next += phase.interval + jitter;
            sleep_until(next);
            i += 1;
            post(phase.name, Instant::now(), Event::Move(fraction(i)));
        }
    }
    post("release", Instant::now(), Event::Release(fraction(i)));
    // Give the last frames time to complete before reporting.
    std::thread::sleep(Duration::from_millis(500));
    let _ = app.upgrade_in_event_loop(move |app| {
        if let Some(finish) = FINISH.with(|f| f.borrow_mut().take()) {
            finish(&app);
        }
    });
}

#[derive(Clone, Copy)]
enum Event {
    Press(f32),
    Move(f32),
    Release(f32),
}

impl Event {
    fn fraction(self) -> f32 {
        match self {
            Event::Press(f) | Event::Move(f) | Event::Release(f) => f,
        }
    }
}

fn sleep_until(deadline: Instant) {
    let now = Instant::now();
    if deadline > now {
        std::thread::sleep(deadline - now);
    }
}
