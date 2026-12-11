//! The render thread: owns the [`Renderer`] of the current photo, renders the newest request,
//! exports, and hands finished frames to the UI.
//!
//! Requests carry an immutable graph snapshot, so there are no locks between the UI and the
//! engine. Requests that arrive while one is rendering are coalesced into the newest one. A
//! settled request (`Quality::Full`) is rendered progressively: first the proxy (fast, shows
//! the change at once even with the GPU at idle clocks), then full resolution, unless a newer
//! request arrives in between.
//!
//! **Getting results on screen without an extra frame.** The engine and Slint share one GPU
//! queue, and the display texture is imported into Slint once. So anything the render thread
//! has *submitted* before Slint submits a frame is in that frame; no hand-off through the event
//! loop is needed. The render thread records each submission in a [`SubmitLog`]; at the start
//! of every frame (`BeforeRendering`) the UI thread waits briefly, at most a few milliseconds,
//! for the request it last sent to be submitted (encoding a proxy takes well under a
//! millisecond of CPU), then draws. The event-loop delivery ([`Frame`]) is still used for what
//! the UI must change itself: a new display texture when the size changes, and the photo's
//! placement.
//!
//! **The loupe** is drawn with every render (so it follows edits live), and on its own when it
//! moves or changes zoom ([`Message::Loupe`]): one small pass from the cached output, never a
//! render of the photo.
//!
//! **Thumbnails** (the presets' picker, [`Message::Thumbs`]) are rendered one at a time, only
//! while nothing else waits; a newer list replaces the one not yet done.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use graft_core::presets;
use graft_core::{Graph, NodeId};
use graft_render::{
    DisplayTransform, Gpu, Loupe, LoupePlacement, Quality, RenderInfo, Renderer, SourceImage,
    ViewTransform, wgpu,
};

use crate::latency::{FrameRecord, Input};
use crate::viewport::{Viewport, Zoom};

/// Which photo a message is about (the library's photo id).
pub type PhotoKey = u64;

#[derive(Clone)]
pub struct Request {
    /// Increases with every request.
    pub seq: u64,
    pub photo: PhotoKey,
    pub graph: Arc<Graph>,
    pub view: Option<NodeId>,
    /// `Proxy` while a slider is held; `Full` once the edit is settled.
    pub quality: Quality,
    pub viewport: Viewport,
    pub zoom: Zoom,
    /// Slider changes this request shows (for latency measurement).
    pub inputs: Vec<Input>,
    /// The loupe, when it is on.
    pub loupe: Option<Loupe>,
    /// A Tone Curve whose input's histogram the UI shows (sent when it changes).
    pub histogram: Option<NodeId>,
    /// The viewer's clipping warning: highlights, shadows (the display only).
    pub clip: [bool; 2],
    /// The selected mask, tinted over the photo where it is (the display only).
    pub overlay: Option<NodeId>,
    /// The split compare's divider (a fraction of the viewer's width): the photo before its
    /// edit left of it.
    pub split: Option<f32>,
}

pub enum Message {
    /// Make `source` the current photo (replaces the previous renderer and its cache).
    Load {
        photo: PhotoKey,
        source: SourceImage,
        working: (u32, u32),
    },
    Render(Request),
    /// The loupe moved, changed zoom, or was switched off: draw it again from the last render.
    Loupe {
        photo: PhotoKey,
        loupe: Option<Loupe>,
    },
    /// A better development of the current photo (progressive loading: X-Trans RAW files are
    /// demosaiced again on the CPU). Replaces the photo and renders the last request again.
    Refine {
        photo: PhotoKey,
        source: SourceImage,
    },
    /// The screen's colour space changed (the window moved to another monitor, or the
    /// profile was read at startup).
    Display(DisplayTransform),
    /// Export several photos (Export selected, all in folder, again): one each turn of the
    /// loop, the rest put back at the queue's end, so the photo on screen keeps rendering in
    /// between. A photo not on screen is decoded and rendered by a renderer of its own, then
    /// dropped.
    ExportBatch {
        items: Vec<ExportItem>,
        settings: graft_export::Settings,
    },
    /// The eyedropper: the average colour of `at`'s output (`None`: the photo) about `point`
    /// (fractions of its size), for White Balance node `node`.
    Sample {
        photo: PhotoKey,
        graph: Arc<Graph>,
        at: Option<NodeId>,
        point: (f64, f64),
        node: NodeId,
    },
    /// Small renders of the current photo (the presets' picker), replacing those not yet done
    /// (an empty list cancels them).
    Thumbs {
        photo: PhotoKey,
        jobs: Vec<ThumbJob>,
    },
    /// Render `view` (the chain's end) at full resolution and save it (see graft-export).
    /// `source` is the original, whose metadata the export carries.
    Export {
        photo: PhotoKey,
        graph: Arc<Graph>,
        view: Option<NodeId>,
        path: PathBuf,
        source: PathBuf,
        settings: graft_export::Settings,
    },
}

/// A thumbnail to render: `graph` to `view`, `width` pixels wide; `key` names it.
#[derive(Clone)]
pub struct ThumbJob {
    pub key: String,
    pub graph: Arc<Graph>,
    pub view: Option<NodeId>,
    pub width: u32,
}

/// One photo of a batch export: its file, its edit (to the node whose chain it renders) and
/// where it goes.
#[derive(Clone)]
pub struct ExportItem {
    pub photo: PhotoKey,
    pub source: PathBuf,
    pub graph: Arc<Graph>,
    pub view: Option<NodeId>,
    pub path: PathBuf,
}

/// A finished render, for the UI thread to place (and import, if the texture is new).
pub struct Frame {
    pub photo: PhotoKey,
    /// A new display texture to import into the UI (only when the size changed).
    pub texture: Option<wgpu::Texture>,
    /// A new loupe texture to import into the UI (the first time, or when its size changed).
    pub loupe: Option<wgpu::Texture>,
    pub display_size: (u32, u32),
    pub transform: ViewTransform,
    pub info: RenderInfo,
}

/// What the render thread tells the UI besides frames.
pub enum Event {
    Frame(Frame),
    /// The loupe drawn on its own: where it is now, and its texture if new.
    Loupe {
        photo: PhotoKey,
        texture: Option<wgpu::Texture>,
        placement: LoupePlacement,
    },
    Loaded {
        photo: PhotoKey,
        working: (u32, u32),
        /// The lens whose profile the Lens node uses (`None`: unknown lens, or not a RAW).
        lens: Option<String>,
    },
    Exported {
        path: PathBuf,
        result: Result<(u32, u32), String>,
    },
    /// The viewed image's brightness histogram (`graft_render::HISTOGRAM_BINS`) and clipped
    /// samples, live.
    ViewHistogram {
        photo: PhotoKey,
        counts: graft_render::ViewCounts,
    },
    /// The eyedropper's sample (linear working space) for White Balance node `node`.
    Sample {
        photo: PhotoKey,
        node: NodeId,
        colour: [f32; 3],
    },
    /// The brightness histogram of a Tone Curve's input (`graft_render::HISTOGRAM_BINS`).
    Histogram {
        photo: PhotoKey,
        node: NodeId,
        bins: Vec<u32>,
    },
    /// A thumbnail ([`Message::Thumbs`]): RGBA8 pixels in the display's colours.
    Thumb {
        photo: PhotoKey,
        key: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
}

/// What the render thread has submitted to the GPU queue so far.
#[derive(Default)]
pub struct Submitted {
    /// Newest request whose first render has been submitted (or dropped).
    pub seq: u64,
    /// Inputs shown by those submissions, not yet claimed by a UI frame.
    pub records: Vec<FrameRecord>,
}

#[derive(Clone, Default)]
pub struct SubmitLog(Arc<(Mutex<Submitted>, Condvar)>);

impl SubmitLog {
    fn record(&self, seq: u64, record: Option<FrameRecord>) {
        let (lock, cv) = &*self.0;
        let mut s = lock.lock().unwrap();
        s.seq = s.seq.max(seq);
        s.records.extend(record);
        cv.notify_all();
    }

    /// Waits up to `timeout` until request `seq` has been submitted, then takes the inputs
    /// submitted so far: the frame about to be drawn shows them.
    pub fn claim(&self, seq: u64, timeout: Duration) -> Vec<FrameRecord> {
        let (lock, cv) = &*self.0;
        let guard = lock.lock().unwrap();
        let (mut s, _) = cv
            .wait_timeout_while(guard, timeout, |s| s.seq < seq)
            .unwrap();
        std::mem::take(&mut s.records)
    }
}

#[derive(Clone)]
pub struct RenderThread {
    tx: Sender<Message>,
}

impl RenderThread {
    /// Starts the thread. `notify` runs on the render thread for every event; it should
    /// forward it to the UI thread.
    pub fn start(gpu: Gpu, log: SubmitLog, notify: impl Fn(Event) + Send + Sync + 'static) -> Self {
        let (tx, rx) = channel();
        let notify: Notify = Arc::new(notify);
        std::thread::Builder::new()
            .name("render".into())
            .spawn(move || Worker::new(gpu, log, notify).run(rx))
            .expect("spawn render thread");
        RenderThread { tx }
    }

    pub fn send(&self, message: Message) {
        let _ = self.tx.send(message);
    }
}

type Notify = Arc<dyn Fn(Event) + Send + Sync>;

struct Worker {
    gpu: Gpu,
    log: SubmitLog,
    notify: Notify,
    current: Option<(PhotoKey, Renderer)>,
    /// The newest request, kept until its photo is loaded.
    waiting: Option<Request>,
    /// The last request rendered (rendered again when the photo is refined).
    last: Option<Request>,
    display: DisplayTransform,
    /// Thumbnails still to render, for a photo.
    thumbs: VecDeque<(PhotoKey, ThumbJob)>,
}

impl Worker {
    fn new(gpu: Gpu, log: SubmitLog, notify: Notify) -> Self {
        Worker {
            gpu,
            log,
            notify,
            current: None,
            waiting: None,
            last: None,
            display: DisplayTransform::srgb(),
            thumbs: VecDeque::new(),
        }
    }

    fn run(mut self, rx: Receiver<Message>) {
        let mut queue: VecDeque<Message> = VecDeque::new();
        loop {
            if queue.is_empty() {
                if !drain(&rx, &mut queue) {
                    return;
                }
                // Idle: a thumbnail, then look again.
                if queue.is_empty() && !self.thumbs.is_empty() {
                    self.thumb();
                    continue;
                }
            }
            if queue.is_empty() {
                match rx.recv() {
                    Ok(m) => queue.push_back(m),
                    Err(_) => return, // UI gone.
                }
            }
            if !drain(&rx, &mut queue) {
                return;
            }
            let message = queue.pop_front().expect("non-empty");
            match message {
                Message::Load {
                    photo,
                    source,
                    working,
                } => {
                    // A later load in the queue supersedes this one.
                    if queue.iter().any(|m| matches!(m, Message::Load { .. })) {
                        continue;
                    }
                    self.current = None; // Free the old photo's GPU memory first.
                    let mut renderer = Renderer::new(&self.gpu, &source, working);
                    renderer.set_display_transform(self.display.clone());
                    let lens = renderer.lens_profile().map(|c| c.lens.clone());
                    self.current = Some((photo, renderer));
                    (self.notify)(Event::Loaded {
                        photo,
                        working,
                        lens,
                    });
                    if let Some(request) = self.waiting.take() {
                        queue.push_front(Message::Render(request));
                    }
                }
                Message::Render(mut request) => {
                    // Coalesce with the renders right behind it.
                    while let Some(Message::Render(_)) = queue.front() {
                        let Some(Message::Render(newer)) = queue.pop_front() else {
                            unreachable!()
                        };
                        request = merge(request, newer);
                    }
                    self.render(request, &rx, &mut queue);
                }
                Message::Sample {
                    photo,
                    graph,
                    at,
                    point,
                    node,
                } => {
                    let Some((_, renderer)) = self.current.as_mut().filter(|(p, _)| *p == photo)
                    else {
                        continue;
                    };
                    if let Ok(Some(colour)) =
                        catch_unwind(AssertUnwindSafe(|| renderer.sample(&graph, at, point, 3)))
                    {
                        (self.notify)(Event::Sample {
                            photo,
                            node,
                            colour,
                        });
                    }
                }
                Message::Loupe { photo, loupe } => {
                    // Only the newest matters, and a render queued after it draws it anyway.
                    if queue
                        .iter()
                        .any(|m| matches!(m, Message::Loupe { .. } | Message::Render(_)))
                    {
                        continue;
                    }
                    self.loupe(photo, loupe);
                }
                Message::Refine { photo, source } => {
                    let Some((_, renderer)) = self.current.as_mut().filter(|(p, _)| *p == photo)
                    else {
                        continue; // The user moved on.
                    };
                    renderer.replace_source(&source);
                    drop(source);
                    if let Some(mut last) = self.last.clone().filter(|r| r.photo == photo) {
                        last.inputs.clear();
                        last.quality = Quality::Full;
                        queue.push_front(Message::Render(last));
                    }
                }
                Message::Display(transform) => {
                    if let Some((_, renderer)) = &mut self.current {
                        renderer.set_display_transform(transform.clone());
                    }
                    self.display = transform;
                }
                Message::Thumbs { photo, jobs } => {
                    self.thumbs = jobs.into_iter().map(|j| (photo, j)).collect();
                }
                Message::Export {
                    photo,
                    graph,
                    view,
                    path,
                    source,
                    settings,
                } => self.export(photo, &graph, view, path, source, settings),
                Message::ExportBatch {
                    mut items,
                    settings,
                } => {
                    if items.is_empty() {
                        continue;
                    }
                    let item = items.remove(0);
                    if !items.is_empty() {
                        queue.push_back(Message::ExportBatch { items, settings });
                    }
                    self.export_other(item, settings);
                }
            }
        }
    }

    fn render(
        &mut self,
        mut request: Request,
        rx: &Receiver<Message>,
        queue: &mut VecDeque<Message>,
    ) {
        let Some((photo, renderer)) = self.current.as_mut().filter(|(p, _)| *p == request.photo)
        else {
            // Its photo is still loading: render it once loaded. Don't keep the UI waiting.
            self.log.record(request.seq, None);
            self.waiting = Some(request);
            return;
        };
        let photo = *photo;
        self.last = Some(request.clone());
        let viewer = request.viewport.viewer;
        if viewer.0 == 0 || viewer.1 == 0 {
            self.log.record(request.seq, None);
            return;
        }
        let mut texture = None;
        if renderer.display_size() != Some(viewer) {
            texture = Some(renderer.set_display_size(viewer.0, viewer.1));
        }
        let mut loupe = renderer.set_loupe(request.loupe);
        renderer.set_clip_warning(request.clip[0], request.clip[1]);
        renderer.set_mask_overlay(request.overlay);
        renderer.set_compare(
            request
                .split
                .map(|f| (Arc::new(request.graph.geometry_only()), f * viewer.0 as f32)),
        );
        let output = request
            .graph
            .output_size(request.view, renderer.working_size());
        let transform = request.viewport.transform(request.zoom, output);
        renderer.set_view_transform(Some(transform));
        // A proxy first, unless everything is already cached at full resolution (panning):
        // then the full render is just as quick.
        let progressive = request.quality == Quality::Full
            && renderer.proxy_level() > 0
            && !renderer.is_cached(&request.graph, request.view);
        let stages: &[Quality] = if progressive {
            &[Quality::Proxy, Quality::Full]
        } else {
            &[request.quality]
        };
        for (i, &quality) in stages.iter().enumerate() {
            if i > 0 {
                if !drain(rx, queue) {
                    return;
                }
                if !queue.is_empty() {
                    break; // Something newer to do first.
                }
            }
            let rendered = catch_unwind(AssertUnwindSafe(|| {
                renderer.render(&request.graph, request.view, quality)
            }));
            let info = match rendered {
                Ok(info) => info,
                Err(_) => {
                    // Phase 1 stability (docs/ARCHITECTURE.md): survive a failed render job.
                    eprintln!("[graft] render job panicked; waiting for the next edit");
                    self.log.record(request.seq, None);
                    break;
                }
            };
            let record = (!request.inputs.is_empty()).then(|| FrameRecord {
                inputs: std::mem::take(&mut request.inputs),
                engine_submitted: Instant::now(),
            });
            self.log.record(request.seq, record);
            (self.notify)(Event::Frame(Frame {
                photo,
                texture: texture.take(),
                loupe: loupe.take(),
                display_size: viewer,
                transform,
                info,
            }));
            // The viewed image's histogram: whenever ready while dragging, and the settled one.
            if let Ok(Some(counts)) = catch_unwind(AssertUnwindSafe(|| {
                renderer.take_view_histogram(quality == Quality::Full)
            })) {
                (self.notify)(Event::ViewHistogram { photo, counts });
            }
            // Settled: the Tone Curve's histogram, if its input changed.
            if quality == Quality::Full
                && let Some(node) = request.histogram
                && let Ok(Some(bins)) = catch_unwind(AssertUnwindSafe(|| {
                    renderer.input_histogram(&request.graph, node)
                }))
            {
                (self.notify)(Event::Histogram { photo, node, bins });
            }
        }
    }

    /// Renders the next thumbnail (dropped if its photo isn't the one loaded any more).
    fn thumb(&mut self) {
        let Some((photo, job)) = self.thumbs.pop_front() else {
            return;
        };
        let Some((_, renderer)) = self.current.as_mut().filter(|(p, _)| *p == photo) else {
            self.thumbs.retain(|(p, _)| *p != photo);
            return;
        };
        let rendered = catch_unwind(AssertUnwindSafe(|| {
            renderer.render_small(&job.graph, job.view, job.width)
        }));
        if let Ok(Some((width, height, rgba))) = rendered {
            (self.notify)(Event::Thumb {
                photo,
                key: job.key,
                width,
                height,
                rgba,
            });
        }
    }

    /// Draws the loupe on its own, from the last render.
    fn loupe(&mut self, photo: PhotoKey, loupe: Option<Loupe>) {
        let Some((_, renderer)) = self.current.as_mut().filter(|(p, _)| *p == photo) else {
            return;
        };
        if let Some(last) = &mut self.last {
            last.loupe = loupe; // A refined photo renders again with it.
        }
        let texture = renderer.set_loupe(loupe);
        let drawn = catch_unwind(AssertUnwindSafe(|| renderer.render_loupe()));
        if let Ok(Some(placement)) = drawn {
            (self.notify)(Event::Loupe {
                photo,
                texture,
                placement,
            });
        }
    }

    /// Exports a photo of a batch: with the renderer on screen if it is that photo, else with
    /// one of its own for the time it takes.
    fn export_other(&mut self, item: ExportItem, settings: graft_export::Settings) {
        let ExportItem {
            photo,
            source,
            graph,
            view,
            path,
        } = item;
        if self.current.as_ref().is_some_and(|(p, _)| *p == photo) {
            self.export(photo, &graph, view, path, source, settings);
            return;
        }
        let rendered = catch_unwind(AssertUnwindSafe(|| {
            let image = SourceImage::load(&source).map_err(|e| e.to_string())?;
            let mut renderer = Renderer::new(&self.gpu, &image, (image.width, image.height));
            // A RAW never opened: its exposure was a guess until now.
            let start = image.start.unwrap_or(presets::Start::Guess.ev());
            let graph = presets::measured(&graph, start).map_or(graph, Arc::new);
            Ok::<_, String>(renderer.render_linear(&graph, view))
        }));
        let (width, height, rgba) = match rendered {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                (self.notify)(Event::Exported {
                    path,
                    result: Err(e),
                });
                return;
            }
            Err(_) => {
                (self.notify)(Event::Exported {
                    path,
                    result: Err("rendering failed".into()),
                });
                return;
            }
        };
        let notify = self.notify.clone();
        std::thread::spawn(move || {
            let image = graft_export::Linear {
                width,
                height,
                rgba,
            };
            let metadata = graft_export::Metadata::read(&source);
            let result = graft_export::write(&path, &image, &settings, &metadata)
                .map(|_| (width, height))
                .map_err(|e| e.to_string());
            notify(Event::Exported { path, result });
        });
    }

    fn export(
        &mut self,
        photo: PhotoKey,
        graph: &Graph,
        view: Option<NodeId>,
        path: PathBuf,
        source: PathBuf,
        settings: graft_export::Settings,
    ) {
        let Some((_, renderer)) = self.current.as_mut().filter(|(p, _)| *p == photo) else {
            (self.notify)(Event::Exported {
                path,
                result: Err("the photo changed before the export started".into()),
            });
            return;
        };
        let rendered = catch_unwind(AssertUnwindSafe(|| renderer.render_linear(graph, view)));
        let Ok((width, height, rgba)) = rendered else {
            (self.notify)(Event::Exported {
                path,
                result: Err("rendering failed".into()),
            });
            return;
        };
        // Encoding a large image takes a moment: do it off the render thread, which goes back
        // to serving edits straight away.
        let notify = self.notify.clone();
        std::thread::spawn(move || {
            let image = graft_export::Linear {
                width,
                height,
                rgba,
            };
            let metadata = graft_export::Metadata::read(&source);
            let result = graft_export::write(&path, &image, &settings, &metadata)
                .map(|_| (width, height))
                .map_err(|e| e.to_string());
            notify(Event::Exported { path, result });
        });
    }
}

/// Moves every message waiting in the channel onto `queue`. False if the UI is gone.
fn drain(rx: &Receiver<Message>, queue: &mut VecDeque<Message>) -> bool {
    loop {
        match rx.try_recv() {
            Ok(m) => queue.push_back(m),
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => return false,
        }
    }
}

fn merge(older: Request, mut newer: Request) -> Request {
    let mut inputs = older.inputs;
    inputs.append(&mut newer.inputs);
    newer.inputs = inputs;
    newer
}
