//! Comparing two photos: with exactly two picked in the strip, the photo toolbar shows either
//! of them (A or B, at once: both are held by the render thread), or both side by side, zoomed
//! and moved together. docs/PRODUCT.md, "Comparing two photos".
//!
//! One of the two is always the open photo: its nodes, histogram and tools, as ever. The other
//! is only looked at, until it is clicked (or its letter is).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use graft_core::{Graph, NodeId};
use graft_library::{Flag, PhotoId};
use graft_render::{Quality, ViewCounts, ViewTransform};
use slint::ComponentHandle;

use crate::render_thread::{Message, Request};
use crate::viewport::{Viewport, Zoom};
use crate::{
    AppWindow, Compared, State, for_photo, load_edit, request, select_photo, show_message, with_ui,
};

/// Two photos picked this long: the other is loaded too, so its first look is instant. (Not at
/// once: a pick may be going on to a third.)
const LOAD_BOTH: Duration = Duration::from_millis(400);

#[derive(Default)]
pub(crate) struct Compare {
    /// The two picked, in the strip's order: A and B.
    pub pair: Option<[PhotoId; 2]>,
    /// They are being compared (the other was looked at): stars, presets and pastes go to the
    /// open one alone.
    pub on: bool,
    /// Both shown, side by side.
    pub beside: bool,
    /// The render thread holds both.
    both: bool,
    /// The photos it holds, or is about to: the open one, and the other.
    held: Vec<PhotoId>,
    /// What it last drew of each.
    views: HashMap<PhotoId, View>,
    /// What the other photo was last asked to show.
    asked: Option<Asked>,
    timer: slint::Timer,
}

/// A photo as last drawn.
#[derive(Clone)]
pub(crate) struct View {
    pub image: slint::Image,
    /// The texture's size, physical pixels.
    pub size: (u32, u32),
    pub transform: ViewTransform,
    pub output: (u32, u32),
    pub histogram: Option<Rc<ViewCounts>>,
}

struct Asked {
    photo: PhotoId,
    graph: Arc<Graph>,
    view: Option<NodeId>,
    viewport: Viewport,
    zoom: Zoom,
    clip: [bool; 2],
}

/// The one of the two that isn't open.
pub(crate) fn other(s: &State) -> Option<PhotoId> {
    let [a, b] = s.compare.pair?;
    Some(if s.photo == Some(a) { b } else { a })
}

/// Whether opening `id` is going from one of the two to the other: the zoom stays, and it is
/// there at once.
pub(crate) fn swaps(s: &State, id: PhotoId) -> bool {
    s.compare.pair.is_some_and(|pair| {
        pair.contains(&id)
            && s.photo.is_some_and(|p| p != id)
            && pair.iter().all(|p| s.picked.contains(p))
    })
}

/// The pick, the photo or the list changed: which two there are to compare, if any.
pub(crate) fn update_pair(app: &AppWindow, s: &mut State) {
    let pair = match s.picked[..] {
        [x, y] if x != y && s.photo.is_some_and(|p| p == x || p == y) => match s.compare.pair {
            // The same two keep their letters, however the strip is sorted by now.
            Some(old) if old.contains(&x) && old.contains(&y) => Some(old),
            _ => {
                let place = |id: PhotoId| {
                    let at = s.browse.list.iter().position(|p| *p == id);
                    at.unwrap_or(usize::MAX)
                };
                Some(if place(y) < place(x) { [y, x] } else { [x, y] })
            }
        },
        _ => None,
    };
    if pair != s.compare.pair {
        s.compare.pair = pair;
        s.compare.on = false;
        s.compare.both = false;
        s.compare.beside = false;
        app.set_beside(false);
        s.compare.timer.stop();
        if pair.is_some() {
            s.compare
                .timer
                .start(slint::TimerMode::SingleShot, LOAD_BOTH, || {
                    with_ui(|app, s| {
                        s.compare.both = s.compare.pair.is_some();
                        hold(s);
                        request_other(app, s);
                    });
                });
        }
        hold(s);
    }
    app.set_pair(pair.is_some());
    let Some(pair) = pair else { return };
    app.set_pair_open(i32::from(s.photo == Some(pair[1])));
    let about = |id: PhotoId| {
        let photo = s.library.photo(id);
        Compared {
            name: photo.map(|p| p.name()).unwrap_or_default().into(),
            rating: photo.map_or(0, |p| p.rating as i32),
            flag: match photo.map(|p| p.flag) {
                Some(Flag::Picked) => 1,
                Some(Flag::Rejected) => -1,
                _ => 0,
            },
        }
    };
    app.set_pair_a(about(pair[0]));
    app.set_pair_b(about(pair[1]));
}

/// 1 for A, 2 for B, 0 for any other photo (the letters on the strip's thumbnails).
pub(crate) fn letter(pair: Option<[PhotoId; 2]>, id: PhotoId) -> i32 {
    pair.and_then(|pair| pair.iter().position(|p| *p == id))
        .map_or(0, |i| i as i32 + 1)
}

/// Has the render thread hold the open photo, and the other once it is to be compared; any
/// other is let go.
pub(crate) fn hold(s: &mut State) {
    let mut wanted: Vec<PhotoId> = s.photo.into_iter().collect();
    if s.compare.both {
        wanted.extend(other(s));
    }
    let same = wanted.len() == s.compare.held.len();
    if same && wanted.iter().all(|p| s.compare.held.contains(p)) {
        return;
    }
    let c = &mut s.compare;
    c.held.retain(|p| wanted.contains(p));
    c.views.retain(|p, _| wanted.contains(p));
    c.asked = None;
    let keys: Vec<u64> = wanted.iter().map(|p| p.0).collect();
    s.loader.want(keys.clone());
    s.render.send(Message::Keep(keys));
    for id in wanted {
        if let Some(photo) = s.library.photo(id)
            && !s.compare.held.contains(&id)
        {
            s.compare.held.push(id);
            s.loader.load(id.0, photo.path.clone());
        }
    }
}

/// Photo `id` couldn't be read: opening it again tries again.
pub(crate) fn failed(s: &mut State, id: PhotoId) {
    s.compare.held.retain(|p| *p != id);
}

/// A frame of photo `id`: kept (`image`: its texture, if new). False if it is one let go since.
pub(crate) fn keep_frame(
    s: &mut State,
    id: PhotoId,
    image: Option<slint::Image>,
    size: (u32, u32),
    transform: ViewTransform,
    output: (u32, u32),
) -> bool {
    let c = &mut s.compare;
    if !c.held.contains(&id) {
        return false;
    }
    let before = c.views.remove(&id);
    let (old, histogram) = before.map_or((None, None), |v| (Some(v.image), v.histogram));
    let Some(image) = image.or(old) else {
        return false;
    };
    let view = View {
        image,
        size,
        transform,
        output,
        histogram,
    };
    c.views.insert(id, view);
    true
}

pub(crate) fn keep_histogram(s: &mut State, id: PhotoId, counts: Rc<ViewCounts>) {
    if let Some(view) = s.compare.views.get_mut(&id) {
        view.histogram = Some(counts);
    }
}

pub(crate) fn view(s: &State, id: PhotoId) -> Option<View> {
    s.compare.views.get(&id).cloned()
}

/// The output size of photo `id` as it is shown, once it is loaded.
fn output_of(s: &State, id: PhotoId) -> Option<(u32, u32)> {
    let doc = &s.edits.get(&id)?.doc;
    let view = doc.view().filter(|_| !s.before);
    Some(doc.graph().output_size(view, *s.working.get(&id)?))
}

/// The zoom at which `to` shows what `from` shows now.
pub(crate) fn linked_zoom(s: &State, from: PhotoId, to: PhotoId) -> Zoom {
    match (output_of(s, from), output_of(s, to)) {
        (Some(a), Some(b)) => s.viewport.linked(s.zoom, a, b),
        _ => s.zoom,
    }
}

/// Asks for the other photo as it is to show: side by side, zoomed as the open one; else once,
/// so that it is there when it is looked at. Called with every request for the open photo: it
/// asks only for what changed.
pub(crate) fn request_other(app: &AppWindow, s: &mut State) {
    let (Some(open), Some(id)) = (s.photo, other(s).filter(|_| s.compare.both)) else {
        return;
    };
    let Some(path) = s.library.photo(id).map(|p| p.path.clone()) else {
        return;
    };
    load_edit(app, s, id, &path);
    let Some(doc) = s.edits.get(&id).map(|e| &e.doc) else {
        return;
    };
    let new = Asked {
        photo: id,
        graph: doc.graph().clone(),
        view: doc.view().filter(|_| !s.before),
        viewport: s.viewport,
        zoom: linked_zoom(s, open, id),
        clip: s.clip,
    };
    let c = &s.compare;
    if c.asked.as_ref().is_some_and(|a| {
        a.photo == new.photo
            && a.viewport == new.viewport
            && Arc::ptr_eq(&a.graph, &new.graph)
            && (!c.beside || (a.view == new.view && a.zoom == new.zoom && a.clip == new.clip))
    }) {
        return;
    }
    s.sent_seq += 1;
    s.render.send(Message::Render(Request {
        seq: s.sent_seq,
        photo: id.0,
        graph: for_photo(s, id, new.graph.clone()),
        view: new.view,
        quality: Quality::Full,
        viewport: new.viewport,
        zoom: new.zoom,
        inputs: Vec::new(),
        loupe: None,
        histogram: None,
        clip: new.clip,
        clipped_only: None,
        overlay: None,
        split: None,
        settle: false,
    }));
    s.compare.asked = Some(new);
}

/// Side by side: the other photo in its half, as last drawn (or its thumbnail until it is).
pub(crate) fn show_other(app: &AppWindow, s: &State) {
    let Some(id) = other(s).filter(|_| s.compare.beside) else {
        return;
    };
    app.set_other_placeholder(s.thumbs.get(&id).cloned().unwrap_or_default());
    let view = s.compare.views.get(&id);
    app.set_other_ready(view.is_some());
    let Some(view) = view else { return };
    // On whole physical pixels, as the open photo (`place`).
    let sf = app.window().scale_factor();
    app.set_other_photo(view.image.clone());
    app.set_other_photo_x((app.get_other_x() * sf).round() / sf);
    app.set_other_photo_y((app.get_viewer_y() * sf).round() / sf);
    app.set_other_photo_width(view.size.0 as f32 / sf);
    app.set_other_photo_height(view.size.1 as f32 / sf);
}

/// Opens A (0), B (1), or the one that isn't open (-1).
pub(crate) fn show(app: &AppWindow, s: &mut State, which: i32) {
    let Some(pair) = s.compare.pair else { return };
    let to = match which {
        0 => pair[0],
        1 => pair[1],
        _ => other(s).unwrap_or(pair[0]),
    };
    s.compare.on = true;
    s.compare.both = true;
    if s.photo == Some(to) {
        hold(s);
    } else {
        select_photo(app, s, to);
    }
}

fn set_beside(app: &AppWindow, s: &mut State, on: bool) {
    if on && s.compare.pair.is_none() {
        let text = "Ctrl-click a second photo in the strip to compare";
        show_message(app, s, text.into());
        return;
    }
    if s.compare.beside == on {
        return;
    }
    s.compare.beside = on;
    if on {
        s.compare.on = true;
        s.compare.both = true;
    }
    hold(s);
    app.set_beside(on);
    show_other(app, s);
    request(app, s, Quality::Full);
}

pub(crate) fn wire(app: &AppWindow) {
    app.on_compare_show(|which| with_ui(|app, s| show(app, s, which)));
    app.on_compare_beside(|| {
        with_ui(|app, s| {
            let on = !s.compare.beside;
            set_beside(app, s, on);
        });
    });
}
