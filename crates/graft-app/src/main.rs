//! Graft: drag photos in, edit them as a node graph, export.
//!
//! graft [PATHS…] [--mp 24|native] [--backend vulkan|dx12|metal] [--bench] [--snapshot OUT.png]
//!       [--loupe 1.5|2|4|1:1] [--ephemeral]

// A released Graft opens no console window on Windows (see `startup`).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bench;
mod compare;
mod crop_tool;
mod display_profile;
mod gpu_gate;
mod guides;
mod latency;
mod layout;
mod loader;
mod loupe;
mod paper;
mod paths;
mod photos;
mod picker;
mod presets_ui;
mod render_thread;
mod startup;
mod summary;
mod title_bar;
mod ui_model;
mod ui_scale;
mod user_presets;
mod viewport;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use graft_core::presets::Start;
use graft_core::{
    Affine, BezierPoint, CanvasLayout, Command, Document, Graph, NodeId, NodeKind, ParamKind,
    Params, Shape, Stroke, Value, ViewLayout,
};
use graft_library::{Catalog, GroupId, PhotoId, Source, ThumbnailCache};
use graft_render::{
    Clipped, Gpu, GpuOptions, Loupe, LoupePlacement, LoupeZoom, Quality, RenderInfo, ViewTransform,
    wgpu,
};
use slint::wgpu_30::WGPUConfiguration;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, Model, ModelRc, RenderingState, VecModel};

use latency::{FrameRecord, Input, LatencyProbe};
use loader::{LoadEvent, Loader};
use render_thread::{Event, ExportItem, Frame, Message, RenderThread, Request, SubmitLog};
use ui_model::NodeModels;
use viewport::{FIT_MARGIN, Viewport, Zoom};

slint::include_modules!();

/// Longest a frame waits for the render thread to submit the newest edit.
const CLAIM_WAIT: Duration = Duration::from_millis(3);
/// Edits are saved this long after the last change.
const SAVE_DELAY: Duration = Duration::from_millis(600);
/// Under a fitted photo: the photo toolbar's room, from the viewer's bottom (logical px; the
/// Slint `toolbar-room`).
const TOOLBAR_ROOM: f64 = 56.0;
/// How long a note stays in the viewer's corner.
const MESSAGE_TIME: Duration = Duration::from_secs(5);
/// The catalog setting holding the folded sections of node settings (`fold_key`s, one a line).
const FOLDED_KEY: &str = "folded_sections";
/// How often the loupe moves while it catches up with the pointer.
const LOUPE_TICK: Duration = Duration::from_millis(8);
/// Holding Z at least this long shows the loupe only until it is released.
const LOUPE_HOLD: Duration = Duration::from_millis(300);
/// A wheel notch, in Slint's logical pixels: one zoom step.
const WHEEL_NOTCH: f64 = 60.0;

struct Args {
    /// Photos or folders to add, as if dropped.
    paths: Vec<PathBuf>,
    /// Working resolution in megapixels; `None` keeps each photo's own size.
    megapixels: Option<f64>,
    backend: Option<wgpu::Backends>,
    bench: bool,
    /// Render the window at +0.7 EV into this PNG (via Slint, not a screen grab), then quit.
    snapshot: Option<PathBuf>,
    /// Put the loupe out at this zoom (for snapshots).
    loupe: Option<LoupeZoom>,
    /// Don't save the library or any edits.
    ephemeral: bool,
    /// Show the live slider latency in the corner label.
    debug: bool,
    /// The window's size in logical pixels (for snapshots at a given screen size).
    size: Option<(f32, f32)>,
}

const USAGE: &str = "graft [PATHS…] [--mp 24|native] [--backend vulkan|dx12|metal] [--bench] [--snapshot OUT.png] [--loupe 1.5|2|4|1:1] [--size WxH] [--ephemeral] [--debug]";

impl Args {
    fn parse() -> Result<Self, String> {
        let mut args = Args {
            paths: Vec::new(),
            megapixels: None,
            backend: None,
            bench: false,
            snapshot: None,
            loupe: None,
            ephemeral: false,
            debug: false,
            size: None,
        };
        let mut megapixels_given = false;
        let mut it = std::env::args().skip(1);
        while let Some(arg) = it.next() {
            let mut value = || it.next().ok_or_else(|| format!("{arg} needs a value"));
            match arg.as_str() {
                "--photo" => args.paths.push(value()?.into()),
                "--mp" => {
                    let v = value()?;
                    megapixels_given = true;
                    args.megapixels = match v.as_str() {
                        "native" => None,
                        n => Some(n.parse().map_err(|e| format!("--mp {n}: {e}"))?),
                    };
                }
                "--backend" => {
                    args.backend = Some(match value()?.to_lowercase().as_str() {
                        "vulkan" => wgpu::Backends::VULKAN,
                        "dx12" => wgpu::Backends::DX12,
                        "metal" => wgpu::Backends::METAL,
                        other => return Err(format!("unknown backend {other}")),
                    })
                }
                "--bench" => args.bench = true,
                "--snapshot" => args.snapshot = Some(value()?.into()),
                "--loupe" => {
                    let v = value()?;
                    args.loupe = Some(
                        LoupeZoom::ALL
                            .into_iter()
                            .find(|z| z.label().trim_end_matches('×') == v)
                            .ok_or_else(|| format!("--loupe {v}: 1.5, 2, 4 or 1:1"))?,
                    );
                }
                "--ephemeral" => args.ephemeral = true,
                "--debug" => args.debug = true,
                "--size" => {
                    let v = value()?;
                    let parse = |n: &str| n.trim().parse::<f32>().ok().filter(|n| *n >= 200.0);
                    args.size = v
                        .split_once(['x', 'X'])
                        .and_then(|(w, h)| Some((parse(w)?, parse(h)?)))
                        .map(Some)
                        .ok_or_else(|| format!("--size {v}: WIDTHxHEIGHT, e.g. 1920x1080"))?;
                }
                "-h" | "--help" => {
                    println!("{USAGE}");
                    std::process::exit(0);
                }
                other if other.starts_with("--") => {
                    return Err(format!("unknown argument {other} (try --help)"));
                }
                path => args.paths.push(path.into()),
            }
        }
        // A snapshot of the photo views (`GRAFT_SNAPSHOT_PHOTOS`) shows the catalog in an
        // explicitly given GRAFT_HOME (a demo one: graft-library's `demo_catalog` example).
        let demo = args.snapshot.is_some()
            && std::env::var_os("GRAFT_SNAPSHOT_PHOTOS").is_some()
            && std::env::var_os("GRAFT_HOME").is_some();
        if (args.bench || args.snapshot.is_some()) && !demo {
            // Measurements and snapshots never touch the user's library or edit files.
            args.ephemeral = true;
            if args.paths.is_empty() {
                args.paths.push(
                    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../../reference/photos/R0000462-stairwell.jpg"),
                );
            }
            if args.bench && !megapixels_given {
                args.megapixels = Some(24.0); // Comparable with M0 and M1.
            }
        }
        Ok(args)
    }
}

/// One photo's edit.
struct Edit {
    doc: Document,
    /// Revision last written to the `.graft` file.
    saved: u64,
    /// Layout revision last written.
    saved_layout: u64,
    /// The `.graft` file couldn't be read; keep a copy before overwriting it.
    broken: bool,
}

/// UI-thread state.
struct State {
    persist: bool,
    library: Catalog,
    /// The strip and the drawer: what they show, the drawer's selection, an import.
    browse: photos::Browse,
    photo: Option<PhotoId>,
    thumbs: HashMap<PhotoId, slint::Image>,
    thumbs_requested: HashSet<PhotoId>,
    photos_model: Rc<VecModel<PhotoData>>,

    edits: HashMap<PhotoId, Edit>,
    /// The canvas: the selected cards, the expanded one, an empty branch being started (UI
    /// state, not part of the edit).
    canvas: ui_model::CanvasState,
    /// The selection when a selecting rectangle started (it adds to it with Shift or Ctrl).
    band_base: Option<HashSet<NodeId>>,
    /// Ends the undo step of a turn of the wheel over a setting, once it stops.
    wheel_timer: slint::Timer,
    models: NodeModels,
    save_timer: slint::Timer,

    render: RenderThread,
    loader: Loader,
    zoom: Zoom,
    /// Viewer geometry of the last request.
    viewport: Viewport,
    /// Transform and output size of the frame on screen.
    shown: Option<(ViewTransform, (u32, u32))>,
    last_info: Option<RenderInfo>,

    /// Slider changes not yet sent to the render thread.
    pending_inputs: Vec<Input>,
    sent_seq: u64,
    log: SubmitLog,
    in_frame: Vec<FrameRecord>,
    /// Appended to the status label (live latency while editing by hand).
    status_extra: String,
    message_timer: slint::Timer,
    /// The screen the window was last on, whose profile the viewer uses.
    display_screen: Option<graft_display::Screen>,
    loupe: LoupeState,
    /// The lens profile each loaded photo's Lens node uses (`None`: no profile).
    lens_profiles: HashMap<PhotoId, Option<String>>,
    /// Export settings (the Export… popover), remembered in `export.json`.
    export: graft_export::Settings,
    /// Where they are saved (`None`: not saved).
    export_file: Option<PathBuf>,
    /// The viewer shows the photo without edits (the before/after eye).
    before: bool,
    /// The user's interface size (Ctrl+= / Ctrl+-), remembered in `settings.json`.
    interface_size: f64,
    settings_file: Option<PathBuf>,
    /// Graft sets the interface scale (not when measuring, or with `SLINT_SCALE_FACTOR`).
    auto_scale: bool,
    /// The window has had its scale for its screen at least once.
    scale_settled: bool,
    /// The window is fitted to its screen as it opens (not for measurements and snapshots).
    fit_window: bool,
    /// The value ladder, while it is open.
    ladder: Option<Ladder>,
    /// A node being dragged to another wire.
    node_move: Option<NodeId>,
    /// The second input being connected by hand.
    wire: Option<Wire>,
    /// A drawn mask being drawn.
    draw: Option<Draw>,
    /// A curve point being dragged.
    curve: Option<CurveDrag>,
    /// Tone Curves' input histograms, by photo (the render thread's `PhotoKey`) and node.
    histograms: HashMap<(u64, NodeId), Vec<u32>>,
    /// Each loaded photo's working size (where drawn masks map onto it).
    working: HashMap<PhotoId, (u32, u32)>,
    /// What new photos start from instead of the library's choice: a preset's id (the bench
    /// keeps to Standard, so its numbers compare).
    default_preset: Option<String>,
    /// What each RAW photo read so far starts at (stops; see `presets::Start`).
    starts: HashMap<PhotoId, f64>,
    /// Whether the current photo's graph still matches its preset, at a photo and revision.
    preset_check: Option<(PhotoId, u64, bool)>,
    /// The nodes before the last change that added some (shown once the change settles).
    reveal: Option<HashSet<NodeId>>,
    /// The viewer's composition guides (remembered in `settings.json`).
    guides: guides::Guides,
    /// The viewer's clipping warning: highlights, shadows.
    clip: [bool; 2],
    /// The slider being dragged, and whether Alt is held: on a white or black point's, the
    /// viewer shows only what clips (`ui_model::clipped_by`).
    dragging: Option<(NodeId, String)>,
    alt: bool,
    /// The Crop node the viewer last showed with the crop tool (the whole turned photo).
    crop_shown: Option<NodeId>,
    /// The mask the viewer last showed over the photo (`overlay_mask`).
    overlay_shown: Option<NodeId>,
    /// The split compare's divider (a fraction of the viewer's width), while it is on.
    split: Option<f32>,
    /// `\` held: when it went down, and whether the original was showing then.
    before_key: Option<(Instant, bool)>,
    /// The photo alone on the whole screen (F): the zoom and pan it left, to go back to.
    full: Option<Zoom>,
    /// F held: when it went down, and whether the full screen was on then.
    full_key: Option<(Instant, bool)>,
    /// Photos picked in the strip (Ctrl / Shift-click), the current one among them: what a
    /// paste, a sync or a preset goes to.
    picked: Vec<PhotoId>,
    /// Two of them compared, and what the render thread holds.
    compare: compare::Compare,
    /// Copied: a whole edit's graph, or selected nodes as a chain (`false`).
    clipboard: Option<(Graph, bool)>,
    /// The folder of the last export (Export again repeats it there), and a batch being
    /// exported: how many have come back, of how many.
    last_export: Option<PathBuf>,
    batch: Option<(usize, usize)>,
    /// The presets (built in and the user's), their picker, and a preset previewed from it.
    presets: presets_ui::PresetsUi,
    /// A press on the photo with the crop tool.
    crop_drag: Option<CropDrag>,
    /// Photos taken out of the library (or out of a group), newest last: undo puts them back,
    /// in turn with the photos' own edits (newest first, by `graft_core::stamp`). And those put
    /// back, for redo.
    removals: Vec<Removal>,
    put_back: Vec<PutBack>,
}

/// Photos taken out of the library, or out of a group: undo puts them back.
struct Removal {
    /// When (a `graft_core::stamp`, like the photos' undo steps).
    stamp: u64,
    /// Out of this group (`None`: out of the catalog).
    group: Option<GroupId>,
    removed: graft_library::Removed,
    /// The photo open then, if it was one of them: open again once it is back.
    open: Option<PhotoId>,
}

/// Photos undo put back: redo takes them out again.
struct PutBack {
    stamp: u64,
    group: Option<GroupId>,
    photos: Vec<PhotoId>,
}

/// How many removals undo remembers.
const REMOVALS: usize = 100;

/// A press on the photo with the crop tool: what it holds, where it started (on the preview:
/// the turned photo's pixels), the frame then, and whether it draws a line to level.
struct CropDrag {
    zone: crop_tool::Zone,
    from: (f64, f64),
    to: (f64, f64),
    start: [f64; 4],
    straighten: bool,
}

/// The UI thread's state and window.
type UiHandles = (Rc<RefCell<State>>, slint::Weak<AppWindow>);

thread_local! {
    /// Reachable from closures posted by the render, decode and thumbnail threads.
    static UI: RefCell<Option<UiHandles>> = const { RefCell::new(None) };
}

fn with_ui(f: impl FnOnce(&AppWindow, &mut State)) {
    UI.with(|ui| {
        let ui = ui.borrow();
        let Some((state, app)) = ui.as_ref() else {
            return;
        };
        let Some(app) = app.upgrade() else { return };
        f(&app, &mut state.borrow_mut());
    });
}

/// The window, without borrowing the state (for calls that re-enter callbacks or render).
fn app_handle() -> Option<AppWindow> {
    UI.with(|ui| ui.borrow().as_ref().and_then(|(_, app)| app.upgrade()))
}

fn main() -> std::process::ExitCode {
    let terminal = startup::attach_terminal();
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            startup::say_failure(&e.to_string(), terminal);
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse()?;
    if !args.ephemeral {
        startup::log_crashes();
    }

    // The interface scale goes to Slint before any thread starts (`ui_scale::preset` sets an
    // environment variable). The bench keeps the system's factor, so its numbers stay
    // comparable; a hand-set SLINT_SCALE_FACTOR wins.
    let settings_file = (!args.ephemeral).then(|| graft_library::app_dir().join("settings.json"));
    let interface_size = load_interface_size(settings_file.as_deref());
    let auto_scale = !args.bench && std::env::var_os("SLINT_SCALE_FACTOR").is_none();
    let preset_scale = if auto_scale {
        ui_scale::preset(interface_size)
    } else {
        None
    };
    if let Some(factor) = preset_scale {
        println!("[graft] interface scale {factor}");
    }

    let mut options = GpuOptions::default();
    if let Some(backends) = args.backend {
        options.backends = backends;
    }
    let no_gpu = |why: &str| {
        format!(
            "Graft needs a graphics card that supports Vulkan, DirectX 12 or Metal, and found \
             none it can use. Updating the graphics driver often helps.\n\n({why})"
        )
    };
    let gpu = Gpu::new(&options).map_err(|e| no_gpu(&e.to_string()))?;
    println!("[graft] GPU: {}", gpu.describe());
    // The system's stand-in for a graphics card: far too slow, and Slint won't draw with it
    // either, unless told to (the release workflow's picture of each build does).
    if gpu.is_software() && std::env::var_os("SLINT_WGPU_CPU").is_none() {
        return Err(no_gpu(&format!("only {}", gpu.describe())).into());
    }
    // A resize racing an engine submission is retried, not fatal (`gpu_gate`).
    gpu.device.on_uncaptured_error(gpu_gate::error_handler());

    // Slint renders with the engine's device and queue, so textures are shared directly.
    slint::BackendSelector::new()
        .require_wgpu_30(WGPUConfiguration::Manual {
            instance: gpu.instance.clone(),
            adapter: gpu.adapter.clone(),
            device: gpu.device.clone(),
            queue: gpu.queue.clone(),
        })
        .select()?;
    // On Linux, what ties the window to its desktop entry (packaging/linux/graft.desktop), and
    // so to its name and icon in the dock.
    #[cfg(target_os = "linux")]
    slint::set_xdg_app_id("graft")?;

    let app = AppWindow::new()?;
    app.set_version(env!("CARGO_PKG_VERSION").into());

    let export_file = (!args.ephemeral).then(|| graft_library::app_dir().join("export.json"));
    let export_settings: graft_export::Settings = export_file
        .as_ref()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    let (library, thumb_dir) = if args.ephemeral {
        (Catalog::in_memory(), None)
    } else {
        let dir = graft_library::app_dir();
        let library = Catalog::open_in(&dir).unwrap_or_else(|e| {
            eprintln!("[graft] {e}; starting with an empty catalog");
            Catalog::in_memory()
        });
        println!("[graft] catalog: {}", dir.join("catalog.sqlite").display());
        (library, Some(dir.join("thumbnails")))
    };

    let log = SubmitLog::default();
    let render = RenderThread::start(gpu.clone(), log.clone(), |event| {
        let _ = slint::invoke_from_event_loop(move || on_render_event(event));
    });
    let loader = Loader::start(
        render.clone(),
        ThumbnailCache::new(thumb_dir),
        args.megapixels,
        |event| {
            let _ = slint::invoke_from_event_loop(move || on_load_event(event));
        },
    );

    let settings_file_for_guides = settings_file.clone();
    let presets_dir = (!args.ephemeral).then(|| graft_library::app_dir().join("presets"));
    let mut models = NodeModels::new();
    models.set_folded(
        library
            .setting(FOLDED_KEY)
            .map(|v| v.lines().map(str::to_string).collect())
            .unwrap_or_default(),
    );
    let state = Rc::new(RefCell::new(State {
        persist: !args.ephemeral,
        library,
        browse: photos::Browse::new(),
        photo: None,
        thumbs: HashMap::new(),
        thumbs_requested: HashSet::new(),
        photos_model: Rc::new(VecModel::default()),
        edits: HashMap::new(),
        canvas: ui_model::CanvasState::default(),
        band_base: None,
        wheel_timer: slint::Timer::default(),
        models,
        save_timer: slint::Timer::default(),
        render,
        loader,
        zoom: Zoom::Fit,
        viewport: Viewport {
            viewer: (0, 0),
            margin: FIT_MARGIN,
            room: TOOLBAR_ROOM - FIT_MARGIN,
        },
        shown: None,
        last_info: None,
        pending_inputs: Vec::new(),
        sent_seq: 0,
        log,
        in_frame: Vec::new(),
        status_extra: String::new(),
        message_timer: slint::Timer::default(),
        display_screen: None,
        loupe: LoupeState {
            size: load_setting(settings_file.as_deref(), "loupe_size")
                .unwrap_or(Loupe::SIZE)
                .clamp(Loupe::MIN_SIZE, Loupe::MAX_SIZE),
            ..LoupeState::default()
        },
        export: export_settings,
        export_file,
        lens_profiles: HashMap::new(),
        before: false,
        interface_size,
        settings_file,
        auto_scale,
        scale_settled: preset_scale.is_some(),
        fit_window: false,
        ladder: None,
        node_move: None,
        wire: None,
        draw: None,
        curve: None,
        histograms: HashMap::new(),
        working: HashMap::new(),
        default_preset: args.bench.then(|| "standard".into()),
        starts: HashMap::new(),
        preset_check: None,
        reveal: None,
        crop_shown: None,
        overlay_shown: None,
        crop_drag: None,
        split: None,
        before_key: None,
        full: None,
        full_key: None,
        picked: Vec::new(),
        compare: compare::Compare::default(),
        clipboard: None,
        last_export: None,
        batch: None,
        removals: Vec::new(),
        put_back: Vec::new(),
        presets: presets_ui::PresetsUi::new(user_presets::Library::load(presets_dir.as_deref())),
        guides: guides::Guides::from_index(
            load_setting(settings_file_for_guides.as_deref(), "guides").map_or(0, |g| g as i32),
        ),
        clip: [false; 2],
        dragging: None,
        alt: false,
    }));
    UI.with(|ui| *ui.borrow_mut() = Some((state.clone(), app.as_weak())));
    {
        let s = state.borrow();
        app.set_cards(s.models.cards());
        app.set_wires(s.models.wires());
        app.set_sockets(s.models.sockets());
        app.set_plugs(s.models.plugs());
        app.set_columns(s.models.columns());
        app.set_badges(s.models.badges());
        app.set_add_kinds(kind_model(&NodeKind::ADDABLE, ""));
        app.set_guides(s.guides.index());
        presets_ui::init(&app, &s);
        // The node area's width, as the user left it (not for the bench).
        if !args.bench
            && let Some(w) = load_setting(s.settings_file.as_deref(), "node_column")
        {
            app.set_node_column_width(w as f32);
        }
        app.set_mask_kinds(mask_kind_model());
        show_export_settings(&app, &s.export);
        app.set_photos(ModelRc::from(s.photos_model.clone()));
    }

    let probe = Rc::new(RefCell::new(LatencyProbe::start(
        gpu.device.clone(),
        gpu.queue.clone(),
    )));
    wire_node_callbacks(&app, &state);
    wire_library_callbacks(&app, &state);
    photos::wire(&app, &state);
    presets_ui::wire(&app, &state);
    wire_viewer_callbacks(&app, &state);
    compare::wire(&app);

    app.window().set_rendering_notifier({
        let (state, probe, app) = (state.clone(), probe.clone(), app.as_weak());
        move |rendering_state, _graphics_api| match rendering_state {
            RenderingState::BeforeRendering => {
                // Give the render thread a moment to submit the newest request, so this frame
                // shows it (submission only: GPU execution overlaps with Slint's own work).
                let mut s = state.borrow_mut();
                let claimed = s.log.claim(s.sent_seq, CLAIM_WAIT);
                s.in_frame.extend(claimed);
            }
            RenderingState::AfterRendering => {
                // A frame is drawn: any resize's surface reconfiguration is behind us.
                gpu_gate::open();
                let records = std::mem::take(&mut state.borrow_mut().in_frame);
                probe.borrow_mut().frame_rendered(records);
                // A DPI change doesn't resize the viewer in logical px; catch it here.
                if let Some(app) = app.upgrade()
                    && viewer_physical(&app) != state.borrow().viewport.viewer
                {
                    request(&app, &mut state.borrow_mut(), Quality::Full);
                }
            }
            _ => {}
        }
    })?;

    if args.bench {
        // Keep the bench window out of the way of whatever the mouse is doing: real pointer
        // events over the window would hijack the synthetic drag.
        app.window()
            .set_position(slint::PhysicalPosition::new(0, 0));
    }
    if let Some((w, h)) = args.size {
        app.window().set_size(slint::LogicalSize::new(w, h));
    }
    // The title bar: the app's own (Windows), unless the user chose the system's.
    let system_bar = state
        .borrow()
        .settings_file
        .as_deref()
        .and_then(|f| load_setting(Some(f), "system_title_bar"))
        == Some(1.0);
    let custom_frame = title_bar::custom_available() && !system_bar;
    app.set_custom_frame(custom_frame);
    app.set_frame_choice(title_bar::custom_available());
    app.set_system_title_bar(system_bar);
    // The viewer's background (`Backgrounds` in common.slint: 0 the workspace's).
    let viewer_background = state
        .borrow()
        .settings_file
        .as_deref()
        .and_then(|f| load_setting(Some(f), "viewer_background"))
        .unwrap_or(0.0);
    app.set_viewer_background((viewer_background as i32).clamp(0, 5));
    // The workspace's paper: its tile, made once, on the workspace's grey; shown unless turned
    // off (View menu).
    let bg = app.global::<Theme>().get_bg();
    app.set_paper(slint::Image::from_rgb8(paper::tile([
        bg.red(),
        bg.green(),
        bg.blue(),
    ])));
    let paper_on = state
        .borrow()
        .settings_file
        .as_deref()
        .and_then(|f| load_setting(Some(f), "paper"))
        != Some(0.0);
    app.set_paper_on(paper_on);
    // The window's surface is first configured as the window is made (once the event loop
    // runs): the engine's first submissions wait for its first frame (`gpu_gate`).
    gpu_gate::close_until_drawn();
    app.show()?;
    title_bar::set_scale(app.window().scale_factor());
    // The native window exists once the event loop runs: the icons and the title bar's hooks
    // wait for it; so does fitting it to the screen (not for measurements and snapshots, which
    // set their own size).
    let fit = args.size.is_none() && !args.bench && args.snapshot.is_none();
    state.borrow_mut().fit_window = fit;
    when_window_exists(move || {
        let Some(app) = app_handle() else {
            return false;
        };
        let ready = windows_icons(&app);
        if ready {
            title_bar::install(&app, custom_frame);
            if fit {
                title_bar::fit_to_screen(&app);
            }
        }
        ready
    });
    hook_file_drops(&app);
    update_display_profile(&app, &mut state.borrow_mut());
    // The interface scale for the window's screen, once the window has one.
    slint::Timer::single_shot(Duration::ZERO, refresh_scale);
    // Right after showing, the window may not be on its monitor yet: look again shortly.
    slint::Timer::single_shot(Duration::from_millis(400), || {
        with_ui(|app, s| {
            if display_profile::screen(app.window()) != s.display_screen {
                update_display_profile(app, s);
                request(app, s, Quality::Full);
            }
        });
        refresh_scale();
    });

    {
        let mut s = state.borrow_mut();
        photos::restore(&app, &mut s);
        photos::refresh(&app, &mut s);
        if !args.paths.is_empty() {
            add_paths(&app, &mut s, args.paths.clone());
        }
        let last = photos::last_photo(&s);
        if s.photo.is_none()
            && let Some(first) = last.or_else(|| s.browse.list.first().copied())
        {
            select_photo(&app, &mut s, first);
        }
        // Every photo's thumbnail on disk, in the background (the drawer opens instantly).
        let paths: Vec<PathBuf> = s.library.photos().iter().map(|p| p.path.clone()).collect();
        s.loader.warm(paths);
    }

    // Live readout while dragging by hand: log once a second and show it in the corner label.
    let ticker = slint::Timer::default();
    if !args.bench {
        let samples = probe.borrow().samples();
        let mut seen = 0usize;
        let debug = args.debug;
        ticker.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
            let all = samples.lock().unwrap();
            let Some(s) = all.get("interactive") else { return };
            let new = &s.input_to_gpu_done[seen..];
            if new.is_empty() {
                return;
            }
            if let Some(sum) = latency::summarize(new) {
                println!(
                    "[latency] slider -> GPU done: median {:.2} ms, p95 {:.2} ms, max {:.2} ms (n={})",
                    sum.median, sum.p95, sum.max, sum.n
                );
                // On screen only when asked for (`--debug`).
                if debug {
                    with_ui(|app, st| {
                        st.status_extra = format!(" · {:.1} ms", sum.median);
                        update_status(app, st);
                    });
                }
            }
            seen = s.input_to_gpu_done.len();
        });
    } else {
        start_bench(&app, &state, &probe, gpu.describe());
    }

    let snapshot_timer = slint::Timer::default();
    if let Some(path) = args.snapshot.clone() {
        let loupe = args.loupe;
        snapshot_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(
                std::env::var("GRAFT_SNAPSHOT_WAIT")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(1500),
            ),
            move || {
                // Development aid: GRAFT_SNAPSHOT_PHOTOS="drawer;rating=3;choose=0,6;…" puts
                // the strip, the drawer and the toolbar in a state (`photos::script`), and
                // leaves the photo's edit alone.
                let script = std::env::var("GRAFT_SNAPSHOT_PHOTOS").ok();
                if let Some(script) = &script {
                    with_ui(|app, s| photos::script(app, s, script));
                }
                // Development aid: GRAFT_SNAPSHOT_EXPORT=1 shows the export settings.
                if std::env::var_os("GRAFT_SNAPSHOT_EXPORT").is_some()
                    && let Some(app) = app_handle()
                {
                    app.invoke_show_export();
                }
                // Development aid: GRAFT_SNAPSHOT_NODE opens a node and changes it (`node_script`).
                let node = std::env::var("GRAFT_SNAPSHOT_NODE").ok();
                if let Some(node) = &node {
                    node_script(node);
                }
                if let Some(zoom) = loupe {
                    // As if the pointer were a little left of and above the middle, or where
                    // GRAFT_SNAPSHOT_LOUPE says (fractions of the photo: "0.6,0.3").
                    let at: Vec<f32> = std::env::var("GRAFT_SNAPSHOT_LOUPE")
                        .unwrap_or_default()
                        .split(',')
                        .filter_map(|v| v.parse().ok())
                        .collect();
                    let (fx, fy) = match at.as_slice() {
                        &[fx, fy] => (fx, fy),
                        _ => (0.42, 0.4),
                    };
                    with_ui(|app, s| {
                        s.loupe.pointer = Some((
                            (app.get_rect_x() + app.get_rect_w() * fx) as f64,
                            (app.get_rect_y() + app.get_rect_h() * fy) as f64,
                        ));
                        s.loupe.zoom = zoom;
                        set_loupe_on(app, s, true);
                    });
                }
                let mut exposure = None;
                with_ui(|_, s| {
                    exposure = current_doc(s).and_then(|d| {
                        d.graph()
                            .chain_order()
                            .iter()
                            .find(|n| n.kind == NodeKind::Exposure)
                            .map(|n| n.id)
                    });
                });
                // Same path as a user edit (outside the borrow: the callback takes it again).
                if let (Some(exposure), Some(app), None, None) =
                    (exposure, app_handle(), &script, &node)
                {
                    app.invoke_edit(exposure.0 as i32, "ev".into(), 0.7);
                }
                let path = path.clone();
                // Taken once that has settled (GRAFT_SNAPSHOT_SETTLE ms: longer for a script
                // with `after=`).
                let settle = std::env::var("GRAFT_SNAPSHOT_SETTLE")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(700);
                slint::Timer::single_shot(Duration::from_millis(settle), move || {
                    // Not inside `with_ui`: taking a snapshot renders a frame.
                    if let Some(app) = app_handle() {
                        match save_snapshot(&app, &path) {
                            Ok(()) => println!("[graft] snapshot saved to {}", path.display()),
                            Err(e) => eprintln!("[graft] snapshot failed: {e}"),
                        }
                    }
                    let _ = slint::quit_event_loop();
                });
            },
        );
    }

    slint::run_event_loop()?;

    // Write whatever is still unsaved.
    let mut s = state.borrow_mut();
    capture_layout(&app, &mut s);
    let ids: Vec<PhotoId> = s.edits.keys().copied().collect();
    for id in ids {
        save_edit_now(&mut s, id);
    }
    Ok(())
}

// ── Library ─────────────────────────────────────────────────────────────────────────────

fn wire_library_callbacks(app: &AppWindow, state: &Rc<RefCell<State>>) {
    let weak = app.as_weak();
    let ui = |f: fn(&AppWindow, &mut State, i32)| {
        let (state, weak) = (state.clone(), weak.clone());
        move |v: i32| {
            if let Some(app) = weak.upgrade() {
                f(&app, &mut state.borrow_mut(), v);
            }
        }
    };

    // A click on a thumbnail in the strip (0), with Ctrl (1: picks it, or drops it), with
    // Shift (2: picks the run from the current one). A click on the other of two picked opens
    // it, and both stay picked (`compare`); on the open one, it alone is.
    app.on_select_photo({
        let (state, weak) = (state.clone(), app.as_weak());
        move |id, mode| {
            let Some(app) = weak.upgrade() else { return };
            let (app, s) = (&app, &mut *state.borrow_mut());
            let id = PhotoId(id as u64);
            match mode {
                1 => {
                    if s.picked.is_empty() {
                        s.picked.extend(s.photo);
                    }
                    if let Some(i) = s.picked.iter().position(|p| *p == id) {
                        if s.picked.len() > 1 && s.photo != Some(id) {
                            s.picked.remove(i);
                        }
                    } else {
                        s.picked.push(id);
                    }
                    photos::refresh_list(app, s);
                }
                2 => {
                    let order = s.browse.list.clone();
                    let (Some(a), Some(b)) = (
                        s.photo.and_then(|c| order.iter().position(|p| *p == c)),
                        order.iter().position(|p| *p == id),
                    ) else {
                        return;
                    };
                    s.picked = order[a.min(b)..=a.max(b)].to_vec();
                    photos::refresh_list(app, s);
                }
                _ => {
                    if compare::swaps(s, id) {
                        s.compare.on = true;
                    } else {
                        s.picked = vec![id];
                    }
                    select_photo(app, s, id);
                    photos::refresh_list(app, s);
                }
            }
        }
    });

    app.on_rename_group({
        let (state, weak) = (state.clone(), app.as_weak());
        move |id, name| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            if s.library.rename_group(GroupId(id as u64), &name) {
                photos::refresh(&app, &mut s);
            }
        }
    });

    app.on_delete_group(ui(|app, s, id| {
        if s.library.delete_group(GroupId(id as u64)) {
            photos::refresh(app, s);
        }
    }));

    // Delete (no node selected): the open photo out of the group shown, or (a folder or
    // RECENT) out of Graft. The file is never touched; undo puts it back.
    app.on_remove_photo({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(photo) = s.photo else { return };
            let group = match s.browse.source {
                Source::Group(g) => Some(g),
                _ => None,
            };
            take_out(&app, &mut s, &[photo], group, None);
        }
    });

    // Export again: the picked photos (or this one), to the last export's folder, no dialog.
    app.on_export_again({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(folder) = s.last_export.clone() else {
                return;
            };
            let photos = targets(&s);
            export_batch(&app, &mut s, &photos, folder);
        }
    });

    // File › Add photos… / Add folder…: as if dropped.
    app.on_add_photos({
        let (state, weak) = (state.clone(), app.as_weak());
        move |folder| {
            let Some(app) = weak.upgrade() else { return };
            let picked: Vec<PathBuf> = if folder {
                rfd::FileDialog::new()
                    .set_title("Add a folder")
                    .pick_folder()
                    .into_iter()
                    .collect()
            } else {
                rfd::FileDialog::new()
                    .set_title("Add photos")
                    .pick_files()
                    .unwrap_or_default()
            };
            if !picked.is_empty() {
                photos::start_import(&app, &mut state.borrow_mut(), picked, true);
            }
        }
    });

    // The title bar's window buttons, and moving the window by it.
    app.on_title_drag({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                title_bar::drag(&app);
            }
        }
    });
    app.on_toggle_maximised({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                title_bar::toggle_maximised(&app);
            }
        }
    });
    app.on_minimise({
        let weak = app.as_weak();
        move || {
            if let Some(app) = weak.upgrade() {
                title_bar::minimise(&app);
            }
        }
    });
    app.on_close_window(|| {
        let _ = slint::quit_event_loop();
    });
    app.on_system_title_bar_changed({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let on = app.get_system_title_bar();
            save_setting(
                s.settings_file.as_deref(),
                "system_title_bar",
                if on { 1.0 } else { 0.0 },
            );
            show_message(
                &app,
                &mut s,
                "The title bar changes when Graft restarts".into(),
            );
        }
    });

    app.on_viewer_background_changed({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let s = state.borrow();
            let choice = app.get_viewer_background() as f64;
            save_setting(s.settings_file.as_deref(), "viewer_background", choice);
        }
    });
    app.on_paper_changed({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let s = state.borrow();
            let on = if app.get_paper_on() { 1.0 } else { 0.0 };
            save_setting(s.settings_file.as_deref(), "paper", on);
        }
    });

    // The export dialog's button: this photo (a file), the picked photos or the current
    // folder's (a folder).
    app.on_export({
        let (state, weak) = (state.clone(), app.as_weak());
        move |mode| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let photos: Vec<PhotoId> = match mode {
                0 => {
                    export(&app, &mut s);
                    return;
                }
                1 => s.picked.clone(),
                3 => s.browse.menu.clone(),
                _ => photos::shown(&s),
            };
            let Some(folder) = pick_folder(&s, photos.first().copied()) else {
                return;
            };
            export_batch(&app, &mut s, &photos, folder);
        }
    });

    app.on_export_settings_changed({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let settings = graft_export::Settings {
                format: pick(&graft_export::Format::ALL, app.get_export_format()),
                quality: app.get_export_quality().round().clamp(50.0, 100.0) as u8,
                space: pick(&graft_export::Space::ALL, app.get_export_space()),
            };
            s.export = settings;
            if let Some(file) = &s.export_file
                && let Ok(json) = serde_json::to_string_pretty(&settings)
                && let Err(e) = std::fs::write(file, json)
            {
                eprintln!("[graft] cannot save the export settings: {e}");
            }
        }
    });
}

fn show_export_settings(app: &AppWindow, settings: &graft_export::Settings) {
    app.set_export_format(index_of(&graft_export::Format::ALL, settings.format));
    app.set_export_quality(settings.quality as f32);
    app.set_export_space(index_of(&graft_export::Space::ALL, settings.space));
}

/// The choice at a UI index (the first one if out of range).
fn pick<T: Copy + Default>(choices: &[T], index: i32) -> T {
    choices
        .get(index.max(0) as usize)
        .copied()
        .unwrap_or_default()
}

fn index_of<T: PartialEq>(choices: &[T], value: T) -> i32 {
    choices.iter().position(|c| *c == value).unwrap_or(0) as i32
}

/// Adds command-line paths to the catalog straight away (their files kept where they are).
fn add_paths(app: &AppWindow, s: &mut State, paths: Vec<PathBuf>) {
    let found = graft_library::import::examine(&graft_library::import::list(&paths));
    let added = s.library.import(&found, None, None);
    photos::refresh(app, s);
    if let Some(first) = added.photos.first().copied() {
        select_photo(app, s, first);
    }
}

/// OS file drops arrive as winit events, one per file (dragged over the window, then dropped):
/// the drawer's drop target (`photos`).
fn hook_file_drops(app: &AppWindow) {
    app.window().on_winit_window_event(|_window, event| {
        // Slint reconfigures the window's surface as it takes these: the engine's submissions
        // wait meanwhile (`gpu_gate`).
        if matches!(
            event,
            winit::event::WindowEvent::Resized(_)
                | winit::event::WindowEvent::ScaleFactorChanged { .. }
        ) {
            gpu_gate::close();
        }
        match event {
            winit::event::WindowEvent::HoveredFile(path) => {
                let path = path.clone();
                with_ui(|_, s| photos::hovered(s, path));
            }
            winit::event::WindowEvent::HoveredFileCancelled => {
                with_ui(photos::hover_cancelled);
            }
            winit::event::WindowEvent::Resized(_) => {
                // The system's state (Aero snap, a double-click, Win+Up), not Slint's own, once
                // the event is through.
                slint::Timer::single_shot(Duration::ZERO, || {
                    with_ui(|app, _| {
                        let maximised = title_bar::is_maximised(app);
                        if app.get_maximised() != maximised {
                            app.set_maximised(maximised);
                        }
                    });
                });
            }
            // On another monitor the screen's colour profile and size may differ.
            winit::event::WindowEvent::Moved(_)
            | winit::event::WindowEvent::ScaleFactorChanged { .. } => {
                let rescaled =
                    matches!(event, winit::event::WindowEvent::ScaleFactorChanged { .. });
                with_ui(|app, s| {
                    let moved = display_profile::screen(app.window()) != s.display_screen;
                    if moved {
                        update_display_profile(app, s);
                        request(app, s, Quality::Full);
                    }
                    if moved || rescaled {
                        // After Slint has handled the event (it sets the system's factor).
                        slint::Timer::single_shot(Duration::ZERO, refresh_scale);
                    }
                });
            }
            winit::event::WindowEvent::DroppedFile(path) => {
                let path = path.clone();
                with_ui(|_, s| photos::dropped(s, path));
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// Sets the interface scale for the window's screen and the user's size (see `ui_scale`).
/// The first time, unless Slint already had it from the start, the window keeps its size in
/// logical pixels.
fn refresh_scale() {
    let Some(app) = app_handle() else { return };
    let mut wanted = None;
    with_ui(|_, s| {
        if s.auto_scale {
            wanted = Some((s.interface_size, !s.scale_settled));
        }
    });
    let Some((size, first)) = wanted else { return };
    let Some(screen) = ui_scale::screen_of(app.window()) else {
        return;
    };
    let factor = ui_scale::scale(screen, size);
    let previous = app.window().scale_factor();
    // Outside the state borrow: the window handles the change right away.
    let changed = ui_scale::apply(app.window(), factor);
    if changed && first && !title_bar::is_maximised(&app) {
        let logical = app.window().size().to_logical(previous);
        app.window().set_size(logical.to_physical(factor));
        // Larger on screen now: it may no longer fit.
        let mut fit = false;
        with_ui(|_, s| fit = s.fit_window);
        if fit {
            title_bar::fit_to_screen(&app);
        }
    }
    with_ui(|app, s| {
        s.scale_settled = true;
        title_bar::set_scale(app.window().scale_factor());
        if changed {
            println!("[graft] interface scale {factor}");
            app.invoke_frame_nodes();
            request(app, s, Quality::Full);
        }
    });
}

/// On Windows, the window's icons from the executable's (`assets/icon/graft.ico`, embedded by
/// `build.rs`), at the sizes the screen's scale asks for, so its hand-tuned 16, 20 and 24 px
/// images are used: the title bar's and Alt+Tab's (small), the taskbar's (big). Elsewhere the
/// window's `icon` (`png/graft-64.png`) stands.
/// Whether the native window exists yet (and, on Windows, now has the icons).
fn windows_icons(app: &AppWindow) -> bool {
    app.window()
        .with_winit_window(|_w| {
            #[cfg(target_os = "windows")]
            {
                use winit::dpi::PhysicalSize;
                use winit::platform::windows::{IconExtWindows, WindowExtWindows};
                let at = |px: f64| {
                    let side = (px * _w.scale_factor()).round() as u32;
                    winit::window::Icon::from_resource(1, Some(PhysicalSize::new(side, side))).ok()
                };
                _w.set_window_icon(at(16.0));
                _w.set_taskbar_icon(at(32.0));
            }
        })
        .is_some()
}

/// Runs `f` on the event loop until it reports done (it returns false while the native window
/// doesn't exist yet), every 20 ms for up to two seconds.
fn when_window_exists(f: impl Fn() -> bool + 'static) {
    fn attempt(f: Rc<dyn Fn() -> bool>, left: u32) {
        if f() || left == 0 {
            return;
        }
        slint::Timer::single_shot(Duration::from_millis(20), move || attempt(f, left - 1));
    }
    let f: Rc<dyn Fn() -> bool> = Rc::new(f);
    slint::Timer::single_shot(Duration::ZERO, move || attempt(f, 100));
}

/// A number from `settings.json`.
fn load_setting(file: Option<&Path>, key: &str) -> Option<f64> {
    file.and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
        .and_then(|v| v.get(key)?.as_f64())
}

/// Sets a number in `settings.json`, keeping the others.
fn save_setting(file: Option<&Path>, key: &str, value: f64) {
    let Some(file) = file else { return };
    let mut json = std::fs::read_to_string(file)
        .ok()
        .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}));
    json[key] = value.into();
    if let Err(e) = std::fs::write(file, format!("{json:#}\n")) {
        eprintln!("[graft] cannot save {}: {e}", file.display());
    }
}

/// The user's interface size from `settings.json` (1 without one).
fn load_interface_size(file: Option<&Path>) -> f64 {
    let (lo, hi) = ui_scale::SIZE_RANGE;
    load_setting(file, "interface_size").map_or(1.0, |size| size.clamp(lo, hi))
}

fn save_interface_size(file: Option<&Path>, size: f64) {
    save_setting(file, "interface_size", size);
}

/// Reads the colour profile of the screen the window is on and gives it to the render thread.
fn update_display_profile(app: &AppWindow, s: &mut State) {
    s.display_screen = display_profile::screen(app.window());
    let (source, transform) = display_profile::transform(s.display_screen.as_ref());
    match source {
        Some(source) => println!(
            "[graft] display colour space: {} ({source})",
            transform.name
        ),
        None => println!("[graft] display colour space: sRGB (no display profile)"),
    }
    s.render.send(Message::Display(transform));
}

// ── Photos and edits ────────────────────────────────────────────────────────────────────

/// The preset photo `id` starts from when it has no edit: the one chosen when it was imported,
/// else the one new photos start from.
fn starting_preset(s: &State, id: PhotoId) -> &graft_core::presets::Preset {
    let lib = &s.presets.library;
    let chosen = s.library.photo(id).and_then(|p| p.preset.as_deref());
    [chosen, s.default_preset.as_deref()]
        .into_iter()
        .flatten()
        .find_map(|key| lib.preset(key))
        .unwrap_or_else(|| lib.for_new_photos())
}

/// What photo `id` starts at: a RAW's exposure, as measured if it was read already, or a guess
/// until it is (`None`: not a RAW; its camera did that part).
pub(crate) fn raw_start(s: &State, id: PhotoId) -> Option<Start> {
    let known = s.starts.get(&id).copied();
    is_raw(s, id).then(|| known.map_or(Start::Guess, Start::Measured))
}

/// RAW photo `id` has been read, and starts at `ev` stops: its edit, if it was built on the
/// guess, is put right. A new photo still has no edit file then.
fn set_raw_start(app: &AppWindow, s: &mut State, id: PhotoId, ev: f64) {
    s.starts.insert(id, ev);
    let path = s.library.photo(id).map(|p| p.path.clone());
    let Some(edit) = s.edits.get_mut(&id) else {
        return;
    };
    let untouched = edit.doc.revision() == edit.saved;
    if !edit.doc.measured(ev) {
        return;
    }
    let file = path.is_some_and(|p| graft_library::sidecar_path(&p).exists());
    if untouched && !file {
        edit.saved = edit.doc.revision();
    }
    if s.photo == Some(id) {
        refresh_nodes(app, s);
        schedule_save(s);
        request(app, s, Quality::Full);
    } else {
        compare::request_other(app, s);
    }
}

/// Lets go of photo `id`'s edit if it was never touched and new photos start from another
/// preset by now: it is made again from that one.
fn renew_untouched(s: &mut State, id: PhotoId) {
    let (Some(edit), Some(path)) = (
        s.edits.get(&id),
        s.library.photo(id).map(|p| p.path.clone()),
    ) else {
        return;
    };
    let untouched = edit.doc.revision() == edit.saved && !edit.broken;
    let old = edit.doc.preset() != Some(starting_preset(s, id).id.as_str());
    if untouched && old && !graft_library::sidecar_path(&path).exists() {
        s.edits.remove(&id);
    }
}

/// A new edit made from preset `p` (a RAW photo, starting from `raw`, gets the camera's part
/// too: see `graft_core::presets`), and the preset's name.
fn preset_doc(p: &graft_core::presets::Preset, raw: Option<Start>) -> (Document, String) {
    let (graph, view) = p.build(raw, 1);
    (Document::from_preset(graph, view, &p.id), p.name.clone())
}

/// `graph` as it runs on photo `id`: its name and day in the Labels that ask for them, the
/// Films of its Preset nodes told what light they read.
pub(crate) fn for_photo(s: &State, id: PhotoId, graph: Arc<Graph>) -> Arc<Graph> {
    let Some(photo) = s.library.photo(id) else {
        return graph;
    };
    let facts = graft_core::PhotoFacts {
        filename: photo.name(),
        date: graft_library::day_of(photo.taken),
        raw: is_raw(s, id),
    };
    let own = match graph.for_photo(&facts) {
        std::borrow::Cow::Borrowed(_) => None,
        std::borrow::Cow::Owned(own) => Some(Arc::new(own)),
    };
    own.unwrap_or(graph)
}

fn is_raw(s: &State, id: PhotoId) -> bool {
    s.library
        .photo(id)
        .is_some_and(|p| graft_library::file_kind(&p.path) == graft_library::FileKind::Raw)
}

/// The node whose settings open with a photo: Exposure (where most edits start), else the
/// first that isn't the Lens node, which rarely needs it.
fn first_to_open(doc: &Document) -> Option<NodeId> {
    let chain = doc.graph().chain_order();
    chain
        .iter()
        .find(|n| n.kind == NodeKind::Exposure)
        .or_else(|| chain.iter().find(|n| n.kind != NodeKind::Lens))
        .or(chain.first())
        .map(|n| n.id)
}

/// The current photo's preset ("Custom" for an edit from before presets were saved) and
/// whether its graph differs from it now (built again and compared, once per revision).
fn preset_state(s: &mut State) -> (String, bool) {
    let Some(id) = s.photo else {
        return (String::new(), false);
    };
    let Some(doc) = s.edits.get(&id).map(|e| &e.doc) else {
        return (String::new(), false);
    };
    let Some(key) = doc.preset() else {
        return ("Custom".into(), false);
    };
    // A preset since deleted: its name as it was (a user's id is "mine:<file name>").
    let preset = s.presets.library.preset(key);
    let name = preset.map_or_else(
        || key.strip_prefix("mine:").unwrap_or(key).to_string(),
        |p| p.name.clone(),
    );
    let revision = doc.revision();
    if let Some((p, r, modified)) = s.preset_check
        && (p, r) == (id, revision)
    {
        return (name, modified);
    }
    // From the start this edit was built on (an older one: what they all started at).
    let start = Start::of(doc.graph()).or(raw_start(s, id));
    let raw = start.filter(|_| is_raw(s, id));
    let built = preset.map(|p| p.build(raw, 1).0);
    let modified = built.is_none_or(|graph| !graph.same_as(doc.graph()));
    s.preset_check = Some((id, revision, modified));
    (name, modified)
}

fn current_doc(s: &State) -> Option<&Document> {
    s.photo.and_then(|p| s.edits.get(&p)).map(|e| &e.doc)
}

fn select_photo(app: &AppWindow, s: &mut State, id: PhotoId) {
    let Some(path) = s.library.photo(id).map(|p| p.path.clone()) else {
        return;
    };
    if s.photo == Some(id) {
        return;
    }
    // From one of two being compared to the other: it shows at once, zoomed as the first, with
    // the same node open if it has it.
    let swap = compare::swaps(s, id);
    let open = s.canvas.expanded;
    let was = open.and_then(|n| Some(current_doc(s)?.graph().node(n)?.kind));
    if let Some(previous) = s.photo {
        capture_layout(app, s);
        save_edit_now(s, previous);
    }
    renew_untouched(s, id);
    s.draw = None;
    let previous = s.photo.replace(id);
    load_edit(app, s, id, &path);
    let first = match open {
        None if swap => None,
        Some(n)
            if swap
                && current_doc(s)
                    .and_then(|d| d.graph().node(n))
                    .is_some_and(|n| Some(n.kind) == was) =>
        {
            open
        }
        _ => current_doc(s).and_then(first_to_open),
    };
    s.canvas = ui_model::CanvasState::default();
    expand(s, first);
    s.shown = None;
    app.set_loupe_shown(false);
    app.set_histogram(Default::default());
    app.set_has_photo(true);
    app.set_placeholder(s.thumbs.get(&id).cloned().unwrap_or_default());
    let view = compare::view(s, id).filter(|_| swap);
    app.set_show_placeholder(view.is_none());
    refresh_nodes(app, s);
    let zoom = previous.map(|p| (compare::linked_zoom(s, p, id), s.full));
    restore_layout(app, s);
    if let Some((zoom, full)) = zoom.filter(|_| swap) {
        (s.zoom, s.full) = (zoom, full);
        app.set_zoomed(matches!(s.zoom, Zoom::At { .. }));
    }
    photos::refresh_list(app, s);
    photos::remember_photo(s, id);
    compare::hold(s);
    if let Some(view) = view {
        app.set_photo(view.image);
        place(app, s, view.size, view.transform, view.output);
        if let Some(counts) = view.histogram {
            show_histogram(app, &counts);
        }
    }
    compare::show_other(app, s);
    request(app, s, Quality::Full);
}

/// Photo `id`'s edit (at `path`), read from its file (or a new one) unless it is already open.
fn load_edit(app: &AppWindow, s: &mut State, id: PhotoId, path: &Path) {
    if s.photo != Some(id) {
        renew_untouched(s, id);
    }
    if s.edits.contains_key(&id) {
        return;
    }
    let raw = raw_start(s, id);
    let (doc, broken) = match graft_library::load_edit(path) {
        Ok(Some(doc)) => (doc, false),
        Ok(None) => (preset_doc(starting_preset(s, id), raw).0, false),
        Err(e) => {
            let (doc, name) = preset_doc(starting_preset(s, id), raw);
            show_message(app, s, format!("{e}; starting from the {name} preset"));
            (doc, true)
        }
    };
    let saved = doc.revision();
    let saved_layout = doc.layout_revision();
    s.edits.insert(
        id,
        Edit {
            doc,
            saved,
            saved_layout,
            broken,
        },
    );
    // Its Preset nodes follow their presets, changed since it was saved.
    presets_ui::follow_in(s, id);
}

/// What stars, a paste or a preset go to: the photos picked in the strip, or the current one
/// (two being compared: the open one, so they can be told apart).
fn targets(s: &State) -> Vec<PhotoId> {
    if s.picked.len() > 1 && !s.compare.on {
        s.picked.clone()
    } else {
        s.photo.into_iter().collect()
    }
}

/// Changes photo `id`'s edit with `change` (given its graph and, for a RAW, what it starts at;
/// `None`: no change): one undo step in that photo's history. Photos not on screen are saved now.
/// Returns whether it changed.
fn change_edit(
    app: &AppWindow,
    s: &mut State,
    id: PhotoId,
    change: impl FnOnce(
        &Graph,
        Option<Start>,
        Option<NodeId>,
    ) -> Option<(String, Graph, Option<NodeId>, Option<Option<String>>)>,
) -> bool {
    let Some(path) = s.library.photo(id).map(|p| p.path.clone()) else {
        return false;
    };
    load_edit(app, s, id, &path);
    let raw = raw_start(s, id);
    let Some(edit) = s.edits.get_mut(&id) else {
        return false;
    };
    let Some((label, graph, view, preset)) = change(edit.doc.graph(), raw, edit.doc.view()) else {
        return false;
    };
    if let Err(e) = edit.doc.replace(label, graph, view, preset) {
        eprintln!("[graft] edit rejected: {e}");
        return false;
    }
    if s.photo != Some(id) {
        save_edit_now(s, id);
    }
    true
}

/// After changing the current photo's graph wholesale: its first node open, the canvas at
/// its top, saved and shown.
fn after_replace(app: &AppWindow, s: &mut State) {
    let first = current_doc(s).and_then(first_to_open);
    s.canvas = ui_model::CanvasState::default();
    expand(s, first);
    end_before(app, s);
    refresh_nodes(app, s);
    app.set_canvas_dx(0.0);
    app.set_canvas_dy(0.0);
    schedule_save(s);
    request(app, s, Quality::Full);
}

fn clear_photo(app: &AppWindow, s: &mut State) {
    set_loupe_on(app, s, false);
    set_full(app, s, false);
    s.photo = None;
    compare::hold(s);
    s.canvas = ui_model::CanvasState::default();
    s.shown = None;
    app.set_has_photo(false);
    s.models.clear();
    update_status(app, s);
}

/// Saves the photo's edit if it changed since the last save.
fn save_edit_now(s: &mut State, id: PhotoId) {
    if !s.persist {
        return;
    }
    let Some(path) = s.library.photo(id).map(|p| p.path.clone()) else {
        return;
    };
    let Some(edit) = s.edits.get_mut(&id) else {
        return;
    };
    let graph_changed = edit.doc.revision() != edit.saved;
    let layout_changed = edit.doc.layout_revision() != edit.saved_layout;
    if !(graph_changed || layout_changed) || edit.doc.in_gesture() {
        return;
    }
    // Looking at a photo (zooming, moving its nodes) doesn't create an edit file.
    if !graph_changed && !graft_library::sidecar_path(&path).exists() {
        return;
    }
    if edit.broken {
        let sidecar = graft_library::sidecar_path(&path);
        let mut backup = sidecar.clone().into_os_string();
        backup.push(".bak");
        let _ = std::fs::rename(&sidecar, backup);
        edit.broken = false;
    }
    match graft_library::save_edit(&path, &edit.doc) {
        Ok(_) => {
            edit.saved = edit.doc.revision();
            edit.saved_layout = edit.doc.layout_revision();
            // The teal dot in the strip and the grid.
            if s.library.set_edited(id, true)
                && let Some(app) = app_handle()
            {
                photos::refresh_list(&app, s);
            }
        }
        Err(e) => eprintln!("[graft] cannot save the edit of {}: {e}", path.display()),
    }
}

/// Saves the current edit a moment after the last change.
fn schedule_save(s: &mut State) {
    if !s.persist {
        return;
    }
    s.save_timer
        .start(slint::TimerMode::SingleShot, SAVE_DELAY, || {
            with_ui(|_, s| {
                if let Some(id) = s.photo {
                    save_edit_now(s, id);
                }
            });
        });
}

fn wire_node_callbacks(app: &AppWindow, state: &Rc<RefCell<State>>) {
    let handler = |f: fn(&AppWindow, &mut State)| {
        let (state, app) = (state.clone(), app.as_weak());
        move || {
            if let Some(app) = app.upgrade() {
                f(&app, &mut state.borrow_mut());
            }
        }
    };

    app.on_select({
        let (state, app) = (state.clone(), app.as_weak());
        move |id, toggle| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let id = NodeId(id as u32);
            let c = &mut s.canvas;
            if toggle {
                // Shift / Ctrl: in or out of the selection; nothing stays open.
                if !c.selection.remove(&id) {
                    c.selection.insert(id);
                }
                c.expanded = None;
            } else if c.expanded == Some(id) {
                c.expanded = None;
                c.selection.clear();
            } else {
                expand(&mut s, Some(id));
            }
            // An image node closes the open mask (back to it); any node clicked off to the
            // side is glided to.
            let image = current_doc(&s)
                .and_then(|d| d.graph().node(id))
                .is_some_and(|n| !n.kind.is_mask());
            let closing = image && !toggle && s.canvas.focus.is_some();
            if closing {
                s.canvas.focus = None;
                refresh_gliding(&app, &mut s);
            } else {
                refresh_nodes(&app, &mut s);
            }
            if !toggle {
                glide_to_card(&app, &s, id);
            }
            ask_histogram(&app, &mut s);
        }
    });

    app.on_select_rect({
        let (state, app) = (state.clone(), app.as_weak());
        move |x0, y0, x1, y1, additive| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            if s.band_base.is_none() {
                s.band_base = Some(if additive {
                    s.canvas.selection.clone()
                } else {
                    HashSet::new()
                });
            }
            let mut selection = s.band_base.clone().unwrap_or_default();
            selection.extend(
                s.models
                    .layout()
                    .cards
                    .iter()
                    .filter(|c| c.x < x1 && c.x + c.w > x0 && c.y < y1 && c.y + c.h > y0)
                    .map(|c| c.id),
            );
            if selection != s.canvas.selection || s.canvas.expanded.is_some() {
                s.canvas.selection = selection;
                s.canvas.expanded = None;
                refresh_nodes(&app, &mut s);
            }
        }
    });

    app.on_band_end({
        let state = state.clone();
        move || state.borrow_mut().band_base = None
    });

    app.on_canvas_click(handler(|app, s| {
        if !s.canvas.selection.is_empty() || s.canvas.expanded.is_some() || s.canvas.ghost.is_some()
        {
            // An open mask stays open.
            s.canvas = ui_model::CanvasState {
                focus: s.canvas.focus,
                ..Default::default()
            };
            refresh_nodes(app, s);
        }
    }));

    // The empty branch dropped (Delete, Escape, its ×): the view glides back to the node it
    // started from.
    app.on_cancel_ghost(handler(|app, s| {
        if let Some(fork) = s.canvas.ghost.take() {
            refresh_nodes(app, s);
            if let Some(f) = fork {
                glide_to_card(app, s, f);
            }
        }
    }));

    app.on_delete_selection(handler(|app, s| {
        let ids: Vec<NodeId> = s.canvas.selection.iter().copied().collect();
        grouped(app, s, |app, s| {
            for id in ids {
                // Gone already with a node or mask removed before it.
                if current_doc(s).is_some_and(|d| d.graph().contains(id)) {
                    apply(app, s, Command::RemoveNode { id });
                }
            }
        });
        s.canvas = ui_model::CanvasState {
            focus: s.canvas.focus,
            ..Default::default()
        };
        refresh_nodes(app, s);
    }));

    app.on_toggle_enabled({
        let (state, app) = (state.clone(), app.as_weak());
        move |id| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let id = NodeId(id as u32);
            let Some(enabled) = current_doc(&s)
                .and_then(|d| d.graph().node(id))
                .map(|n| n.enabled)
            else {
                return;
            };
            apply(
                &app,
                &mut s,
                Command::SetEnabled {
                    id,
                    enabled: !enabled,
                },
            );
        }
    });

    app.on_view({
        let (state, app) = (state.clone(), app.as_weak());
        move |id| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(photo) = s.photo else { return };
            let Some(edit) = s.edits.get_mut(&photo) else {
                return;
            };
            if edit.doc.set_view(Some(NodeId(id as u32))).is_ok() {
                end_before(&app, &mut s);
                refresh_nodes(&app, &mut s);
                schedule_save(&mut s);
                request(&app, &mut s, Quality::Full);
            }
        }
    });

    app.on_edit({
        let (state, app) = (state.clone(), app.as_weak());
        move |id, key, value| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let id = NodeId(id as u32);
            let Some(param) = current_doc(&s)
                .and_then(|d| d.graph().node(id))
                .and_then(|n| n.kind.spec().param(&key))
            else {
                return;
            };
            let Some(value) = ui_model::value_from_ui(param, value) else {
                return;
            };
            // Crop's aspect made Custom: it starts from the crop's own.
            if key == "aspect"
                && value == Value::from("custom")
                && let Some((crop, params, input)) = crop_input(&s, id)
            {
                let ratio = graft_core::crop_ratio(&params, input);
                set_params(
                    &app,
                    &mut s,
                    crop,
                    vec![("aspect", value), ("ratio", ratio.into())],
                );
                return;
            }
            let (at, phase) = bench::current_input().unwrap_or((Instant::now(), "interactive"));
            s.pending_inputs.push(Input { at, phase });
            apply(
                &app,
                &mut s,
                Command::SetParam {
                    id,
                    key: key.to_string(),
                    value,
                },
            );
        }
    });

    // A text setting typed (Enter, or leaving the field).
    app.on_edit_text({
        let (state, app) = (state.clone(), app.as_weak());
        move |id, key, text| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            apply(
                &app,
                &mut s,
                Command::SetParam {
                    id: NodeId(id as u32),
                    key: key.to_string(),
                    value: Value::Text(text.to_string()),
                },
            );
        }
    });

    app.on_drag_start({
        let (state, app) = (state.clone(), app.as_weak());
        move |id, key| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            if let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p)) {
                // One slider drag = one undo step.
                let _ = edit.doc.begin_gesture();
            }
            let was = clipped_only(&s);
            s.dragging = Some((NodeId(id as u32), key.into()));
            if clipped_only(&s) != was {
                request(&app, &mut s, Quality::Full);
            }
        }
    });

    // Alt pressed or let go while a slider is dragged.
    app.on_alt_changed({
        let (state, app) = (state.clone(), app.as_weak());
        move |held| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let was = clipped_only(&s);
            s.alt = held;
            if clipped_only(&s) != was {
                request(&app, &mut s, Quality::Full);
            }
        }
    });

    app.on_drag_end(handler(|app, s| {
        let only = clipped_only(s).is_some();
        s.dragging = None;
        let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p)) else {
            return;
        };
        if edit.doc.in_gesture() {
            edit.doc.end_gesture();
            schedule_save(s);
            request(app, s, Quality::Full);
        } else if only {
            request(app, s, Quality::Full);
        }
    }));

    app.on_reset({
        let (state, app) = (state.clone(), app.as_weak());
        move |id, key| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let id = NodeId(id as u32);
            let Some(value) = current_doc(&s)
                .and_then(|d| d.graph().node(id))
                .and_then(|n| n.kind.spec().param(&key))
                .map(|p| p.default_value())
            else {
                return;
            };
            apply(
                &app,
                &mut s,
                Command::SetParam {
                    id,
                    key: key.to_string(),
                    value,
                },
            );
        }
    });

    app.on_add_search({
        let app = app.as_weak();
        move |text| {
            if let Some(app) = app.upgrade() {
                app.set_add_kinds(kind_model(&NodeKind::ADDABLE, &text));
                let query = text.trim().to_lowercase();
                app.set_add_preset_shown(
                    query.is_empty() || "preset".contains(&query) || query.starts_with("preset"),
                );
            }
        }
    });

    app.on_add_node({
        let (state, app) = (state.clone(), app.as_weak());
        move |mode, target, kind| {
            let Some(app) = app.upgrade() else { return };
            let Some(kind) = NodeKind::ADDABLE.get(kind as usize).copied() else {
                return;
            };
            let mut s = state.borrow_mut();
            let target = (target >= 0).then_some(NodeId(target as u32));
            let mut params = Params::default();
            // Film on a JPEG: the camera's curve in it is taken back before the film sees it.
            if kind == NodeKind::Film && s.photo.is_some_and(|p| !is_raw(&s, p)) {
                params = Params::with(&[("input", "display".into())]);
            }
            // Film does the Look's job (its print is display-referred): it takes the place of
            // the Look, or the Film set to None, in the column it goes into, as one undo step.
            let look = (kind == NodeKind::Film)
                .then(|| current_doc(&s))
                .flatten()
                .and_then(|doc| {
                    let g = doc.graph();
                    let column = match (mode, target) {
                        (1, Some(below)) => g.column(below),
                        (2 | 3, _) => return None,
                        (_, Some(after)) => g.column(after),
                        (_, None) => g.chain_order(),
                    };
                    column
                        .iter()
                        .find(|n| n.kind == NodeKind::Look || n.no_film())
                        .map(|n| n.id)
                });
            let command = match (mode, target) {
                (1, Some(below)) => Command::InsertAbove {
                    below,
                    kind,
                    params,
                },
                (2, Some(blend)) => Command::InsertOnSecond {
                    blend,
                    kind,
                    params,
                },
                (3, from) => Command::StartBranch { from, kind, params },
                (_, after) => Command::InsertNode {
                    after,
                    kind,
                    params,
                },
            };
            let before = card_spots(&s);
            let added = match look {
                Some(id) => {
                    let mut added = None;
                    grouped(&app, &mut s, |app, s| {
                        added = apply(app, s, command);
                        if added.is_some() {
                            apply(app, s, Command::RemoveNode { id });
                        }
                    });
                    added
                }
                None => apply(&app, &mut s, command),
            };
            // Open the new node's settings; the nodes it went above slide down to make room.
            if added.is_some() {
                expand(&mut s, added);
                refresh_nodes(&app, &mut s);
                let after = card_spots(&s);
                let moved = before
                    .iter()
                    .any(|b| after.iter().any(|a| a.0 == b.0 && a != b));
                if moved {
                    glide_cards(&app, added);
                }
                ask_histogram(&app, &mut s);
            }
        }
    });

    app.on_branch({
        let (state, app) = (state.clone(), app.as_weak());
        move |from, copy| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let from = NodeId(from as u32);
            // A copy of what is below; with nothing below (or asked for), an empty branch
            // waiting for its first node.
            let copied = if copy
                && current_doc(&s).is_some_and(|d| {
                    d.graph()
                        .column_below(Some(from))
                        .iter()
                        .any(|n| !n.kind.joins())
                }) {
                apply(&app, &mut s, Command::CopyBranch { from })
            } else {
                None
            };
            match copied {
                Some(top) => {
                    s.canvas.selection = [top].into();
                    s.canvas.expanded = None;
                }
                // The empty branch is what is selected now (Delete drops it).
                None => {
                    s.canvas.ghost = Some(Some(from));
                    s.canvas.selection.clear();
                    s.canvas.expanded = None;
                }
            }
            refresh_nodes(&app, &mut s);
            // The empty branch's ⊕, where its first node will go.
            if copied.is_none()
                && let Some(p) = s.models.layout().plugs.iter().find(|p| p.ghost)
            {
                let half = layout::node_w() / 2.0;
                app.invoke_reveal(
                    p.x - half,
                    p.y - layout::PLUS,
                    p.x + half,
                    p.y + layout::PLUS,
                );
            }
        }
    });

    // A column's tab clicked: the view glides there (in Slint); the tabs are now seen from it.
    app.on_column_shown({
        let (state, app) = (state.clone(), app.as_weak());
        move |i| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let column = s.models.layout().columns.get(i as usize);
            let node = column.and_then(|c| c.first);
            s.canvas.shown = node.map(|n| (n, s.canvas.selected_node()));
            refresh_nodes(&app, &mut s);
        }
    });

    app.on_merge_branch({
        let (state, app) = (state.clone(), app.as_weak());
        move |end, ghost, switch| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(graph) = current_doc(&s).map(|d| d.graph().clone()) else {
                return;
            };
            let end = (end >= 0).then_some(NodeId(end as u32));
            // The column it starts from: the Blend (or Switch) goes after that column's end.
            let (fork, second) = if ghost {
                (end, end)
            } else {
                let top = end.map(|e| graph.column_top(e));
                (top.and_then(|t| graph.node(t)).and_then(|t| t.input), end)
            };
            let after = match fork {
                Some(f) => Some(graph.column_end(f)),
                None => graph.last(),
            };
            let (Some(after), Some(second)) = (after, second) else {
                return;
            };
            let command = if switch {
                Command::AddSwitch { after, second }
            } else {
                Command::AddBlend { after, second }
            };
            let added = apply(&app, &mut s, command);
            if added.is_some() {
                expand(&mut s, added);
                refresh_nodes(&app, &mut s);
            }
        }
    });

    // The add-node menu at a column's end offers a Switch with each other branch's open end.
    app.on_add_menu_opened({
        let (state, app) = (state.clone(), app.as_weak());
        move |_, target| {
            let Some(app) = app.upgrade() else { return };
            let s = state.borrow();
            let targets: Vec<SwitchTarget> = match (current_doc(&s), target) {
                (Some(doc), 0..) => ui_model::switch_targets(doc.graph(), NodeId(target as u32))
                    .into_iter()
                    .map(|(end, name)| SwitchTarget {
                        end: end.0 as i32,
                        name: name.into(),
                    })
                    .collect(),
                _ => Vec::new(),
            };
            app.set_switch_targets(ModelRc::new(VecModel::from(targets)));
        }
    });
    app.on_switch_with({
        let (state, app) = (state.clone(), app.as_weak());
        move |end, other| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let (after, second) = (NodeId(end as u32), NodeId(other as u32));
            let added = apply(&app, &mut s, Command::AddSwitch { after, second });
            if added.is_some() {
                expand(&mut s, added);
                refresh_nodes(&app, &mut s);
            }
        }
    });

    app.on_wheel_step({
        let (state, app) = (state.clone(), app.as_weak());
        move |id, key, notches, mode| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            wheel_step(&app, &mut s, NodeId(id as u32), &key, notches as f64, mode);
        }
    });

    app.on_summary_reset({
        let (state, app) = (state.clone(), app.as_weak());
        move |id, col, line| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let id = NodeId(id as u32);
            let (Ok(col), Ok(line)) = (usize::try_from(col), usize::try_from(line)) else {
                return;
            };
            let Some(key) = s.models.summary_key_at(id, col, line) else {
                return;
            };
            let Some(value) = current_doc(&s)
                .and_then(|d| d.graph().node(id))
                .and_then(|n| n.kind.spec().param(&key))
                .map(|p| p.default_value())
            else {
                return;
            };
            apply(&app, &mut s, Command::SetParam { id, key, value });
        }
    });

    app.on_remove_node({
        let (state, app) = (state.clone(), app.as_weak());
        move |id| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let id = NodeId(id as u32);
            apply(&app, &mut s, Command::RemoveNode { id });
            let ids: HashSet<NodeId> = current_doc(&s)
                .map(|d| d.graph().nodes().iter().map(|n| n.id).collect())
                .unwrap_or_default();
            let c = &mut s.canvas;
            let before = c.clone();
            c.selection.retain(|n| ids.contains(n));
            c.expanded = c.expanded.filter(|n| ids.contains(n));
            if *c != before {
                refresh_nodes(&app, &mut s);
            }
        }
    });

    wire_mask_callbacks(app, state);

    wire_ladder_callbacks(app, state);
    wire_layout_callbacks(app, state);
    wire_connect_callbacks(app, state);
    wire_draw_callbacks(app, state);
    wire_curve_callbacks(app, state);

    app.on_add_mask_op({
        let (state, app) = (state.clone(), app.as_weak());
        move |above, preset| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let above = NodeId(above as u32);
            // A Merge, or a Mask Filter (already inverting, feathering or expanding).
            let kind = if preset == 1 {
                NodeKind::MaskMerge
            } else {
                NodeKind::MaskFilter
            };
            let setting: Option<(&str, Value)> = match preset {
                2 => Some(("invert", true.into())),
                3 => Some(("blur", 10.0.into())),
                4 => Some(("dilate", 10.0.into())),
                _ => None,
            };
            let mut added = None;
            grouped(&app, &mut s, |app, s| {
                added = apply(app, s, Command::AddMaskOp { above, kind });
                if let (Some(id), Some((key, value))) = (added, setting) {
                    apply(
                        app,
                        s,
                        Command::SetParam {
                            id,
                            key: key.into(),
                            value,
                        },
                    );
                }
            });
            // Open the new node's settings.
            if added.is_some() {
                expand(&mut s, added);
                refresh_nodes(&app, &mut s);
            }
        }
    });

    app.on_move_node({
        let (state, app) = (state.clone(), app.as_weak());
        move |id, step| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            // -1: the selected node (Alt+Up / Alt+Down).
            let id = if id < 0 {
                match single_selection(&s) {
                    Some(id) => id,
                    None => return,
                }
            } else {
                NodeId(id as u32)
            };
            move_in_chain(&app, &mut s, id, step);
        }
    });

    app.on_undo(handler(|app, s| history(app, s, true)));
    app.on_redo(handler(|app, s| history(app, s, false)));

    // Ctrl+A: every image node selected (not the Preset card, which is no node).
    app.on_select_all_nodes({
        let (state, app) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(doc) = current_doc(&s) else { return };
            let all: HashSet<NodeId> = doc
                .graph()
                .nodes()
                .iter()
                .filter(|n| !n.kind.is_mask())
                .map(|n| n.id)
                .collect();
            s.canvas.selection = all;
            refresh_nodes(&app, &mut s);
        }
    });

    // Copy: the selected nodes (as a chain, with their masks), or the whole edit.
    app.on_copy_settings({
        let (state, app) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(doc) = current_doc(&s) else { return };
            let ids: Vec<NodeId> = s
                .canvas
                .selection
                .iter()
                .copied()
                .filter(|id| doc.graph().node(*id).is_some_and(|n| !n.kind.is_mask()))
                .collect();
            // Every node selected (Ctrl+A): the graph as it is, branches and all, to paste in
            // somewhere; some: those, as a chain; none: the edit, to replace another's.
            let every = doc
                .graph()
                .nodes()
                .iter()
                .filter(|n| !n.kind.is_mask())
                .all(|n| ids.contains(&n.id));
            let (clip, text) = if ids.is_empty() {
                ((**doc.graph()).clone(), true)
            } else if every {
                ((**doc.graph()).clone(), false)
            } else {
                (doc.graph().extract(&ids), false)
            };
            let what = if text {
                "the edit".to_string()
            } else {
                format!(
                    "{} node{}",
                    ids.len(),
                    if ids.len() == 1 { "" } else { "s" }
                )
            };
            s.clipboard = Some((clip, text));
            show_message(&app, &mut s, format!("Copied {what}"));
        }
    });

    // Paste onto the picked photos (or this one): a whole edit replaces each one's graph;
    // nodes go in after the node each one's viewer is on (between it and the next; at the
    // photo if it has none), the viewer moving to their end.
    app.on_paste_settings({
        let (state, app) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some((clip, whole)) = s.clipboard.clone() else {
                return;
            };
            let photos = targets(&s);
            let had: HashSet<NodeId> = current_doc(&s)
                .map(|d| d.graph().nodes().iter().map(|n| n.id).collect())
                .unwrap_or_default();
            let mut done = 0;
            for id in &photos {
                let changed = change_edit(&app, &mut s, *id, |graph, raw, view| {
                    if whole {
                        let next = graph.nodes().iter().map(|n| n.id.0 + 1).max().unwrap_or(1);
                        let mut pasted = clip.renumbered(next);
                        pasted.set_film_inputs(raw.is_none());
                        let view = pasted.last();
                        Some(("Paste edit".into(), pasted, view, Some(None)))
                    } else {
                        // On a mask: after the node it is the mask of.
                        let after = view.and_then(|v| match graph.node(v) {
                            Some(n) if n.kind.is_mask() => graph.mask_target(v).map(|t| t.id),
                            _ => Some(v),
                        });
                        let (out, end) = graph.pasted(after, &clip).ok()?;
                        Some(("Paste nodes".into(), out, end, None))
                    }
                });
                done += changed as usize;
            }
            if photos.len() > 1 {
                show_message(&app, &mut s, format!("Pasted onto {done} photos"));
            }
            if whole {
                after_replace(&app, &mut s);
            } else {
                // Nodes: the pasted ones selected, the rest of the canvas as it was.
                let pasted: HashSet<NodeId> = current_doc(&s)
                    .map(|d| {
                        d.graph()
                            .nodes()
                            .iter()
                            .filter(|n| !n.kind.is_mask() && !had.contains(&n.id))
                            .map(|n| n.id)
                            .collect()
                    })
                    .unwrap_or_default();
                s.canvas = ui_model::CanvasState {
                    selection: pasted,
                    ..Default::default()
                };
                end_before(&app, &mut s);
                refresh_nodes(&app, &mut s);
                schedule_save(&mut s);
                request(&app, &mut s, Quality::Full);
            }
        }
    });

    // Sync: this photo's edit onto the other picked photos.
    app.on_sync_settings({
        let (state, app) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let (Some(current), Some(doc)) = (s.photo, current_doc(&s)) else {
                return;
            };
            let (graph, preset) = ((**doc.graph()).clone(), doc.preset().map(str::to_string));
            let others: Vec<PhotoId> =
                (s.picked.iter().copied().filter(|p| *p != current)).collect();
            if others.is_empty() {
                show_message(
                    &app,
                    &mut s,
                    "Pick other photos to sync to (Ctrl-click)".into(),
                );
                return;
            }
            for id in &others {
                change_edit(&app, &mut s, *id, |g, raw, _| {
                    let next = g.nodes().iter().map(|n| n.id.0 + 1).max().unwrap_or(1);
                    let mut synced = graph.renumbered(next);
                    synced.set_film_inputs(raw.is_none());
                    let view = synced.last();
                    Some(("Sync".into(), synced, view, Some(preset.clone())))
                });
            }
            let n = others.len();
            show_message(
                &app,
                &mut s,
                format!("Synced to {n} photo{}", if n == 1 { "" } else { "s" }),
            );
            compare::request_other(&app, &mut s);
        }
    });

    // A node's tool button (a setting row): Crop's Straighten, White Balance's Pick neutral;
    // again to put it down.
    app.on_row_action({
        let (state, app) = (state.clone(), app.as_weak());
        move |id, key| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let id = NodeId(id as u32);
            let key: &'static str = match key.as_str() {
                "straighten" => "straighten",
                "pick" => "pick",
                _ => return,
            };
            s.canvas.tool = if s.canvas.tool == Some((id, key)) {
                None
            } else {
                Some((id, key))
            };
            refresh_nodes(&app, &mut s);
        }
    });

    // A section's title clicked: folded (or opened again) on every node of its kind, and
    // remembered.
    app.on_fold_section({
        let (state, app) = (state.clone(), app.as_weak());
        move |key| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            s.models.toggle_fold(&key);
            let mut keys: Vec<&str> = s.models.folded().iter().map(String::as_str).collect();
            keys.sort_unstable();
            let value = keys.join("\n");
            s.library.set_setting(FOLDED_KEY, &value);
            refresh_nodes(&app, &mut s);
        }
    });

    // The crop tool on the photo: a handle, the frame, or (Ctrl, or the Straighten button) a
    // line to level. One undo step a drag.
    app.on_crop_press({
        let (state, app) = (state.clone(), app.as_weak());
        move |zone, x, y, ctrl| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some((id, params, input)) = crop_tool(&s) else {
                return;
            };
            let Some(at) = on_preview(&app, &s, x, y) else {
                return;
            };
            let zone = crop_tool::Zone::from_index(zone);
            let straighten = ctrl || s.canvas.tool == Some((id, "straighten"));
            if !straighten && zone == crop_tool::Zone::Outside {
                return;
            }
            if let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p)) {
                let _ = edit.doc.begin_gesture();
            }
            s.crop_drag = Some(CropDrag {
                zone,
                from: at,
                to: at,
                start: crop_tool::frame(&params, input),
                straighten,
            });
            update_crop(&app, &s);
        }
    });
    app.on_crop_move({
        let (state, app) = (state.clone(), app.as_weak());
        move |x, y| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let (Some((id, params, input)), Some(at)) = (crop_tool(&s), on_preview(&app, &s, x, y))
            else {
                return;
            };
            let Some(drag) = s.crop_drag.as_mut() else {
                return;
            };
            drag.to = at;
            if drag.straighten {
                update_crop(&app, &s);
                return;
            }
            let lock = params
                .bool(NodeKind::Crop, "lock")
                .then(|| graft_core::crop_ratio(&params, input));
            let (bw, bh) = crop_tool::bounds(&params, input);
            let frame = crop_tool::drag(
                drag.start,
                drag.zone,
                drag.from,
                at,
                lock,
                0.02 * bw.min(bh),
            );
            let changes = crop_tool::settings(&params, input, frame);
            set_params(&app, &mut s, id, changes);
        }
    });
    app.on_crop_release({
        let (state, app) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(drag) = s.crop_drag.take() else {
                return;
            };
            if drag.straighten
                && let Some((id, params, _)) = crop_tool(&s)
                && (drag.to.0 - drag.from.0).hypot(drag.to.1 - drag.from.1) > 4.0
            {
                let angle =
                    crop_tool::level(params.float(NodeKind::Crop, "angle"), drag.from, drag.to);
                if s.canvas.tool == Some((id, "straighten")) {
                    s.canvas.tool = None;
                }
                set_params(&app, &mut s, id, vec![("angle", angle.into())]);
            }
            if let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p)) {
                edit.doc.end_gesture();
            }
            schedule_save(&mut s);
            refresh_nodes(&app, &mut s);
            request(&app, &mut s, Quality::Full);
        }
    });

    // The eyedropper: a click on the photo samples White Balance's input there.
    app.on_pick({
        let (state, app) = (state.clone(), app.as_weak());
        move |x, y| {
            let Some(app) = app.upgrade() else { return };
            let s = state.borrow();
            let Some((id, "pick")) = s.canvas.tool else {
                return;
            };
            let (Some(photo), Some(doc), Some((t, _))) = (s.photo, current_doc(&s), s.shown) else {
                return;
            };
            let Some(working) = s.working.get(&photo).copied() else {
                return;
            };
            let graph = doc.graph().clone();
            let Some(node) = graph.node(id) else { return };
            // Viewer → the viewed output → the photo → White Balance's input.
            let sf = app.window().scale_factor() as f64;
            let out = (
                x as f64 * sf / t.scale.0 + t.origin.0,
                y as f64 * sf / t.scale.1 + t.origin.1,
            );
            let Some(back) = graph.geometry_to(doc.view(), working).invert() else {
                return;
            };
            let to_input = graph.geometry_to(node.input, working);
            let p = to_input.apply(back.apply(out));
            let size = graph.output_size(node.input, working);
            let point = (p.0 / size.0 as f64, p.1 / size.1 as f64);
            if !(0.0..=1.0).contains(&point.0) || !(0.0..=1.0).contains(&point.1) {
                return;
            }
            s.render.send(Message::Sample {
                photo: photo.0,
                graph: for_photo(&s, photo, graph.clone()),
                at: node.input,
                point,
                node: id,
            });
        }
    });

    // The node area made wider or narrower: the cards follow (laid out again once the change
    // settles into this frame).
    app.on_card_width_changed(|width| {
        if layout::set_node_w(width) {
            slint::Timer::single_shot(Duration::ZERO, || with_ui(refresh_nodes));
        }
    });

    // The divider between the photo and the node area, moved: remembered.
    app.on_node_column_changed({
        let state = state.clone();
        move |width| {
            let s = state.borrow();
            save_setting(s.settings_file.as_deref(), "node_column", width as f64);
        }
    });
}

/// Takes `photos` out of `group` (`None`: out of the catalog; their files are never touched),
/// as an undo step (made at `stamp`; `None`: now, a new step, so nothing put back is redone
/// after it). If the open photo goes, the next one in the strip opens.
pub(crate) fn take_out(
    app: &AppWindow,
    s: &mut State,
    photos: &[PhotoId],
    group: Option<GroupId>,
    stamp: Option<u64>,
) -> usize {
    let open = s.photo.filter(|p| photos.contains(p));
    let index = open.and_then(|p| s.browse.list.iter().position(|l| *l == p));
    if let Some(p) = open {
        save_edit_now(s, p);
    }
    let removed = match group {
        Some(g) => s.library.remove_from_group(photos, g),
        None => s.library.remove_photos(photos),
    };
    let n = removed.len();
    if n == 0 {
        return 0;
    }
    // Out of the catalog it is among those removed; out of a group, still in the catalog.
    let (name, them) = match photos {
        [one] => (
            removed
                .photo(*one)
                .or_else(|| s.library.photo(*one))
                .map_or_else(|| "1 photo".into(), |p| p.name()),
            "it",
        ),
        _ => (format!("{n} photos"), "them"),
    };
    if stamp.is_none() {
        s.put_back.clear();
    }
    s.removals.push(Removal {
        stamp: stamp.unwrap_or_else(graft_core::stamp),
        group,
        removed,
        open,
    });
    if s.removals.len() > REMOVALS {
        s.removals.remove(0);
    }
    s.picked.retain(|p| !photos.contains(p));
    photos::refresh(app, s);
    if let Some(index) = index {
        let list = s.browse.list.clone();
        match list.get(index.min(list.len().saturating_sub(1))).copied() {
            Some(next) => select_photo(app, s, next),
            None => clear_photo(app, s),
        }
    }
    photos::refresh_list(app, s);
    let from = match group {
        Some(g) => s.library.source_name(Source::Group(g)),
        None => "Graft".into(),
    };
    show_message(
        app,
        s,
        format!("Removed {name} from {from} · Ctrl+Z puts {them} back"),
    );
    n
}

/// Puts back the photos taken out last (undo).
fn put_back(app: &AppWindow, s: &mut State) {
    let Some(r) = s.removals.pop() else {
        return;
    };
    let photos = s.library.restore(&r.removed);
    if photos.is_empty() {
        return;
    }
    let name = match photos.as_slice() {
        [one] => s.library.photo(*one).map(|p| p.name()).unwrap_or_default(),
        _ => format!("{} photos", photos.len()),
    };
    s.put_back.push(PutBack {
        stamp: r.stamp,
        group: r.group,
        photos: photos.clone(),
    });
    photos::refresh(app, s);
    // The photo open then opens again (by its id now), if the strip shows it.
    let open = r
        .open
        .filter(|p| photos.contains(p))
        .or_else(|| r.open.and(photos.first().copied()));
    if let Some(p) = open.filter(|p| s.browse.list.contains(p)) {
        s.picked = vec![p];
        select_photo(app, s, p);
    }
    photos::refresh_list(app, s);
    show_message(app, s, format!("Put back {name}"));
}

fn history(app: &AppWindow, s: &mut State, undo: bool) {
    // The newest step first: the open photo's own, or photos taken out of the library. Redo:
    // the step undone last (the older), and photos put back only while this photo hasn't
    // changed since.
    let doc = s.photo.and_then(|p| s.edits.get(&p)).map(|e| &e.doc);
    let (done, undone) = (
        doc.and_then(|d| d.undo_stamp()),
        doc.and_then(|d| d.redo_stamp()),
    );
    if undo {
        if s.removals
            .last()
            .is_some_and(|r| done.is_none_or(|d| r.stamp > d))
        {
            put_back(app, s);
            return;
        }
    } else if let Some(b) = s.put_back.last()
        && undone.is_none_or(|d| b.stamp < d)
        && done.is_none_or(|d| b.stamp > d)
    {
        let (photos, group, stamp) = (b.photos.clone(), b.group, b.stamp);
        s.put_back.pop();
        take_out(app, s, &photos, group, Some(stamp));
        return;
    }
    let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p)) else {
        return;
    };
    let moved = if undo {
        edit.doc.undo()
    } else {
        edit.doc.redo()
    };
    if moved.unwrap_or(false) {
        end_before(app, s);
        refresh_nodes(app, s);
        schedule_save(s);
        request(app, s, Quality::Full);
    }
}

/// Selects only `id` (if any) and opens its settings.
fn expand(s: &mut State, id: Option<NodeId>) {
    s.canvas.selection = id.into_iter().collect();
    s.canvas.expanded = id;
}

/// The one node selected (the open one, if any).
fn single_selection(s: &State) -> Option<NodeId> {
    s.canvas.expanded.or_else(|| {
        (s.canvas.selection.len() == 1)
            .then(|| s.canvas.selection.iter().next().copied())
            .flatten()
    })
}

/// Runs `f`'s edits as one undo step, then renders at full quality.
fn grouped(app: &AppWindow, s: &mut State, f: impl FnOnce(&AppWindow, &mut State)) {
    let opened = s
        .photo
        .and_then(|p| s.edits.get_mut(&p))
        .is_some_and(|e| e.doc.begin_gesture().is_ok());
    f(app, s);
    if opened && let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p)) {
        edit.doc.end_gesture();
        schedule_save(s);
        request(app, s, Quality::Full);
    }
}

/// The wheel over a setting row: `notches` steps of the setting (×0.1 fine, ×10 coarse), or
/// to the next or previous choice; one undo step until the wheel rests.
fn wheel_step(app: &AppWindow, s: &mut State, id: NodeId, key: &str, notches: f64, mode: i32) {
    let Some(node) = current_doc(s).and_then(|d| d.graph().node(id)) else {
        return;
    };
    let Some(param) = node.kind.spec().param(key) else {
        return;
    };
    let value = match (&param.kind, node.params.get(key)) {
        (ParamKind::Float { min, max, step, .. }, Some(Value::Float(v))) => {
            let scale = match mode {
                1 => 0.1,
                2 => 10.0,
                _ => 1.0,
            };
            let v = (v + notches * step * scale).clamp(*min, *max);
            Value::Float((v * 1e4).round() / 1e4)
        }
        (ParamKind::Choice { options, .. }, Some(Value::Choice(id))) if notches.abs() >= 0.5 => {
            let i = options.iter().position(|o| o.id == id).unwrap_or(0) as i64;
            // Up: the one before (up the list).
            let j = (i - notches.signum() as i64).clamp(0, options.len() as i64 - 1);
            Value::Choice(options[j as usize].id.to_string())
        }
        _ => return,
    };
    if let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p))
        && !edit.doc.in_gesture()
    {
        let _ = edit.doc.begin_gesture();
    }
    apply(
        app,
        s,
        Command::SetParam {
            id,
            key: key.to_string(),
            value,
        },
    );
    s.wheel_timer.start(
        slint::TimerMode::SingleShot,
        Duration::from_millis(600),
        || {
            with_ui(|app, s| {
                if let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p))
                    && edit.doc.in_gesture()
                {
                    edit.doc.end_gesture();
                    schedule_save(s);
                    request(app, s, Quality::Full);
                }
            })
        },
    );
}

/// Shows the original (the before/after eye) or the edit.
fn set_before(app: &AppWindow, s: &mut State, on: bool) {
    s.before = on;
    app.set_before_on(on);
    refresh_nodes(app, s);
    request(app, s, Quality::Full);
}

/// An edit shows the edited photo again.
fn end_before(app: &AppWindow, s: &mut State) {
    if s.before {
        s.before = false;
        app.set_before_on(false);
    }
}

/// Applies a command; while a slider is held the render is a proxy, otherwise full quality.
/// Returns the node it added, if any.
fn apply(app: &AppWindow, s: &mut State, command: Command) -> Option<NodeId> {
    let edit = s.photo.and_then(|p| s.edits.get_mut(&p))?;
    // Not changing settings: the empty branch being started goes.
    let structural = !matches!(
        command,
        Command::SetParam { .. } | Command::SetEnabled { .. } | Command::SetShape { .. }
    );
    let before: Option<HashSet<NodeId>> =
        structural.then(|| edit.doc.graph().nodes().iter().map(|n| n.id).collect());
    match edit.doc.apply(command) {
        Ok(added) => {
            let quality = if edit.doc.in_gesture() {
                Quality::Proxy
            } else {
                Quality::Full
            };
            if let Some(before) = before {
                s.canvas.ghost = None;
                reveal_later(s, before);
            }
            end_before(app, s);
            refresh_nodes(app, s);
            schedule_save(s);
            request(app, s, quality);
            added
        }
        Err(e) => {
            eprintln!("[graft] edit rejected: {e}");
            None
        }
    }
}

/// Scrolls the node canvas to what a change added, once the change has settled (the caller may
/// still open the new node): the nodes not in `before`.
fn reveal_later(s: &mut State, before: HashSet<NodeId>) {
    if s.reveal.is_none() {
        slint::Timer::single_shot(Duration::ZERO, || {
            with_ui(|app, s| {
                if let Some(before) = s.reveal.take() {
                    reveal_new(app, s, &before);
                }
            });
        });
    }
    s.reveal = Some(before);
}

/// Scrolls the node canvas (not its zoom) to show the cards not in `before`: sideways to the
/// whole of them (a new branch), down to the top one.
fn reveal_new(app: &AppWindow, s: &State, before: &HashSet<NodeId>) {
    let new: Vec<_> = s
        .models
        .layout()
        .cards
        .iter()
        .filter(|c| !before.contains(&c.id))
        .collect();
    let Some(top) = new.iter().min_by(|a, b| a.y.total_cmp(&b.y)) else {
        return;
    };
    let x0 = new.iter().map(|c| c.x).fold(f32::MAX, f32::min);
    let x1 = new.iter().map(|c| c.x + c.w).fold(f32::MIN, f32::max);
    app.invoke_reveal(x0, top.y, x1, top.y + top.h);
}

/// Moves image node `id` one place up (`step` < 0) or down its column.
fn move_in_chain(app: &AppWindow, s: &mut State, id: NodeId, step: i32) {
    let Some(doc) = current_doc(s) else { return };
    if doc.graph().node(id).is_none_or(|n| n.kind.is_mask()) {
        return;
    }
    let column: Vec<NodeId> = doc.graph().column(id).iter().map(|n| n.id).collect();
    let Some(i) = column.iter().position(|&n| n == id) else {
        return;
    };
    let command = match step {
        ..0 if i == 0 => return,
        ..0 => Command::MoveAbove {
            id,
            below: column[i - 1],
        },
        _ if i + 1 >= column.len() => return,
        _ => Command::MoveNode {
            id,
            after: Some(column[i + 1]),
        },
    };
    apply(app, s, command);
}

/// Node types for a menu, filtered by `search` (case-insensitive, on the name); `kind` is the
/// index into `kinds`.
/// The New mask menu: the masks that make one, by what they make.
fn mask_kind_model() -> ModelRc<KindData> {
    let items: Vec<KindData> = NodeKind::MASKS
        .iter()
        .enumerate()
        .map(|(i, k)| KindData {
            kind: i as i32,
            name: match k {
                NodeKind::PaintMask => "Paint",
                NodeKind::LinearMask => "Gradient",
                NodeKind::RadialMask => "Radial gradient",
                NodeKind::LuminanceMask => "Luminance range",
                NodeKind::ColourRangeMask => "Colour range",
                NodeKind::BezierMask => "Shape (Bezier)",
                _ => k.spec().label,
            }
            .into(),
            icon: k.spec().icon.into(),
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

/// Where the image cards are (not the open chain's).
fn card_spots(s: &State) -> Vec<(NodeId, f32, f32)> {
    s.models
        .layout()
        .cards
        .iter()
        .filter(|c| !c.mask)
        .map(|c| (c.id, c.x, c.y))
        .collect()
}

/// `refresh_nodes` for a mask's chain opening or closing: if that moves nodes (they drop
/// below the chain, or close up again), they slide to their new places.
fn refresh_gliding(app: &AppWindow, s: &mut State) {
    let before = card_spots(s);
    refresh_nodes(app, s);
    if card_spots(s) != before {
        glide_cards(app, None);
    }
}

/// Lets the cards slide to their new places (the wires and badges, which can't, hide until
/// they are there; so does node `fresh`, just added, and fades in once there is room for it):
/// set before the cards draw at their new places, off once they are there.
fn glide_cards(app: &AppWindow, fresh: Option<NodeId>) {
    app.set_fresh_card(fresh.map_or(-1, |n| n.0 as i32));
    app.set_cards_glide(true);
    let weak = app.as_weak();
    slint::Timer::single_shot(Duration::from_millis(230), move || {
        if let Some(app) = weak.upgrade() {
            app.set_cards_glide(false);
            app.set_fresh_card(-1);
        }
    });
}

/// Glides the node canvas to show card `id` (as laid out now: open, its settings too), if it is
/// off to the side, above the area or past its bottom: whole if it fits, else from its top.
fn glide_to_card(app: &AppWindow, s: &State, id: NodeId) {
    if let Some(c) = s.models.layout().card(id) {
        app.invoke_glide_reveal(c.x, c.y, c.x + c.w, c.y + c.h);
    }
}

/// Opens mask `root` from node `user` (mask focus): its chain beside the graph, its root
/// selected, the view gliding to it.
fn open_mask(app: &AppWindow, s: &mut State, user: NodeId, root: NodeId) {
    let Some(doc) = current_doc(s) else { return };
    let graph = doc.graph();
    let Some(top) = graph.mask_column(root).first().map(|n| n.id) else {
        return;
    };
    let focus = ui_model::MaskFocus { mask: top, user };
    let was_open = s.canvas.focus.is_some();
    s.canvas.focus = Some(focus);
    s.canvas.selection = [root].into();
    s.canvas.expanded = None;
    s.canvas.hover_mask = None;
    refresh_gliding(app, s);
    if let Some(chain) = &s.models.layout().chain {
        // From the badge's row: the chain and the first node using it.
        let (x0, y0, x1, y1) = (chain.x0, chain.label[1], chain.x1, chain.y1);
        if was_open {
            app.invoke_glide_reveal(x0, y0, x1, y1);
        } else {
            app.invoke_glide_to_chain(x0, y0, x1, y1);
        }
    }
}

/// Closes the open mask: the chain folds away, the node it was opened from is selected, and
/// the view glides back.
fn close_mask(app: &AppWindow, s: &mut State) {
    let Some(focus) = s.canvas.focus.take() else {
        return;
    };
    let user = current_doc(s)
        .and_then(|d| focus.resolve(d.graph()))
        .map(|(_, u)| u);
    s.canvas.selection = user.into_iter().collect();
    s.canvas.expanded = None;
    refresh_gliding(app, s);
    app.invoke_glide_back();
}

fn wire_mask_callbacks(app: &AppWindow, state: &Rc<RefCell<State>>) {
    let with = |f: fn(&AppWindow, &mut State, i32, i32)| {
        let (state, app) = (state.clone(), app.as_weak());
        move |a: i32, b: i32| {
            if let Some(app) = app.upgrade() {
                f(&app, &mut state.borrow_mut(), a, b);
            }
        }
    };

    // A badge opens its mask; "+N" the first it hides.
    app.on_badge_clicked(with(|app, s, node, root| {
        if root >= 0 {
            open_mask(app, s, NodeId(node as u32), NodeId(root as u32));
        }
    }));

    app.on_badge_hover({
        let (state, app) = (state.clone(), app.as_weak());
        move |root| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let hover = (root >= 0).then_some(NodeId(root as u32));
            if s.canvas.hover_mask != hover {
                s.canvas.hover_mask = hover;
                refresh_nodes(&app, &mut s);
            }
        }
    });

    app.on_leave_focus({
        let (state, app) = (state.clone(), app.as_weak());
        move || {
            if let Some(app) = app.upgrade() {
                close_mask(&app, &mut state.borrow_mut());
            }
        }
    });

    // A new mask: given to the node, opened (its settings too); on a Merge, its new side.
    app.on_add_mask(with(|app, s, node, kind| {
        let Some(kind) = usize::try_from(kind)
            .ok()
            .and_then(|k| NodeKind::MASKS.get(k).copied())
        else {
            return;
        };
        let id = NodeId(node as u32);
        let merge = current_doc(s)
            .and_then(|d| d.graph().node(id))
            .is_some_and(|n| n.kind.is_mask());
        let Some(added) = apply(app, s, Command::AddMask { id, kind }) else {
            return;
        };
        if merge {
            expand(s, Some(added));
            refresh_nodes(app, s);
        } else {
            open_mask(app, s, id, added);
            expand(s, Some(added));
            refresh_nodes(app, s);
        }
    }));

    app.on_share_mask(with(|app, s, node, root| {
        apply(
            app,
            s,
            Command::ShareMask {
                id: NodeId(node as u32),
                mask: NodeId(root as u32),
            },
        );
    }));

    // Off a node: at once while another node uses it, else after asking (it would be deleted).
    // A Merge's side (-1) goes at once.
    app.on_remove_mask(with(|app, s, node, root| {
        let Some(doc) = current_doc(s) else { return };
        let graph = doc.graph();
        let id = NodeId(node as u32);
        let mask = if root >= 0 {
            NodeId(root as u32)
        } else {
            match graph.node(id).and_then(|n| n.masks.first()) {
                Some(m) => *m,
                None => return,
            }
        };
        let side = graph.node(id).is_some_and(|n| n.kind.is_mask());
        if side || graph.mask_users(mask).len() > 1 {
            apply(app, s, Command::RemoveMask { id, mask });
        } else {
            let name = graph.mask_name(mask);
            app.invoke_ask_delete_mask(node, mask.0 as i32, name.into());
        }
    }));

    app.on_remove_mask_confirmed(with(|app, s, node, root| {
        apply(
            app,
            s,
            Command::RemoveMask {
                id: NodeId(node as u32),
                mask: NodeId(root as u32),
            },
        );
    }));

    // A copy of its own for a node (-1: the node the open mask was opened from); if that mask
    // was open, the copy is.
    app.on_separate_mask(with(|app, s, node, root| {
        let Some(doc) = current_doc(s) else { return };
        let graph = doc.graph();
        let open = s.canvas.focus.and_then(|f| f.resolve(graph));
        let id = if node >= 0 {
            NodeId(node as u32)
        } else {
            match open {
                Some((_, user)) => user,
                None => return,
            }
        };
        let mask = graph.mask_root(NodeId(root as u32));
        let Some(copy) = apply(app, s, Command::SeparateMask { id, mask }) else {
            return;
        };
        if open.is_some_and(|(r, u)| r == mask && u == id) {
            open_mask(app, s, id, copy);
        }
    }));

    app.on_rename_mask({
        let (state, app) = (state.clone(), app.as_weak());
        move |root, name| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(doc) = current_doc(&s) else { return };
            let mask = doc.graph().mask_root(NodeId(root as u32));
            apply(
                &app,
                &mut s,
                Command::RenameMask {
                    mask,
                    name: name.to_string(),
                },
            );
        }
    });

    // A node renamed (its name box): empty, or its type's name, is its type alone again.
    app.on_rename_node({
        let (state, app) = (state.clone(), app.as_weak());
        move |id, name| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let id = NodeId(id as u32);
            let Some(node) = current_doc(&s).and_then(|d| d.graph().node(id)) else {
                return;
            };
            let name = name.trim();
            let plain = name.is_empty()
                || name == ui_model::card_name(node.kind)
                || name == node.kind.spec().label;
            let name = (!plain).then(|| name.to_string());
            if node.name == name {
                return;
            }
            apply(&app, &mut s, Command::RenameNode { id, name });
        }
    });

    app.on_rename_mask_of({
        let (state, app) = (state.clone(), app.as_weak());
        move |node, x, y| {
            let Some(app) = app.upgrade() else { return };
            let s = state.borrow();
            let Some(doc) = current_doc(&s) else { return };
            let graph = doc.graph();
            let root = graph.mask_root(NodeId(node as u32));
            let name = graph.mask_name(root);
            app.invoke_ask_rename_mask(root.0 as i32, name.into(), x, y);
        }
    });

    // The Use existing menu: every mask the node doesn't use yet, with the nodes using it.
    app.on_mask_menu_opening({
        let (state, app) = (state.clone(), app.as_weak());
        move |node| {
            let Some(app) = app.upgrade() else { return };
            let s = state.borrow();
            let Some(doc) = current_doc(&s) else { return };
            let graph = doc.graph();
            let own = graph
                .node(NodeId(node as u32))
                .map(|n| n.masks.clone())
                .unwrap_or_default();
            let choices: Vec<MaskChoice> = graph
                .mask_roots()
                .into_iter()
                .filter(|r| !own.contains(r))
                .map(|r| MaskChoice {
                    root: r.0 as i32,
                    name: graph.mask_name(r).into(),
                    users: graph
                        .mask_users(r)
                        .iter()
                        .map(|n| ui_model::node_title(n))
                        .collect::<Vec<_>>()
                        .join(", ")
                        .into(),
                })
                .collect();
            app.set_mask_choices(ModelRc::new(VecModel::from(choices)));
        }
    });
}

fn kind_model(kinds: &[NodeKind], search: &str) -> ModelRc<KindData> {
    let search = search.trim().to_lowercase();
    let items: Vec<KindData> = kinds
        .iter()
        .enumerate()
        .filter(|(_, k)| k.spec().label.to_lowercase().contains(&search))
        .map(|(i, k)| KindData {
            kind: i as i32,
            name: k.spec().label.into(),
            icon: k.spec().icon.into(),
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

// ── The Tone Curve's editor ───────────────────────────────────────────────────────────────

/// A curve point being dragged: the curve as it was when pressed (with the point, if the press
/// added it), which point, and where the press was. Coordinates are the curve's (0..1, y up).
struct CurveDrag {
    id: NodeId,
    key: String,
    points: Vec<[f64; 2]>,
    index: usize,
    press: (f64, f64),
}

/// The closest gap between two points' x (fractions of the width).
const CURVE_GAP: f64 = 0.01;
/// How far past the square a dragged point goes before it is removed.
const CURVE_OFF: f64 = 0.08;

/// The curve setting `key` of node `id`.
fn curve_points(s: &State, id: NodeId, key: &str) -> Option<Vec<[f64; 2]>> {
    let node = current_doc(s)?.graph().node(id)?;
    matches!(node.kind.spec().param(key)?.kind, ParamKind::Curve)
        .then(|| node.params.points(node.kind, key))
}

/// The point within `grab` of (x, y), the closest.
fn curve_point_near(points: &[[f64; 2]], (x, y): (f64, f64), grab: f64) -> Option<usize> {
    points
        .iter()
        .enumerate()
        .map(|(i, p)| (i, (p[0] - x).hypot(p[1] - y)))
        .filter(|&(_, d)| d <= grab)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The curve with point `index` moved to (x, y): ends stay at the left and right edges, the
/// others between their neighbours. A middle point dragged well off the square is removed.
fn curve_moved(points: &[[f64; 2]], index: usize, (x, y): (f64, f64)) -> Vec<[f64; 2]> {
    let mut out = points.to_vec();
    let last = points.len() - 1;
    let off = !(-CURVE_OFF..=1.0 + CURVE_OFF).contains(&x)
        || !(-CURVE_OFF..=1.0 + CURVE_OFF).contains(&y);
    if index != 0 && index != last && off {
        out.remove(index);
        return out;
    }
    let x = match index {
        0 => 0.0,
        i if i == last => 1.0,
        i => x.clamp(points[i - 1][0] + CURVE_GAP, points[i + 1][0] - CURVE_GAP),
    };
    out[index] = [x, y.clamp(0.0, 1.0)];
    out
}

fn set_curve(app: &AppWindow, s: &mut State, id: NodeId, key: &str, points: Vec<[f64; 2]>) {
    apply(
        app,
        s,
        Command::SetParam {
            id,
            key: key.to_string(),
            value: graft_core::Value::Points(points),
        },
    );
}

fn wire_curve_callbacks(app: &AppWindow, state: &Rc<RefCell<State>>) {
    // Press: grab the point under the pointer, or add one there. The press and its drag are
    // one undo step.
    app.on_curve_press({
        let (state, weak) = (state.clone(), app.as_weak());
        move |id, key, x, y, grab| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let id = NodeId(id as u32);
            let Some(mut points) = curve_points(&s, id, &key) else {
                return;
            };
            let at = (x as f64, y as f64);
            let (index, added) = match curve_point_near(&points, at, grab as f64) {
                Some(i) => (i, false),
                None => {
                    let i = points
                        .iter()
                        .position(|p| p[0] > at.0)
                        .unwrap_or(points.len());
                    let fits = points.len() < graft_core::CURVE_POINTS
                        && (1..points.len()).contains(&i)
                        && at.0 - points[i - 1][0] >= CURVE_GAP
                        && points[i][0] - at.0 >= CURVE_GAP;
                    if !fits {
                        return;
                    }
                    points.insert(i, [at.0, at.1.clamp(0.0, 1.0)]);
                    (i, true)
                }
            };
            if let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p))
                && !edit.doc.in_gesture()
            {
                let _ = edit.doc.begin_gesture();
            }
            if added {
                set_curve(&app, &mut s, id, &key, points.clone());
            }
            // The point keeps its distance to the pointer (none for a new one).
            s.curve = Some(CurveDrag {
                id,
                key: key.to_string(),
                points,
                index,
                press: at,
            });
        }
    });

    app.on_curve_move({
        let (state, weak) = (state.clone(), app.as_weak());
        move |x, y| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(drag) = s.curve.as_ref() else { return };
            let p = drag.points[drag.index];
            let to = (
                p[0] + x as f64 - drag.press.0,
                p[1] + y as f64 - drag.press.1,
            );
            let points = curve_moved(&drag.points, drag.index, to);
            let (id, key) = (drag.id, drag.key.clone());
            if curve_points(&s, id, &key).as_ref() != Some(&points) {
                set_curve(&app, &mut s, id, &key, points);
            }
        }
    });

    app.on_curve_release({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let s = &mut *state.borrow_mut();
            s.curve = None;
            let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p)) else {
                return;
            };
            if edit.doc.in_gesture() {
                edit.doc.end_gesture();
                schedule_save(s);
                request(&app, s, Quality::Full);
            }
        }
    });

    // Right-click: remove the point under the pointer (not the ends).
    app.on_curve_remove({
        let (state, weak) = (state.clone(), app.as_weak());
        move |id, key, x, y, grab| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let id = NodeId(id as u32);
            let Some(mut points) = curve_points(&s, id, &key) else {
                return;
            };
            match curve_point_near(&points, (x as f64, y as f64), grab as f64) {
                Some(i) if i != 0 && i + 1 != points.len() => {
                    points.remove(i);
                    set_curve(&app, &mut s, id, &key, points);
                }
                _ => {}
            }
        }
    });
}

// ── Layout: moved nodes, the viewer and the canvas, per photo ─────────────────────────────

fn wire_layout_callbacks(app: &AppWindow, state: &Rc<RefCell<State>>) {
    app.on_node_move_start({
        let state = state.clone();
        move |id| state.borrow_mut().node_move = Some(NodeId(id as u32))
    });
    app.on_node_move_end({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let moved = s.node_move.take();
            // Dropped on a wire (or a column's end): the node moves there. Elsewhere it goes
            // back: nodes have no place of their own.
            let drag = app.global::<Drag>();
            let (dragged, kind, target) = (drag.get_node(), drag.get_kind(), drag.get_target());
            let command = match (moved, kind) {
                (Some(id), 1 | 2) if dragged == id.0 as i32 && target >= 0 => {
                    let target = NodeId(target as u32);
                    Some(if kind == 1 {
                        Command::MoveAbove { id, below: target }
                    } else {
                        Command::MoveNode {
                            id,
                            after: Some(target),
                        }
                    })
                }
                _ => None,
            };
            if let Some(command) = command {
                apply(&app, &mut s, command);
            }
        }
    });
}

/// A Blend's or Switch's second input dragged by hand: the graph is shown whole meanwhile, its
/// open node closed.
struct Wire {
    join: NodeId,
    /// The node that was open, to open again.
    open: Option<NodeId>,
    /// The node under the pointer, if the input can read it.
    to: Option<NodeId>,
}

/// How far from a node (base units) a wire can be let go and still connect to it.
const WIRE_REACH: f32 = 12.0;

fn wire_connect_callbacks(app: &AppWindow, state: &Rc<RefCell<State>>) {
    app.on_wire_start({
        let (state, weak) = (state.clone(), app.as_weak());
        move |join| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let join = NodeId(join as u32);
            s.wire = Some(Wire {
                join,
                open: s.canvas.expanded.take(),
                to: None,
            });
            s.canvas.wiring = Some(join);
            refresh_gliding(&app, &mut s);
            if let Some(card) = s.models.layout().card(join) {
                app.set_wire_x0(card.x + layout::second_at());
                app.set_wire_y0(card.y);
            }
            show_wire(&app, &s);
        }
    });

    // The pointer moved (base units), or the graph under it did.
    app.on_wire_move({
        let (state, weak) = (state.clone(), app.as_weak());
        move |x, y| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(join) = s.wire.as_ref().map(|w| w.join) else {
                return;
            };
            let near = s
                .models
                .layout()
                .image_card_near([x, y], WIRE_REACH)
                .map(|c| c.id);
            let to =
                near.filter(|id| current_doc(&s).is_some_and(|d| d.graph().can_connect(join, *id)));
            if let Some(wire) = &mut s.wire
                && wire.to != to
            {
                wire.to = to;
                show_wire(&app, &s);
            }
        }
    });

    // Let go (`connect`), or given up.
    app.on_wire_end({
        let (state, weak) = (state.clone(), app.as_weak());
        move |connect| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(wire) = s.wire.take() else { return };
            s.canvas.wiring = None;
            s.canvas.expanded = wire.open;
            let read = current_doc(&s)
                .and_then(|d| d.graph().node(wire.join))
                .and_then(|n| n.second);
            glide_cards(&app, None);
            if let Some(second) = wire.to.filter(|to| connect && read != Some(*to)) {
                let id = wire.join;
                apply(&app, &mut s, Command::Connect { id, second });
            }
            refresh_nodes(&app, &mut s);
        }
    });
}

/// Where the wire being drawn goes: the node it would connect to (its output, base units), and
/// what letting go does.
fn show_wire(app: &AppWindow, s: &State) {
    let Some(wire) = &s.wire else { return };
    let title = |id: NodeId| {
        current_doc(s)
            .and_then(|d| d.graph().node(id))
            .map_or("?", ui_model::node_title)
    };
    let card = wire.to.and_then(|id| s.models.layout().card(id));
    app.set_wire_to(card.map_or(-1, |c| c.id.0 as i32));
    if let Some(card) = card {
        app.set_wire_x1(card.x + layout::image_at());
        app.set_wire_y1(card.y + card.h);
    }
    app.set_wire_tip(
        match wire.to {
            Some(id) => format!("{} \u{2192} {}", title(id), title(wire.join)),
            None => format!("Drop on the node {} should read", title(wire.join)),
        }
        .into(),
    );
}

/// Stores the viewer's zoom and pan and the node canvas's place in the current photo's
/// layout (node moves are stored as they happen).
fn capture_layout(app: &AppWindow, s: &mut State) {
    let zoom = s.full.unwrap_or(s.zoom);
    // (Two compared share theirs: each keeps its own.)
    let shared = s.compare.pair.is_some();
    let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p)) else {
        return;
    };
    let mut layout = edit.doc.layout().clone();
    layout.view = match zoom {
        _ if shared => layout.view,
        Zoom::Fit => None,
        Zoom::At { scale, center } => Some(ViewLayout {
            scale,
            center: [center.0, center.1],
        }),
    };
    let k = app.global::<Theme>().get_k();
    let (x, y) = (app.get_canvas_dx(), app.get_canvas_dy());
    let rest = app.global::<Theme>().get_rest();
    layout.canvas = (x.abs() > 0.5 || y.abs() > 0.5 || (k - rest).abs() > 1e-3)
        .then_some(CanvasLayout { x, y, zoom: k });
    edit.doc.set_layout(layout);
}

/// Puts the viewer and the node canvas where the current photo's layout has them.
fn restore_layout(app: &AppWindow, s: &mut State) {
    let layout = current_doc(s)
        .map(|d| d.layout().clone())
        .unwrap_or_default();
    s.zoom = layout.view.map_or(Zoom::Fit, |v| Zoom::At {
        scale: v.scale,
        center: (v.center[0], v.center[1]),
    });
    // Full screen: fitted, its own view for afterwards.
    if s.full.is_some() {
        s.full = Some(std::mem::replace(&mut s.zoom, Zoom::Fit));
    }
    app.set_zoomed(matches!(s.zoom, Zoom::At { .. }));
    match layout.canvas {
        None => app.invoke_frame_nodes(),
        Some(c) => {
            app.global::<Theme>().set_k(c.zoom);
            app.set_canvas_dx(c.x);
            app.set_canvas_dy(c.y);
        }
    }
}

// ── Drawn masks ─────────────────────────────────────────────────────────────────────────

/// What a press on the photo is doing to a drawn mask.
enum DrawGesture {
    /// Moving a Bezier point, or one of its handles (`Some(true)`: the one after it).
    Point { index: usize, handle: Option<bool> },
    /// A new Bezier point; dragging pulls out its handles.
    NewPoint { index: usize, start: (f64, f64) },
    /// Painting a stroke (the last).
    Stroke,
}

struct Draw {
    mask: NodeId,
    gesture: DrawGesture,
}

/// How near (logical px) a press must be to a point or handle to grab it.
const GRAB: f64 = 8.0;

/// How a drawn mask's image (the input of the node it limits) sits in the viewer: through
/// the Borders and Crops between it and the viewed node, which may move, turn or cut it.
struct MaskMap {
    sf: f64,
    transform: ViewTransform,
    /// The image's pixels → the viewed output's pixels, and back.
    to_out: Affine,
    from_out: Affine,
    /// The image's size in pixels.
    size: (f64, f64),
}

impl MaskMap {
    /// Viewer logical px → fractions of the image.
    fn to_image(&self, (x, y): (f64, f64)) -> [f32; 2] {
        let t = &self.transform;
        let out = (
            t.origin.0 + x * self.sf / t.scale.0,
            t.origin.1 + y * self.sf / t.scale.1,
        );
        let (ix, iy) = self.from_out.apply(out);
        [(ix / self.size.0) as f32, (iy / self.size.1) as f32]
    }

    /// Fractions of the image → viewer logical px.
    fn to_viewer(&self, p: [f32; 2]) -> (f64, f64) {
        let t = &self.transform;
        let out = self
            .to_out
            .apply((p[0] as f64 * self.size.0, p[1] as f64 * self.size.1));
        (
            (out.0 - t.origin.0) * t.scale.0 / self.sf,
            (out.1 - t.origin.1) * t.scale.1 / self.sf,
        )
    }

    /// Viewer logical px per image px.
    fn zoom(&self) -> f64 {
        let m = &self.to_out.m;
        let det = (m[0][0] * m[1][1] - m[0][1] * m[1][0]).abs().sqrt();
        self.transform.scale.0 / self.sf * det
    }
}

/// The open node, if it is a drawn mask.
fn drawn_mask(s: &State) -> Option<&graft_core::Node> {
    let id = s.canvas.expanded?;
    current_doc(s)?
        .graph()
        .node(id)
        .filter(|n| n.kind.is_drawn())
}

fn mask_map(app: &AppWindow, s: &State, mask: NodeId) -> Option<MaskMap> {
    let doc = current_doc(s)?;
    let graph = doc.graph();
    let target = graph.mask_target(mask)?;
    let working = *s.working.get(&s.photo?)?;
    let (transform, _) = s.shown?;
    let view = doc.view().filter(|_| !s.before);
    // The image back to the photo, then forward to the viewed output.
    let to_out = graph
        .geometry_to(target.input, working)
        .invert()?
        .then(&graph.geometry_to(view, working));
    let size = graph.output_size(target.input, working);
    Some(MaskMap {
        sf: app.window().scale_factor() as f64,
        transform,
        to_out,
        from_out: to_out.invert()?,
        size: (size.0 as f64, size.1 as f64),
    })
}

fn wire_draw_callbacks(app: &AppWindow, state: &Rc<RefCell<State>>) {
    app.on_draw_press({
        let (state, weak) = (state.clone(), app.as_weak());
        move |x, y, alt| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(mask) = drawn_mask(&s).cloned() else {
                return;
            };
            let Some(map) = mask_map(&app, &s, mask.id) else {
                return;
            };
            let at = (x as f64, y as f64);
            let f = map.to_image(at);
            let near = |p: [f32; 2]| {
                let v = map.to_viewer(p);
                (v.0 - at.0).hypot(v.1 - at.1)
            };
            let (shape, gesture) = match mask.shape.clone() {
                Some(Shape::Bezier(mut points)) => {
                    let anchor = points.iter().position(|p| near(p.at) <= GRAB);
                    let handle = points.iter().enumerate().find_map(|(i, p)| {
                        let end = |h: [f32; 2]| [p.at[0] + h[0], p.at[1] + h[1]];
                        if p.after != [0.0; 2] && near(end(p.after)) <= GRAB {
                            Some((i, true))
                        } else if p.before != [0.0; 2] && near(end(p.before)) <= GRAB {
                            Some((i, false))
                        } else {
                            None
                        }
                    });
                    match (anchor, handle) {
                        (Some(index), _) => (
                            None,
                            DrawGesture::Point {
                                index,
                                handle: None,
                            },
                        ),
                        (None, Some((index, after))) => (
                            None,
                            DrawGesture::Point {
                                index,
                                handle: Some(after),
                            },
                        ),
                        (None, None) => {
                            points.push(BezierPoint {
                                at: f,
                                before: [0.0; 2],
                                after: [0.0; 2],
                            });
                            let index = points.len() - 1;
                            (
                                Some(Shape::Bezier(points)),
                                DrawGesture::NewPoint { index, start: at },
                            )
                        }
                    }
                }
                Some(Shape::Paint(mut strokes)) => {
                    let p = &mask.params;
                    let k = mask.kind;
                    strokes.push(Stroke {
                        points: vec![f],
                        radius: brush_radius(p.float(k, "size")),
                        hardness: p.float(k, "hardness") as f32 / 100.0,
                        opacity: p.float(k, "opacity") as f32 / 100.0,
                        erase: p.bool(k, "erase") || alt,
                    });
                    (Some(Shape::Paint(strokes)), DrawGesture::Stroke)
                }
                None => return,
            };
            if let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p))
                && !edit.doc.in_gesture()
            {
                // One press on the photo, one undo step.
                let _ = edit.doc.begin_gesture();
            }
            s.draw = Some(Draw {
                mask: mask.id,
                gesture,
            });
            if let Some(shape) = shape {
                apply(&app, &mut s, Command::SetShape { id: mask.id, shape });
            }
        }
    });

    app.on_draw_move({
        let (state, weak) = (state.clone(), app.as_weak());
        move |x, y| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(draw) = &s.draw else { return };
            let id = draw.mask;
            let Some(map) = mask_map(&app, &s, id) else {
                return;
            };
            let Some(node) = current_doc(&s).and_then(|d| d.graph().node(id)) else {
                return;
            };
            let at = (x as f64, y as f64);
            let f = map.to_image(at);
            let shape = match (node.shape.clone(), &draw.gesture) {
                (Some(Shape::Bezier(mut points)), DrawGesture::Point { index, handle }) => {
                    let Some(p) = points.get_mut(*index) else {
                        return;
                    };
                    let rel = [f[0] - p.at[0], f[1] - p.at[1]];
                    match handle {
                        None => p.at = f,
                        // Handles stay opposite each other: a smooth point.
                        Some(true) => {
                            p.after = rel;
                            p.before = [-rel[0], -rel[1]];
                        }
                        Some(false) => {
                            p.before = rel;
                            p.after = [-rel[0], -rel[1]];
                        }
                    }
                    Shape::Bezier(points)
                }
                (Some(Shape::Bezier(mut points)), DrawGesture::NewPoint { index, start }) => {
                    if (at.0 - start.0).hypot(at.1 - start.1) < 3.0 {
                        return;
                    }
                    let Some(p) = points.get_mut(*index) else {
                        return;
                    };
                    p.after = [f[0] - p.at[0], f[1] - p.at[1]];
                    p.before = [-p.after[0], -p.after[1]];
                    Shape::Bezier(points)
                }
                (Some(Shape::Paint(mut strokes)), DrawGesture::Stroke) => {
                    let Some(stroke) = strokes.last_mut() else {
                        return;
                    };
                    let last = *stroke.points.last().expect("starts with a point");
                    // In image pixels: a new point every quarter of the brush's radius.
                    let short = map.size.0.min(map.size.1);
                    let gap = ((f[0] - last[0]) as f64 * map.size.0)
                        .hypot((f[1] - last[1]) as f64 * map.size.1);
                    if gap < (stroke.radius as f64 * short * 0.25).max(1.0) {
                        return;
                    }
                    stroke.points.push(f);
                    Shape::Paint(strokes)
                }
                _ => return,
            };
            apply(&app, &mut s, Command::SetShape { id, shape });
        }
    });

    app.on_draw_release({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            s.draw = None;
            if let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p))
                && edit.doc.in_gesture()
            {
                edit.doc.end_gesture();
                schedule_save(&mut s);
                request(&app, &mut s, Quality::Full);
            }
        }
    });

    app.on_draw_remove({
        let (state, weak) = (state.clone(), app.as_weak());
        move |x, y| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(mask) = drawn_mask(&s).cloned() else {
                return;
            };
            let (Some(map), Some(Shape::Bezier(mut points))) =
                (mask_map(&app, &s, mask.id), mask.shape)
            else {
                return;
            };
            let at = (x as f64, y as f64);
            let near = |p: [f32; 2]| {
                let v = map.to_viewer(p);
                (v.0 - at.0).hypot(v.1 - at.1)
            };
            if let Some(i) = points.iter().position(|p| near(p.at) <= GRAB) {
                points.remove(i);
                apply(
                    &app,
                    &mut s,
                    Command::SetShape {
                        id: mask.id,
                        shape: Shape::Bezier(points),
                    },
                );
            }
        }
    });
}

/// A Paint mask's brush radius (fraction of the short side) for its Size setting: 100 is a
/// quarter of the short side.
fn brush_radius(size: f64) -> f32 {
    (size / 100.0 * 0.25) as f32
}

/// The drawing overlay: a Bezier mask's outline, handles and points, or a Paint mask's brush;
/// nothing unless a drawn mask is selected.
fn update_draw(app: &AppWindow, s: &State) {
    let mask = drawn_mask(s);
    let mode = match mask.map(|m| m.kind) {
        Some(NodeKind::BezierMask) => 1,
        Some(NodeKind::PaintMask) => 2,
        _ => 0,
    };
    if app.get_draw_mode() != mode {
        app.set_draw_mode(mode);
    }
    let map = mask.and_then(|m| mask_map(app, s, m.id));
    let mut path = String::new();
    let mut points = Vec::new();
    if let (Some(Shape::Bezier(bezier)), Some(map)) = (mask.and_then(|m| m.shape.as_ref()), &map) {
        use std::fmt::Write;
        let v = |p: [f32; 2]| map.to_viewer(p);
        let add = |a: [f32; 2], b: [f32; 2]| [a[0] + b[0], a[1] + b[1]];
        if let Some(first) = bezier.first() {
            let (x, y) = v(first.at);
            let _ = write!(path, "M {x:.1} {y:.1}");
            let n = bezier.len();
            let segments = if n >= 3 { n } else { n - 1 };
            for i in 0..segments {
                let (a, b) = (&bezier[i], &bezier[(i + 1) % n]);
                let (c1, c2, to) = (v(add(a.at, a.after)), v(add(b.at, b.before)), v(b.at));
                let _ = write!(
                    path,
                    " C {:.1} {:.1} {:.1} {:.1} {:.1} {:.1}",
                    c1.0, c1.1, c2.0, c2.1, to.0, to.1
                );
            }
            if n >= 3 {
                path.push_str(" Z");
            }
        }
        for p in bezier {
            let (x, y) = v(p.at);
            for h in [p.before, p.after] {
                if h != [0.0; 2] {
                    let (hx, hy) = v(add(p.at, h));
                    let _ = write!(path, " M {x:.1} {y:.1} L {hx:.1} {hy:.1}");
                    points.push(DrawPoint {
                        x: hx as f32,
                        y: hy as f32,
                        handle: true,
                    });
                }
            }
            points.push(DrawPoint {
                x: x as f32,
                y: y as f32,
                handle: false,
            });
        }
    }
    app.set_draw_path(path.into());
    app.set_draw_points(ModelRc::new(VecModel::from(points)));
    update_brush(app, s);
}

/// The Paint mask's brush circle, under the pointer.
fn update_brush(app: &AppWindow, s: &State) {
    let shown = (|| {
        let mask = drawn_mask(s).filter(|m| m.kind == NodeKind::PaintMask)?;
        let (x, y) = s.loupe.pointer?;
        let map = mask_map(app, s, mask.id)?;
        let radius = brush_radius(mask.params.float(mask.kind, "size")) as f64
            * map.size.0.min(map.size.1)
            * map.zoom();
        app.set_brush_x(x as f32);
        app.set_brush_y(y as f32);
        app.set_brush_radius(radius.max(1.0) as f32);
        Some(())
    })()
    .is_some();
    if app.get_brush_shown() != shown {
        app.set_brush_shown(shown);
    }
}

// ── Value ladder ────────────────────────────────────────────────────────────────────────

/// The value ladder (Houdini's): middle-button on a slider row opens a column of step sizes
/// around the pointer. Held, moving up and down picks a step and sideways changes the value
/// by it (10 px per step); released after a drag it closes, released without one it stays
/// open with − and + per step. Layout from the mockup: 148 wide, 30 px header, 28 px rows.
struct Ladder {
    node: NodeId,
    key: String,
    min: f64,
    max: f64,
    steps: &'static [f64],
    active: usize,
    /// Where the value was when the pointer was at `anchor_x` (moving to another row
    /// re-anchors, so each row drags from where the value is).
    anchor_x: f64,
    anchor_value: f64,
    press_x: f64,
    /// The panel's top-left, window coordinates.
    left: f64,
    top: f64,
    dragged: bool,
    pinned: bool,
}

const LADDER_WIDTH: f64 = 148.0;
const LADDER_HEADER: f64 = 30.0;
const LADDER_ROW: f64 = 28.0;
/// Pointer travel per step.
const LADDER_UNIT: f64 = 10.0;

fn wire_ladder_callbacks(app: &AppWindow, state: &Rc<RefCell<State>>) {
    app.on_ladder_press({
        let (state, app) = (state.clone(), app.as_weak());
        move |id, key, x, y| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let id = NodeId(id as u32);
            let Some((min, max, step, value)) = current_doc(&s)
                .and_then(|d| d.graph().node(id))
                .and_then(|n| {
                    let p = n.kind.spec().param(&key)?;
                    match p.kind {
                        ParamKind::Float { min, max, step, .. } => {
                            Some((min, max, step, n.params.float(n.kind, &key)))
                        }
                        _ => None,
                    }
                })
            else {
                return;
            };
            let steps = ui_model::ladder_steps(max - min);
            let active = steps
                .iter()
                .position(|st| *st <= step)
                .unwrap_or(steps.len() - 1);
            // The active row under the pointer, the panel inside the window.
            let size = app.window().size().to_logical(app.window().scale_factor());
            let height = LADDER_HEADER + LADDER_ROW * steps.len() as f64;
            let (x, y) = (x as f64, y as f64);
            let left = (x - LADDER_WIDTH / 2.0)
                .clamp(4.0, (size.width as f64 - LADDER_WIDTH - 4.0).max(4.0));
            let top = (y - LADDER_HEADER - LADDER_ROW * (active as f64 + 0.5))
                .clamp(4.0, (size.height as f64 - height - 4.0).max(4.0));
            if let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p))
                && !edit.doc.in_gesture()
            {
                // One drag on the ladder = one undo step.
                let _ = edit.doc.begin_gesture();
            }
            s.ladder = Some(Ladder {
                node: id,
                key: key.to_string(),
                min,
                max,
                steps,
                active,
                anchor_x: x,
                anchor_value: value,
                press_x: x,
                left,
                top,
                dragged: false,
                pinned: false,
            });
            show_ladder(&app, &s);
        }
    });

    app.on_ladder_move({
        let (state, app) = (state.clone(), app.as_weak());
        move |x, y| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let current = ladder_value(&s);
            let Some(l) = s.ladder.as_mut().filter(|l| !l.pinned) else {
                return;
            };
            let (x, y) = (x as f64, y as f64);
            let row = ((y - l.top - LADDER_HEADER) / LADDER_ROW)
                .floor()
                .clamp(0.0, (l.steps.len() - 1) as f64) as usize;
            if row != l.active {
                l.active = row;
                l.anchor_x = x;
                l.anchor_value = current.unwrap_or(l.anchor_value);
            }
            l.dragged |= (x - l.press_x).abs() > 3.0;
            let units = ((x - l.anchor_x) / LADDER_UNIT).trunc();
            let value = l.anchor_value + units * l.steps[row];
            set_ladder_value(&app, &mut s, value);
        }
    });

    app.on_ladder_release({
        let (state, app) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            if let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p))
                && edit.doc.in_gesture()
            {
                edit.doc.end_gesture();
                schedule_save(&mut s);
                request(&app, &mut s, Quality::Full);
            }
            let Some(l) = s.ladder.as_mut() else { return };
            if l.dragged {
                s.ladder = None;
            } else {
                l.pinned = true;
            }
            show_ladder(&app, &s);
        }
    });

    app.on_ladder_step({
        let (state, app) = (state.clone(), app.as_weak());
        move |row, sign| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let current = ladder_value(&s);
            let Some(l) = s.ladder.as_mut() else { return };
            let Some(&step) = l.steps.get(row as usize) else {
                return;
            };
            l.active = row as usize;
            if let Some(v) = current {
                set_ladder_value(&app, &mut s, v + step * sign as f64);
            }
        }
    });

    app.on_ladder_close({
        let (state, app) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            s.ladder = None;
            show_ladder(&app, &s);
        }
    });
}

/// The ladder's setting's current value.
fn ladder_value(s: &State) -> Option<f64> {
    let l = s.ladder.as_ref()?;
    let node = current_doc(s)?.graph().node(l.node)?;
    Some(node.params.float(node.kind, &l.key))
}

/// Sets the ladder's setting (clamped, four decimals), if it changes.
fn set_ladder_value(app: &AppWindow, s: &mut State, value: f64) {
    let Some(l) = s.ladder.as_ref() else { return };
    let value = (value.clamp(l.min, l.max) * 1e4).round() / 1e4;
    if ladder_value(s) == Some(value) {
        show_ladder(app, s);
        return;
    }
    let command = Command::SetParam {
        id: l.node,
        key: l.key.clone(),
        value: value.into(),
    };
    let (at, phase) = bench::current_input().unwrap_or((Instant::now(), "interactive"));
    s.pending_inputs.push(Input { at, phase });
    apply(app, s, command);
    show_ladder(app, s);
}

fn show_ladder(app: &AppWindow, s: &State) {
    let Some(l) = &s.ladder else {
        app.set_ladder_open(false);
        return;
    };
    let label = current_doc(s)
        .and_then(|d| d.graph().node(l.node))
        .and_then(|n| n.kind.spec().param(&l.key))
        .map_or("", |p| p.label);
    let rows: Vec<LadderRow> = l
        .steps
        .iter()
        .enumerate()
        .map(|(i, st)| LadderRow {
            step: ui_model::ladder_text(*st).into(),
            active: i == l.active,
        })
        .collect();
    app.set_ladder_label(label.into());
    app.set_ladder_value(
        ladder_value(s)
            .map_or(String::new(), ui_model::ladder_text)
            .into(),
    );
    app.set_ladder_rows(ModelRc::new(VecModel::from(rows)));
    app.set_ladder_x(l.left as f32);
    app.set_ladder_y(l.top as f32);
    app.set_ladder_pinned(l.pinned);
    app.set_ladder_open(true);
}

/// Updates the node models and the status label from the current edit.
fn refresh_nodes(app: &AppWindow, s: &mut State) {
    // The cards as wide as the node area makes them.
    layout::set_node_w(app.get_card_width());
    match s.photo.and_then(|p| s.edits.get(&p)) {
        Some(edit) => {
            // The Lens node names the lens it corrects (once the photo is loaded).
            let lens = s.photo.and_then(|p| s.lens_profiles.get(&p)).map(|l| {
                l.clone()
                    .unwrap_or_else(|| "No profile for this lens".to_string())
            });
            let working = s.photo.and_then(|p| s.working.get(&p)).copied();
            let photo = s.photo.map(|p| p.0);
            let histograms: HashMap<NodeId, Vec<u32>> = s
                .histograms
                .iter()
                .filter(|((p, _), _)| Some(*p) == photo)
                .map(|((_, n), bins)| (*n, bins.clone()))
                .collect();
            // Drop what the graph no longer has (undo, a removed tree); tools go with their
            // node's settings.
            let graph = edit.doc.graph();
            let c = &mut s.canvas;
            if c.tool.is_some_and(|(id, _)| c.expanded != Some(id)) {
                c.tool = None;
            }
            c.selection.retain(|n| graph.contains(*n));
            c.expanded = c.expanded.filter(|n| graph.contains(*n));
            if c.ghost
                .is_some_and(|f| f.is_some_and(|f| !graph.contains(f)))
            {
                c.ghost = None;
            }
            // The open mask gone (removed, undone): closed, the view back.
            let open = c.focus.and_then(|f| f.resolve(graph));
            if c.focus.is_some() && open.is_none() {
                c.focus = None;
                glide_cards(app, None);
                slint::Timer::single_shot(Duration::ZERO, || {
                    with_ui(|app, _| app.invoke_glide_back());
                });
            }
            if c.hover_mask.is_some_and(|m| graph.mask_users(m).is_empty()) {
                c.hover_mask = None;
            }
            let crumb = open.map(|(root, user)| {
                let name = graph.node(user).map_or("", ui_model::node_title);
                (name.to_string(), graph.mask_name(root))
            });
            s.models
                .sync(&edit.doc, &s.canvas, lens.as_deref(), working, &histograms);
            let l = s.models.layout();
            let (width, bottom) = (l.width, l.bottom);
            if app.get_graph_width() != width {
                app.set_graph_width(width);
            }
            if app.get_graph_bottom() != bottom {
                app.set_graph_bottom(bottom);
            }
            app.set_mask_focus(crumb.is_some());
            if let Some((node, mask)) = crumb {
                app.set_crumb_node(node.into());
                app.set_crumb_mask(mask.into());
            }
            if let Some(chain) = &l.chain {
                app.set_chain_label_x(chain.label[0]);
                app.set_chain_label_y(chain.label[1]);
            }
            app.set_selection_count(s.canvas.selection.len() as i32);
            app.set_ghost_on(s.canvas.ghost.is_some());
            let (name, modified) = preset_state(s);
            app.set_preset_name(name.into());
            app.set_preset_modified(modified);
            let file = s
                .photo
                .and_then(|p| s.library.photo(p))
                .and_then(|p| p.path.file_stem())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            app.set_preset_file(file.into());
        }
        None => {
            s.models.clear();
            app.set_graph_width(layout::node_w());
            app.set_graph_bottom(0.0);
            app.set_mask_focus(false);
            app.set_selection_count(0);
            app.set_ghost_on(false);
        }
    }
    update_draw(app, s);
    update_guides(app, s);
    app.set_pick_on(matches!(s.canvas.tool, Some((_, "pick"))));
    app.set_straighten_on(matches!(s.canvas.tool, Some((_, "straighten"))));
    // Opening or closing the crop tool changes what the viewer shows.
    let crop = crop_tool(s).map(|(id, ..)| id);
    if crop != s.crop_shown {
        s.crop_shown = crop;
        request(app, s, Quality::Full);
    }
    // So does selecting a mask, or leaving it (its overlay).
    let overlay = overlay_mask(s);
    if overlay != s.overlay_shown {
        s.overlay_shown = overlay;
        request(app, s, Quality::Full);
    }
    update_crop(app, s);
    update_status(app, s);
}

/// The crop tool, while it is on: the open Crop node (turned on, the photo loaded, the edited
/// image shown), its settings, and its input's size (the working resolution's).
fn crop_tool(s: &State) -> Option<(NodeId, Params, (u32, u32))> {
    if s.before {
        return None;
    }
    let id = s.canvas.expanded?;
    let doc = current_doc(s)?;
    let node = doc.graph().node(id)?;
    if node.kind != NodeKind::Crop || !node.enabled {
        return None;
    }
    let working = s.photo.and_then(|p| s.working.get(&p)).copied()?;
    Some((
        id,
        node.params.clone(),
        doc.graph().output_size(node.input, working),
    ))
}

/// Crop node `id`, its settings and its input's size (the working resolution's).
fn crop_input(s: &State, id: NodeId) -> Option<(NodeId, Params, (u32, u32))> {
    let doc = current_doc(s)?;
    let node = doc.graph().node(id).filter(|n| n.kind == NodeKind::Crop)?;
    let working = s.photo.and_then(|p| s.working.get(&p)).copied()?;
    Some((
        id,
        node.params.clone(),
        doc.graph().output_size(node.input, working),
    ))
}

/// The preview's pixels at viewer point (`x`, `y`) (logical px), from the frame on screen.
fn on_preview(app: &AppWindow, s: &State, x: f32, y: f32) -> Option<(f64, f64)> {
    let (t, _) = s.shown?;
    let sf = app.window().scale_factor() as f64;
    Some((
        x as f64 * sf / t.scale.0 + t.origin.0,
        y as f64 * sf / t.scale.1 + t.origin.1,
    ))
}

/// The crop tool's frame over the photo (once the viewer shows the preview).
fn update_crop(app: &AppWindow, s: &State) {
    let on = crop_tool(s)
        .zip(s.shown)
        .filter(|((_, params, input), (_, output))| {
            let size = NodeKind::Crop.output_size(&crop_tool::preview(params, *input), *input);
            size == *output
        });
    let Some(((_, params, input), (t, _))) = on else {
        app.set_crop_on(false);
        app.set_line_on(false);
        return;
    };
    let sf = app.window().scale_factor() as f64;
    let [x0, y0, x1, y1] = crop_tool::frame(&params, input);
    let x = |v: f64| ((v - t.origin.0) * t.scale.0 / sf) as f32;
    let y = |v: f64| ((v - t.origin.1) * t.scale.1 / sf) as f32;
    app.set_crop_x(x(x0));
    app.set_crop_y(y(y0));
    app.set_crop_w(x(x1) - x(x0));
    app.set_crop_h(y(y1) - y(y0));
    app.set_crop_on(true);
    if let Some(d) = s.crop_drag.as_ref().filter(|d| d.straighten) {
        app.set_line_x0(x(d.from.0));
        app.set_line_y0(y(d.from.1));
        app.set_line_x1(x(d.to.0));
        app.set_line_y1(y(d.to.1));
        app.set_line_on(true);
    } else {
        app.set_line_on(false);
    }
}

/// Applies `changes` to node `id`'s settings as one change of the edit (inside a gesture, a
/// proxy render).
fn set_params(app: &AppWindow, s: &mut State, id: NodeId, changes: Vec<(&str, Value)>) {
    let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p)) else {
        return;
    };
    let mut changed = false;
    for (key, value) in changes {
        let command = Command::SetParam {
            id,
            key: key.to_string(),
            value,
        };
        match edit.doc.apply(command) {
            Ok(_) => changed = true,
            Err(e) => eprintln!("[graft] edit rejected: {e}"),
        }
    }
    if changed {
        let quality = if edit.doc.in_gesture() {
            Quality::Proxy
        } else {
            Quality::Full
        };
        end_before(app, s);
        refresh_nodes(app, s);
        schedule_save(s);
        request(app, s, quality);
    }
}

/// The guides over the photo: the chosen ones; none while the crop tool is on (its frame has
/// the thirds).
fn update_guides(app: &AppWindow, s: &State) {
    let shown = match crop_tool(s) {
        Some(_) => guides::Guides::Off,
        None => s.guides,
    };
    let Some((_, (w, h))) = s.shown else {
        app.set_guide_lines("".into());
        return;
    };
    let path = shown.path(w as f32, h as f32);
    if app.get_guide_lines() != path.as_str() {
        app.set_guide_w(w as f32);
        app.set_guide_h(h as f32);
        app.set_guide_lines(path.into());
    }
}

fn update_status(app: &AppWindow, s: &State) {
    let Some(photo) = s.photo.and_then(|p| s.library.photo(p)) else {
        app.set_status(s.status_extra.trim().into());
        return;
    };
    let viewer = current_doc(s)
        .and_then(|d| d.view().and_then(|id| d.graph().node(id)))
        .filter(|_| !s.before)
        .map_or("Original", ui_model::node_title);
    // The zoom on screen (fitted too): screen pixels per output pixel.
    let zoom = s
        .shown
        .map(|(t, _)| format!(" · {:.0}%", t.scale.0 * 100.0))
        .unwrap_or_default();
    let percent = s.shown.map(|(t, _)| t.scale.0 * 100.0);
    app.set_zoom_text(
        match (s.zoom, percent) {
            (Zoom::Fit, Some(p)) => format!("Fit · {p:.0}%"),
            (Zoom::Fit, None) => "Fit".into(),
            (_, Some(p)) => format!("{p:.0}%"),
            (_, None) => String::new(),
        }
        .into(),
    );
    app.set_status(
        format!(
            "{} · Viewer: {viewer}{zoom}{}",
            photo.name(),
            s.status_extra
        )
        .into(),
    );
}

fn show_message(app: &AppWindow, s: &mut State, text: String) {
    println!("[graft] {text}");
    app.set_message(text.into());
    s.message_timer
        .start(slint::TimerMode::SingleShot, MESSAGE_TIME, || {
            with_ui(|app, _| app.set_message("".into()));
        });
}

fn export(app: &AppWindow, s: &mut State) {
    let (Some(photo), Some(doc)) = (s.photo, current_doc(s)) else {
        return;
    };
    let Some(source) = s.library.photo(photo).map(|p| p.path.clone()) else {
        return;
    };
    // The whole edit: where the viewed node's chain ends (through any merge), whichever node
    // (or mask) the viewer shows.
    let (graph, view) = (
        for_photo(s, photo, doc.graph().clone()),
        doc.graph().output_end(doc.view()),
    );
    let settings = s.export;
    let extensions = settings.format.extensions();
    let stem = source
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "photo".into());
    let mut dialog = rfd::FileDialog::new()
        .set_title("Export")
        .set_file_name(format!("{stem}_graft.{}", extensions[0]))
        .add_filter(settings.format.label(), extensions);
    if let Some(dir) = source.parent() {
        dialog = dialog.set_directory(dir);
    }
    let Some(mut path) = dialog.save_file() else {
        return;
    };
    let known = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.iter().any(|x| x.eq_ignore_ascii_case(e)));
    if !known {
        let mut name = path.clone().into_os_string();
        name.push(".");
        name.push(extensions[0]);
        path = name.into();
    }
    if same_file(&path, &source) {
        show_message(app, s, "Graft never overwrites the original photo".into());
        return;
    }
    s.last_export = path.parent().map(Path::to_path_buf);
    app.set_can_export_again(true);
    show_message(
        app,
        s,
        format!(
            "Exporting {} ({})…",
            file_name(&path),
            settings.space.label()
        ),
    );
    s.render.send(Message::Export {
        photo: photo.0,
        graph,
        view,
        path,
        source,
        settings,
    });
}

/// Exports `photos` into `folder` (each as `<name>_graft.<format>`) with the current settings,
/// one after another on the render thread; the originals are never overwritten.
fn export_batch(app: &AppWindow, s: &mut State, photos: &[PhotoId], folder: PathBuf) {
    let settings = s.export;
    let extension = settings.format.extensions()[0];
    let mut items = Vec::new();
    for id in photos {
        let Some(source) = s.library.photo(*id).map(|p| p.path.clone()) else {
            continue;
        };
        load_edit(app, s, *id, &source);
        let Some(doc) = s.edits.get(id).map(|e| &e.doc) else {
            continue;
        };
        let stem = source
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "photo".into());
        let path = folder.join(format!("{stem}_graft.{extension}"));
        if same_file(&path, &source) {
            continue;
        }
        items.push(ExportItem {
            photo: id.0,
            source,
            graph: for_photo(s, *id, doc.graph().clone()),
            view: doc.graph().output_end(doc.view()),
            path,
        });
    }
    if items.is_empty() {
        return;
    }
    let n = items.len();
    s.batch = Some((0, n));
    s.last_export = Some(folder);
    app.set_can_export_again(true);
    show_message(
        app,
        s,
        format!("Exporting {n} photo{}…", if n == 1 { "" } else { "s" }),
    );
    s.render.send(Message::ExportBatch { items, settings });
}

/// A folder to export into (starting where the last export went, or by the first photo).
fn pick_folder(s: &State, near: Option<PhotoId>) -> Option<PathBuf> {
    let start = s.last_export.clone().or_else(|| {
        near.and_then(|p| s.library.photo(p))
            .and_then(|p| p.path.parent().map(Path::to_path_buf))
    });
    let mut dialog = rfd::FileDialog::new().set_title("Export to folder");
    if let Some(dir) = start {
        dialog = dialog.set_directory(dir);
    }
    dialog.pick_folder()
}

/// The Export menu's counts: photos picked, photos in the current folder.
fn update_export_menu(app: &AppWindow, s: &State) {
    app.set_picked_count(s.picked.len() as i32);
    app.set_folder_count(s.browse.list.len() as i32);
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// ── Viewer ──────────────────────────────────────────────────────────────────────────────

fn wire_viewer_callbacks(app: &AppWindow, state: &Rc<RefCell<State>>) {
    app.on_viewer_resized({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            if let Some(app) = weak.upgrade() {
                request(&app, &mut state.borrow_mut(), Quality::Full);
            }
        }
    });

    app.on_viewer_click({
        let (state, weak) = (state.clone(), app.as_weak());
        move |x, y| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(output) = output_size(&s) else {
                return;
            };
            let sf = app.window().scale_factor() as f64;
            s.zoom = s
                .viewport
                .click(s.zoom, output, (x as f64 * sf, y as f64 * sf));
            update_status(&app, &s);
            request(&app, &mut s, Quality::Full);
        }
    });

    app.on_fit_photo({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            if s.zoom == Zoom::Fit {
                return;
            }
            s.zoom = Zoom::Fit;
            update_status(&app, &s);
            request(&app, &mut s, Quality::Full);
        }
    });

    // The toolbar's zoom menu: fit, 100%, 200% (about the middle of what is shown).
    app.on_zoom_to({
        let (state, weak) = (state.clone(), app.as_weak());
        move |choice| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(output) = output_size(&s) else {
                return;
            };
            s.zoom = match choice {
                0 => Zoom::Fit,
                _ => {
                    let scale = if choice == 1 { 1.0 } else { 2.0 };
                    let middle = (
                        s.viewport.viewer.0 as f64 / 2.0,
                        s.viewport.viewer.1 as f64 / 2.0,
                    );
                    let t = s.viewport.transform(s.zoom, output);
                    let center = (
                        (t.origin.0 + middle.0 / t.scale.0) / output.0 as f64,
                        (t.origin.1 + middle.1 / t.scale.1) / output.1 as f64,
                    );
                    Zoom::At { scale, center }
                }
            };
            update_status(&app, &s);
            request(&app, &mut s, Quality::Full);
        }
    });

    app.on_viewer_scroll({
        let (state, weak) = (state.clone(), app.as_weak());
        move |x, y, delta| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(output) = output_size(&s) else {
                return;
            };
            let sf = app.window().scale_factor() as f64;
            // A wheel notch is 60 logical px in Slint; trackpads send smaller steps.
            let notches = (delta as f64 / 60.0).clamp(-4.0, 4.0);
            s.zoom = s
                .viewport
                .scroll(s.zoom, output, (x as f64 * sf, y as f64 * sf), notches);
            update_status(&app, &s);
            request(&app, &mut s, Quality::Full);
        }
    });

    // The guides button (or O): the next guides, remembered.
    app.on_guides_changed({
        let (state, weak) = (state.clone(), app.as_weak());
        move |index| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            s.guides = guides::Guides::from_index(index);
            save_setting(
                s.settings_file.as_deref(),
                "guides",
                s.guides.index() as f64,
            );
            update_guides(&app, &s);
        }
    });

    // The clipping warning (button, J, the histogram's corner buttons, or the pointer over one
    // of those): drawn by the display pass.
    app.on_clip_changed({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let peek = app.get_clip_peek();
            s.clip = [
                app.get_clip_highlights() || peek == 2,
                app.get_clip_shadows() || peek == 1,
            ];
            request(&app, &mut s, Quality::Full);
        }
    });

    app.on_before_changed({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let on = app.get_before_on();
            set_before(&app, &mut s, on);
        }
    });

    // `\`: held, the original shows until it is let go; tapped, it toggles.
    app.on_before_key({
        let (state, weak) = (state.clone(), app.as_weak());
        move |down| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            if down {
                if s.before_key.is_none() {
                    s.before_key = Some((Instant::now(), s.before));
                    if !s.before {
                        set_before(&app, &mut s, true);
                    }
                }
            } else if let Some((at, was)) = s.before_key.take() {
                let held = at.elapsed() >= Duration::from_millis(300);
                // Held from showing the edit, or tapped while showing the original: back.
                if held != was && s.before {
                    set_before(&app, &mut s, false);
                }
            }
        }
    });

    // F: held, the full screen lasts until it is let go; tapped, it toggles.
    app.on_full_key({
        let (state, weak) = (state.clone(), app.as_weak());
        move |down| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            if down {
                if s.full_key.is_none() {
                    s.full_key = Some((Instant::now(), s.full.is_some()));
                    set_full(&app, &mut s, true);
                }
            } else if let Some((at, was)) = s.full_key.take() {
                let held = at.elapsed() >= Duration::from_millis(300);
                if held != was {
                    set_full(&app, &mut s, false);
                } else if s.full.is_some() {
                    show_message(&app, &mut s, "F or Esc leaves the full screen".into());
                }
            }
        }
    });

    app.on_toggle_full({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let on = s.full.is_none();
            set_full(&app, &mut s, on);
        }
    });

    // The arrows in full screen: the next photo of the strip, or the one before (of two picked:
    // B, or A).
    app.on_step_photo({
        let (state, weak) = (state.clone(), app.as_weak());
        move |step| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            if s.compare.pair.is_some() {
                compare::show(&app, &mut s, i32::from(step > 0));
                return;
            }
            let at = s
                .photo
                .and_then(|p| s.browse.list.iter().position(|q| *q == p));
            let next = at
                .and_then(|i| i.checked_add_signed(step as isize))
                .and_then(|i| s.browse.list.get(i).copied());
            if let Some(id) = next {
                s.picked = vec![id];
                select_photo(&app, &mut s, id);
                photos::refresh_list(&app, &mut s);
            }
        }
    });

    // The split compare (Y, the View menu), and its divider moved.
    app.on_split_changed({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            s.split = app.get_split_on().then(|| app.get_split_at());
            request(&app, &mut s, Quality::Full);
        }
    });

    app.on_interface_size({
        let (state, weak) = (state.clone(), app.as_weak());
        move |step| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            if !s.auto_scale {
                return;
            }
            s.interface_size = ui_scale::step_size(s.interface_size, step);
            save_interface_size(s.settings_file.as_deref(), s.interface_size);
            let text = format!("Interface size {:.0}%", s.interface_size * 100.0);
            show_message(&app, &mut s, text);
            // Not inside a key event.
            slint::Timer::single_shot(Duration::ZERO, refresh_scale);
        }
    });

    wire_loupe_callbacks(app, state);

    app.on_viewer_pan({
        let (state, weak) = (state.clone(), app.as_weak());
        move |dx, dy| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(output) = output_size(&s) else {
                return;
            };
            let sf = app.window().scale_factor() as f64;
            s.zoom = s
                .viewport
                .pan(s.zoom, output, (dx as f64 * sf, dy as f64 * sf));
            request(&app, &mut s, Quality::Full);
        }
    });
}

/// The photo alone on the whole screen, fitted, or back to the window with the zoom it had.
fn set_full(app: &AppWindow, s: &mut State, on: bool) {
    if s.full.is_some() == on || (on && s.photo.is_none()) {
        return;
    }
    s.zoom = if on {
        s.full = Some(s.zoom);
        Zoom::Fit
    } else {
        s.full.take().unwrap_or(Zoom::Fit)
    };
    app.set_zoomed(matches!(s.zoom, Zoom::At { .. }));
    app.set_photo_only(on);
    update_status(app, s);
    // At once in the window as it is; again as it grows or shrinks (`viewer-resized`).
    request(app, s, Quality::Full);
    // Outside this borrow: the window's events come while it changes.
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(app) = app_handle() {
            title_bar::set_full(&app, on);
        }
    });
}

/// Full-resolution size of the viewed output (from the frame on screen).
fn output_size(s: &State) -> Option<(u32, u32)> {
    s.shown.map(|(_, output)| output)
}

/// Sends the current photo's graph snapshot to the render thread.
fn request(app: &AppWindow, s: &mut State, quality: Quality) {
    let (Some(photo), Some(doc)) = (s.photo, current_doc(s)) else {
        return;
    };
    // Before / after: the photo itself. The crop tool: the edit on the whole turned photo (the
    // crop's frame is drawn over it).
    let working = s.working.get(&photo).copied();
    let (graph, view) = match crop_tool(s).zip(working) {
        Some(((id, params, input), working)) => {
            let whole = crop_tool::preview(&params, input);
            let (graph, view) = doc.graph().crop_view(id, doc.view(), whole, working);
            (Arc::new(graph), Some(view))
        }
        // A preset hovered in the picker.
        None => match s.presets.shown() {
            Some(shown) => shown,
            None => (doc.graph().clone(), doc.view().filter(|_| !s.before)),
        },
    };
    let graph = for_photo(s, photo, graph);
    s.viewport.viewer = viewer_physical(app);
    // Full screen: to the edges, no toolbar.
    let framed = if s.full.is_some() { 0.0 } else { 1.0 };
    let unit = framed * app.window().scale_factor() as f64;
    s.viewport.margin = FIT_MARGIN * unit;
    s.viewport.room = (TOOLBAR_ROOM - FIT_MARGIN) * unit;
    let loupe = loupe_request(app, s);
    s.sent_seq += 1;
    s.render.send(Message::Render(Request {
        seq: s.sent_seq,
        photo: photo.0,
        graph,
        view,
        quality,
        viewport: s.viewport,
        zoom: s.zoom,
        inputs: std::mem::take(&mut s.pending_inputs),
        loupe,
        histogram: selected_curve(s),
        clip: s.clip,
        clipped_only: clipped_only(s),
        overlay: overlay_mask(s).filter(|_| !s.before && crop_tool(s).is_none()),
        split: s.split.filter(|_| !s.before && crop_tool(s).is_none()),
        settle: false,
    }));
    compare::request_other(app, s);
}

/// What the viewer shows alone while a white or black point's slider is dragged with Alt held:
/// the clipped highlights or the crushed shadows.
fn clipped_only(s: &State) -> Option<Clipped> {
    let (id, key) = s.dragging.as_ref().filter(|_| s.alt)?;
    let node = current_doc(s)?.graph().node(*id)?;
    ui_model::clipped_by(node.kind, key)
}

/// The mask shown over the photo: the mask node open, or the one selected alone (so drawing
/// or setting a mask shows where it is, the photo still in view).
fn overlay_mask(s: &State) -> Option<NodeId> {
    let c = &s.canvas;
    let one = (c.selection.len() == 1)
        .then(|| c.selection.iter().next().copied())
        .flatten();
    let graph = current_doc(s)?.graph();
    c.expanded
        .or(one)
        .filter(|id| graph.node(*id).is_some_and(|n| n.kind.is_mask()))
}

/// The open node, if it is a Tone Curve (its histogram shows behind it).
fn selected_curve(s: &State) -> Option<NodeId> {
    let id = s.canvas.expanded?;
    current_doc(s)?
        .graph()
        .node(id)
        .filter(|n| n.kind == NodeKind::ToneCurve)
        .map(|n| n.id)
}

/// A Tone Curve just selected: render (from the cache) so its histogram comes.
fn ask_histogram(app: &AppWindow, s: &mut State) {
    if let (Some(photo), Some(id)) = (s.photo, selected_curve(s))
        && !s.histograms.contains_key(&(photo.0, id))
    {
        request(app, s, Quality::Full);
    }
}

// ── Loupe ───────────────────────────────────────────────────────────────────────────────

/// The loupe (see `docs/PRODUCT.md`). It stays put until grabbed; while dragged it eases after
/// the pointer (`loupe::Follow`), and each step asks the render thread to draw it again from
/// the cached output (`Message::Loupe`), which places it inside the photo.
#[derive(Default)]
struct LoupeState {
    on: bool,
    zoom: LoupeZoom,
    /// Where it looks, easing towards the pointer: logical pixels in the viewer.
    follow: Option<loupe::Follow>,
    /// The pointer, while it is over the photo (Z puts the loupe there).
    pointer: Option<(f64, f64)>,
    /// While it is dragged: its focus less the pointer, as when it was grabbed.
    grab: Option<(f64, f64)>,
    timer: slint::Timer,
    last_tick: Option<Instant>,
    /// Wheel movement not yet turned into zoom steps.
    wheel: f64,
    /// When Z switched it on, until Z is released: a long press shows it only while held.
    held: Option<Instant>,
    /// Its side (logical px; `Loupe::SIZE` at first), resized from its edge and remembered.
    size: f64,
    /// While its edge is dragged: its side then, and the pointer's distance from its centre
    /// (the larger of the two axes) and that centre, as when the edge was grabbed.
    resize: Option<(f64, f64, (f64, f64))>,
}

fn wire_loupe_callbacks(app: &AppWindow, state: &Rc<RefCell<State>>) {
    let ui = |f: fn(&AppWindow, &mut State)| {
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            if let Some(app) = weak.upgrade() {
                f(&app, &mut state.borrow_mut());
            }
        }
    };
    app.on_loupe_toggle(ui(|app, s| {
        let on = !s.loupe.on;
        set_loupe_on(app, s, on);
    }));
    app.on_loupe_release({
        let state = state.clone();
        move || state.borrow_mut().loupe.grab = None
    });
    app.on_pointer_left({
        let (state, weak) = (state.clone(), app.as_weak());
        move || {
            let mut s = state.borrow_mut();
            s.loupe.pointer = None;
            if let Some(app) = weak.upgrade() {
                app.set_brush_shown(false);
            }
        }
    });
    app.on_loupe_pointer({
        let (state, weak) = (state.clone(), app.as_weak());
        move |x, y| {
            let mut s = state.borrow_mut();
            s.loupe.pointer = Some((x as f64, y as f64));
            if let Some(app) = weak.upgrade()
                && app.get_draw_mode() == 2
            {
                update_brush(&app, &s);
            }
        }
    });
    app.on_loupe_grab({
        let state = state.clone();
        move |x, y| {
            let mut s = state.borrow_mut();
            if let (true, Some(f)) = (s.loupe.on, s.loupe.follow) {
                s.loupe.grab = Some((f.target.0 - x as f64, f.target.1 - y as f64));
            }
        }
    });
    app.on_loupe_drag({
        let (state, weak) = (state.clone(), app.as_weak());
        move |x, y| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some(offset) = s.loupe.grab else { return };
            // Its focus stays on the photo (the loupe itself stops at the edges).
            let (rx, ry) = (app.get_rect_x() as f64, app.get_rect_y() as f64);
            let (rw, rh) = (app.get_rect_w() as f64, app.get_rect_h() as f64);
            let target = (
                (x as f64 + offset.0).clamp(rx, rx + rw),
                (y as f64 + offset.1).clamp(ry, ry + rh),
            );
            match &mut s.loupe.follow {
                Some(f) => f.target = target,
                None => s.loupe.follow = Some(loupe::Follow::at(target)),
            }
            if !s.loupe.timer.running() {
                s.loupe.last_tick = Some(Instant::now());
                s.loupe
                    .timer
                    .start(slint::TimerMode::Repeated, LOUPE_TICK, loupe_tick);
            }
        }
    });
    // Its edge dragged: the square grows or shrinks round its centre, as far as the pointer
    // moves from it (the larger axis: it stays square), in 4 px steps (each a new texture).
    app.on_loupe_resize_start({
        let (state, app) = (state.clone(), app.as_weak());
        move |x, y| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let half = app.get_loupe_frame_size() as f64 / 2.0;
            let centre = (
                app.get_loupe_frame_x() as f64 + half,
                app.get_loupe_frame_y() as f64 + half,
            );
            let reach = (x as f64 - centre.0).abs().max((y as f64 - centre.1).abs());
            s.loupe.resize = Some((s.loupe.size, reach, centre));
        }
    });
    app.on_loupe_resize({
        let (state, app) = (state.clone(), app.as_weak());
        move |x, y| {
            let Some(app) = app.upgrade() else { return };
            let mut s = state.borrow_mut();
            let Some((size, reach, centre)) = s.loupe.resize else {
                return;
            };
            let now = (x as f64 - centre.0).abs().max((y as f64 - centre.1).abs());
            let size = ((size + 2.0 * (now - reach)) / 4.0).round() * 4.0;
            let size = size.clamp(Loupe::MIN_SIZE, Loupe::MAX_SIZE);
            if size != s.loupe.size {
                s.loupe.size = size;
                send_loupe(&app, &s);
            }
        }
    });
    app.on_loupe_resize_end({
        let state = state.clone();
        move || {
            let mut s = state.borrow_mut();
            if s.loupe.resize.take().is_some() {
                save_setting(s.settings_file.as_deref(), "loupe_size", s.loupe.size);
            }
        }
    });
    app.on_loupe_wheel({
        let (state, weak) = (state.clone(), app.as_weak());
        move |delta| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            let delta = delta as f64;
            if s.loupe.wheel * delta < 0.0 {
                s.loupe.wheel = 0.0; // Changed direction.
            }
            s.loupe.wheel += delta;
            let notches = (s.loupe.wheel / WHEEL_NOTCH).trunc();
            if notches != 0.0 {
                s.loupe.wheel -= notches * WHEEL_NOTCH;
                let zoom = s.loupe.zoom.step(notches as i32);
                set_loupe_zoom(&app, &mut s, zoom);
            }
        }
    });
    app.on_loupe_key({
        let (state, weak) = (state.clone(), app.as_weak());
        move |pressed| {
            let Some(app) = weak.upgrade() else { return };
            let mut s = state.borrow_mut();
            if pressed {
                let on = !s.loupe.on;
                set_loupe_on(&app, &mut s, on);
                if on {
                    s.loupe.held = Some(Instant::now());
                }
            } else if let Some(since) = s.loupe.held.take()
                && since.elapsed() >= LOUPE_HOLD
            {
                set_loupe_on(&app, &mut s, false);
            }
        }
    });
}

/// The loupe for the render thread, in display pixels, if it is on.
fn loupe_request(app: &AppWindow, s: &State) -> Option<Loupe> {
    if !s.loupe.on {
        return None;
    }
    let pos = s.loupe.follow?.pos;
    let sf = app.window().scale_factor() as f64;
    Some(Loupe {
        focus: (pos.0 * sf, pos.1 * sf),
        scale: sf,
        zoom: s.loupe.zoom,
        size: s.loupe.size,
    })
}

/// Draws the loupe again (it moved or changed), without rendering the photo.
fn send_loupe(app: &AppWindow, s: &State) {
    if let Some(photo) = s.photo {
        s.render.send(Message::Loupe {
            photo: photo.0,
            loupe: loupe_request(app, s),
        });
    }
}

fn set_loupe_on(app: &AppWindow, s: &mut State, on: bool) {
    if s.loupe.on == on {
        return;
    }
    s.loupe.on = on;
    app.set_loupe_on(on);
    if on {
        // Right under the pointer if it is over the photo; else where it was; else the middle.
        let middle = (
            (app.get_rect_x() + app.get_rect_w() / 2.0) as f64,
            (app.get_rect_y() + app.get_rect_h() / 2.0) as f64,
        );
        let start = s
            .loupe
            .pointer
            .or(s.loupe.follow.map(|f| f.target))
            .unwrap_or(middle);
        s.loupe.follow = Some(loupe::Follow::at(start));
        app.set_loupe_label(s.loupe.zoom.label().into());
    } else {
        s.loupe.timer.stop();
        s.loupe.held = None;
        s.loupe.grab = None;
        app.set_loupe_shown(false);
    }
    send_loupe(app, s);
}

fn set_loupe_zoom(app: &AppWindow, s: &mut State, zoom: LoupeZoom) {
    if zoom != s.loupe.zoom {
        s.loupe.zoom = zoom;
        app.set_loupe_label(zoom.label().into());
        send_loupe(app, s);
    }
}

/// One step of the loupe catching up with the pointer.
fn loupe_tick() {
    with_ui(|app, s| {
        let now = Instant::now();
        let dt = s
            .loupe
            .last_tick
            .map_or(0.0, |t| (now - t).as_secs_f64())
            .min(0.1);
        s.loupe.last_tick = Some(now);
        let arrived = match (&mut s.loupe.follow, s.loupe.on) {
            (Some(f), true) => f.step(dt),
            _ => true,
        };
        if arrived {
            s.loupe.timer.stop();
        }
        send_loupe(app, s);
    });
}

/// Puts a freshly drawn loupe on screen (and imports its texture, if new).
fn show_loupe(
    app: &AppWindow,
    s: &mut State,
    texture: Option<wgpu::Texture>,
    placement: LoupePlacement,
) {
    if let Some(texture) = texture {
        match slint::Image::try_from(texture) {
            Ok(image) => app.set_loupe(image),
            Err(e) => {
                eprintln!("[graft] cannot import the loupe texture into Slint: {e}");
                return;
            }
        }
    }
    let Some(loupe) = loupe_request(app, s) else {
        return; // Switched off since.
    };
    // Display pixels are the viewer texture's, which starts on a whole physical pixel.
    let sf = app.window().scale_factor() as f64;
    let origin = (
        (app.get_viewer_x() as f64 * sf).round(),
        (app.get_viewer_y() as f64 * sf).round(),
    );
    let logical = |v: f64| (v / sf) as f32;
    app.set_loupe_x(logical(origin.0 + placement.texture.0));
    app.set_loupe_y(logical(origin.1 + placement.texture.1));
    app.set_loupe_size(logical(loupe.texture_size() as f64));
    app.set_loupe_frame_x(logical(origin.0 + placement.frame.0));
    app.set_loupe_frame_y(logical(origin.1 + placement.frame.1));
    app.set_loupe_frame_size(logical(loupe.side()));
    app.set_loupe_label(placement.zoom.label().into());
    app.set_loupe_shown(true);
    app.window().request_redraw();
}

/// Events from the render thread (run on the UI thread).
fn on_render_event(event: Event) {
    with_ui(|app, s| match event {
        Event::Frame(frame) => show_frame(app, s, frame),
        Event::Loupe {
            photo,
            texture,
            placement,
        } => {
            if s.photo.map(|p| p.0) == Some(photo) {
                show_loupe(app, s, texture, placement);
            }
        }
        Event::Loaded {
            photo,
            working,
            lens,
        } => {
            println!(
                "[graft] loaded photo {photo}: working image {}x{} = {:.1} MP, lens profile: {}",
                working.0,
                working.1,
                working.0 as f64 * working.1 as f64 / 1e6,
                lens.as_deref().unwrap_or("none")
            );
            s.lens_profiles.insert(PhotoId(photo), lens);
            s.working.insert(PhotoId(photo), working);
            if s.photo == Some(PhotoId(photo)) {
                refresh_nodes(app, s);
                presets_ui::photo_loaded(s);
            }
            // Its size is known now: two side by side line up.
            compare::request_other(app, s);
        }
        Event::Thumb {
            photo,
            key,
            width,
            height,
            rgba,
        } => presets_ui::thumb_ready(s, photo, &key, (width, height), &rgba),
        Event::ViewHistogram { photo, counts } => {
            if s.photo.map(|p| p.0) == Some(photo) {
                show_histogram(app, &counts);
            }
            compare::keep_histogram(s, PhotoId(photo), Rc::new(counts));
        }
        Event::Sample {
            photo,
            node,
            colour,
        } => {
            if s.photo.map(|p| p.0) == Some(photo) {
                let (temperature, tint) = graft_render::maths::neutral_balance(colour);
                s.canvas.tool = None;
                set_params(
                    app,
                    s,
                    node,
                    vec![("temperature", temperature.into()), ("tint", tint.into())],
                );
            }
        }
        Event::Histogram { photo, node, bins } => {
            s.histograms.insert((photo, node), bins);
            if s.photo.map(|p| p.0) == Some(photo) {
                refresh_nodes(app, s);
            }
        }
        Event::Exported { path, result } => {
            let text = match (&result, s.batch) {
                (_, Some((done, total))) => {
                    let done = done + 1;
                    s.batch = (done < total).then_some((done, total));
                    match &result {
                        Err(e) => format!("Export failed: {} ({e})", file_name(&path)),
                        Ok(_) if done < total => format!("Exported {done} of {total}…"),
                        Ok(_) => format!("Exported {total} photos"),
                    }
                }
                (Ok((w, h)), None) => format!("Exported {} ({w} × {h})", file_name(&path)),
                (Err(e), None) => format!("Export failed: {e}"),
            };
            show_message(app, s, text);
        }
    });
}

/// The viewed image's histogram, and whether its clipping buttons have something to show.
fn show_histogram(app: &AppWindow, counts: &graft_render::ViewCounts) {
    app.set_histogram(ui_model::view_histogram(&counts.channels));
    app.set_clipped_highlights(counts.highlights > 0);
    app.set_clipped_shadows(counts.shadows > 0);
}

fn show_frame(app: &AppWindow, s: &mut State, frame: Frame) {
    let id = PhotoId(frame.photo);
    let image = match frame.texture.map(slint::Image::try_from).transpose() {
        Ok(image) => image,
        Err(e) => {
            eprintln!("[graft] cannot import display texture into Slint: {e}");
            return;
        }
    };
    let output = frame.info.output_size;
    let (size, transform) = (frame.display_size, frame.transform);
    if !compare::keep_frame(s, id, image.clone(), size, transform, output) {
        return; // A frame of the previous photo.
    }
    if s.photo != Some(id) {
        compare::show_other(app, s);
        app.window().request_redraw();
        return;
    }
    if let Some(image) = image {
        app.set_photo(image);
    }
    if let Some(placement) = frame.info.loupe {
        show_loupe(app, s, frame.loupe, placement);
    }
    place(app, s, size, transform, output);
    if frame.info.quality == Quality::Proxy {
        bench::note_drag_render(frame.info.level, frame.info.rendered_size);
    }
    s.last_info = Some(frame.info);
    // Usually the frame that claimed this submission has already been drawn; if not (or
    // for the full-resolution follow-up), draw again.
    app.window().request_redraw();
}

/// Where the open photo is in the viewer, as last drawn: a texture of `size` showing its output
/// (of size `output`) through `transform`. And what is drawn over it.
fn place(
    app: &AppWindow,
    s: &mut State,
    size: (u32, u32),
    transform: ViewTransform,
    output: (u32, u32),
) {
    // The texture covers the viewer area at whole physical pixels, so Slint draws it 1:1.
    let sf = app.window().scale_factor();
    let x = (app.get_viewer_x() * sf).round();
    let y = (app.get_viewer_y() * sf).round();
    app.set_photo_x(x / sf);
    app.set_photo_y(y / sf);
    app.set_photo_width(size.0 as f32 / sf);
    app.set_photo_height(size.1 as f32 / sf);
    let viewport = Viewport {
        viewer: size,
        ..s.viewport
    };
    let (rx, ry, rw, rh) = viewport.photo_rect(&transform, output);
    app.set_rect_x(rx as f32 / sf);
    app.set_rect_y(ry as f32 / sf);
    app.set_rect_w(rw as f32 / sf);
    app.set_rect_h(rh as f32 / sf);
    // The whole image (beyond the viewer while zoomed in): where the guides go.
    let t = &transform;
    app.set_image_x((-t.origin.0 * t.scale.0) as f32 / sf);
    app.set_image_y((-t.origin.1 * t.scale.1) as f32 / sf);
    app.set_image_w((output.0 as f64 * t.scale.0) as f32 / sf);
    app.set_image_h((output.1 as f64 * t.scale.1) as f32 / sf);
    app.set_zoomed(matches!(s.zoom, Zoom::At { .. }));
    app.set_show_placeholder(false);
    s.shown = Some((transform, output));
    update_status(app, s);
    update_guides(app, s);
    update_crop(app, s);
    update_draw(app, s);
}

/// Events from the decode and thumbnail threads (run on the UI thread).
fn on_load_event(event: LoadEvent) {
    with_ui(|app, s| match event {
        LoadEvent::Thumbnail { photo, image } => {
            let id = PhotoId(photo);
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                image.as_raw(),
                image.width(),
                image.height(),
            );
            let thumb = slint::Image::from_rgba8(buffer);
            s.thumbs.insert(id, thumb.clone());
            if s.photo == Some(id) {
                app.set_placeholder(thumb.clone());
            }
            if s.browse.quick == Some(id) && app.get_quick_image().size().width == 0 {
                app.set_quick_image(thumb.clone());
            }
            photos::set_thumb(s, id, &thumb);
        }
        LoadEvent::Preview { photo, image } => {
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                image.as_raw(),
                image.width(),
                image.height(),
            );
            photos::on_preview(app, s, PhotoId(photo), slint::Image::from_rgba8(buffer));
        }
        LoadEvent::Decoded {
            photo,
            start,
            millis,
        } => {
            println!("[graft] decoded photo {photo} in {millis:.0} ms");
            if let Some(ev) = start {
                println!("[graft] photo {photo} starts at {ev:+.2} EV");
                set_raw_start(app, s, PhotoId(photo), ev);
            }
        }
        LoadEvent::Failed { photo, message } => {
            compare::failed(s, PhotoId(photo));
            if s.photo.map(|p| p.0) == Some(photo)
                || compare::letter(s.compare.pair, PhotoId(photo)) != 0
            {
                show_message(app, s, format!("Can't open {message}"));
            }
        }
    });
}

fn viewer_physical(app: &AppWindow) -> (u32, u32) {
    let sf = app.window().scale_factor();
    (
        (app.get_viewer_width() * sf).floor().max(0.0) as u32,
        (app.get_viewer_height() * sf).floor().max(0.0) as u32,
    )
}

// ── Bench and snapshots ─────────────────────────────────────────────────────────────────

/// Development aid (snapshots): `GRAFT_SNAPSHOT_NODE="Exposure;whites=-12;fold=Tone"` opens the
/// first node of the main column with that name (as a click on it would; `+Grade` adds one at
/// the column's end first and opens that), then, in order, sets its settings (as a slider
/// would), folds its sections (by title), names it (`name=Sky darken`), gives it a new mask
/// (`mask=Linear Gradient`) and names that (`maskname=Sky grad`), starts a branch from it
/// (`branch=Grain`, its first node; `branch=Grain/open` opens that, the view gliding to it),
/// views it (`view`), or scrolls the node area (`scroll=120`: px down), through the same
/// callbacks as the UI. Several nodes:
/// `|` between them (the last stays open); `panel=440` alone makes the node area that wide,
/// `zoom=0.45` alone zooms the node canvas (as Ctrl and the wheel would, from its home),
/// `strip=2` clicks the strip's third photo (`strip=2,1` with Ctrl, `strip=2,2` with Shift),
/// `photo=100` (or 200) zooms the photo, `wheel=x,y,-120` turns the wheel over the photo there
/// (logical px in the viewer; negative zooms out), `pan=-180,0` moves the node canvas (once any
/// glide is over). `focus` opens the node's mask (as a click on its
/// badge); `ghost` starts an empty branch from the node; `addmenu` opens the ⊕ menu at the end
/// of the node's column (its branch's, after `branch=`); `above=Grain` inserts a Grain above it
/// (as the ⊕ between them would), `then=Film` adds a Film after it (at the end of its column),
/// `switch` adds a Switch between its branch (`branch=`) and the main column: the settings after
/// any of these, and after `branch=`, go to the node added. Alone: `tab=1` clicks the tab of
/// column 1 (out of view), `press=Delete` (or `Escape`) is that key, `undo` and `redo` are
/// Ctrl+Z and Ctrl+Y, `selectall`, `copy` and `paste` are Ctrl+A, C and V (`press=Tab` opens the
/// drawer), `remove` is Delete with no node selected, `pointer=-6,655` moves the
/// pointer there (logical px; x < 0 from the right edge; `click=` clicks there, `rightclick=`
/// with the right button; `drag=x0,y0,x1,y1` drags from one to the other; `hold=` too, but
/// keeps the button down: `pointer=` drags on, `release=x,y` lets go), `down=Alt` and `up=Alt`
/// press and let go of a key (`down=f`), `paper=0` turns the workspace's
/// paper off, `about` shows the About box, `background=3` gives the viewer a white background
/// (`Backgrounds` in common.slint has the others), and
/// `after=300` does the rest 300 ms later.
fn node_script(script: &str) {
    let mut parts = script.split('|');
    while let Some(part) = parts.next() {
        if let Some(ms) = part.strip_prefix("after=") {
            // The rest later (as clicks a moment apart would be).
            let rest: Vec<&str> = parts.collect();
            let rest = rest.join("|");
            match ms.parse::<u64>() {
                Ok(ms) => slint::Timer::single_shot(Duration::from_millis(ms), move || {
                    node_script(&rest);
                }),
                Err(_) => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
            return;
        } else if let Some(px) = part.strip_prefix("panel=") {
            match (px.parse::<f32>(), app_handle()) {
                (Ok(px), Some(app)) => app.set_node_column_width(px),
                _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
        } else if let Some(k) = part.strip_prefix("zoom=") {
            match k.parse::<f32>() {
                // Once any glide is over.
                Ok(k) => slint::Timer::single_shot(Duration::from_millis(300), move || {
                    if let Some(app) = app_handle() {
                        app.global::<Theme>().set_k(k);
                        app.set_canvas_dx(0.0);
                        app.set_canvas_dy(0.0);
                    }
                }),
                _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
        } else if let Some(at) = part.strip_prefix("wheel=") {
            let v: Vec<f32> = at.split(',').filter_map(|v| v.parse().ok()).collect();
            match (v.as_slice(), app_handle()) {
                ([x, y, delta], Some(app)) => app.invoke_viewer_scroll(*x, *y, *delta),
                _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
        } else if let Some(by) = part.strip_prefix("pan=") {
            let v: Vec<f32> = by.split(',').filter_map(|v| v.parse().ok()).collect();
            match v.as_slice() {
                &[dx, dy] => slint::Timer::single_shot(Duration::from_millis(350), move || {
                    if let Some(app) = app_handle() {
                        app.set_canvas_dx(dx);
                        app.set_canvas_dy(dy);
                    }
                }),
                _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
        } else if let Some(zoom) = part.strip_prefix("photo=") {
            match (zoom, app_handle()) {
                ("100", Some(app)) => app.invoke_zoom_to(1),
                ("200", Some(app)) => app.invoke_zoom_to(2),
                _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
        } else if let Some(at) = part.strip_prefix("strip=") {
            let v: Vec<i32> = at.split(',').filter_map(|v| v.parse().ok()).collect();
            let mut id = None;
            with_ui(|_, s| {
                id = v
                    .first()
                    .and_then(|i| s.browse.list.get(*i as usize).copied())
            });
            match (id, app_handle()) {
                (Some(id), Some(app)) => {
                    app.invoke_select_photo(id.0 as i32, v.get(1).copied().unwrap_or(0));
                }
                _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
        } else if let Some(i) = part.strip_prefix("tab=") {
            // Column `i`'s tab clicked, once any glide is over.
            match i.parse::<usize>() {
                Ok(i) => slint::Timer::single_shot(Duration::from_millis(300), move || {
                    if let Some(app) = app_handle()
                        && let Some(c) = app.get_columns().row_data(i)
                    {
                        app.invoke_glide_to_column(c.x0, c.x1, c.y0, c.h0);
                        app.invoke_column_shown(i as i32);
                    }
                }),
                _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
        } else if let Some((step, key)) = part
            .split_once('=')
            .filter(|(step, _)| ["press", "down", "up"].contains(step))
        {
            use slint::platform::{Key, WindowEvent};
            let text: slint::SharedString = match key {
                "Delete" => Key::Delete.into(),
                "Escape" => Key::Escape.into(),
                "Left" => Key::LeftArrow.into(),
                "Right" => Key::RightArrow.into(),
                "Tab" => Key::Tab.into(),
                "Alt" => Key::Alt.into(),
                "Shift" => Key::Shift.into(),
                _ => key.into(),
            };
            if let Some(app) = app_handle() {
                if step != "up" {
                    app.window()
                        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                }
                if step != "down" {
                    app.window()
                        .dispatch_event(WindowEvent::KeyReleased { text });
                }
            }
        } else if let Some((step, at)) = part
            .split_once('=')
            .filter(|(step, _)| ["drag", "hold"].contains(step))
        {
            // A left drag from (x0, y0) to (x1, y1), logical px, in a few steps; `hold`: the
            // button still down at its end.
            let v: Vec<f32> = at.split(',').filter_map(|v| v.parse().ok()).collect();
            match (v.as_slice(), app_handle()) {
                (&[x0, y0, x1, y1], Some(app)) => {
                    use slint::platform::{PointerEventButton, WindowEvent};
                    let (x0, x1) = (from_right(&app, x0), from_right(&app, x1));
                    let at = |t: f32| {
                        slint::LogicalPosition::new(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t)
                    };
                    let button = PointerEventButton::Left;
                    let w = app.window();
                    w.dispatch_event(WindowEvent::PointerMoved { position: at(0.0) });
                    w.dispatch_event(WindowEvent::PointerPressed {
                        position: at(0.0),
                        button,
                    });
                    for i in 1..=8 {
                        w.dispatch_event(WindowEvent::PointerMoved {
                            position: at(i as f32 / 8.0),
                        });
                    }
                    if step == "drag" {
                        w.dispatch_event(WindowEvent::PointerReleased {
                            position: at(1.0),
                            button,
                        });
                    }
                }
                _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
        } else if let Some((step, at)) = part
            .split_once('=')
            .filter(|(step, _)| ["pointer", "click", "rightclick", "release"].contains(step))
        {
            // The pointer moved to (x, y), logical px (x < 0: from the right edge); `click`: and
            // a left click there (`rightclick`: a right one); `release`: a held button let go.
            let xy: Vec<f32> = at.split(',').filter_map(|v| v.parse().ok()).collect();
            match (xy.as_slice(), app_handle()) {
                ([x, y], Some(app)) => {
                    use slint::platform::{PointerEventButton, WindowEvent};
                    let position = slint::LogicalPosition::new(from_right(&app, *x), *y);
                    app.window()
                        .dispatch_event(WindowEvent::PointerMoved { position });
                    if step != "pointer" {
                        let button = match step {
                            "rightclick" => PointerEventButton::Right,
                            _ => PointerEventButton::Left,
                        };
                        if step != "release" {
                            app.window()
                                .dispatch_event(WindowEvent::PointerPressed { position, button });
                        }
                        app.window()
                            .dispatch_event(WindowEvent::PointerReleased { position, button });
                    }
                }
                _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
        } else if let Some(on) = part.strip_prefix("paper=") {
            // View › Paper texture (not remembered: snapshots have no settings).
            match (on, app_handle()) {
                ("0" | "1", Some(app)) => app.set_paper_on(on == "1"),
                _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
        } else if let Some(choice) = part.strip_prefix("background=") {
            // The viewer's background: 0 the workspace's, 1 mid grey, 2 black.
            match (choice.parse::<i32>(), app_handle()) {
                (Ok(c @ 0..=5), Some(app)) => app.set_viewer_background(c),
                _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part}?"),
            }
        } else if part == "about" {
            // Help › About Graft….
            if let Some(app) = app_handle() {
                app.invoke_show_about();
            }
        } else if part == "picker" || part == "savebox" {
            // The Preset card's picker; its "+ Save as preset…".
            if let Some(app) = app_handle() {
                if part == "picker" {
                    let top = app.get_canvas_y() + 44.0 * app.global::<Theme>().get_k() + 4.0;
                    app.invoke_open_whole_picker(top);
                } else {
                    app.invoke_picker_save();
                }
            }
        } else if let Some((step, value)) = part
            .split_once('=')
            .filter(|(step, _)| ["hover", "choose", "star", "search", "group"].contains(step))
        {
            // In the open picker: the pointer onto preset `value`'s row, a click on it, its
            // star; a search; group `value` folded or opened.
            let Some(app) = app_handle() else { continue };
            match step {
                "hover" => {
                    let mut at = None;
                    with_ui(|app, s| at = presets_ui::row_at(app, s, value));
                    match at {
                        Some((x, y)) => {
                            let position = slint::LogicalPosition::new(x, y);
                            app.window().dispatch_event(
                                slint::platform::WindowEvent::PointerMoved { position },
                            );
                        }
                        None => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {part} (no such row)"),
                    }
                }
                "choose" => app.invoke_picker_choose(value.into()),
                "star" => app.invoke_picker_star(value.into(), true),
                "group" => app.invoke_picker_toggle_group(value.into()),
                _ => {
                    app.set_picker_search(value.into());
                    app.invoke_picker_search_edited(value.into());
                }
            }
        } else if ["undo", "redo", "remove", "selectall", "copy", "paste"].contains(&part) {
            if let Some(app) = app_handle() {
                match part {
                    "undo" => app.invoke_undo(),
                    "redo" => app.invoke_redo(),
                    "selectall" => app.invoke_select_all_nodes(),
                    "copy" => app.invoke_copy_settings(),
                    "paste" => app.invoke_paste_settings(),
                    _ => app.invoke_remove_photo(),
                }
            }
        } else {
            node_steps(part);
        }
    }
}

/// `x`, logical px; negative: from the window's right edge.
fn from_right(app: &AppWindow, x: f32) -> f32 {
    if x < 0.0 {
        let window = app.window();
        window.size().to_logical(window.scale_factor()).width + x
    } else {
        x
    }
}

fn node_steps(script: &str) {
    let mut steps = script.split(';');
    let first = steps.next().unwrap_or_default();
    let name = first.trim_start_matches('+');
    let added = first.starts_with('+');
    if added {
        let kind = NodeKind::ADDABLE
            .iter()
            .position(|k| k.spec().label == name);
        let mut end = None;
        with_ui(|_, s| {
            end = current_doc(s).and_then(|d| d.graph().chain_order().last().map(|n| n.id));
        });
        if let (Some(kind), Some(app)) = (kind, app_handle()) {
            app.invoke_add_node(0, end.map_or(-1, |n| n.0 as i32), kind as i32);
        }
    }
    let (mut found, mut open) = (None, false);
    with_ui(|_, s| {
        found = current_doc(s).and_then(|d| {
            let order = d.graph().chain_order();
            let node = if added {
                order.last().filter(|n| n.kind.spec().label == name)
            } else {
                order.iter().find(|n| n.kind.spec().label == name)
            };
            node.map(|n| (n.id, n.kind))
        });
        open = found.is_some_and(|(id, _)| s.canvas.expanded == Some(id));
    });
    let (Some((id, kind)), Some(app)) = (found, app_handle()) else {
        eprintln!("[graft] GRAFT_SNAPSHOT_NODE: no {name} node");
        return;
    };
    // (A click on the open node would close it.)
    if !open {
        app.invoke_select(id.0 as i32, false);
    }
    let mut mask = None;
    // What later settings go to: the node, or a node added since (`above=`, `switch`).
    let (mut target, mut branch_top) = (id, None);
    let opened = || {
        let mut open = None;
        with_ui(|_, s| open = s.canvas.expanded);
        open
    };
    for step in steps {
        match step.split_once('=') {
            // Inserted above the node, as the ⊕ on the seam over it does.
            Some(("above", label)) => {
                let Some(i) = NodeKind::ADDABLE
                    .iter()
                    .position(|k| k.spec().label == label)
                else {
                    eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {step}?");
                    continue;
                };
                app.invoke_add_node(1, id.0 as i32, i as i32);
                target = opened().unwrap_or(target);
            }
            Some(("fold", title)) => {
                app.invoke_fold_section(ui_model::fold_key(kind, title).into());
            }
            Some(("name", name)) => app.invoke_rename_node(id.0 as i32, name.into()),
            Some(("mask", label)) => {
                let Some(&mask_kind) = NodeKind::MASKS.iter().find(|k| k.spec().label == label)
                else {
                    eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {step}?");
                    continue;
                };
                with_ui(|app, s| {
                    mask = apply(
                        app,
                        s,
                        Command::AddMask {
                            id,
                            kind: mask_kind,
                        },
                    );
                });
            }
            Some(("branch", label)) => {
                let (label, open) = match label.strip_suffix("/open") {
                    Some(l) => (l, true),
                    None => (label, false),
                };
                let Some(&branch_kind) = NodeKind::ADDABLE.iter().find(|k| k.spec().label == label)
                else {
                    eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {step}?");
                    continue;
                };
                let mut top = None;
                with_ui(|app, s| {
                    top = apply(
                        app,
                        s,
                        Command::StartBranch {
                            from: Some(id),
                            kind: branch_kind,
                            params: Params::default(),
                        },
                    );
                });
                branch_top = top;
                target = top.unwrap_or(target);
                if let (true, Some(top)) = (open, top) {
                    app.invoke_select(top.0 as i32, false);
                }
            }
            // A node added at the end of the column the settings go to, as its end's ⊕ would.
            Some(("then", label)) => {
                let Some(i) = NodeKind::ADDABLE
                    .iter()
                    .position(|k| k.spec().label == label)
                else {
                    eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {step}?");
                    continue;
                };
                let mut end = None;
                with_ui(|_, s| end = current_doc(s).map(|d| d.graph().column_end(target)));
                if let Some(end) = end {
                    app.invoke_add_node(0, end.0 as i32, i as i32);
                    target = opened().unwrap_or(target);
                }
            }
            // A Preset node of preset `id` added after it, as Add node › Preset… and a click
            // on the preset's row do.
            Some(("preset", preset)) => {
                app.invoke_add_preset_node(0, id.0 as i32, 300.0);
                app.invoke_picker_choose(preset.into());
                target = opened().unwrap_or(target);
            }
            Some(("maskname", name)) => match mask {
                Some(m) => app.invoke_rename_mask(m.0 as i32, name.into()),
                None => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {step} (no mask yet)"),
            },
            // Once the glide to the node is over.
            Some(("scroll", px)) => match px.parse::<f32>() {
                Ok(px) => slint::Timer::single_shot(Duration::from_millis(300), move || {
                    if let Some(app) = app_handle() {
                        app.set_canvas_dy(app.get_canvas_dy() - px);
                    }
                }),
                Err(_) => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {step}?"),
            },
            Some((key, value)) => match value.parse::<f32>() {
                Ok(v) => app.invoke_edit(target.0 as i32, key.into(), v),
                Err(_) => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {step}?"),
            },
            None if step == "view" => app.invoke_view(target.0 as i32),
            // A Switch (or a Blend) between the branch (from `branch=`, else the node's) and the
            // main column.
            None if step == "switch" || step == "merge" => {
                let top = branch_top.unwrap_or(id).0 as i32;
                app.invoke_merge_branch(top, false, step == "switch");
                target = opened().unwrap_or(target);
            }
            // An empty branch from it.
            None if step == "ghost" => app.invoke_branch(id.0 as i32, false),
            // Its Preset box clicked (a Preset node, open): the picker under it. Add node ›
            // Preset… after it.
            None if step == "picker" || step == "addpreset" => {
                let mut card = None;
                with_ui(|app, s| {
                    let k = app.global::<Theme>().get_k();
                    let open = s.canvas.expanded.unwrap_or(target);
                    card = app
                        .get_cards()
                        .iter()
                        .find(|c| c.id == open.0 as i32)
                        .map(|c| (c.id, app.get_canvas_y() + (c.y + c.h) * k + 6.0));
                });
                match (card, step) {
                    (Some((c, y)), "picker") => app.invoke_open_node_picker(c, y),
                    (Some((c, y)), _) => app.invoke_add_preset_node(0, c, y),
                    _ => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {step} (no card)"),
                }
            }
            // The ⊕ menu at the end of its column (its branch's, after `branch=`), opened near
            // the window's middle.
            None if step == "addmenu" => {
                let at = branch_top.unwrap_or(id);
                let mut end = None;
                with_ui(|_, s| {
                    end = current_doc(s).map(|d| {
                        let graph = d.graph();
                        let end = graph.column_end(at);
                        let branch = graph.node(graph.column_top(at)).is_some_and(|n| n.branch);
                        (end, branch)
                    });
                });
                if let Some((end, branch)) = end {
                    let e = end.0 as i32;
                    app.invoke_open_add_menu(0, e, e, branch, false, 760.0, 240.0);
                }
            }
            None if step == "focus" => {
                let mut root = mask;
                with_ui(|_, s| {
                    root = root.or_else(|| {
                        current_doc(s).and_then(|d| d.graph().node(id)?.masks.first().copied())
                    });
                });
                match root {
                    Some(r) => app.invoke_badge_clicked(id.0 as i32, r.0 as i32),
                    None => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {step} (no mask)"),
                }
            }
            None => eprintln!("[graft] GRAFT_SNAPSHOT_NODE: {step}?"),
        }
    }
}

fn start_bench(
    app: &AppWindow,
    state: &Rc<RefCell<State>>,
    probe: &Rc<RefCell<LatencyProbe>>,
    gpu_name: String,
) {
    let samples = probe.borrow().samples();
    let state = state.clone();
    bench::start(app.as_weak(), move |app| {
        let s = state.borrow();
        println!("\n=== slider-to-pixels latency (bench) ===\nGPU {gpu_name}");
        if let Some(info) = &s.last_info {
            let output = info.output_size;
            println!(
                "{} nodes, output {}x{}; while dragging: proxy level {} ({}x{}); viewer {:?}, scale factor {:.2}",
                current_doc(&s).map_or(0, |d| d.graph().nodes().len()),
                output.0,
                output.1,
                bench::drag_level(),
                bench::drag_size().0,
                bench::drag_size().1,
                s.viewport.viewer,
                app.window().scale_factor(),
            );
            println!(
                "last render: {:?} at level {}, {} nodes run, {} cached",
                info.quality, info.level, info.nodes_run, info.cache_hits
            );
        }
        let all = samples.lock().unwrap();
        for phase in bench::phase_names() {
            let measured = all.get(phase).map_or(0, |p| p.input_to_gpu_done.len());
            println!(
                "── {phase} ── {} pointer events dispatched, {measured} slider changes measured",
                bench::dispatched(phase)
            );
            match all.get(phase) {
                Some(p) => print!("{}", latency::report(p)),
                None => println!("  (no samples)"),
            }
        }
        if let Some(p) = all.get("interactive") {
            println!(
                "!! INVALID RUN: {} slider changes came from the real mouse during the bench",
                p.input_to_gpu_done.len()
            );
        }
        let _ = slint::quit_event_loop();
    });
}

/// Renders the window through Slint (including the engine texture) into a PNG.
fn save_snapshot(
    app: &AppWindow,
    path: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let pixels = app.window().take_snapshot()?;
    let image =
        image::RgbaImage::from_raw(pixels.width(), pixels.height(), pixels.as_bytes().to_vec())
            .ok_or("snapshot buffer has an unexpected size")?;
    image.save(path)?;
    Ok(())
}
