//! The presets on screen (docs/PRODUCT.md, "Presets"): the picker opened from the Preset card,
//! a Preset node's Preset box or Add node › Preset…; its list (thumbnails, folds, stars, the
//! search); a hovered preset previewed on the photo once the pointer rests on it, and put back
//! when it leaves; choosing one; the rows' and groups' menus; saving the edit as a preset; and
//! Preset nodes following their presets.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use graft_core::presets::{Preset, Start};
use graft_core::{Command, Graph, NodeId, NodeKind};
use graft_library::PhotoId;
use graft_render::Quality;
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::picker::{self, Picker, Preview, Row, Target};
use crate::render_thread::{Message, ThumbJob};
use crate::user_presets::Library;
use crate::{AppWindow, PickerGroup, PickerRow, SaveNode, State};

/// How long the pointer rests on a row before the photo previews it, and is off the list
/// before the preview goes (moving down the list doesn't flash the edit in between).
const SETTLE: Duration = Duration::from_millis(80);
/// Thumbnails' graphs are numbered from here, so their cache slots aren't the edit's.
const THUMB_IDS: u32 = 100_000;
/// Thumbnails kept, of every photo, before those of other photos are let go.
const THUMBS_KEPT: usize = 600;
/// Nodes a saved preset leaves out unless asked: they belong to the photo, not the look.
const PER_PHOTO: [NodeKind; 4] = [
    NodeKind::Crop,
    NodeKind::Lens,
    NodeKind::WhiteBalance,
    NodeKind::Exposure,
];

/// The presets, the picker while it is open, and what the photo previews from it.
pub struct PresetsUi {
    pub library: Library,
    pub picker: Option<Picker>,
    pub preview: Option<Preview>,
    /// The preset row the pointer is on.
    hovered: Option<String>,
    timer: slint::Timer,
    /// By photo, preset and its version.
    thumbs: HashMap<(u64, String, u32), slint::Image>,
    rows: Rc<VecModel<PickerRow>>,
    groups: Rc<VecModel<PickerGroup>>,
    save_nodes: Rc<VecModel<SaveNode>>,
    /// The preset chosen over an edit, waiting on the box asking what it does.
    pending: Option<String>,
}

impl PresetsUi {
    pub fn new(library: Library) -> Self {
        PresetsUi {
            library,
            picker: None,
            preview: None,
            hovered: None,
            timer: slint::Timer::default(),
            thumbs: HashMap::new(),
            rows: Rc::new(VecModel::default()),
            groups: Rc::new(VecModel::default()),
            save_nodes: Rc::new(VecModel::default()),
            pending: None,
        }
    }

    /// The graph and view the viewer shows instead of the edit's, while previewing.
    pub fn shown(&self) -> Option<(Arc<Graph>, Option<NodeId>)> {
        self.preview.as_ref().map(|p| (p.graph.clone(), p.view))
    }
}

/// The window's models, once.
pub(crate) fn init(app: &AppWindow, s: &State) {
    app.set_picker_rows(ModelRc::from(s.presets.rows.clone()));
    app.set_picker_groups(ModelRc::from(s.presets.groups.clone()));
    app.set_save_nodes(ModelRc::from(s.presets.save_nodes.clone()));
}

pub(crate) fn wire(app: &AppWindow, state: &Rc<RefCell<State>>) {
    macro_rules! on {
        ($setter:ident, |$app:ident, $s:ident $(, $arg:ident)*| $body:block) => {{
            let (state, weak) = (state.clone(), app.as_weak());
            app.$setter(move |$($arg),*| {
                let Some($app) = weak.upgrade() else { return Default::default() };
                let $s = &mut *state.borrow_mut();
                let $app = &$app;
                $body
            });
        }};
    }
    on!(on_open_whole_picker, |app, s, top| {
        open(app, s, Target::Whole, top);
    });
    on!(on_open_node_picker, |app, s, id, top| {
        open(app, s, Target::Node(NodeId(id as u32)), top);
    });
    on!(on_add_preset_node, |app, s, mode, target, top| {
        let target = (target >= 0).then_some(NodeId(target as u32));
        open(app, s, Target::Insert { mode, target }, top);
    });
    on!(on_picker_hover, |app, s, id| {
        hover(app, s, Some(id.to_string()));
    });
    on!(on_picker_unhover, |app, s, id| {
        if s.presets.hovered.as_deref() == Some(id.as_str()) {
            hover(app, s, None);
        }
    });
    on!(on_picker_choose, |app, s, id| {
        choose(app, s, &id);
    });
    on!(on_picker_toggle_group, |app, s, id| {
        let folded = s.presets.library.is_collapsed(&id);
        let done = s.presets.library.set_collapsed(&id, !folded);
        after_library(app, s, done, false);
    });
    on!(on_picker_star, |app, s, id, on| {
        let done = s.presets.library.set_favourite(&id, on);
        after_library(app, s, done, false);
    });
    on!(on_picker_scrolled, |app, s, top, height| {
        if let Some(p) = &mut s.presets.picker {
            p.top = top;
            p.height = height;
        }
        ask_thumbs(s);
        let _ = app;
    });
    on!(on_picker_search_edited, |app, s, text| {
        if let Some(p) = &mut s.presets.picker {
            p.search = text.to_string();
        }
        after_library(app, s, Ok(()), false);
    });
    on!(on_picker_row_action, |app, s, action, id| {
        row_action(app, s, &action, &id);
    });
    on!(on_picker_prompt_done, |app, s, what, id, text| {
        let lib = &mut s.presets.library;
        let done = match what.as_str() {
            "rename" => lib.rename(&id, &text),
            "new-group" => lib.new_group(&text).map(|_| ()),
            "rename-group" => lib.rename_group(&id, &text),
            _ => Ok(()),
        };
        after_library(app, s, done, what == "rename");
    });
    on!(on_picker_group_action, |app, s, action, id| {
        let step = if action == "up" { -1 } else { 1 };
        let done = s.presets.library.move_group(&id, step);
        after_library(app, s, done, false);
    });
    on!(on_picker_save, |app, s| {
        open_save(app, s);
    });
    on!(on_picker_update, |app, s| {
        update_preset(app, s);
    });
    on!(on_picker_edit_top, |app, s| {
        edit_in_top_bar(app, s);
    });
    on!(on_picker_close, |app, s| {
        close(app, s, true);
    });
    on!(on_confirm_replace, |app, s| {
        let Some(p) = s
            .presets
            .pending
            .take()
            .and_then(|id| s.presets.library.preset(&id).cloned())
        else {
            return;
        };
        close(app, s, false);
        let photos = crate::targets(s);
        apply_whole(app, s, &p, &photos);
    });
    on!(on_confirm_add_node, |app, s| {
        let Some(p) = s
            .presets
            .pending
            .take()
            .and_then(|id| s.presets.library.preset(&id).cloned())
        else {
            return;
        };
        close(app, s, false);
        add_after_view(app, s, &p);
    });
    on!(on_save_toggle, |app, s, i| {
        let model = &s.presets.save_nodes;
        if let Some(mut n) = model.row_data(i as usize) {
            n.checked = !n.checked;
            model.set_row_data(i as usize, n);
        }
        let _ = app;
    });
    on!(on_save_done, |app, s, name, group, new_group| {
        save(app, s, &name, group, &new_group);
    });
    on!(on_detach_preset, |app, s, id| {
        let id = NodeId(id as u32);
        let Some(mut link) = crate::current_doc(s)
            .and_then(|d| d.graph().node(id))
            .and_then(|n| n.preset.clone())
        else {
            return;
        };
        link.linked = false;
        crate::apply(app, s, Command::SetPreset { id, link });
    });
}

/// The ids a new graph's nodes start from so that none is one of `graph`'s (their cache slots
/// stay the edit's).
fn next_id(graph: &Graph) -> u32 {
    graph.nodes().iter().map(|n| n.id.0 + 1).max().unwrap_or(1)
}

/// A preset that has Preset nodes in it can't go into one (presets don't nest).
fn nests(p: &Preset) -> bool {
    p.graph.nodes().iter().any(|n| n.kind == NodeKind::Preset)
}

/// The current photo and, for a RAW, what it starts at.
fn photo_raw(s: &State) -> Option<(PhotoId, Option<Start>)> {
    let photo = s.photo?;
    Some((photo, crate::raw_start(s, photo)))
}

/// Opens the picker for `target`, its top at `top` (window coordinates).
fn open(app: &AppWindow, s: &mut State, target: Target, top: f32) {
    if s.photo.is_none() || crate::current_doc(s).is_none() {
        return;
    }
    s.presets.timer.stop();
    s.presets.hovered = None;
    s.presets.pending = None;
    end_preview(app, s);
    let rows = picker::rows(&s.presets.library, "");
    // Until the list says: the window below its top.
    let window = app.window().size().height as f32 / app.window().scale_factor();
    s.presets.picker = Some(Picker {
        target,
        search: String::new(),
        rows,
        top: 0.0,
        height: (window - top - 90.0).max(200.0),
    });
    app.set_picker_search("".into());
    app.set_picker_top(top);
    app.set_picker_whole(target == Target::Whole);
    app.set_picker_title(
        match target {
            Target::Whole => "Presets \u{2014} whole edit",
            Target::Node(_) => "Choose preset",
            Target::Insert { .. } => "Add a Preset node",
        }
        .into(),
    );
    show_footer(app, s);
    show_groups(s);
    show_rows(s);
    app.set_picker_mode(1);
    ask_thumbs(s);
}

/// The footer: the top bar's saves the edit (or updates the user's preset it came from); a
/// Preset node's edits its preset in the top bar.
fn show_footer(app: &AppWindow, s: &mut State) {
    let Some(target) = s.presets.picker.as_ref().map(|p| p.target) else {
        return;
    };
    let (mut save, mut update, mut edit) =
        ("+ Save as preset\u{2026}", String::new(), String::new());
    match target {
        Target::Whole => {
            let (_, modified) = crate::preset_state(s);
            if let Some(p) = source(s).filter(|_| modified) {
                save = "+ Save as new\u{2026}";
                if !p.builtin {
                    update = p.name.clone();
                }
            }
        }
        Target::Node(id) => {
            if let Some(link) = crate::current_doc(s)
                .and_then(|d| d.graph().node(id))
                .and_then(|n| n.preset.as_ref())
            {
                edit = link.name.clone();
            }
        }
        Target::Insert { .. } => {}
    }
    app.set_picker_save_label(save.into());
    app.set_picker_update_name(update.into());
    app.set_picker_edit_name(edit.into());
}

/// The preset the current photo's edit was made from, if the library has it.
fn source(s: &State) -> Option<&Preset> {
    let key = crate::current_doc(s)?.preset()?;
    s.presets.library.preset(key)
}

/// The preset in use where the picker was opened: the edit's, or the Preset node's.
fn in_use(s: &State) -> Option<String> {
    match s.presets.picker.as_ref()?.target {
        Target::Whole => source(s).map(|p| p.id.clone()),
        Target::Node(id) => crate::current_doc(s)?
            .graph()
            .node(id)?
            .preset
            .as_ref()
            .map(|l| l.id.clone()),
        Target::Insert { .. } => None,
    }
}

fn show_groups(s: &State) {
    let groups: Vec<PickerGroup> = s
        .presets
        .library
        .groups()
        .iter()
        .map(|g| PickerGroup {
            id: g.id.as_str().into(),
            name: g.name.as_str().into(),
        })
        .collect();
    sync(&s.presets.groups, groups);
}

/// The list's rows into the window (changing only the rows that differ, so the one under the
/// pointer stays).
fn show_rows(s: &State) {
    let Some(picker) = &s.presets.picker else {
        return;
    };
    let lib = &s.presets.library;
    let photo = s.photo.map(|p| p.0);
    let current = in_use(s);
    let rows: Vec<PickerRow> = picker
        .rows
        .iter()
        .filter_map(|row| {
            Some(match row {
                Row::Group {
                    id,
                    name,
                    count,
                    collapsed,
                } => PickerRow {
                    kind: 0,
                    id: id.as_str().into(),
                    group: if id == picker::FAVOURITES {
                        "Favourites".into()
                    } else {
                        lib.group_name(id).into()
                    },
                    name: name.as_str().into(),
                    count: *count as i32,
                    collapsed: *collapsed,
                    ..PickerRow::default()
                },
                Row::Preset { id, group } => {
                    let p = lib.preset(id)?;
                    let thumb =
                        photo.and_then(|ph| s.presets.thumbs.get(&(ph, id.clone(), p.version)));
                    PickerRow {
                        kind: 1,
                        id: id.as_str().into(),
                        group: group.as_str().into(),
                        name: p.name.as_str().into(),
                        starred: lib.is_favourite(p),
                        builtin: p.builtin,
                        current: current.as_deref() == Some(id.as_str()),
                        for_new: lib.for_new_photos().id == *id,
                        thumb: thumb.cloned().unwrap_or_default(),
                        has_thumb: thumb.is_some(),
                        ..PickerRow::default()
                    }
                }
            })
        })
        .collect();
    sync(&s.presets.rows, rows);
}

fn sync<T: Clone + PartialEq + 'static>(model: &VecModel<T>, items: Vec<T>) {
    if model.row_count() != items.len() {
        model.set_vec(items);
        return;
    }
    for (j, item) in items.into_iter().enumerate() {
        if model.row_data(j).as_ref() != Some(&item) {
            model.set_row_data(j, item);
        }
    }
}

/// After the library changed (or the search did): the list again, or what went wrong. A
/// preset renamed or updated: the Preset nodes following it follow (`follow`).
fn after_library(app: &AppWindow, s: &mut State, done: std::io::Result<()>, follow: bool) {
    if let Err(e) = done {
        crate::show_message(app, s, format!("Can't change the presets: {e}"));
    }
    if let Some(p) = &mut s.presets.picker {
        p.rows = picker::rows(&s.presets.library, &p.search);
    }
    if follow {
        follow_presets(app, s);
    }
    show_groups(s);
    show_rows(s);
    show_footer(app, s);
    ask_thumbs(s);
    crate::photos::show_import_presets(app, s);
    crate::refresh_nodes(app, s);
}

/// The current photo's linked Preset nodes brought up to their presets' versions (no undo
/// step).
pub(crate) fn follow_presets(app: &AppWindow, s: &mut State) {
    let Some(photo) = s.photo else { return };
    if follow_in(s, photo) {
        crate::refresh_nodes(app, s);
        crate::schedule_save(s);
        crate::request(app, s, Quality::Full);
    }
}

/// Photo `photo`'s open edit with its linked Preset nodes following their presets: whether it
/// changed.
pub(crate) fn follow_in(s: &mut State, photo: PhotoId) -> bool {
    let Some(edit) = s.edits.get_mut(&photo) else {
        return false;
    };
    let Some(graph) = picker::refreshed(edit.doc.graph(), &s.presets.library) else {
        return false;
    };
    match edit.doc.follow(graph) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("[graft] presets not followed: {e}");
            false
        }
    }
}

/// Thumbnails for the rows in view that have none yet (the render thread drops those asked
/// for before).
fn ask_thumbs(s: &mut State) {
    let (Some(picker), Some((photo, raw))) = (&s.presets.picker, photo_raw(s)) else {
        return;
    };
    let lib = &s.presets.library;
    let jobs: Vec<ThumbJob> = picker::in_view(&picker.rows, picker.top, picker.height)
        .iter()
        .filter_map(|id| {
            let p = lib.preset(id)?;
            if s.presets
                .thumbs
                .contains_key(&(photo.0, id.clone(), p.version))
            {
                return None;
            }
            let (graph, view) = p.build(raw, THUMB_IDS);
            Some(ThumbJob {
                key: format!("{}:{}", p.version, p.id),
                graph: crate::for_photo(s, photo, Arc::new(graph)),
                view,
                width: picker::THUMB_W,
            })
        })
        .collect();
    s.render.send(Message::Thumbs {
        photo: photo.0,
        jobs,
    });
}

/// The picker was open before the photo's pixels were: its thumbnails now.
pub(crate) fn photo_loaded(s: &mut State) {
    if s.presets.picker.is_some() {
        ask_thumbs(s);
    }
}

/// A thumbnail rendered: kept, and shown in its rows.
pub(crate) fn thumb_ready(s: &mut State, photo: u64, key: &str, size: (u32, u32), rgba: &[u8]) {
    let Some((version, id)) = key
        .split_once(':')
        .and_then(|(v, id)| Some((v.parse::<u32>().ok()?, id)))
    else {
        return;
    };
    if rgba.len() != (size.0 * size.1 * 4) as usize {
        return;
    }
    let buffer =
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(rgba, size.0, size.1);
    let image = slint::Image::from_rgba8(buffer);
    let thumbs = &mut s.presets.thumbs;
    if thumbs.len() >= THUMBS_KEPT {
        thumbs.retain(|(p, _, _), _| *p == photo);
    }
    thumbs.insert((photo, id.to_string(), version), image.clone());
    if s.photo.map(|p| p.0) != Some(photo) {
        return;
    }
    let rows = &s.presets.rows;
    for i in 0..rows.row_count() {
        if let Some(mut row) = rows.row_data(i)
            && row.kind == 1
            && row.id == id
        {
            row.thumb = image.clone();
            row.has_thumb = true;
            rows.set_row_data(i, row);
        }
    }
}

/// The pointer onto a row (`Some`) or off the list: the preview follows once it rests.
fn hover(app: &AppWindow, s: &mut State, id: Option<String>) {
    let _ = app;
    s.presets.hovered = id;
    s.presets
        .timer
        .start(slint::TimerMode::SingleShot, SETTLE, || {
            crate::with_ui(settle);
        });
}

fn settle(app: &AppWindow, s: &mut State) {
    // Not while the box asks what the chosen preset does: the photo shows that one.
    if s.presets.picker.is_none() || s.presets.pending.is_some() {
        return;
    }
    let want = s.presets.hovered.clone();
    if want == s.presets.preview.as_ref().map(|p| p.id.clone()) {
        return;
    }
    match want {
        Some(id) => show_preview(app, s, &id),
        None => end_preview(app, s),
    }
}

/// The photo with preset `id` where the picker was opened: as the whole edit, in the Preset
/// node at its Mix, or as a new Preset node.
fn show_preview(app: &AppWindow, s: &mut State, id: &str) {
    let (Some(target), Some(p), Some((_, raw)), Some(doc)) = (
        s.presets.picker.as_ref().map(|p| p.target),
        s.presets.library.preset(id),
        photo_raw(s),
        crate::current_doc(s),
    ) else {
        return;
    };
    let graph = doc.graph();
    let (shown, view, node, whole) = match target {
        Target::Whole => {
            let (g, view) = p.build(raw, next_id(graph));
            (g, view, None, true)
        }
        Target::Node(_) | Target::Insert { .. } if nests(p) => return,
        Target::Node(n) => match picker::with_preset(graph, n, p) {
            Some(g) => (g, doc.view(), Some(n), false),
            None => return,
        },
        Target::Insert { mode, target } => {
            match picker::with_new_node(graph, doc.view(), p, mode, target) {
                Some((g, view, _)) => (g, view, None, false),
                None => return,
            }
        }
    };
    let preview = Preview {
        id: p.id.clone(),
        name: p.name.clone(),
        graph: Arc::new(shown),
        view,
        node,
        whole,
    };
    set_preview(app, s, Some(preview));
}

fn set_preview(app: &AppWindow, s: &mut State, preview: Option<Preview>) {
    let was_node = s.presets.preview.as_ref().and_then(|p| p.node);
    app.set_previewing(
        preview
            .as_ref()
            .map_or_else(Default::default, |p| p.name.as_str().into()),
    );
    app.set_preview_whole(preview.as_ref().is_some_and(|p| p.whole));
    s.canvas.previewing = preview
        .as_ref()
        .and_then(|p| p.node.map(|n| (n, p.name.clone())));
    let is_node = preview.as_ref().and_then(|p| p.node);
    s.presets.preview = preview;
    if was_node.is_some() || is_node.is_some() {
        crate::refresh_nodes(app, s);
    }
    crate::request(app, s, Quality::Full);
}

/// The photo as its edit is again.
fn end_preview(app: &AppWindow, s: &mut State) {
    if s.presets.preview.is_some() {
        set_preview(app, s, None);
    }
}

/// Closes the picker (and the boxes it leads to); `restore`: the photo shows its edit again
/// (not when a change is about to be made, which shows it anyway).
fn close(app: &AppWindow, s: &mut State, restore: bool) {
    s.presets.timer.stop();
    s.presets.hovered = None;
    s.presets.pending = None;
    s.presets.picker = None;
    app.set_picker_mode(0);
    if restore {
        end_preview(app, s);
    } else {
        let node = s.presets.preview.take().and_then(|p| p.node);
        app.set_previewing("".into());
        app.set_preview_whole(false);
        s.canvas.previewing = None;
        if node.is_some() {
            crate::refresh_nodes(app, s);
        }
    }
    // The thumbnails not rendered yet aren't wanted.
    if let Some(photo) = s.photo {
        s.render.send(Message::Thumbs {
            photo: photo.0,
            jobs: Vec::new(),
        });
    }
}

/// Whether the current photo's edit is more than the preset it came from (then choosing
/// another asks first).
fn has_edits(s: &mut State) -> bool {
    let (_, modified) = crate::preset_state(s);
    modified || source(s).is_none()
}

/// A preset clicked in the list.
fn choose(app: &AppWindow, s: &mut State, id: &str) {
    let (Some(target), Some(p)) = (
        s.presets.picker.as_ref().map(|p| p.target),
        s.presets.library.preset(id).cloned(),
    ) else {
        return;
    };
    match target {
        Target::Whole if has_edits(s) => {
            // The photo shows it while the box asks.
            s.presets.timer.stop();
            s.presets.hovered = None;
            if s.presets.preview.as_ref().is_none_or(|v| v.id != p.id) {
                show_preview(app, s, &p.id);
            }
            s.presets.pending = Some(p.id.clone());
            app.set_apply_name(p.name.as_str().into());
            app.set_picker_mode(2);
        }
        Target::Whole => {
            close(app, s, false);
            let photos = crate::targets(s);
            apply_whole(app, s, &p, &photos);
        }
        Target::Node(node) => {
            close(app, s, false);
            set_node_preset(app, s, node, &p);
        }
        Target::Insert { mode, target } => {
            close(app, s, false);
            insert_node(app, s, &p, mode, target);
        }
    }
}

/// Preset `p` as the whole edit of `photos` (one undo step each).
fn apply_whole(app: &AppWindow, s: &mut State, p: &Preset, photos: &[PhotoId]) {
    for photo in photos {
        crate::change_edit(app, s, *photo, |graph, raw, _| {
            let (built, view) = p.build(raw, next_id(graph));
            Some((
                format!("Preset: {}", p.name),
                built,
                view,
                Some(Some(p.id.clone())),
            ))
        });
    }
    if photos.len() > 1 {
        crate::show_message(app, s, format!("{} on {} photos", p.name, photos.len()));
    }
    crate::after_replace(app, s);
}

fn set_node_preset(app: &AppWindow, s: &mut State, node: NodeId, p: &Preset) {
    if nests(p) {
        crate::show_message(
            app,
            s,
            format!("{} has Preset nodes in it: presets don't nest", p.name),
        );
        return;
    }
    crate::apply(
        app,
        s,
        Command::SetPreset {
            id: node,
            link: Box::new(picker::link(p)),
        },
    );
}

/// A new Preset node of `p` at (`mode`, `target`) as the add menu has them (at its column's
/// end if `p` frames the image), its settings open: one undo step.
fn insert_node(app: &AppWindow, s: &mut State, p: &Preset, mode: i32, target: Option<NodeId>) {
    if nests(p) {
        crate::show_message(
            app,
            s,
            format!("{} has Preset nodes in it: presets don't nest", p.name),
        );
        return;
    }
    let Some(doc) = crate::current_doc(s) else {
        return;
    };
    let (mode, target) = picker::place(doc.graph(), p, mode, target);
    let mut added = None;
    crate::grouped(app, s, |app, s| {
        added = crate::apply(app, s, picker::insert_command(mode, target));
        if let Some(id) = added {
            crate::apply(
                app,
                s,
                Command::SetPreset {
                    id,
                    link: Box::new(picker::link(p)),
                },
            );
        }
    });
    if added.is_some() {
        crate::expand(s, added);
        crate::refresh_nodes(app, s);
    }
}

/// `p` as a Preset node after where the eye is (the top bar's "Add as Preset node").
fn add_after_view(app: &AppWindow, s: &mut State, p: &Preset) {
    let Some(doc) = crate::current_doc(s) else {
        return;
    };
    let after = picker::after_view(doc.graph(), doc.view());
    insert_node(app, s, p, 0, after);
}

/// A row's menu.
fn row_action(app: &AppWindow, s: &mut State, action: &str, id: &str) {
    let Some(p) = s.presets.library.preset(id).cloned() else {
        return;
    };
    let target = s.presets.picker.as_ref().map(|p| p.target);
    match action {
        "apply" => choose(app, s, id),
        "node" => {
            close(app, s, false);
            match target {
                Some(Target::Node(n)) => insert_node(app, s, &p, 0, Some(n)),
                Some(Target::Insert { mode, target }) => insert_node(app, s, &p, mode, target),
                _ => add_after_view(app, s, &p),
            }
        }
        "star" | "unstar" => {
            let done = s.presets.library.set_favourite(id, action == "star");
            after_library(app, s, done, false);
        }
        "new-photos" => {
            let done = s.presets.library.use_for_new_photos(id);
            if done.is_ok() {
                let text = format!("New photos start from {}", p.name);
                crate::show_message(app, s, text);
            }
            after_library(app, s, done, false);
        }
        "duplicate" => {
            let done = s.presets.library.duplicate(id);
            if let Ok(Some(copy)) = &done
                && let Some(c) = s.presets.library.preset(copy)
            {
                let text = format!("Duplicated as {}", c.name);
                crate::show_message(app, s, text);
            }
            after_library(app, s, done.map(|_| ()), false);
        }
        "delete" => {
            let done = s.presets.library.delete(id);
            if done.is_ok() {
                crate::show_message(app, s, format!("Deleted the preset {}", p.name));
            }
            after_library(app, s, done, false);
        }
        "file" => {
            if let Some(file) = s.presets.library.file(id) {
                crate::photos::reveal(file, true);
            }
        }
        _ => {
            if let Some(group) = action.strip_prefix("move:") {
                let done = s.presets.library.move_to_group(id, group);
                after_library(app, s, done, false);
            }
        }
    }
}

/// The box saving the edit: its name, group and nodes (all but the photo's own: Crop, Lens,
/// White Balance, Exposure).
fn open_save(app: &AppWindow, s: &mut State) {
    let Some(doc) = crate::current_doc(s) else {
        return;
    };
    let nodes: Vec<SaveNode> = doc
        .graph()
        .nodes()
        .iter()
        .filter(|n| !n.kind.is_mask())
        .map(|n| SaveNode {
            id: n.id.0 as i32,
            name: match (&n.name, &n.preset) {
                (None, Some(link)) => format!("Preset · {}", link.name).into(),
                _ => crate::ui_model::node_title(n).into(),
            },
            icon: n.kind.spec().icon.into(),
            checked: !PER_PHOTO.contains(&n.kind),
        })
        .collect();
    let (name, group) = match source(s) {
        Some(p) => (format!("{} copy", p.name), p.group.clone()),
        None => (
            "My preset".to_string(),
            graft_core::presets::MINE.to_string(),
        ),
    };
    let groups = s.presets.library.groups();
    let index = groups.iter().position(|g| g.id == group).unwrap_or(0);
    app.set_save_title(
        if source(s).is_some() && crate::preset_state(s).1 {
            "Save as a new preset"
        } else {
            "Save as preset"
        }
        .into(),
    );
    app.set_save_name(name.into());
    app.set_save_group(index as i32);
    s.presets.save_nodes.set_vec(nodes);
    s.presets.timer.stop();
    s.presets.hovered = None;
    end_preview(app, s);
    app.set_picker_mode(3);
}

/// The save box's Save: the ticked nodes (the whole graph if all are) as a new preset of the
/// user's in the group chosen (or a new one, `new_group`). The whole edit saved: the photo's
/// edit is that preset now.
fn save(app: &AppWindow, s: &mut State, name: &str, group: i32, new_group: &str) {
    let name = name.trim();
    let Some(doc) = crate::current_doc(s) else {
        return;
    };
    if name.is_empty() {
        return;
    }
    let ticked: Vec<NodeId> = s
        .presets
        .save_nodes
        .iter()
        .filter(|n| n.checked)
        .map(|n| NodeId(n.id as u32))
        .collect();
    let all = ticked.len() == s.presets.save_nodes.row_count();
    let raw = s.photo.is_some_and(|p| crate::is_raw(s, p));
    let keep = (!all).then_some(&ticked[..]);
    let edit = graft_core::presets::from_edit(doc.graph(), doc.view(), keep, raw);
    if edit.graph.nodes().is_empty() {
        crate::show_message(app, s, "No nodes ticked: nothing to save".into());
        return;
    }
    let lib = &mut s.presets.library;
    let group = match lib.groups().get(group as usize) {
        Some(g) => Ok(g.id.clone()),
        None => lib.new_group(new_group),
    };
    let saved = group.and_then(|g| {
        let id = lib.save_new(name, &g, edit)?;
        Ok((id, g))
    });
    match saved {
        Ok((id, group)) => {
            let text = format!("Saved {name} in {}", lib.group_name(&group));
            if all && let Some(edit) = s.photo.and_then(|p| s.edits.get_mut(&p)) {
                edit.doc.set_preset_name(Some(id));
            }
            close(app, s, true);
            crate::schedule_save(s);
            crate::photos::show_import_presets(app, s);
            crate::refresh_nodes(app, s);
            crate::show_message(app, s, text);
        }
        Err(e) => crate::show_message(app, s, format!("Can't save the preset: {e}")),
    }
}

/// The footer's Update: the user's preset the edit came from becomes the edit (its next
/// version; Preset nodes following it follow).
fn update_preset(app: &AppWindow, s: &mut State) {
    let (Some(p), Some(doc)) = (source(s).cloned(), crate::current_doc(s)) else {
        return;
    };
    let raw = s.photo.is_some_and(|p| crate::is_raw(s, p));
    let edit = graft_core::presets::from_edit(doc.graph(), doc.view(), None, raw);
    match s.presets.library.update(&p.id, edit) {
        Ok(_) => {
            close(app, s, true);
            s.preset_check = None;
            follow_presets(app, s);
            crate::refresh_nodes(app, s);
            crate::show_message(app, s, format!("Updated {}", p.name));
        }
        Err(e) => crate::show_message(app, s, format!("Can't update {}: {e}", p.name)),
    }
}

/// A Preset node's footer: its preset as this photo's whole edit, to change it there (one
/// undo step).
fn edit_in_top_bar(app: &AppWindow, s: &mut State) {
    let Some(Target::Node(node)) = s.presets.picker.as_ref().map(|p| p.target) else {
        return;
    };
    let Some(p) = crate::current_doc(s)
        .and_then(|d| d.graph().node(node))
        .and_then(|n| n.preset.as_ref())
        .and_then(|l| s.presets.library.preset(&l.id))
        .cloned()
    else {
        return;
    };
    close(app, s, false);
    let photo: Vec<PhotoId> = s.photo.into_iter().collect();
    apply_whole(app, s, &p, &photo);
    let then = if p.builtin {
        "save it as a new one"
    } else {
        "update it"
    };
    crate::show_message(
        app,
        s,
        format!(
            "Editing {}: change it, then {then} from the Preset card (Undo: your edit)",
            p.name
        ),
    );
}

/// Where preset `id`'s row is in the open list (window coordinates, its middle; snapshots).
pub(crate) fn row_at(app: &AppWindow, s: &State, id: &str) -> Option<(f32, f32)> {
    let picker = s.presets.picker.as_ref()?;
    let i = picker
        .rows
        .iter()
        .position(|r| matches!(r, Row::Preset { id: x, .. } if x == id))?;
    let top = picker::tops(&picker.rows)[i];
    let window = app.window().size().to_logical(app.window().scale_factor());
    let strip = if picker.target == Target::Whole {
        34.0
    } else {
        0.0
    };
    // The list's top: the picker's (no lower than 270 px above the panel's bottom strip, 84
    // px), under its title's 46 px.
    let list = app.get_picker_top().min(window.height - 84.0 - 270.0) + strip + 46.0;
    Some((
        app.get_canvas_home_x() + 160.0,
        list + top - picker.top + picker::ROW_H / 2.0,
    ))
}
