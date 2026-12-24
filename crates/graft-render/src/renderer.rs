//! The pull-based renderer: photo → nodes on the path to the viewed node → display texture.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use graft_core::{Graph, Node, NodeId, NodeKind, Shape, Value};
use wgpu::util::DeviceExt;

use crate::display::DisplayTransform;
use crate::film::{self, FilmNode};
use crate::kernel::{
    DISPLAY_FORMAT, Kernel, extent, f16_to_f32, level_size, level_view, pyramid_levels,
    sampler_entry, source_level, tex_entry, view, working_bytes, working_texture,
};
use crate::loupe::{Loupe, LoupePlacement};
use crate::maths::{LinearImage, MaskFilterOp, MaskPlan, MaskShape, MergeOp, node_uniform};
use crate::{Gpu, SourceImage};

/// How finely to render.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Quality {
    /// Every node runs on the source pyramid level nearest the viewer size (at least as large
    /// as the display). Used while dragging: cost no longer depends on the photo's size.
    Proxy,
    /// Every node runs at the full working resolution; the viewed output is then reduced for
    /// the viewer. Used on release, and for export.
    Full,
}

/// What one [`Renderer::render`] did.
#[derive(Clone, Debug)]
pub struct RenderInfo {
    pub submission: wgpu::SubmissionIndex,
    pub quality: Quality,
    /// Source pyramid level the nodes ran at (0 = full resolution).
    pub level: u32,
    /// Nodes whose kernel ran.
    pub nodes_run: u32,
    /// Outputs taken from the cache (nothing above one of them runs).
    pub cache_hits: u32,
    /// Stages inside nodes that ran rather than coming from the cache (Film's halation,
    /// negative, edge effects and bloom).
    pub stages_run: u32,
    /// Size of the viewed output at full resolution (what export would produce).
    pub output_size: (u32, u32),
    /// Size of the viewed output at this quality.
    pub rendered_size: (u32, u32),
    /// Where the loupe was drawn, if it is on.
    pub loupe: Option<LoupePlacement>,
}

/// GPU execution time of each part of one render (profiling must be on).
#[derive(Clone, Copy, Debug)]
pub struct GpuTimings {
    pub nodes_ms: f64,
    pub pyramid_ms: f64,
    pub display_ms: f64,
}

/// Where the viewed output appears in the display texture:
/// `display px = (output px − origin) × scale`, in physical pixels.
///
/// `output px` are pixels of the viewed output at full resolution (what export would produce),
/// so a transform stays valid across proxy and full renders.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewTransform {
    pub origin: (f64, f64),
    pub scale: (f64, f64),
}

impl ViewTransform {
    /// The whole output stretched onto a `display`-sized texture (no margins).
    pub fn stretch(output: (u32, u32), display: (u32, u32)) -> Self {
        ViewTransform {
            origin: (0.0, 0.0),
            scale: (
                display.0 as f64 / output.0 as f64,
                display.1 as f64 / output.1 as f64,
            ),
        }
    }
}

/// A display transform and its curve table on the GPU.
struct OutputSpace {
    transform: DisplayTransform,
    lut: wgpu::Buffer,
}

impl OutputSpace {
    fn new(device: &wgpu::Device, transform: DisplayTransform) -> Self {
        let lut = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("display curve"),
            contents: bytemuck::cast_slice(transform.lut.as_slice()),
            usage: wgpu::BufferUsages::STORAGE,
        });
        OutputSpace { transform, lut }
    }
}

/// Loupe-pass constants: see `shaders/loupe.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LoupeUniform {
    first: [f32; 2],
    step: [f32; 2],
    corner: [f32; 2],
    side: f32,
    radius: f32,
    scale: f32,
    cross_alpha: f32,
    cross_width: f32,
    _pad: f32,
    cross: [f32; 2],
    _pad2: [f32; 2],
    rows: [[f32; 4]; 3],
}

/// `mask_raster.wgsl`'s parameters.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct RasterUniform {
    size: [u32; 2],
    base: [u32; 2],
    count: u32,
    erase: u32,
    radius: f32,
    inner: f32,
    opacity: f32,
    half: f32,
    _pad: [f32; 2],
}

const RASTER_WGSL: &str = include_str!("../shaders/mask_raster.wgsl");

/// Bins of a histogram ([`Renderer::input_histogram`], [`ViewCounts`]).
pub const HISTOGRAM_BINS: usize = 64;
/// Where the channels' bins start in the histogram pass's buffer: after luminance's and the
/// clipped highlight and shadow counts.
const HISTOGRAM_CHANNELS: usize = HISTOGRAM_BINS + 2;
const HISTOGRAM_WORDS: usize = HISTOGRAM_CHANNELS + 3 * HISTOGRAM_BINS;

/// The viewed image's histogram (see [`Renderer::take_view_histogram`]).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewCounts {
    /// Red, green and blue (the working space's, as the clipping test's), each
    /// [`HISTOGRAM_BINS`] bins of value^(1/2.2).
    pub channels: [Vec<u32>; 3],
    /// Samples a screen shows as 255 in some channel, and as 0 in every channel (the clipping
    /// warning's test).
    pub highlights: u32,
    pub shadows: u32,
}
const MASK_OPS_WGSL: &str = include_str!("../shaders/mask_ops.wgsl");

/// `Params` of `shaders/mask_ops.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct MaskOpUniform {
    src_size: [u32; 2],
    dst_size: [u32; 2],
    dir: [i32; 2],
    reach: f32,
    grow: u32,
    sigma: f32,
    radius: i32,
    op: u32,
    mix: f32,
}

/// Mask buffers for evaluating mask trees (one u32 per pixel), reused from node to node.
#[derive(Default)]
struct MaskPool {
    buffers: Vec<(wgpu::Buffer, bool)>,
}

impl MaskPool {
    /// A free buffer of at least `pixels` values.
    fn take(&mut self, device: &wgpu::Device, pixels: u64) -> usize {
        let bytes = pixels.max(1) * 4;
        if let Some(i) = self
            .buffers
            .iter()
            .position(|(b, busy)| !busy && b.size() >= bytes)
        {
            self.buffers[i].1 = true;
            return i;
        }
        self.buffers.push((
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mask tree"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }),
            true,
        ));
        self.buffers.len() - 1
    }

    fn give(&mut self, i: usize) {
        self.buffers[i].1 = false;
    }

    fn get(&self, i: usize) -> wgpu::Buffer {
        self.buffers[i].0.clone()
    }
}

/// The crosshair's opacity at the strong zooms.
const CROSSHAIR_ALPHA: f32 = 0.35;

/// The mask overlay's tint, in the working space (linear Rec.2020): the masks' orange
/// (`#EBA45C`), and how much of it shows where the mask is whole.
const OVERLAY_TINT: ([f32; 3], f32) = ([0.648, 0.400, 0.142], 0.5);
/// Cache slots of the mask overlay (its mask's id, the level and this): apart from the mask's.
const OVERLAY_SLOT: u32 = 0xF0 << 8;

/// What the last render showed, for drawing the loupe again without rendering.
#[derive(Clone)]
struct LastView {
    viewed: Viewed,
    /// The viewed output's size at the quality rendered, and at full resolution.
    rendered: (u32, u32),
    output: (u32, u32),
    /// The pyramid level the display pass read (levels up to it exist).
    built: u32,
    transform: ViewTransform,
}

/// One end of the range, for [`Renderer::set_clipped_only`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clipped {
    Highlights,
    Shadows,
}

/// Display-pass constants: see `shaders/display.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DisplayUniform {
    origin: [f32; 2],
    step: [f32; 2],
    /// Working space → display primaries.
    rows: [[f32; 4]; 3],
    /// The clipping warning: highlights, shadows (0 or 1); only the clipped highlights (1) or
    /// the crushed shadows (2).
    clip: [u32; 4],
    /// The split compare's divider (display px; −1: none).
    split: [f32; 4],
    /// The photo inside its frame: left, top, right, bottom (texels of the level read).
    photo: [f32; 4],
}

struct Kernels {
    downsample: Kernel,
    display: Kernel,
    exposure: Kernel,
    contrast: Kernel,
    grain: Kernel,
    look: Kernel,
    /// Film's passes (`shaders/nodes/film.wgsl`, `shaders/film_blur.wgsl`).
    film: Kernel,
    film_bright: Kernel,
    film_negative: Kernel,
    film_scan: Kernel,
    film_blur: Kernel,
    film_spread: Kernel,
    border: Kernel,
    lens: Kernel,
    white_balance: Kernel,
    vibrance: Kernel,
    colour_mixer: Kernel,
    black_white: Kernel,
    colour_grading: Kernel,
    vignette: Kernel,
    sharpen: Kernel,
    burn: Kernel,
    crop: Kernel,
    transform: Kernel,
    label: Kernel,
    clarity: Kernel,
    noise: Kernel,
    tone_curve: Kernel,
    grade: Kernel,
    colour_correct: Kernel,
    reformat: Kernel,
    blend: Kernel,
    /// A level of a node input's pyramid (Clarity, Noise Reduction).
    node_pyramid: Kernel,
    /// A mask shown in grey (the eye on a mask node).
    mask_view: Kernel,
    /// The selected mask tinted over the viewed image (`shaders/mask_overlay.wgsl`).
    mask_overlay: Kernel,
    /// Drawn masks: clear, Bezier, paint (`shaders/mask_raster.wgsl`).
    raster_clear: Kernel,
    raster_bezier: Kernel,
    raster_paint: Kernel,
    /// Mask trees (`shaders/mask_ops.wgsl` and `nodes/mask_generate.wgsl`).
    mask_generate: Kernel,
    mask_invert: Kernel,
    mask_morph: Kernel,
    mask_gauss: Kernel,
    mask_down: Kernel,
    mask_up: Kernel,
    mask_merge: Kernel,
    /// The Tone Curve's histogram (`shaders/histogram.wgsl`).
    histogram: Kernel,
    loupe: Kernel,
}

impl Kernels {
    fn node(&self, kind: NodeKind) -> &Kernel {
        match kind {
            NodeKind::Lens => &self.lens,
            NodeKind::Exposure => &self.exposure,
            NodeKind::Contrast => &self.contrast,
            NodeKind::Grain => &self.grain,
            NodeKind::Look => &self.look,
            NodeKind::Film => &self.film,
            NodeKind::Border => &self.border,
            NodeKind::WhiteBalance => &self.white_balance,
            NodeKind::Vibrance => &self.vibrance,
            NodeKind::ColourMixer => &self.colour_mixer,
            NodeKind::BlackWhite => &self.black_white,
            NodeKind::ColourGrading => &self.colour_grading,
            NodeKind::Vignette => &self.vignette,
            NodeKind::Sharpen => &self.sharpen,
            NodeKind::Burn => &self.burn,
            NodeKind::Crop => &self.crop,
            NodeKind::Transform => &self.transform,
            NodeKind::Label => &self.label,
            NodeKind::Clarity => &self.clarity,
            NodeKind::NoiseReduction => &self.noise,
            NodeKind::ToneCurve => &self.tone_curve,
            NodeKind::Grade => &self.grade,
            NodeKind::ColourCorrect => &self.colour_correct,
            NodeKind::Reformat => &self.reformat,
            // A Switch is the Blend that shows the branch wholly (showing its column, it
            // passes through).
            NodeKind::Blend | NodeKind::Switch => &self.blend,
            // Never run: expanded before rendering (`Graph::expanded`).
            NodeKind::Preset => &self.blend,
            NodeKind::LinearMask
            | NodeKind::RadialMask
            | NodeKind::LuminanceMask
            | NodeKind::ColourRangeMask
            | NodeKind::BezierMask
            | NodeKind::PaintMask
            | NodeKind::MaskFilter
            | NodeKind::MaskMerge => &self.mask_view,
        }
    }
}

macro_rules! node_shader {
    ($file:literal) => {
        concat!(
            include_str!("../shaders/nodes/common.wgsl"),
            include_str!(concat!("../shaders/nodes/", $file))
        )
    };
    // With bicubic resampling (Lens, Crop).
    ($file:literal, resample) => {
        concat!(
            include_str!("../shaders/nodes/common.wgsl"),
            include_str!("../shaders/nodes/resample.wgsl"),
            include_str!(concat!("../shaders/nodes/", $file))
        )
    };
    // With the input's pyramid (Clarity, Noise Reduction).
    ($file:literal, pyramid) => {
        concat!(
            include_str!("../shaders/nodes/common.wgsl"),
            include_str!("../shaders/nodes/pyramid.wgsl"),
            include_str!(concat!("../shaders/nodes/", $file))
        )
    };
    // With the colour bands (Colour Mixer, Black & White).
    ($file:literal, bands) => {
        concat!(
            include_str!("../shaders/nodes/common.wgsl"),
            include_str!("../shaders/nodes/bands.wgsl"),
            include_str!(concat!("../shaders/nodes/", $file))
        )
    };
}

const FILM_WGSL: &str = node_shader!("film.wgsl");
const FILM_BLUR_WGSL: &str = include_str!("../shaders/film_blur.wgsl");

struct Profiler {
    query_set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    period_ns: f32,
}

const QUERY_COUNT: u32 = 6;

/// Levels 1.. of the viewed output, for reducing it to the viewer size.
struct Pyramid {
    texture: wgpu::Texture,
    /// Size of the image it reduces (its level 0, not stored here).
    base: (u32, u32),
    /// (viewed output key, levels built) of the current contents.
    built: Option<(u64, u32)>,
}

struct NodeStats {
    level: u32,
    nodes_run: u32,
    cache_hits: u32,
    rendered_size: (u32, u32),
}

/// A node's output at one pyramid level: its cache key, its size, and the same image's size at
/// full resolution.
#[derive(Clone, Copy)]
struct ImageInfo {
    key: u64,
    size: (u32, u32),
    full: (u32, u32),
}

/// One render's bookkeeping while encoding the graph (keyed by node; `None` is the photo).
#[derive(Default)]
struct EncodeCtx {
    infos: HashMap<Option<NodeId>, ImageInfo>,
    done: HashMap<Option<NodeId>, Viewed>,
    keep: HashSet<u64>,
    run: u32,
    hits: u32,
}

/// Its output is its input: turned off, a Blend or Switch with nothing merged in, settings
/// that change nothing.
fn passes_through(node: &Node) -> bool {
    crate::maths::passes_through(node)
}

/// The viewed image's brightness, counted with each render (`Renderer::take_view_histogram`):
/// the bins, where they are copied for reading, and that copy's state.
struct ViewHistogram {
    bins: wgpu::Buffer,
    read: wgpu::Buffer,
    /// 0: free, 1: copied, being mapped, 2: mapped, ready to read.
    state: Arc<AtomicU8>,
}

/// The output being viewed.
#[derive(Clone)]
enum Viewed {
    /// The photo itself, at a source pyramid level.
    Source { level: u32 },
    /// A node output (single level), with its cache key.
    Node { key: u64, texture: wgpu::Texture },
}

/// Node outputs by key, with an LRU byte budget and a small pool of free textures.
///
/// Each node keeps at most [`Cache::VERSIONS`] outputs per resolution. While a slider is
/// dragged every step produces a new key, so the oldest version's texture is handed straight to
/// the new result: a drag allocates nothing, while toggling a node off and on (two versions)
/// stays instant.
struct Cache {
    entries: HashMap<u64, Entry>,
    /// Keys per (node, source level), newest first.
    versions: HashMap<(NodeId, u32), VecDeque<u64>>,
    free: Vec<wgpu::Texture>,
    clock: u64,
    budget: u64,
}

struct Entry {
    texture: wgpu::Texture,
    slot: (NodeId, u32),
    last_used: u64,
}

fn texture_bytes(t: &wgpu::Texture) -> u64 {
    working_bytes((t.width(), t.height()), t.mip_level_count())
}

impl Cache {
    const VERSIONS: usize = 2;

    fn new(budget: u64) -> Self {
        Cache {
            entries: HashMap::new(),
            versions: HashMap::new(),
            free: Vec::new(),
            clock: 0,
            budget,
        }
    }

    fn get(&mut self, key: u64) -> Option<wgpu::Texture> {
        let entry = self.entries.get_mut(&key)?;
        entry.last_used = self.clock;
        Some(entry.texture.clone())
    }

    /// A texture for a new output of `slot`, retiring the slot's oldest version if it is full.
    fn texture(
        &mut self,
        device: &wgpu::Device,
        slot: (NodeId, u32),
        size: (u32, u32),
    ) -> wgpu::Texture {
        let versions = self.versions.entry(slot).or_default();
        while versions.len() >= Self::VERSIONS {
            let old = versions.pop_back().expect("non-empty");
            if let Some(entry) = self.entries.remove(&old) {
                self.free.push(entry.texture);
            }
        }
        match self
            .free
            .iter()
            .rposition(|t| (t.width(), t.height()) == size)
        {
            Some(i) => self.free.swap_remove(i),
            None => working_texture(device, "node output", size, 1),
        }
    }

    fn insert(&mut self, key: u64, slot: (NodeId, u32), texture: wgpu::Texture) {
        self.versions.entry(slot).or_default().push_front(key);
        self.entries.insert(
            key,
            Entry {
                texture,
                slot,
                last_used: self.clock,
            },
        );
    }

    fn bytes(&self) -> u64 {
        self.entries
            .values()
            .map(|e| texture_bytes(&e.texture))
            .sum()
    }

    /// Evicts least-recently-used entries not in `keep` until under budget; evicted textures
    /// go to the free pool, which is itself capped.
    fn trim(&mut self, keep: &HashSet<u64>) {
        let mut used = self.bytes();
        while used > self.budget {
            let Some((&key, _)) = self
                .entries
                .iter()
                .filter(|(k, _)| !keep.contains(k))
                .min_by_key(|(_, e)| e.last_used)
            else {
                break;
            };
            let entry = self.entries.remove(&key).expect("present");
            if let Some(v) = self.versions.get_mut(&entry.slot) {
                v.retain(|k| *k != key);
            }
            used -= texture_bytes(&entry.texture);
            self.free.push(entry.texture);
        }
        let mut free: u64 = self.free.iter().map(texture_bytes).sum();
        while !self.free.is_empty() && (free > self.budget / 4 || self.free.len() > 8) {
            free -= texture_bytes(&self.free.remove(0));
        }
        self.clock += 1;
    }
}

static NEXT_SOURCE: AtomicU64 = AtomicU64::new(1);

/// Renders a photo's graph on the GPU.
///
/// Every node output on the viewed path is cached under a hash of its settings and everything
/// upstream (plus the resolution), so changing a node re-runs only it and what is below it,
/// and switching the eye or toggling a node usually runs nothing but the display pass.
pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    kernels: Kernels,
    sampler: wgpu::Sampler,
    /// Linear working image with a full 2× box pyramid (the proxy levels).
    source: wgpu::Texture,
    source_size: (u32, u32),
    source_id: u64,
    cache: Cache,
    pyramid: Option<Pyramid>,
    display: Option<wgpu::Texture>,
    /// `None`: the whole output stretched onto the display texture.
    transform: Option<ViewTransform>,
    /// The screen's colour space (the viewer; export converts on the CPU, see graft-export).
    output: OutputSpace,
    /// The photo's lens profile, for the Lens node.
    profile: Option<graft_lens::Correction>,
    /// Drawn masks' raster (one u32 per pixel, grown as needed), and a placeholder bound
    /// where a node has no drawn mask.
    raster: Option<wgpu::Buffer>,
    no_raster: wgpu::Buffer,
    /// Mask trees' buffers.
    mask_pool: MaskPool,
    /// The cache key of the image the last histogram was counted on.
    histogram_key: Option<u64>,
    /// The viewed image's histogram (made on first use).
    view_histogram: Option<ViewHistogram>,
    /// The viewer's clipping warning: highlights, shadows (display pass only).
    clip_warning: [bool; 2],
    clipped_only: Option<Clipped>,
    /// The mask (a mask node) tinted over the viewed image (the viewer only).
    mask_overlay: Option<NodeId>,
    /// The split compare: the "before" graph shown left of the divider (display px).
    compare: Option<(Arc<Graph>, f32)>,
    /// A node input's pyramid (Clarity, Noise Reduction): levels 1.. as mips, reused.
    input_pyramid: Option<wgpu::Texture>,
    /// Film's working textures between its passes (reused), and a placeholder bound where a
    /// pass has nothing to read.
    film_pool: Vec<wgpu::Texture>,
    film_none: wgpu::Texture,
    /// Film stages run since the render started.
    stages_run: u32,
    /// The loupe, when it is on, and the texture it is drawn into (square plus shadow).
    loupe: Option<Loupe>,
    loupe_texture: Option<wgpu::Texture>,
    last: Option<LastView>,
    profiler: Option<Profiler>,
}

impl Renderer {
    /// Default node-cache budget. Override with `GRAFT_CACHE_MB`.
    pub const DEFAULT_CACHE_BYTES: u64 = 1536 << 20;

    /// Uploads `source` and converts it into a linear working image of `working_size`.
    pub fn new(gpu: &Gpu, source: &SourceImage, working_size: (u32, u32)) -> Self {
        let device = gpu.device.clone();
        let queue = gpu.queue.clone();
        let kernels = Kernels {
            downsample: Kernel::new(
                &device,
                "downsample",
                include_str!("../shaders/downsample.wgsl"),
            ),
            display: Kernel::new(&device, "display", include_str!("../shaders/display.wgsl")),
            exposure: Kernel::new(&device, "exposure", node_shader!("exposure.wgsl")),
            contrast: Kernel::new(&device, "contrast", node_shader!("contrast.wgsl")),
            grain: Kernel::new(&device, "grain", node_shader!("grain.wgsl")),
            look: Kernel::new(&device, "look", node_shader!("look.wgsl")),
            film: Kernel::new(&device, "film", FILM_WGSL),
            film_bright: Kernel::with_entry(&device, "film halation", FILM_WGSL, "bright"),
            film_negative: Kernel::with_entry(&device, "film negative", FILM_WGSL, "negative"),
            film_scan: Kernel::with_entry(&device, "film scan", FILM_WGSL, "scan"),
            film_blur: Kernel::with_entry(&device, "film blur", FILM_BLUR_WGSL, "blur"),
            film_spread: Kernel::with_entry(&device, "film spread", FILM_BLUR_WGSL, "spread"),
            border: Kernel::new(&device, "border", node_shader!("border.wgsl")),
            lens: Kernel::new(&device, "lens", node_shader!("lens.wgsl", resample)),
            white_balance: Kernel::new(
                &device,
                "white balance",
                node_shader!("white_balance.wgsl"),
            ),
            vibrance: Kernel::new(&device, "vibrance", node_shader!("vibrance.wgsl")),
            colour_mixer: Kernel::new(
                &device,
                "colour mixer",
                node_shader!("colour_mixer.wgsl", bands),
            ),
            black_white: Kernel::new(
                &device,
                "black & white",
                node_shader!("black_white.wgsl", bands),
            ),
            colour_grading: Kernel::new(
                &device,
                "colour grading",
                node_shader!("colour_grading.wgsl"),
            ),
            vignette: Kernel::new(&device, "vignette", node_shader!("vignette.wgsl")),
            sharpen: Kernel::new(&device, "sharpen", node_shader!("sharpen.wgsl")),
            burn: Kernel::new(&device, "burn", node_shader!("burn.wgsl")),
            crop: Kernel::new(&device, "crop", node_shader!("crop.wgsl", resample)),
            transform: Kernel::new(
                &device,
                "transform",
                node_shader!("transform.wgsl", resample),
            ),
            label: Kernel::new(&device, "label", node_shader!("label.wgsl")),
            clarity: Kernel::new(&device, "clarity", node_shader!("clarity.wgsl", pyramid)),
            noise: Kernel::new(
                &device,
                "noise reduction",
                node_shader!("noise.wgsl", pyramid),
            ),
            tone_curve: Kernel::new(&device, "tone curve", node_shader!("tone_curve.wgsl")),
            grade: Kernel::new(&device, "grade", node_shader!("grade.wgsl")),
            reformat: Kernel::new(&device, "reformat", node_shader!("reformat.wgsl")),
            blend: Kernel::new(&device, "blend", node_shader!("blend.wgsl")),
            colour_correct: Kernel::new(
                &device,
                "colour correct",
                node_shader!("colour_correct.wgsl"),
            ),
            node_pyramid: Kernel::new(
                &device,
                "node pyramid",
                include_str!("../shaders/node_pyramid.wgsl"),
            ),
            mask_view: Kernel::new(&device, "mask view", node_shader!("mask_view.wgsl")),
            mask_overlay: Kernel::new(
                &device,
                "mask overlay",
                include_str!("../shaders/mask_overlay.wgsl"),
            ),
            raster_clear: Kernel::with_entry(&device, "mask clear", RASTER_WGSL, "clear"),
            raster_bezier: Kernel::with_entry(&device, "bezier mask", RASTER_WGSL, "bezier"),
            raster_paint: Kernel::with_entry(&device, "paint mask", RASTER_WGSL, "paint"),
            mask_generate: Kernel::new(
                &device,
                "mask generate",
                node_shader!("mask_generate.wgsl"),
            ),
            mask_invert: Kernel::with_entry(&device, "mask invert", MASK_OPS_WGSL, "invert"),
            mask_morph: Kernel::with_entry(&device, "mask morph", MASK_OPS_WGSL, "morph"),
            mask_gauss: Kernel::with_entry(&device, "mask gauss", MASK_OPS_WGSL, "gauss"),
            mask_down: Kernel::with_entry(&device, "mask down", MASK_OPS_WGSL, "down"),
            mask_up: Kernel::with_entry(&device, "mask up", MASK_OPS_WGSL, "up"),
            mask_merge: Kernel::with_entry(&device, "mask merge", MASK_OPS_WGSL, "merge"),
            histogram: Kernel::new(
                &device,
                "histogram",
                include_str!("../shaders/histogram.wgsl"),
            ),
            loupe: Kernel::new(&device, "loupe", include_str!("../shaders/loupe.wgsl")),
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let working = crate::ingest::ingest(
            &device,
            &queue,
            &sampler,
            &kernels.downsample,
            source,
            working_size,
        );

        let budget = std::env::var("GRAFT_CACHE_MB")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map_or(Self::DEFAULT_CACHE_BYTES, |mb| mb << 20);
        let output = OutputSpace::new(&device, DisplayTransform::srgb());
        Renderer {
            device,
            queue,
            kernels,
            sampler,
            source: working,
            source_size: working_size,
            source_id: NEXT_SOURCE.fetch_add(1, Ordering::Relaxed),
            cache: Cache::new(budget),
            pyramid: None,
            display: None,
            transform: None,
            output,
            profile: source.lens.clone(),
            raster: None,
            mask_pool: MaskPool::default(),
            histogram_key: None,
            view_histogram: None,
            clip_warning: [false; 2],
            clipped_only: None,
            mask_overlay: None,
            compare: None,
            input_pyramid: None,
            film_pool: Vec::new(),
            film_none: working_texture(&gpu.device, "film placeholder", (1, 1), 1),
            stages_run: 0,
            no_raster: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("no mask raster"),
                size: 16,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }),
            loupe: None,
            loupe_texture: None,
            last: None,
            profiler: None,
        }
    }

    /// Replaces the photo with a better development of it (the same size): the working image
    /// is rebuilt and every cached output dropped. For progressive loading (see
    /// [`SourceImage::refine`]).
    pub fn replace_source(&mut self, source: &SourceImage) {
        self.source = crate::ingest::ingest(
            &self.device,
            &self.queue,
            &self.sampler,
            &self.kernels.downsample,
            source,
            self.source_size,
        );
        self.source_id = NEXT_SOURCE.fetch_add(1, Ordering::Relaxed);
        self.profile = source.lens.clone();
        self.cache = Cache::new(self.cache.budget);
        self.pyramid = None;
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// The photo's lens profile, if its lens is known (shown by the Lens node).
    pub fn lens_profile(&self) -> Option<&graft_lens::Correction> {
        self.profile.as_ref()
    }

    pub fn working_size(&self) -> (u32, u32) {
        self.source_size
    }

    pub fn display_size(&self) -> Option<(u32, u32)> {
        self.display.as_ref().map(|d| (d.width(), d.height()))
    }

    /// Bytes held by cached node outputs.
    pub fn cache_bytes(&self) -> u64 {
        self.cache.bytes()
    }

    pub fn set_cache_budget(&mut self, bytes: u64) {
        self.cache.budget = bytes;
    }

    /// (Re)creates the viewer texture at `width × height` physical pixels and returns it.
    ///
    /// The returned handle refers to the same GPU texture the renderer draws into; give it to
    /// the UI once and every later [`render`](Self::render) shows up in it with no copies.
    pub fn set_display_size(&mut self, width: u32, height: u32) -> wgpu::Texture {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("display"),
            size: extent(width.max(1), height.max(1)),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DISPLAY_FORMAT,
            // RENDER_ATTACHMENT is required by Slint's texture import, COPY_SRC by tests.
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        self.display = Some(texture.clone());
        texture
    }

    /// Renders the path to `view` small, `width` pixels wide (its aspect kept, no wider than
    /// it is), through the display transform, and reads it back as RGBA8: a thumbnail (the
    /// presets' picker). It works from a reduced level of the photo, like a proxy, so it costs
    /// little; the viewer's display, its loupe and what is cached for it stay as they are.
    /// Blocks until the GPU is done.
    pub fn render_small(
        &mut self,
        graph: &Graph,
        view: Option<NodeId>,
        width: u32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        // Preset nodes run as their presets' nodes.
        let flat = graph.expanded();
        let graph: &Graph = &flat;
        if view.is_some_and(|v| !graph.contains(v)) {
            return None;
        }
        let output = graph.output_size(view, self.source_size);
        if output.0 == 0 || output.1 == 0 || width == 0 {
            return None;
        }
        let w = width.min(output.0);
        let h = ((output.1 as f64 * w as f64 / output.0 as f64).round() as u32).max(1);
        let scale = w as f64 / output.0 as f64;
        let needed = (
            (self.source_size.0 as f64 * scale).ceil() as u32,
            (self.source_size.1 as f64 * scale).ceil() as u32,
        );
        let level = source_level(self.source_size, needed);
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("small"),
            size: extent(w, h),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DISPLAY_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("small"),
            });
        let (viewed, keep, stats) = self.encode_nodes(&mut encoder, graph, view, level);
        // The viewer's clipping warning is the viewer's alone.
        let clip = std::mem::take(&mut self.clip_warning);
        let only = self.clipped_only.take();
        self.encode_display(
            &mut encoder,
            &viewed,
            None,
            stats.rendered_size,
            output,
            [0.0, 0.0, 1.0, 1.0],
            &target,
            ViewTransform::stretch(output, (w, h)),
        );
        self.clip_warning = clip;
        self.clipped_only = only;
        crate::gpu::submit(&self.queue, encoder.finish());
        self.cache.trim(&keep);
        Some(self.readback(&target, 0, 4))
    }

    /// Shows the loupe from the next render on (`None` hides it). Returns a new texture for the
    /// UI to import when one is needed (the first time, or when the interface scale changes
    /// its size); like the display texture, it is imported once.
    pub fn set_loupe(&mut self, loupe: Option<Loupe>) -> Option<wgpu::Texture> {
        self.loupe = loupe;
        let size = loupe?.texture_size();
        if self
            .loupe_texture
            .as_ref()
            .is_some_and(|t| t.width() == size)
        {
            return None;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("loupe"),
            size: extent(size, size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DISPLAY_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        self.loupe_texture = Some(texture.clone());
        Some(texture)
    }

    /// Draws the loupe again from the last render's output (it moved, or its zoom changed):
    /// one small pass, no nodes, no display pass. `None` if it is off or nothing has been
    /// rendered yet.
    pub fn render_loupe(&mut self) -> Option<LoupePlacement> {
        let last = self.last.clone()?;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("loupe"),
            });
        let placement = self.encode_loupe(&mut encoder, &last);
        crate::gpu::submit(&self.queue, encoder.finish());
        placement
    }

    /// The brightness histogram of node `id`'s input (the Tone Curve's axis: luminance^(1/2.2)
    /// in [`HISTOGRAM_BINS`] bins), counted on what the last render cached: at full resolution
    /// if there, else the proxy's. `None` if that isn't cached (the node isn't on the viewed
    /// path), or nothing changed since the last call.
    pub fn input_histogram(&mut self, graph: &Graph, id: NodeId) -> Option<Vec<u32>> {
        // Preset nodes run as their presets' nodes.
        let flat = graph.expanded();
        let graph: &Graph = &flat;
        let node = graph.node(id)?;
        let mut found = None;
        for level in [0, self.proxy_level()] {
            let mut ctx = EncodeCtx::default();
            let key = self.image_info(graph, node.input, level, &mut ctx).key;
            let source = self.image_info(graph, None, level, &mut ctx).key;
            let view = if key != source {
                self.cache
                    .get(key)
                    .map(|t| (view_of(&t), (t.width(), t.height())))
            } else {
                Some((
                    level_view(&self.source, level),
                    level_size(self.source_size, level),
                ))
            };
            if let Some((view, size)) = view {
                found = Some((key, view, size));
                break;
            }
        }
        let (key, view, (w, h)) = found?;
        if self.histogram_key == Some(key) {
            return None;
        }
        let stride = w.max(h).div_ceil(768).max(1);
        let bytes = (HISTOGRAM_WORDS * 4) as u64;
        let bins = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("histogram"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let read = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("histogram readback"),
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let params = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("histogram params"),
                contents: bytemuck::cast_slice(&[stride, 0, 0, 0, 0, 0, w, h]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let kernel = &self.kernels.histogram;
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("histogram"),
            layout: &kernel.layout,
            entries: &[
                tex_entry(0, &view),
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: bins.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.clear_buffer(&bins, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            kernel.dispatch(&mut pass, &bind, (w.div_ceil(stride), h.div_ceil(stride)));
        }
        encoder.copy_buffer_to_buffer(&bins, 0, &read, 0, bytes);
        crate::gpu::submit(&self.queue, encoder.finish());
        let slice = read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let counts = slice
            .get_mapped_range()
            .ok()?
            .as_chunks::<4>()
            .0
            .iter()
            .take(HISTOGRAM_BINS)
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        self.histogram_key = Some(key);
        Some(counts)
    }

    /// Counts the viewed image's red, green and blue (the pass [`Renderer::input_histogram`]
    /// runs) into the view histogram's bins and copies them for reading, unless the last copy hasn't been
    /// read yet. Only within `photo` (fractions: [`Graph::inside_frame`]). Returns whether it
    /// did.
    fn encode_view_histogram(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        viewed: &Viewed,
        size: (u32, u32),
        photo: [f64; 4],
    ) -> bool {
        let bytes = (HISTOGRAM_WORDS * 4) as u64;
        let h = self.view_histogram.get_or_insert_with(|| ViewHistogram {
            bins: self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("view histogram"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            read: self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("view histogram readback"),
                size: bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            state: Arc::new(AtomicU8::new(0)),
        });
        if h.state.load(Ordering::Acquire) != 0 {
            return false;
        }
        let view = match viewed {
            Viewed::Source { level } => level_view(&self.source, *level),
            Viewed::Node { texture, .. } => view_of(texture),
        };
        // About 512 samples across: plenty for 64 bins, and cheap at any size.
        let stride = size.0.max(size.1).div_ceil(512).max(1);
        // Whole texels of the photo: none mixed with the frame.
        let (width, height) = (size.0 as f64, size.1 as f64);
        let [x0, y0] = [photo[0] * width, photo[1] * height].map(|v| (v - 1e-6).ceil() as u32);
        let [x1, y1] = [photo[2] * width, photo[3] * height].map(|v| (v + 1e-6).floor() as u32);
        let params = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("view histogram params"),
                contents: bytemuck::cast_slice(&[stride, 0, 0, 0, x0, y0, x1, y1]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let kernel = &self.kernels.histogram;
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("view histogram"),
            layout: &kernel.layout,
            entries: &[
                tex_entry(0, &view),
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: h.bins.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        encoder.clear_buffer(&h.bins, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            kernel.dispatch(
                &mut pass,
                &bind,
                (size.0.div_ceil(stride), size.1.div_ceil(stride)),
            );
        }
        encoder.copy_buffer_to_buffer(&h.bins, 0, &h.read, 0, bytes);
        h.state.store(1, Ordering::Release);
        true
    }

    /// The viewed image's histogram from a recent render (its red, green and blue, and the
    /// clipped samples), if it has been read back: waiting for the
    /// GPU if `wait`, else only if it is done. Each count is returned once.
    pub fn take_view_histogram(&mut self, wait: bool) -> Option<ViewCounts> {
        let h = self.view_histogram.as_ref()?;
        if h.state.load(Ordering::Acquire) == 1 {
            let poll = if wait {
                wgpu::PollType::wait_indefinitely()
            } else {
                wgpu::PollType::Poll
            };
            self.device.poll(poll).ok()?;
        }
        if h.state.load(Ordering::Acquire) != 2 {
            return None;
        }
        let words: Vec<u32> = h
            .read
            .slice(..)
            .get_mapped_range()
            .ok()?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect();
        h.read.unmap();
        h.state.store(0, Ordering::Release);
        Some(ViewCounts {
            channels: [0, 1, 2].map(|c| {
                let first = HISTOGRAM_CHANNELS + c * HISTOGRAM_BINS;
                words[first..first + HISTOGRAM_BINS].to_vec()
            }),
            highlights: words[HISTOGRAM_BINS],
            shadows: words[HISTOGRAM_BINS + 1],
        })
    }

    /// Copies the loupe texture back to the CPU as RGBA8 rows (tests and tools only).
    pub fn readback_loupe(&self) -> Option<(u32, u32, Vec<u8>)> {
        let texture = self.loupe_texture.as_ref()?;
        Some(self.readback(texture, 0, 4))
    }

    /// The screen's colour space, from its ICC profile (sRGB until set).
    pub fn set_display_transform(&mut self, transform: DisplayTransform) {
        self.output = OutputSpace::new(&self.device, transform);
    }

    /// The split compare: `before` (rendered like the edit, to the same node) shown left of
    /// `split` display pixels, the edit right of it; `None`: the edit everywhere.
    pub fn set_compare(&mut self, compare: Option<(Arc<Graph>, f32)>) {
        // Preset nodes run as their presets' nodes.
        let compare = compare.map(|(g, x)| {
            let flat = match g.expanded() {
                std::borrow::Cow::Borrowed(_) => None,
                std::borrow::Cow::Owned(o) => Some(Arc::new(o)),
            };
            (flat.unwrap_or(g), x)
        });
        self.compare = compare;
    }

    /// The viewer's clipping warning: paint clipped highlights red and crushed shadows blue in
    /// the display texture (only there: never in renders, exports or the loupe).
    pub fn set_clip_warning(&mut self, highlights: bool, shadows: bool) {
        self.clip_warning = [highlights, shadows];
    }

    /// Shows only the viewed image's clipped highlights (on black) or crushed shadows (on
    /// white), a channel at a time, in the display texture (`None`: the image). For setting a
    /// white or black point; like the clipping warning, the viewer's alone.
    pub fn set_clipped_only(&mut self, end: Option<Clipped>) {
        self.clipped_only = end;
    }

    /// The viewer's mask overlay: mask node `mask`, as it is there, tinted over the viewed
    /// image where it covers it (`None`: off). Only on the display texture (and the loupe,
    /// which shows what the viewer does): never in the histogram, renders or exports. Not
    /// while the eye is on a mask (that shows the mask itself).
    pub fn set_mask_overlay(&mut self, mask: Option<NodeId>) {
        self.mask_overlay = mask;
    }

    pub fn display_transform(&self) -> &DisplayTransform {
        &self.output.transform
    }

    /// Places the viewed output in the display texture (zoom and pan). `None` stretches the
    /// whole output over the texture.
    pub fn set_view_transform(&mut self, transform: Option<ViewTransform>) {
        self.transform = transform;
    }

    /// Source pyramid level a proxy render runs at: the smallest level still at least as
    /// detailed as the display (0 when zoomed to 100% or more).
    pub fn proxy_level(&self) -> u32 {
        match (self.transform, self.display_size()) {
            (Some(t), _) => {
                let s = t.scale.0.max(t.scale.1);
                let needed = (
                    (self.source_size.0 as f64 * s).ceil() as u32,
                    (self.source_size.1 as f64 * s).ceil() as u32,
                );
                source_level(self.source_size, needed)
            }
            (None, Some(d)) => source_level(self.source_size, d),
            (None, None) => 0,
        }
    }

    /// Renders the path to `view` (`None` = the photo) into the display texture and submits.
    ///
    /// Returns as soon as the work is queued. Queue order guarantees anything submitted
    /// afterwards (such as the UI's frame) sees the result.
    pub fn render(&mut self, graph: &Graph, view: Option<NodeId>, quality: Quality) -> RenderInfo {
        // Preset nodes run as their presets' nodes.
        let flat = graph.expanded();
        let graph: &Graph = &flat;
        let level = match quality {
            Quality::Full => 0,
            Quality::Proxy => self.proxy_level(),
        };
        if quality == Quality::Full {
            // Its own histogram, not an earlier render's that nobody has read yet (that one
            // would be taken for this picture's, and stay).
            self.take_view_histogram(true);
        }
        let output_size = graph.output_size(view, self.source_size);
        self.stages_run = 0;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("render"),
            });
        let (viewed, mut keep, stats) = self.encode_nodes(&mut encoder, graph, view, level);
        let photo = match viewed_mask(graph, view) {
            Some(_) => [0.0, 0.0, 1.0, 1.0],
            None => graph.inside_frame(view, self.source_size),
        };
        let counted = self.encode_view_histogram(&mut encoder, &viewed, stats.rendered_size, photo);
        // The selected mask over it (after the histogram counted it as it is).
        let viewed = match self.mask_overlay.and_then(|m| graph.node(m)) {
            Some(mask) if mask.kind.is_mask() && viewed_mask(graph, view).is_none() => {
                let out = (stats.rendered_size, output_size);
                self.encode_overlay(
                    &mut encoder,
                    graph,
                    view,
                    mask,
                    viewed,
                    out,
                    level,
                    &mut keep,
                )
            }
            _ => viewed,
        };
        // The split compare's "before", to the same node (mostly cached: its geometry only).
        let before = match self.compare.clone() {
            Some((g, x)) => {
                let (b, kept, _) = self.encode_nodes(&mut encoder, &g, view, level);
                keep.extend(kept);
                Some((b, x))
            }
            None => None,
        };

        let mut loupe = None;
        if let Some(display) = self.display.clone() {
            let display_size = (display.width(), display.height());
            let transform = self
                .transform
                .unwrap_or_else(|| ViewTransform::stretch(output_size, display_size));
            let built = self.encode_display(
                &mut encoder,
                &viewed,
                before.as_ref().map(|(b, x)| (b, *x)),
                stats.rendered_size,
                output_size,
                photo,
                &display,
                transform,
            );
            let last = LastView {
                viewed,
                rendered: stats.rendered_size,
                output: output_size,
                built,
                transform,
            };
            loupe = self.encode_loupe(&mut encoder, &last);
            self.last = Some(last);
        }
        if let Some(p) = &self.profiler {
            encoder.resolve_query_set(&p.query_set, 0..QUERY_COUNT, &p.resolve, 0);
            encoder.copy_buffer_to_buffer(&p.resolve, 0, &p.readback, 0, p.resolve.size());
        }
        let submission = crate::gpu::submit(&self.queue, encoder.finish());
        if counted && let Some(h) = &self.view_histogram {
            let state = h.state.clone();
            h.read.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                state.store(if r.is_ok() { 2 } else { 0 }, Ordering::Release);
            });
        }
        self.cache.trim(&keep);
        RenderInfo {
            submission,
            quality,
            level: stats.level,
            nodes_run: stats.nodes_run,
            cache_hits: stats.cache_hits,
            stages_run: self.stages_run,
            output_size,
            rendered_size: stats.rendered_size,
            loupe,
        }
    }

    /// Renders the path to `view` at full resolution and returns it in linear light (the
    /// working space, RGBA half floats), `output_size` pixels, for export to encode. Blocks
    /// until the GPU is done.
    pub fn render_linear(
        &mut self,
        graph: &Graph,
        view: Option<NodeId>,
    ) -> (u32, u32, Vec<half::f16>) {
        // Preset nodes run as their presets' nodes.
        let flat = graph.expanded();
        let graph: &Graph = &flat;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let (viewed, keep, _) = self.encode_nodes(&mut encoder, graph, view, 0);
        crate::gpu::submit(&self.queue, encoder.finish());
        self.cache.trim(&keep);
        let (texture, mip) = match &viewed {
            Viewed::Source { level } => (self.source.clone(), *level),
            Viewed::Node { texture, .. } => (texture.clone(), 0),
        };
        let mut out = Vec::new();
        let (w, h) = self.readback_rows(&texture, mip, 8, |row| {
            out.extend(
                row.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| half::f16::from_le_bytes(*b)),
            )
        });
        (w, h, out)
    }

    /// Encodes the display pass: the viewed output (rendered at `rendered` pixels, standing for
    /// `output` pixels at full resolution) placed by `transform` into `target`. `photo`: the
    /// part of it that can count as clipped (fractions: [`Graph::inside_frame`]).
    /// Colours go to the screen's colour space. Returns the pyramid level of the viewed output
    /// it read (levels up to it are built).
    #[allow(clippy::too_many_arguments)]
    fn encode_display(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        viewed: &Viewed,
        before: Option<(&Viewed, f32)>,
        rendered: (u32, u32),
        output: (u32, u32),
        photo: [f64; 4],
        target: &wgpu::Texture,
        transform: ViewTransform,
    ) -> u32 {
        // How large the whole output is on screen; reduce to the pyramid level nearest it.
        let on_screen = (
            (output.0 as f64 * transform.scale.0).ceil().max(1.0) as u32,
            (output.1 as f64 * transform.scale.1).ceil().max(1.0) as u32,
        );
        let reduce = source_level(rendered, on_screen);
        let src = self.reduced_view(encoder, viewed, rendered, reduce);
        let (before_view, split) = match before {
            Some((b, x)) => (self.reduced_view(encoder, b, rendered, reduce), x),
            None => (src.clone(), -1.0),
        };
        let level = level_size(rendered, reduce);
        // Source texels of this level per output pixel.
        let per_output = (
            level.0 as f64 / output.0 as f64,
            level.1 as f64 / output.1 as f64,
        );
        let uniform = DisplayUniform {
            origin: [
                (transform.origin.0 * per_output.0) as f32,
                (transform.origin.1 * per_output.1) as f32,
            ],
            step: [
                (per_output.0 / transform.scale.0) as f32,
                (per_output.1 / transform.scale.1) as f32,
            ],
            rows: crate::colour::to_rows(&self.output.transform.matrix),
            clip: [
                self.clip_warning[0] as u32,
                self.clip_warning[1] as u32,
                match self.clipped_only {
                    None => 0,
                    Some(Clipped::Highlights) => 1,
                    Some(Clipped::Shadows) => 2,
                },
                0,
            ],
            split: [split, 0.0, 0.0, 0.0],
            photo: [
                (photo[0] * level.0 as f64 - 1e-3) as f32,
                (photo[1] * level.1 as f64 - 1e-3) as f32,
                (photo[2] * level.0 as f64 + 1e-3) as f32,
                (photo[3] * level.1 as f64 + 1e-3) as f32,
            ],
        };
        let params = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("display params"),
                contents: bytemuck::bytes_of(&uniform),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("display"),
            layout: &self.kernels.display.layout,
            entries: &[
                tex_entry(0, &src),
                sampler_entry(1, &self.sampler),
                tex_entry(2, &view_of(target)),
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.output.lut.as_entire_binding(),
                },
                tex_entry(5, &before_view),
            ],
        });
        let mut pass = encoder.begin_compute_pass(&self.pass("display", 4));
        self.kernels
            .display
            .dispatch(&mut pass, &bind, (target.width(), target.height()));
        reduce
    }

    /// Draws the loupe, if it is on, from `last` (the viewed output and where it is shown).
    fn encode_loupe(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        last: &LastView,
    ) -> Option<LoupePlacement> {
        let (loupe, target) = (self.loupe?, self.loupe_texture.clone()?);
        let display = self.display.as_ref()?;
        let LastView {
            viewed,
            rendered,
            output,
            built,
            transform,
        } = last;
        let placement = crate::loupe::place(
            &loupe,
            *transform,
            *output,
            (display.width(), display.height()),
        );
        let z = placement.magnification;

        // Read the level that is just detailed enough for the magnified picture.
        let magnified = (
            (output.0 as f64 * transform.scale.0 * z).ceil().max(1.0) as u32,
            (output.1 as f64 * transform.scale.1 * z).ceil().max(1.0) as u32,
        );
        let reduce = source_level(*rendered, magnified).min(*built);
        let src = match viewed {
            Viewed::Source { level } => level_view(&self.source, level + reduce),
            Viewed::Node { texture, .. } if reduce == 0 => view_of(texture),
            Viewed::Node { .. } => level_view(&self.pyramid.as_ref()?.texture, reduce - 1),
        };
        let level = level_size(*rendered, reduce);
        // Source texels of this level per display pixel, and at the display's origin.
        let step = (
            level.0 as f64 / output.0 as f64 / transform.scale.0,
            level.1 as f64 / output.1 as f64 / transform.scale.1,
        );
        let origin = (
            transform.origin.0 * level.0 as f64 / output.0 as f64,
            transform.origin.1 * level.1 as f64 / output.1 as f64,
        );
        // Texture pixel q shows display position centre + (q + ½ − margin − side/2) / z.
        let (side, margin) = (loupe.side(), loupe.margin());
        let first = |axis: usize| {
            let (o, st, c) = match axis {
                0 => (origin.0, step.0, placement.centre.0),
                _ => (origin.1, step.1, placement.centre.1),
            };
            (o + (c + (0.5 - margin - side / 2.0) / z) * st) as f32
        };
        // The crosshair's lines on whole pixels.
        let cross_width = loupe.scale.round().max(1.0);
        let on_pixels = |v: f64| {
            if cross_width as u32 % 2 == 1 {
                v.floor() + 0.5
            } else {
                v.round()
            }
        };
        let uniform = LoupeUniform {
            first: [first(0), first(1)],
            step: [(step.0 / z) as f32, (step.1 / z) as f32],
            corner: [margin as f32, margin as f32],
            side: side as f32,
            radius: (Loupe::RADIUS * loupe.scale) as f32,
            scale: loupe.scale as f32,
            cross_alpha: if loupe.zoom.crosshair() {
                CROSSHAIR_ALPHA
            } else {
                0.0
            },
            cross_width: cross_width as f32,
            _pad: 0.0,
            cross: [
                on_pixels(placement.cross.0) as f32,
                on_pixels(placement.cross.1) as f32,
            ],
            _pad2: [0.0; 2],
            rows: crate::colour::to_rows(&self.output.transform.matrix),
        };
        let params = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("loupe params"),
                contents: bytemuck::bytes_of(&uniform),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("loupe"),
            layout: &self.kernels.loupe.layout,
            entries: &[
                tex_entry(0, &src),
                sampler_entry(1, &self.sampler),
                tex_entry(2, &view_of(&target)),
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.output.lut.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("loupe"),
            timestamp_writes: None,
        });
        self.kernels
            .loupe
            .dispatch(&mut pass, &bind, (target.width(), target.height()));
        Some(placement)
    }

    /// True when every enabled node on the path to `view` is cached at full resolution, so a
    /// full-quality render runs nothing but the display (no need to show a proxy first).
    pub fn is_cached(&self, graph: &Graph, view: Option<NodeId>) -> bool {
        // Preset nodes run as their presets' nodes.
        let flat = graph.expanded();
        let graph: &Graph = &flat;
        let mut ctx = EncodeCtx::default();
        let mask = viewed_mask(graph, view);
        let at = match mask {
            Some(mask) => graph.mask_target(mask.id).and_then(|t| t.input),
            None => view,
        };
        let key = self.image_info(graph, at, 0, &mut ctx).key;
        let source = self.image_info(graph, None, 0, &mut ctx).key;
        let image = key == source || self.cache.entries.contains_key(&key);
        image
            && match mask {
                Some(mask) => self
                    .cache
                    .entries
                    .contains_key(&mask_view_key(key, graph, mask)),
                None => true,
            }
    }

    /// Builds levels 1..=`levels` of `input`'s pyramid (`size` pixels) and returns a view of all
    /// of them (mip k − 1 is level k).
    fn encode_input_pyramid(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        input: &wgpu::TextureView,
        size: (u32, u32),
        levels: u32,
    ) -> wgpu::TextureView {
        let base = level_size(size, 1);
        let fits = self
            .input_pyramid
            .as_ref()
            .is_some_and(|t| (t.width(), t.height()) == base && t.mip_level_count() == levels);
        if !fits {
            self.input_pyramid = Some(working_texture(&self.device, "input pyramid", base, levels));
        }
        let texture = self.input_pyramid.clone().expect("just made");
        for level in 1..=levels {
            let src = if level == 1 {
                input.clone()
            } else {
                level_view(&texture, level - 2)
            };
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("input pyramid"),
                layout: &self.kernels.node_pyramid.layout,
                entries: &[
                    tex_entry(0, &src),
                    tex_entry(1, &level_view(&texture, level - 1)),
                ],
            });
            self.kernels
                .node_pyramid
                .dispatch(pass, &bind, level_size(size, level));
        }
        view_of(&texture)
    }

    /// Rasterises a drawn mask at `size` into the raster buffer and returns it; for any other
    /// mask (or none), the placeholder.
    fn encode_raster(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        mask: Option<&Node>,
        size: (u32, u32),
    ) -> wgpu::Buffer {
        let Some(node) = mask.filter(|m| m.shape.is_some()) else {
            return self.no_raster.clone();
        };
        let bytes = size.0 as u64 * size.1 as u64 * 4;
        if self.raster.as_ref().is_none_or(|b| b.size() < bytes) {
            self.raster = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mask raster"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }));
        }
        let raster = self.raster.clone().expect("just made");
        self.raster_into(pass, node, size, &raster);
        raster
    }

    /// Rasterises drawn mask `node` at `size` into `raster`.
    fn raster_into(
        &self,
        pass: &mut wgpu::ComputePass<'_>,
        node: &Node,
        size: (u32, u32),
        raster: &wgpu::Buffer,
    ) {
        let Some(shape) = node.shape.as_ref() else {
            return;
        };
        let dispatch = |this: &Self,
                        pass: &mut wgpu::ComputePass<'_>,
                        kernel: &Kernel,
                        uniform: RasterUniform,
                        points: &[[f32; 2]],
                        extent: (u32, u32)| {
            let params = this
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mask raster params"),
                    contents: bytemuck::bytes_of(&uniform),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
            let mut entries = vec![
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: raster.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
            ];
            let buffer;
            if !points.is_empty() {
                buffer = this
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("mask points"),
                        contents: bytemuck::cast_slice(points),
                        usage: wgpu::BufferUsages::STORAGE,
                    });
                entries.push(wgpu::BindGroupEntry {
                    binding: 1,
                    resource: buffer.as_entire_binding(),
                });
            }
            let bind = this.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mask raster"),
                layout: &kernel.layout,
                entries: &entries,
            });
            kernel.dispatch(pass, &bind, extent);
        };
        let base = RasterUniform {
            size: [size.0, size.1],
            ..RasterUniform::default()
        };
        match shape {
            Shape::Bezier(points) => {
                let polygon = crate::maths::bezier_polygon(points, size);
                if polygon.is_empty() {
                    dispatch(self, pass, &self.kernels.raster_clear, base, &[], size);
                } else {
                    let feather = node.params.float(node.kind, "feather") as f32 / 100.0 * 0.2;
                    let uniform = RasterUniform {
                        count: polygon.len() as u32,
                        half: (feather * size.0.min(size.1) as f32 * 0.5).max(0.5),
                        ..base
                    };
                    dispatch(
                        self,
                        pass,
                        &self.kernels.raster_bezier,
                        uniform,
                        &polygon,
                        size,
                    );
                }
            }
            Shape::Paint(strokes) => {
                dispatch(self, pass, &self.kernels.raster_clear, base, &[], size);
                for piece in crate::maths::stroke_pieces(strokes, size) {
                    let uniform = RasterUniform {
                        base: [piece.base.0, piece.base.1],
                        count: piece.points.len() as u32,
                        erase: piece.erase as u32,
                        radius: piece.radius,
                        inner: piece.inner,
                        opacity: piece.opacity,
                        ..base
                    };
                    dispatch(
                        self,
                        pass,
                        &self.kernels.raster_paint,
                        uniform,
                        &piece.points,
                        piece.extent,
                    );
                }
            }
        }
    }

    /// A node kernel's `Mask` uniform (`shaders/nodes/common.wgsl`); `None`: no mask.
    fn mask_uniform(&self, mask: Option<&Node>, mix: f32) -> wgpu::Buffer {
        self.shape_uniform(MaskShape::new(mask), mix)
    }

    /// The `Mask` uniform: `shape`, and the node's Mix (1 where it has none).
    fn shape_uniform(&self, shape: MaskShape, mix: f32) -> wgpu::Buffer {
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mask params"),
                contents: bytemuck::cast_slice(&shape.uniform(mix)),
                usage: wgpu::BufferUsages::UNIFORM,
            })
    }

    /// The `Mask` uniform and the buffer a node kernel (or the mask view) reads its mask
    /// through: a single source as before; a tree evaluated into a buffer first (read as a
    /// drawn mask). The returned pool buffer, if any, goes back once the kernel is encoded.
    fn encode_mask(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        plan: Option<&MaskPlan>,
        input: &wgpu::TextureView,
        size: (u32, u32),
        detail: f32,
        mix: f32,
    ) -> (wgpu::Buffer, wgpu::Buffer, Option<usize>) {
        match plan {
            None => (self.mask_uniform(None, mix), self.no_raster.clone(), None),
            Some(MaskPlan::Source(node)) => {
                let raster = self.encode_raster(pass, Some(node), size);
                (self.mask_uniform(Some(node), mix), raster, None)
            }
            Some(tree) => {
                let i = self.encode_mask_tree(pass, tree, input, size, detail);
                let shape = MaskShape {
                    kind: 4,
                    ..MaskShape::default()
                };
                (
                    self.shape_uniform(shape, mix),
                    self.mask_pool.get(i),
                    Some(i),
                )
            }
        }
    }

    /// Encodes one `mask_ops.wgsl` pass.
    #[allow(clippy::too_many_arguments)]
    fn mask_op(
        &self,
        pass: &mut wgpu::ComputePass<'_>,
        kernel: &Kernel,
        params: MaskOpUniform,
        src: Option<&wgpu::Buffer>,
        dst: &wgpu::Buffer,
        side: Option<&wgpu::Buffer>,
    ) {
        let uniform = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mask op params"),
                contents: bytemuck::bytes_of(&params),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 1,
                resource: dst.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: uniform.as_entire_binding(),
            },
        ];
        if let Some(src) = src {
            entries.push(wgpu::BindGroupEntry {
                binding: 0,
                resource: src.as_entire_binding(),
            });
        }
        if let Some(side) = side {
            entries.push(wgpu::BindGroupEntry {
                binding: 3,
                resource: side.as_entire_binding(),
            });
        }
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mask op"),
            layout: &kernel.layout,
            entries: &entries,
        });
        kernel.dispatch(pass, &bind, (params.dst_size[0], params.dst_size[1]));
    }

    /// Evaluates mask tree `plan` at `size` into a pool buffer (see `MaskPlan::evaluate`).
    /// `input` is the masked node's input (the Luminance Range's).
    fn encode_mask_tree(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        plan: &MaskPlan,
        input: &wgpu::TextureView,
        size: (u32, u32),
        detail: f32,
    ) -> usize {
        let pixels = size.0 as u64 * size.1 as u64;
        let base = MaskOpUniform {
            src_size: [size.0, size.1],
            dst_size: [size.0, size.1],
            ..MaskOpUniform::default()
        };
        match plan {
            MaskPlan::Source(node) => {
                let out = self.mask_pool.take(&self.device, pixels);
                let target = self.mask_pool.get(out);
                if node.shape.is_some() {
                    self.raster_into(pass, node, size, &target);
                    if MaskShape::new(Some(node)).invert {
                        self.mask_op(pass, &self.kernels.mask_invert, base, None, &target, None);
                    }
                } else {
                    let uniform = self.mask_uniform(Some(node), 1.0);
                    let kernel = &self.kernels.mask_generate;
                    let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("mask generate"),
                        layout: &kernel.layout,
                        entries: &[
                            tex_entry(0, input),
                            wgpu::BindGroupEntry {
                                binding: 3,
                                resource: uniform.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 4,
                                resource: self.no_raster.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 6,
                                resource: target.as_entire_binding(),
                            },
                        ],
                    });
                    kernel.dispatch(pass, &bind, size);
                }
                out
            }
            MaskPlan::Filter(node, above) => {
                let out = self.encode_mask_tree(pass, above, input, size, detail);
                let filter = MaskFilterOp::new(node, detail);
                let passes = filter.morph_passes();
                if !passes.is_empty() {
                    let scratch = self.mask_pool.take(&self.device, pixels);
                    let (a, b) = (self.mask_pool.get(out), self.mask_pool.get(scratch));
                    for (i, p) in passes.iter().enumerate() {
                        let (from, to) = if i % 2 == 0 { (&a, &b) } else { (&b, &a) };
                        let params = MaskOpUniform {
                            dir: [p.dir.0, p.dir.1],
                            reach: p.reach,
                            grow: p.grow as u32,
                            ..base
                        };
                        self.mask_op(pass, &self.kernels.mask_morph, params, Some(from), to, None);
                    }
                    if passes.len() % 2 == 1 {
                        // Back into `out` (a pass with nothing to reach copies).
                        let params = MaskOpUniform {
                            dir: [1, 0],
                            ..base
                        };
                        self.mask_op(pass, &self.kernels.mask_morph, params, Some(&b), &a, None);
                    }
                    self.mask_pool.give(scratch);
                }
                if let Some(blur) = filter.blur() {
                    let target = self.mask_pool.get(out);
                    // Down the levels, alternating two scratch buffers.
                    let reduced = level_size(size, 1);
                    let quarter = (reduced.0 as u64 * reduced.1 as u64).max(1);
                    let need = if blur.level == 0 { pixels } else { quarter };
                    let s1 = self.mask_pool.take(&self.device, need);
                    let s2 = self.mask_pool.take(&self.device, need);
                    let (b1, b2) = (self.mask_pool.get(s1), self.mask_pool.get(s2));
                    let mut at = size;
                    let mut cur = target.clone();
                    let mut next = (&b1, &b2);
                    for _ in 0..blur.level {
                        let half = ((at.0 / 2).max(1), (at.1 / 2).max(1));
                        let params = MaskOpUniform {
                            src_size: [at.0, at.1],
                            dst_size: [half.0, half.1],
                            ..MaskOpUniform::default()
                        };
                        self.mask_op(
                            pass,
                            &self.kernels.mask_down,
                            params,
                            Some(&cur),
                            next.0,
                            None,
                        );
                        cur = next.0.clone();
                        next = (next.1, next.0);
                        at = half;
                    }
                    let gauss = |dir: [i32; 2]| MaskOpUniform {
                        src_size: [at.0, at.1],
                        dst_size: [at.0, at.1],
                        dir,
                        sigma: blur.sigma,
                        radius: blur.radius(),
                        ..MaskOpUniform::default()
                    };
                    if blur.level == 0 {
                        // target → scratch → target.
                        self.mask_op(
                            pass,
                            &self.kernels.mask_gauss,
                            gauss([1, 0]),
                            Some(&target),
                            &b1,
                            None,
                        );
                        self.mask_op(
                            pass,
                            &self.kernels.mask_gauss,
                            gauss([0, 1]),
                            Some(&b1),
                            &target,
                            None,
                        );
                    } else {
                        let other = next.0.clone();
                        self.mask_op(
                            pass,
                            &self.kernels.mask_gauss,
                            gauss([1, 0]),
                            Some(&cur),
                            &other,
                            None,
                        );
                        self.mask_op(
                            pass,
                            &self.kernels.mask_gauss,
                            gauss([0, 1]),
                            Some(&other),
                            &cur,
                            None,
                        );
                        let params = MaskOpUniform {
                            src_size: [at.0, at.1],
                            dst_size: [size.0, size.1],
                            ..MaskOpUniform::default()
                        };
                        self.mask_op(
                            pass,
                            &self.kernels.mask_up,
                            params,
                            Some(&cur),
                            &target,
                            None,
                        );
                    }
                    self.mask_pool.give(s1);
                    self.mask_pool.give(s2);
                }
                if filter.invert {
                    let target = self.mask_pool.get(out);
                    self.mask_op(pass, &self.kernels.mask_invert, base, None, &target, None);
                }
                out
            }
            MaskPlan::Merge(node, above, side) => {
                let out = self.encode_mask_tree(pass, above, input, size, detail);
                if let Some(side) = side {
                    let b = self.encode_mask_tree(pass, side, input, size, detail);
                    let op = MergeOp::new(node);
                    let params = MaskOpUniform {
                        op: op.op,
                        mix: op.mix,
                        ..base
                    };
                    let (target, other) = (self.mask_pool.get(out), self.mask_pool.get(b));
                    self.mask_op(
                        pass,
                        &self.kernels.mask_merge,
                        params,
                        None,
                        &target,
                        Some(&other),
                    );
                    self.mask_pool.give(b);
                }
                out
            }
            MaskPlan::Union(plans) => {
                let out = self.encode_mask_tree(pass, &plans[0], input, size, detail);
                for plan in &plans[1..] {
                    let b = self.encode_mask_tree(pass, plan, input, size, detail);
                    let params = MaskOpUniform {
                        op: 0,
                        mix: 1.0,
                        ..base
                    };
                    let (target, other) = (self.mask_pool.get(out), self.mask_pool.get(b));
                    self.mask_op(
                        pass,
                        &self.kernels.mask_merge,
                        params,
                        None,
                        &target,
                        Some(&other),
                    );
                    self.mask_pool.give(b);
                }
                out
            }
        }
    }

    fn pass<'a>(
        &'a self,
        label: &'static str,
        first_query: u32,
    ) -> wgpu::ComputePassDescriptor<'a> {
        wgpu::ComputePassDescriptor {
            label: Some(label),
            timestamp_writes: self
                .profiler
                .as_ref()
                .map(|p| wgpu::ComputePassTimestampWrites {
                    query_set: &p.query_set,
                    beginning_of_pass_write_index: Some(first_query),
                    end_of_pass_write_index: Some(first_query + 1),
                }),
        }
    }

    /// What node `at` outputs, at pyramid `level` (`None`: the photo): its cache key, size, and
    /// size at full resolution. Disabled nodes and an unconnected Blend pass their input on.
    /// Every key worked out is kept from eviction.
    fn image_info(
        &self,
        graph: &Graph,
        at: Option<NodeId>,
        level: u32,
        ctx: &mut EncodeCtx,
    ) -> ImageInfo {
        if let Some(info) = ctx.infos.get(&at) {
            return *info;
        }
        let info = match at.and_then(|id| graph.node(id)) {
            None => ImageInfo {
                key: {
                    let mut h = DefaultHasher::new();
                    (self.source_id, level).hash(&mut h);
                    h.finish()
                },
                size: level_size(self.source_size, level),
                full: self.source_size,
            },
            Some(node) if passes_through(node) => self.image_info(graph, node.input, level, ctx),
            Some(node) => {
                let input = self.image_info(graph, node.input, level, ctx);
                if node.kind == NodeKind::Film {
                    // Its intermediates stay with it.
                    let film = FilmNode::new(&node.params, node.id, input.size);
                    ctx.keep
                        .extend(FilmKeys::new(input.key, input.size, node, &film).all());
                }
                let mut key = step_key(input.key, graph, node);
                if node.kind.joins() {
                    let other = self.image_info(graph, node.second, level, ctx);
                    let mut h = DefaultHasher::new();
                    (key, other.key).hash(&mut h);
                    key = h.finish();
                }
                ImageInfo {
                    key,
                    size: node.kind.output_size(&node.params, input.size),
                    full: node.kind.output_size(&node.params, input.full),
                }
            }
        };
        ctx.infos.insert(at, info);
        ctx.keep.insert(info.key);
        info
    }

    /// Encodes what is needed for node `at`'s output (`None`: the photo) that isn't cached,
    /// its inputs first. Each output is encoded once per render.
    fn encode_image(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        graph: &Graph,
        at: Option<NodeId>,
        level: u32,
        ctx: &mut EncodeCtx,
    ) -> Viewed {
        let mut at = at;
        while let Some(node) = at
            .and_then(|id| graph.node(id))
            .filter(|n| passes_through(n))
        {
            at = node.input;
        }
        if let Some(done) = ctx.done.get(&at) {
            return done.clone();
        }
        let info = self.image_info(graph, at, level, ctx);
        let viewed = match at.and_then(|id| graph.node(id)) {
            None => Viewed::Source { level },
            Some(node) => match self.cache.get(info.key) {
                Some(texture) => {
                    ctx.hits += 1;
                    Viewed::Node {
                        key: info.key,
                        texture,
                    }
                }
                None => {
                    let input = self.encode_image(pass, graph, node.input, level, ctx);
                    let second = node
                        .kind
                        .joins()
                        .then(|| self.encode_image(pass, graph, node.second, level, ctx));
                    let input_info = self.image_info(graph, node.input, level, ctx);
                    let texture = self.encode_node(
                        pass,
                        graph,
                        node,
                        (&input, input_info),
                        second.as_ref(),
                        info,
                        level,
                    );
                    ctx.run += 1;
                    Viewed::Node {
                        key: info.key,
                        texture,
                    }
                }
            },
        };
        ctx.done.insert(at, viewed.clone());
        viewed
    }

    /// Dispatches `node` on `input` (and a Blend's `second`), into a texture it caches under
    /// `out.key`.
    #[allow(clippy::too_many_arguments)]
    fn encode_node(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        graph: &Graph,
        node: &Node,
        (input, input_info): (&Viewed, ImageInfo),
        second: Option<&Viewed>,
        out: ImageInfo,
        level: u32,
    ) -> wgpu::Texture {
        let size = input_info.size;
        // `size` over the same image's size at full resolution: the detail the node works at
        // (Sharpen's radius in full-resolution pixels; a Reformat's output is the same at
        // every level).
        let detail = size.0 as f32 / input_info.full.0.max(1) as f32;
        let slot = (node.id, level);
        let output = self.cache.texture(&self.device, slot, out.size);
        let view_of_viewed = |v: &Viewed, source: &wgpu::Texture| match v {
            Viewed::Source { level } => level_view(source, *level),
            Viewed::Node { texture, .. } => view_of(texture),
        };
        let input = view_of_viewed(input, &self.source);
        // A Label: its text rasterised at this size, placed in its Border's band if it asks.
        let label = (node.kind == NodeKind::Label).then(|| {
            let border = graph
                .border_before(node.id)
                .map(|b| graft_core::border_widths_of(&b.params, size));
            crate::maths::LabelNode::new(&node.params, size, border)
        });
        let values = match &label {
            Some(l) => l.uniform(),
            None => node_uniform(node, size, self.profile.as_ref(), detail),
        };
        let params = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("node params"),
                contents: bytemuck::cast_slice(&values),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let plan = MaskPlan::for_node(graph, node);
        let (mask, raster, pooled) = self.encode_mask(
            pass,
            plan.as_ref(),
            &input,
            size,
            detail,
            crate::maths::node_mix(node),
        );
        // Clarity and Noise Reduction read their input's pyramid; every level they may name
        // exists (at least one). Blend reads its second input there.
        let extra = match node.kind {
            NodeKind::Clarity | NodeKind::NoiseReduction => {
                let levels = crate::maths::pyramid_levels_for(node, size).max(1);
                Some(self.encode_input_pyramid(pass, &input, size, levels))
            }
            NodeKind::Blend | NodeKind::Switch => second.map(|s| view_of_viewed(s, &self.source)),
            NodeKind::Label => label.as_ref().map(|l| self.coverage_view(l)),
            _ => None,
        };
        let film = (node.kind == NodeKind::Film)
            .then(|| self.encode_film(pass, node, &input, input_info, level));
        let kernel = self.kernels.node(node.kind);
        let output_view = view_of(&output);
        let mut entries = vec![
            tex_entry(0, &input),
            tex_entry(1, &output_view),
            wgpu::BindGroupEntry {
                binding: 2,
                resource: params.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: mask.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: raster.as_entire_binding(),
            },
        ];
        if let Some(view) = &extra {
            entries.push(tex_entry(5, view));
        }
        for (i, view) in film.iter().flatten().enumerate() {
            entries.push(tex_entry(5 + i as u32, view));
        }
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(node.kind.spec().label),
            layout: &kernel.layout,
            entries: &entries,
        });
        // Successive dispatches in one pass: wgpu inserts the barriers between them.
        kernel.dispatch(pass, &bind, out.size);
        if let Some(i) = pooled {
            self.mask_pool.give(i);
        }
        self.cache.insert(out.key, slot, output.clone());
        output
    }

    /// Film's intermediates for `node` on `input`, each cached apart from its output so that
    /// changing the grain or the print doesn't develop the negative again: the density, bloom's
    /// glow and the edge effects' mean, as views for its bindings 5–7 (the placeholder for what
    /// is off). Mirrors `FilmNode::render`.
    fn encode_film(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        node: &Node,
        input: &wgpu::TextureView,
        input_info: ImageInfo,
        level: u32,
    ) -> [wgpu::TextureView; 3] {
        let size = input_info.size;
        let half = level_size(size, 1);
        let film = FilmNode::new(&node.params, node.id, size);
        let keys = FilmKeys::new(input_info.key, size, node, &film);
        let params = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("film params"),
                contents: bytemuck::cast_slice(&crate::maths::uniform(&film.uniform())),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let slot = |stage: u32| (node.id, level | stage << 8);
        let mut temps = Vec::new();

        // Halation: the light above the threshold at half size, spread wide.
        let halo = keys.halation.map(|key| {
            if let Some(t) = self.cache.get(key) {
                return t;
            }
            let bright = self.film_temp(half, 1, &mut temps);
            self.film_dispatch(
                pass,
                &self.kernels.film_bright,
                &[
                    tex_entry(0, input),
                    tex_entry(1, &view_of(&bright)),
                    buffer_entry(2, &params),
                ],
                half,
            );
            let out = self.cache.texture(&self.device, slot(1), half);
            self.encode_spread(
                pass,
                &bright,
                size,
                film.halation_spread(),
                &out,
                &mut temps,
            );
            self.cache.insert(key, slot(1), out.clone());
            self.stages_run += 1;
            out
        });

        // The negative.
        let density = match self.cache.get(keys.density) {
            Some(t) => t,
            None => {
                let out = self.cache.texture(&self.device, slot(2), size);
                let aux = view_of(halo.as_ref().unwrap_or(&self.film_none));
                self.film_dispatch(
                    pass,
                    &self.kernels.film_negative,
                    &[
                        tex_entry(0, input),
                        tex_entry(1, &view_of(&out)),
                        buffer_entry(2, &params),
                        tex_entry(5, &aux),
                    ],
                    size,
                );
                self.cache.insert(keys.density, slot(2), out.clone());
                self.stages_run += 1;
                out
            }
        };

        // Edge effects' local mean: the density's pyramid, blurred.
        let mean = keys.edge.map(|key| {
            if let Some(t) = self.cache.get(key) {
                return t;
            }
            let plan = film::blur_plan(film.edge_sigma, size);
            let level1 = self.film_temp(half, 1, &mut temps);
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("film edge pyramid"),
                layout: &self.kernels.node_pyramid.layout,
                entries: &[
                    tex_entry(0, &view_of(&density)),
                    tex_entry(1, &view_of(&level1)),
                ],
            });
            self.kernels.node_pyramid.dispatch(pass, &bind, half);
            let levels = self.encode_levels(pass, &level1, size, plan.level, &mut temps);
            let out = self
                .cache
                .texture(&self.device, slot(3), level_size(size, plan.level));
            self.encode_gauss(
                pass,
                &levels[plan.level as usize - 1],
                plan,
                &out,
                &mut temps,
            );
            self.cache.insert(key, slot(3), out.clone());
            self.stages_run += 1;
            out
        });

        // Bloom's glow: the print without grain at half size, spread wide.
        let glow = keys.glow.map(|key| {
            if let Some(t) = self.cache.get(key) {
                return t;
            }
            let scan = self.film_temp(half, 1, &mut temps);
            let edges = view_of(mean.as_ref().unwrap_or(&self.film_none));
            self.film_dispatch(
                pass,
                &self.kernels.film_scan,
                &[
                    tex_entry(1, &view_of(&scan)),
                    buffer_entry(2, &params),
                    tex_entry(5, &view_of(&density)),
                    tex_entry(7, &edges),
                ],
                half,
            );
            let out = self.cache.texture(&self.device, slot(4), half);
            self.encode_spread(pass, &scan, size, film.bloom_spread(), &out, &mut temps);
            self.cache.insert(key, slot(4), out.clone());
            self.stages_run += 1;
            out
        });

        // Back to the pool for the next time (the queue runs these passes first).
        self.film_pool.extend(temps);
        let excess = self.film_pool.len().saturating_sub(Self::FILM_POOL);
        self.film_pool.drain(..excess);
        [
            view_of(&density),
            view_of(glow.as_ref().unwrap_or(&self.film_none)),
            view_of(mean.as_ref().unwrap_or(&self.film_none)),
        ]
    }

    /// Film's working textures kept between renders.
    const FILM_POOL: usize = 12;

    /// A working texture of `size` with `mips` levels from Film's pool (or new), listed in
    /// `temps` to go back to it.
    fn film_temp(
        &mut self,
        size: (u32, u32),
        mips: u32,
        temps: &mut Vec<wgpu::Texture>,
    ) -> wgpu::Texture {
        let fits = |t: &wgpu::Texture| {
            (t.width(), t.height(), t.mip_level_count()) == (size.0, size.1, mips)
        };
        let texture = match self.film_pool.iter().position(fits) {
            Some(i) => self.film_pool.remove(i),
            None => working_texture(&self.device, "film pass", size, mips),
        };
        temps.push(texture.clone());
        texture
    }

    fn film_dispatch(
        &self,
        pass: &mut wgpu::ComputePass<'_>,
        kernel: &Kernel,
        entries: &[wgpu::BindGroupEntry<'_>],
        size: (u32, u32),
    ) {
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film pass"),
            layout: &kernel.layout,
            entries,
        });
        kernel.dispatch(pass, &bind, size);
    }

    /// A pass's four constants (`film_blur.wgsl`).
    fn pass_uniform(&self, values: [f32; 4]) -> wgpu::Buffer {
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("film blur pass"),
                contents: bytemuck::cast_slice(&values),
                usage: wgpu::BufferUsages::UNIFORM,
            })
    }

    /// Levels 1..=`top` of the pyramid of an image of `size` whose level 1 is `level1`, as
    /// views (index k − 1 is level k).
    fn encode_levels(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        level1: &wgpu::Texture,
        size: (u32, u32),
        top: u32,
        temps: &mut Vec<wgpu::Texture>,
    ) -> Vec<wgpu::TextureView> {
        let mut views = vec![view_of(level1)];
        if top < 2 {
            return views;
        }
        let texture = self.film_temp(level_size(size, 2), top - 1, temps);
        for level in 2..=top {
            let dst = level_view(&texture, level - 2);
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("film pyramid"),
                layout: &self.kernels.node_pyramid.layout,
                entries: &[tex_entry(0, &views[level as usize - 2]), tex_entry(1, &dst)],
            });
            self.kernels
                .node_pyramid
                .dispatch(pass, &bind, level_size(size, level));
            views.push(dst);
        }
        views
    }

    /// A Gaussian of `src` by `plan`, across then down, into `out` (the same size).
    fn encode_gauss(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        src: &wgpu::TextureView,
        plan: film::BlurPlan,
        out: &wgpu::Texture,
        temps: &mut Vec<wgpu::Texture>,
    ) {
        let size = (out.width(), out.height());
        let across = self.film_temp(size, 1, temps);
        for (dir, from, to) in [
            ((1.0, 0.0), src.clone(), view_of(&across)),
            ((0.0, 1.0), view_of(&across), view_of(out)),
        ] {
            let values = self.pass_uniform([dir.0, dir.1, plan.sigma, plan.radius as f32]);
            self.film_dispatch(
                pass,
                &self.kernels.film_blur,
                &[
                    tex_entry(0, &from),
                    tex_entry(1, &to),
                    buffer_entry(2, &values),
                ],
                size,
            );
        }
    }

    /// The sum of `gaussians` (sigma in pixels of `size`, weight) of the half-size `level1`,
    /// into `out` (half size). Mirrors `film::spread`.
    fn encode_spread(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        level1: &wgpu::Texture,
        size: (u32, u32),
        gaussians: [(f32, f32); 3],
        out: &wgpu::Texture,
        temps: &mut Vec<wgpu::Texture>,
    ) {
        let plans = gaussians.map(|(sigma, _)| film::blur_plan(sigma, size));
        let top = plans.iter().map(|p| p.level).max().unwrap_or(1);
        let levels = self.encode_levels(pass, level1, size, top, temps);
        let blurred = plans.map(|plan| {
            let t = self.film_temp(level_size(size, plan.level), 1, temps);
            self.encode_gauss(pass, &levels[plan.level as usize - 1], plan, &t, temps);
            view_of(&t)
        });
        let weights = self.pass_uniform([gaussians[0].1, gaussians[1].1, gaussians[2].1, 0.0]);
        self.film_dispatch(
            pass,
            &self.kernels.film_spread,
            &[
                tex_entry(0, &blurred[0]),
                tex_entry(1, &view_of(out)),
                buffer_entry(2, &weights),
                tex_entry(5, &blurred[1]),
                tex_entry(6, &blurred[2]),
            ],
            (out.width(), out.height()),
        );
    }

    /// A Label's coverage as an R8 texture (1 × 1 empty when nothing shows).
    fn coverage_view(&self, label: &crate::maths::LabelNode) -> wgpu::TextureView {
        let (w, h, data) = match &label.coverage {
            Some(c) => (c.width, c.height, c.alpha.as_slice().to_vec()),
            None => (1, 1, vec![0]),
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("label coverage"),
            size: extent(w, h),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w),
                rows_per_image: Some(h),
            },
            extent(w, h),
        );
        view_of(&texture)
    }

    /// Encodes every uncached output the viewed one needs. Returns the viewed output, the
    /// cache keys of everything above it (kept from eviction) and the stats so far.
    fn encode_nodes(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        graph: &Graph,
        view: Option<NodeId>,
        level: u32,
    ) -> (Viewed, HashSet<u64>, NodeStats) {
        let mut ctx = EncodeCtx::default();
        // A mask is shown on the image its node reads.
        let at = match viewed_mask(graph, view) {
            Some(mask) => graph.mask_target(mask.id).and_then(|t| t.input),
            None => view,
        };
        let mut pass = encoder.begin_compute_pass(&self.pass("nodes", 0));
        let mut current = self.encode_image(&mut pass, graph, at, level, &mut ctx);
        let ImageInfo {
            mut key,
            size,
            full,
        } = self.image_info(graph, at, level, &mut ctx);
        let (mut run, mut hits) = (ctx.run, ctx.hits);
        let mut keep = std::mem::take(&mut ctx.keep);

        // The eye on a mask: the mask itself, in grey, on the image its node reads.
        if let Some(mask) = viewed_mask(graph, view) {
            let image = ImageInfo { key, size, full };
            let (k, texture, ran) =
                self.encode_mask_view(&mut pass, graph, mask, &current, image, level);
            key = k;
            keep.insert(key);
            if ran {
                run += 1;
            } else {
                hits += 1;
            }
            current = Viewed::Node { key, texture };
        }
        drop(pass);

        let stats = NodeStats {
            level,
            nodes_run: run,
            cache_hits: hits,
            rendered_size: size,
        };
        (current, keep, stats)
    }

    /// Mask node `mask`, as it is there, in grey (`mask_view.wgsl`) on `image` (the output of
    /// the node it limits reads, `info`), from the cache if it is there: its key, its texture,
    /// and whether it was run.
    fn encode_mask_view(
        &mut self,
        pass: &mut wgpu::ComputePass<'_>,
        graph: &Graph,
        mask: &Node,
        image: &Viewed,
        info: ImageInfo,
        level: u32,
    ) -> (u64, wgpu::Texture, bool) {
        let key = mask_view_key(info.key, graph, mask);
        if let Some(texture) = self.cache.get(key) {
            return (key, texture, false);
        }
        let size = info.size;
        let slot = (mask.id, level);
        let output = self.cache.texture(&self.device, slot, size);
        let input = match image {
            Viewed::Source { level } => level_view(&self.source, *level),
            Viewed::Node { texture, .. } => view_of(texture),
        };
        // The detail of the image the mask sits on.
        let detail = size.0 as f32 / info.full.0.max(1) as f32;
        let plan = MaskPlan::viewing(graph, mask.id);
        let (uniform, raster, pooled) =
            self.encode_mask(pass, plan.as_ref(), &input, size, detail, 1.0);
        let kernel = &self.kernels.mask_view;
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mask view"),
            layout: &kernel.layout,
            entries: &[
                tex_entry(0, &input),
                tex_entry(1, &view_of(&output)),
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: raster.as_entire_binding(),
                },
            ],
        });
        kernel.dispatch(pass, &bind, size);
        if let Some(i) = pooled {
            self.mask_pool.give(i);
        }
        self.cache.insert(key, slot, output.clone());
        (key, output, true)
    }

    /// The viewer's mask overlay: mask node `mask` (as it is there, on the image its node
    /// reads) tinted over `viewed` (`view`'s output: `rendered` pixels at this level, `output`
    /// at full resolution), each output pixel mapped back to the mask's image through the
    /// geometry between them (a Crop, Border or Reformat). Returns what to show.
    #[allow(clippy::too_many_arguments)]
    fn encode_overlay(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        graph: &Graph,
        view: Option<NodeId>,
        mask: &Node,
        viewed: Viewed,
        (rendered, output): ((u32, u32), (u32, u32)),
        level: u32,
        keep: &mut HashSet<u64>,
    ) -> Viewed {
        let Some(target) = graph.mask_target(mask.id) else {
            return viewed;
        };
        let at = target.input;
        // The viewed output back to the photo, then forward to the mask's image (full
        // resolution pixels).
        let from_out = graph
            .geometry_to(view, self.source_size)
            .invert()
            .map(|back| back.then(&graph.geometry_to(at, self.source_size)));
        let Some(from_out) = from_out else {
            return viewed;
        };
        let mut ctx = EncodeCtx::default();
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("mask overlay"),
            timestamp_writes: None,
        });
        let image = self.encode_image(&mut pass, graph, at, level, &mut ctx);
        let info = self.image_info(graph, at, level, &mut ctx);
        keep.extend(ctx.keep);
        let (mask_key, mask_texture, _) =
            self.encode_mask_view(&mut pass, graph, mask, &image, info, level);
        keep.insert(mask_key);

        // An output pixel (this level) → full resolution → the mask's image at full
        // resolution → at this level.
        let sv = (
            output.0 as f64 / rendered.0.max(1) as f64,
            output.1 as f64 / rendered.1.max(1) as f64,
        );
        let sm = (
            info.size.0 as f64 / info.full.0.max(1) as f64,
            info.size.1 as f64 / info.full.1.max(1) as f64,
        );
        let m = from_out.m;
        let row = |r: usize, s: f64| {
            [
                (s * m[r][0] * sv.0) as f32,
                (s * m[r][1] * sv.1) as f32,
                (s * m[r][2]) as f32,
                0.0,
            ]
        };
        let (tint, strength) = OVERLAY_TINT;
        let values: Vec<f32> = row(0, sm.0)
            .into_iter()
            .chain(row(1, sm.1))
            .chain([tint[0], tint[1], tint[2], strength])
            .collect();
        let params = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mask overlay params"),
                contents: bytemuck::cast_slice(&values),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let key = {
            let mut h = DefaultHasher::new();
            let source = match &viewed {
                Viewed::Node { key, .. } => *key,
                Viewed::Source { level } => u64::from(*level),
            };
            ("mask overlay", source, mask_key).hash(&mut h);
            values.iter().for_each(|v| v.to_bits().hash(&mut h));
            h.finish()
        };
        keep.insert(key);
        if let Some(texture) = self.cache.get(key) {
            return Viewed::Node { key, texture };
        }
        let slot = (mask.id, level | OVERLAY_SLOT);
        let out = self.cache.texture(&self.device, slot, rendered);
        let input = match &viewed {
            Viewed::Source { level } => level_view(&self.source, *level),
            Viewed::Node { texture, .. } => view_of(texture),
        };
        let kernel = &self.kernels.mask_overlay;
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mask overlay"),
            layout: &kernel.layout,
            entries: &[
                tex_entry(0, &input),
                tex_entry(1, &view_of(&out)),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
                tex_entry(5, &view_of(&mask_texture)),
            ],
        });
        kernel.dispatch(&mut pass, &bind, rendered);
        drop(pass);
        self.cache.insert(key, slot, out.clone());
        Viewed::Node { key, texture: out }
    }

    /// A view of the viewed output reduced by `reduce` pyramid levels, building them if needed.
    fn reduced_view(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        viewed: &Viewed,
        size: (u32, u32),
        reduce: u32,
    ) -> wgpu::TextureView {
        let (key, texture) = match viewed {
            // The source already carries its full pyramid.
            Viewed::Source { level } => {
                let _ = encoder.begin_compute_pass(&self.pass("pyramid", 2));
                return level_view(&self.source, level + reduce);
            }
            Viewed::Node { key, texture } => (*key, texture.clone()),
        };
        if reduce == 0 {
            let _ = encoder.begin_compute_pass(&self.pass("pyramid", 2));
            return view_of(&texture);
        }
        if self.pyramid.as_ref().is_none_or(|p| p.base != size) {
            let half = level_size(size, 1);
            self.pyramid = Some(Pyramid {
                texture: working_texture(
                    &self.device,
                    "view pyramid",
                    half,
                    pyramid_levels(size) - 1,
                ),
                base: size,
                built: None,
            });
        }
        let pyramid = self.pyramid.as_ref().expect("just created");
        if pyramid.built != Some((key, reduce)) {
            let mut pass = encoder.begin_compute_pass(&self.pass("pyramid", 2));
            for level in 1..=reduce {
                let src = if level == 1 {
                    view_of(&texture)
                } else {
                    level_view(&pyramid.texture, level - 2)
                };
                let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("view pyramid"),
                    layout: &self.kernels.downsample.layout,
                    entries: &[
                        tex_entry(0, &src),
                        sampler_entry(1, &self.sampler),
                        tex_entry(2, &level_view(&pyramid.texture, level - 1)),
                    ],
                });
                self.kernels
                    .downsample
                    .dispatch(&mut pass, &bind, level_size(size, level));
            }
        } else {
            let _ = encoder.begin_compute_pass(&self.pass("pyramid", 2));
        }
        let view = level_view(&pyramid.texture, reduce - 1);
        if let Some(p) = &mut self.pyramid {
            p.built = Some((key, reduce));
        }
        view
    }

    /// Turns per-pass GPU timestamps on or off. Returns false if the device can't do it.
    ///
    /// When on, call [`read_timings_blocking`](Self::read_timings_blocking) after every
    /// [`render`](Self::render). That is meant for benchmarks, not the interactive path.
    pub fn set_profiling(&mut self, on: bool) -> bool {
        if !on {
            self.profiler = None;
            return true;
        }
        if !self
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            return false;
        }
        let size = QUERY_COUNT as u64 * 8;
        self.profiler = Some(Profiler {
            query_set: self.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("pass timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count: QUERY_COUNT,
            }),
            resolve: self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp resolve"),
                size,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readback: self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp readback"),
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            period_ns: self.queue.get_timestamp_period(),
        });
        true
    }

    /// Waits for the last render and returns its per-pass GPU times (profiling must be on and
    /// a display texture set).
    pub fn read_timings_blocking(&self) -> Option<GpuTimings> {
        let p = self.profiler.as_ref()?;
        let slice = p.readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let ticks: Vec<u64> = bytemuck::cast_slice(&slice.get_mapped_range().ok()?).to_vec();
        p.readback.unmap();
        let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 * p.period_ns as f64 / 1e6;
        Some(GpuTimings {
            nodes_ms: ms(ticks[0], ticks[1]),
            pyramid_ms: ms(ticks[2], ticks[3]),
            display_ms: ms(ticks[4], ticks[5]),
        })
    }

    /// Copies the display texture back to the CPU as tightly packed RGBA8 rows.
    ///
    /// For tests and tools only: the interactive path never reads pixels back.
    pub fn readback_display(&self) -> Option<(u32, u32, Vec<u8>)> {
        let display = self.display.as_ref()?;
        let (w, h, bytes) = self.readback(display, 0, 4);
        Some((w, h, bytes))
    }

    /// Renders the path to `view` without the display pass and reads the viewed output back
    /// in linear light. For tests and tools.
    /// The average colour (linear working space) of node `at`'s output (`None`: the photo)
    /// over a square `radius` pixels about `point` (fractions of its size), at full resolution,
    /// rendering what isn't cached: the White Balance eyedropper's sample.
    pub fn sample(
        &mut self,
        graph: &Graph,
        at: Option<NodeId>,
        point: (f64, f64),
        radius: u32,
    ) -> Option<[f32; 3]> {
        // Preset nodes run as their presets' nodes.
        let flat = graph.expanded();
        let graph: &Graph = &flat;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let (viewed, _, _) = self.encode_nodes(&mut encoder, graph, at, 0);
        crate::gpu::submit(&self.queue, encoder.finish());
        let (texture, mip) = match &viewed {
            Viewed::Source { level } => (self.source.clone(), *level),
            Viewed::Node { texture, .. } => (texture.clone(), 0),
        };
        let (w, h) = level_size((texture.width(), texture.height()), mip);
        let centre = |f: f64, n: u32| ((f * n as f64).floor() as i64).clamp(0, n as i64 - 1) as u32;
        let (cx, cy) = (centre(point.0, w), centre(point.1, h));
        let x0 = cx.saturating_sub(radius);
        let y0 = cy.saturating_sub(radius);
        let size = ((cx + radius + 1).min(w) - x0, (cy + radius + 1).min(h) - y0);
        let row = size.0 * 8;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sample"),
            size: padded as u64 * size.1 as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip,
                origin: wgpu::Origin3d { x: x0, y: y0, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(size.1),
                },
            },
            extent(size.0, size.1),
        );
        crate::gpu::submit(&self.queue, encoder.finish());
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let data = slice.get_mapped_range().ok()?;
        let mut sum = [0.0f64; 3];
        for y in 0..size.1 {
            let line = &data[(y * padded) as usize..(y * padded + row) as usize];
            for px in line.as_chunks::<8>().0 {
                for (c, s) in sum.iter_mut().enumerate() {
                    *s += f16_to_f32(u16::from_le_bytes([px[2 * c], px[2 * c + 1]])) as f64;
                }
            }
        }
        let n = (size.0 * size.1) as f64;
        Some(sum.map(|s| (s / n) as f32))
    }

    pub fn readback_output(
        &mut self,
        graph: &Graph,
        view: Option<NodeId>,
        quality: Quality,
    ) -> LinearImage {
        // Preset nodes run as their presets' nodes.
        let flat = graph.expanded();
        let graph: &Graph = &flat;
        let level = match quality {
            Quality::Full => 0,
            Quality::Proxy => self.proxy_level(),
        };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let (viewed, keep, _) = self.encode_nodes(&mut encoder, graph, view, level);
        crate::gpu::submit(&self.queue, encoder.finish());
        self.cache.trim(&keep);
        let (texture, mip) = match &viewed {
            Viewed::Source { level } => (self.source.clone(), *level),
            Viewed::Node { texture, .. } => (texture.clone(), 0),
        };
        let (width, height, bytes) = self.readback(&texture, mip, 8);
        let rgba = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f16_to_f32(u16::from_le_bytes(*b)))
            .collect();
        LinearImage {
            width,
            height,
            rgba,
        }
    }

    fn readback(&self, texture: &wgpu::Texture, mip: u32, bpp: u32) -> (u32, u32, Vec<u8>) {
        let mut out = Vec::new();
        let (w, h) = self.readback_rows(texture, mip, bpp, |row| out.extend_from_slice(row));
        (w, h, out)
    }

    /// Copies a texture level back to the CPU, handing each row of `bpp`-byte texels to `row`.
    fn readback_rows(
        &self,
        texture: &wgpu::Texture,
        mip: u32,
        bpp: u32,
        mut row_out: impl FnMut(&[u8]),
    ) -> (u32, u32) {
        let (w, h) = level_size((texture.width(), texture.height()), mip);
        let row = w * bpp;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: padded as u64 * h as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: mip,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            extent(w, h),
        );
        crate::gpu::submit(&self.queue, encoder.finish());
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("readback");
        let mapped = slice.get_mapped_range().expect("mapped");
        for y in 0..h as usize {
            let start = y * padded as usize;
            row_out(&mapped[start..start + row as usize]);
        }
        (w, h)
    }
}

fn view_of(texture: &wgpu::Texture) -> wgpu::TextureView {
    view(texture)
}

fn buffer_entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}

/// Cache key of `node`'s output given the key of its input.
fn hash_shape(shape: &Shape, h: &mut DefaultHasher) {
    let point = |p: &[f32; 2], h: &mut DefaultHasher| {
        p[0].to_bits().hash(h);
        p[1].to_bits().hash(h);
    };
    match shape {
        Shape::Bezier(points) => {
            0u8.hash(h);
            for p in points {
                point(&p.at, h);
                point(&p.before, h);
                point(&p.after, h);
            }
        }
        Shape::Paint(strokes) => {
            1u8.hash(h);
            for s in strokes {
                (
                    s.radius.to_bits(),
                    s.hardness.to_bits(),
                    s.opacity.to_bits(),
                    s.erase,
                )
                    .hash(h);
                s.points.len().hash(h);
                for p in &s.points {
                    point(p, h);
                }
            }
        }
    }
}

/// The viewed node, if it is a mask.
fn viewed_mask(graph: &Graph, view: Option<NodeId>) -> Option<&Node> {
    view.and_then(|id| graph.node(id))
        .filter(|n| n.kind.is_mask())
}

/// Cache key of `node`'s output (its mask trees included) after `input`.
fn step_key(input: u64, graph: &Graph, node: &Node) -> u64 {
    node.masks.iter().fold(node_key(input, node), |key, root| {
        tree_key(key, graph, *root)
    })
}

/// `key` with the mask tree ending at `root`: every node's settings and whether it is on.
fn tree_key(key: u64, graph: &Graph, root: NodeId) -> u64 {
    let mut key = key;
    for id in graph.mask_subtree(root) {
        if let Some(n) = graph.node(id) {
            key = node_key(key ^ n.enabled as u64, n);
        }
    }
    key
}

/// Cache key of `mask` (its tree) shown in grey on the image keyed `input`.
fn mask_view_key(input: u64, graph: &Graph, mask: &Node) -> u64 {
    tree_key(input ^ 0x6d61_736b_7669_6577, graph, mask.id)
}

fn node_key(input: u64, node: &Node) -> u64 {
    let mut h = DefaultHasher::new();
    input.hash(&mut h);
    (node.id, node.kind, node.version).hash(&mut h);
    if let Some(shape) = &node.shape {
        hash_shape(shape, &mut h);
    }
    for (key, value) in node.params.iter() {
        key.hash(&mut h);
        hash_value(value, &mut h);
    }
    h.finish()
}

fn hash_value(value: &Value, h: &mut DefaultHasher) {
    match value {
        Value::Float(v) => v.to_bits().hash(h),
        Value::Bool(v) => v.hash(h),
        Value::Choice(v) | Value::Text(v) => v.hash(h),
        Value::Points(points) => {
            for p in points {
                (p[0].to_bits(), p[1].to_bits()).hash(h);
            }
        }
    }
}

/// Cache keys of a Film node's intermediates, from the settings each depends on (`None`: that
/// pass is off).
struct FilmKeys {
    halation: Option<u64>,
    density: u64,
    edge: Option<u64>,
    glow: Option<u64>,
}

impl FilmKeys {
    /// For `node` (as `film`) on the image keyed `input`, of `size`.
    fn new(input: u64, size: (u32, u32), node: &Node, film: &FilmNode) -> Self {
        let hash = |base: u64, stage: &str, keys: &[&str]| {
            let mut h = DefaultHasher::new();
            (base, size, stage).hash(&mut h);
            for key in keys {
                key.hash(&mut h);
                if let Some(v) = node.params.get(key) {
                    hash_value(v, &mut h);
                }
            }
            h.finish()
        };
        const NEGATIVE: [&str; 4] = ["stock", "exposure", "push", "input"];
        let halation = (film.halation > 0.0).then(|| {
            hash(
                input,
                "halation",
                &[
                    &NEGATIVE[..],
                    &["halation_amount", "halation_radius", "format"],
                ]
                .concat(),
            )
        });
        let density = hash(input ^ halation.unwrap_or(0), "density", &NEGATIVE);
        let edge = (film.edge > 0.0).then(|| hash(density, "edge", &["format"]));
        let glow = (film.bloom > 0.0).then(|| {
            hash(
                density ^ edge.unwrap_or(0),
                "glow",
                &[
                    "paper",
                    "print_exposure",
                    "cyan",
                    "magenta",
                    "yellow",
                    "grade",
                    "format",
                ],
            )
        });
        FilmKeys {
            halation,
            density,
            edge,
            glow,
        }
    }

    fn all(&self) -> impl Iterator<Item = u64> + use<> {
        [self.halation, Some(self.density), self.edge, self.glow]
            .into_iter()
            .flatten()
    }
}
