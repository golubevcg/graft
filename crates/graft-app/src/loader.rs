//! Background loading: decoding the open photo (and the one compared with it) for editing, thumbnails for the strip and
//! the drawer (and making every photo's ahead of time), and the drawer's quick-look previews.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use graft_core::presets::Start;
use graft_library::{PREVIEW_EDGE, ThumbnailCache};
use graft_render::{SourceImage, size_for_megapixels};
use image::RgbaImage;

use crate::render_thread::{Message, PhotoKey, RenderThread};

pub enum LoadEvent {
    Thumbnail {
        photo: PhotoKey,
        image: RgbaImage,
    },
    Preview {
        photo: PhotoKey,
        image: RgbaImage,
    },
    /// `start`: what a RAW photo's exposure starts at (stops; see `SourceImage::start`).
    Decoded {
        photo: PhotoKey,
        start: Option<f64>,
        millis: f64,
    },
    Failed {
        photo: PhotoKey,
        message: String,
    },
}

type Notify = Arc<dyn Fn(LoadEvent) + Send + Sync>;

pub struct Loader {
    decode: Sender<(PhotoKey, PathBuf)>,
    thumbs: Sender<(PhotoKey, PathBuf)>,
    previews: Sender<(PhotoKey, PathBuf)>,
    warm: Sender<Vec<PathBuf>>,
    /// The photos the UI wants now; decodes of others are dropped.
    wanted: Wanted,
}

#[derive(Clone, Default)]
struct Wanted(Arc<Mutex<Vec<PhotoKey>>>);

impl Wanted {
    fn has(&self, photo: PhotoKey) -> bool {
        self.0.lock().unwrap().contains(&photo)
    }
}

const THUMB_WORKERS: usize = 3;

impl Loader {
    /// `megapixels` resamples every photo to about that size (for benchmarks); `None` keeps
    /// each photo's own size.
    pub fn start(
        render: RenderThread,
        cache: ThumbnailCache,
        megapixels: Option<f64>,
        notify: impl Fn(LoadEvent) + Send + Sync + 'static,
    ) -> Self {
        let notify: Notify = Arc::new(notify);
        let wanted = Wanted::default();

        let (decode, decode_rx) = channel();
        {
            let (notify, wanted) = (notify.clone(), wanted.clone());
            std::thread::Builder::new()
                .name("decode".into())
                .spawn(move || decode_loop(decode_rx, render, megapixels, wanted, notify))
                .expect("spawn decode thread");
        }

        let (thumbs, thumbs_rx) = channel::<(PhotoKey, PathBuf)>();
        let thumbs_rx = Arc::new(Mutex::new(thumbs_rx));
        let cache = Arc::new(cache);
        for i in 0..THUMB_WORKERS {
            let (rx, cache, notify) = (thumbs_rx.clone(), cache.clone(), notify.clone());
            std::thread::Builder::new()
                .name(format!("thumbnails {i}"))
                .spawn(move || {
                    loop {
                        let job = rx.lock().unwrap().recv();
                        let Ok((photo, path)) = job else { return };
                        match cache.get(&path) {
                            Ok(image) => notify(LoadEvent::Thumbnail { photo, image }),
                            Err(e) => eprintln!("[graft] no thumbnail for {}: {e}", path.display()),
                        }
                    }
                })
                .expect("spawn thumbnail thread");
        }
        // Quick look: only the newest request matters.
        let (previews, previews_rx) = channel::<(PhotoKey, PathBuf)>();
        {
            let notify = notify.clone();
            std::thread::Builder::new()
                .name("previews".into())
                .spawn(move || {
                    while let Ok(mut job) = previews_rx.recv() {
                        while let Ok(newer) = previews_rx.try_recv() {
                            job = newer;
                        }
                        let (photo, path) = job;
                        match graft_library::preview(&path, PREVIEW_EDGE) {
                            Ok(image) => notify(LoadEvent::Preview { photo, image }),
                            Err(e) => eprintln!("[graft] no preview of {}: {e}", path.display()),
                        }
                    }
                })
                .expect("spawn preview thread");
        }

        // Thumbnails made ahead of time, one at a time, behind the ones on screen.
        let (warm, warm_rx) = channel::<Vec<PathBuf>>();
        std::thread::Builder::new()
            .name("thumbnails ahead".into())
            .spawn(move || {
                while let Ok(paths) = warm_rx.recv() {
                    for path in paths {
                        if !cache.has(&path)
                            && let Err(e) = cache.get(&path)
                        {
                            eprintln!("[graft] no thumbnail for {}: {e}", path.display());
                        }
                    }
                }
            })
            .expect("spawn thumbnail thread");
        Loader {
            decode,
            thumbs,
            previews,
            warm,
            wanted,
        }
    }

    /// A large view of `path` for the quick look.
    pub fn preview(&self, photo: PhotoKey, path: PathBuf) {
        let _ = self.previews.send((photo, path));
    }

    /// Makes the thumbnails of `paths` that aren't on disk yet (nothing comes back).
    pub fn warm(&self, paths: Vec<PathBuf>) {
        let _ = self.warm.send(paths);
    }

    /// The photos wanted now: a decode of any other, waiting or under way, is dropped.
    pub fn want(&self, photos: Vec<PhotoKey>) {
        *self.wanted.0.lock().unwrap() = photos;
    }

    /// Decodes `path`, a photo wanted, and hands it to the render thread.
    pub fn load(&self, photo: PhotoKey, path: PathBuf) {
        let _ = self.decode.send((photo, path));
    }

    pub fn thumbnail(&self, photo: PhotoKey, path: PathBuf) {
        let _ = self.thumbs.send((photo, path));
    }
}

fn decode_loop(
    rx: Receiver<(PhotoKey, PathBuf)>,
    render: RenderThread,
    megapixels: Option<f64>,
    wanted: Wanted,
    notify: Notify,
) {
    while let Ok((photo, path)) = rx.recv() {
        if !wanted.has(photo) {
            continue; // The user moved on.
        }
        let t = Instant::now();
        match SourceImage::load_fast(&path) {
            Ok(source) => {
                if !wanted.has(photo) {
                    continue; // The user moved on while this decoded.
                }
                let working = match megapixels {
                    Some(mp) => size_for_megapixels(source.width, source.height, mp),
                    None => (source.width, source.height),
                };
                // A RAW without a picture of the camera's to go by: what most start near.
                let start = source
                    .is_raw()
                    .then(|| source.start.unwrap_or(Start::Guess.ev()));
                notify(LoadEvent::Decoded {
                    photo,
                    start,
                    millis: t.elapsed().as_secs_f64() * 1e3,
                });
                // Show it now; refine it (X-Trans: Markesteijn demosaicing) and swap it in.
                let better = source.refinable().then(|| source.clone());
                render.send(Message::Load {
                    photo,
                    source,
                    working,
                });
                // On its own thread, so choosing another photo meanwhile isn't held up.
                if let Some(mut better) = better
                    && wanted.has(photo)
                {
                    let (render, wanted) = (render.clone(), wanted.clone());
                    std::thread::spawn(move || {
                        let t = Instant::now();
                        better.refine();
                        if wanted.has(photo) && !better.refinable() {
                            println!(
                                "[graft] refined photo {photo} in {:.0} ms",
                                t.elapsed().as_secs_f64() * 1e3
                            );
                            render.send(Message::Refine {
                                photo,
                                source: better,
                            });
                        }
                    });
                }
            }
            Err(e) => notify(LoadEvent::Failed {
                photo,
                message: format!("{}: {e}", path.display()),
            }),
        }
    }
}
