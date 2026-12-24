//! The photos side of the window: the filmstrip, the organising drawer (folders, groups,
//! RECENT, the filtered grid, its selection and keys), ratings and flags, the photo menus,
//! and importing (the drop target, keep or copy). docs/PRODUCT.md, "Photos".
//!
//! The catalog (`graft_library::Catalog`) holds the data; this keeps what the window shows
//! of it in step.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use graft_library::import::{self, Listed};
use graft_library::{Flag, Found, GroupId, PhotoId, Sort, Source, View};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::{
    AppWindow, PhotoData, SourceRow, State, clear_photo, compare, save_edit_now, select_photo,
    show_message, update_export_menu, with_ui,
};

/// What the window shows of the catalog, and the drawer's state.
pub(crate) struct Browse {
    /// The folder, group or RECENT the strip and the grid show.
    pub source: Source,
    pub view: View,
    /// What they show: the source's photos through the filter, in its order.
    pub list: Vec<PhotoId>,
    pub drawer: bool,
    /// Selected in the drawer; the photo the keys are on; where a Shift-selection starts.
    pub chosen: Vec<PhotoId>,
    pub focus: Option<PhotoId>,
    pub anchor: Option<PhotoId>,
    /// Years whose folders are folded away in the sidebar.
    pub closed_years: HashSet<i32>,
    /// Quick look: the photo, and its large preview once loaded.
    pub quick: Option<PhotoId>,
    /// The photos a photo menu (or the footer's Add to group) is for.
    pub menu: Vec<PhotoId>,
    pub import: Option<Import>,
    /// Paths of a drag over the window, or a drop, gathered (they come one event each).
    hovering: Vec<PathBuf>,
    dropping: Vec<PathBuf>,
    pub folder_rows: Rc<VecModel<SourceRow>>,
    pub group_rows: Rc<VecModel<SourceRow>>,
    pub recent_rows: Rc<VecModel<SourceRow>>,
}

impl Browse {
    pub fn new() -> Self {
        Browse {
            source: Source::Recent,
            view: View::default(),
            list: Vec::new(),
            drawer: false,
            chosen: Vec::new(),
            focus: None,
            anchor: None,
            closed_years: HashSet::new(),
            quick: None,
            menu: Vec::new(),
            import: None,
            hovering: Vec::new(),
            dropping: Vec::new(),
            folder_rows: Rc::new(VecModel::default()),
            group_rows: Rc::new(VecModel::default()),
            recent_rows: Rc::new(VecModel::default()),
        }
    }
}

/// An import under way: what was dragged in, found, and chosen.
pub(crate) struct Import {
    paths: Vec<PathBuf>,
    listed: Option<Listed>,
    found: Option<Vec<Found>>,
    /// Dropped (or picked): the choices wait. Before that, only dragged over the window.
    dropped: bool,
    /// Keep (false) or copy (true), once chosen; it starts when the photos have been read.
    choice: Option<bool>,
    /// Copying: done, of.
    copying: Option<(usize, usize)>,
    group: Option<GroupId>,
    /// The preset the photos start from (`None`: the app's default).
    preset: Option<String>,
    /// Which import a background thread's news is for.
    serial: u64,
    /// The drawer was closed when the drag came in (it closes again if the drag leaves).
    opened_drawer: bool,
}

/// News from an import's background threads.
pub(crate) enum ImportEvent {
    Listed(u64, Listed),
    Examined(u64, Vec<Found>),
    Copied(u64, usize, usize),
    CopyDone(u64, Vec<Found>, usize),
}

/// The catalog's settings keys.
const SOURCE_KEY: &str = "source";
const PHOTO_KEY: &str = "photo";

// ── Showing ─────────────────────────────────────────────────────────────────────────────

/// Restores the source, filter, sort and thumbnail size from the catalog's settings.
pub(crate) fn restore(app: &AppWindow, s: &mut State) {
    let c = &s.library;
    let source = c.setting(SOURCE_KEY).and_then(|v| {
        let (kind, id) = v.split_once(':').unwrap_or((v, "0"));
        let id: u64 = id.parse().ok()?;
        match kind {
            "folder" => Some(Source::Folder(graft_library::FolderId(id))),
            "group" => Some(Source::Group(GroupId(id))),
            "recent" => Some(Source::Recent),
            _ => None,
        }
    });
    s.browse.source = source
        .filter(|src| c.has(*src))
        .unwrap_or_else(|| default_source(s));
    let get = |k: &str| s.library.setting(k).and_then(|v| v.parse::<f64>().ok());
    s.browse.view = View {
        min_rating: get("filter_rating").map_or(0, |v| v as u8),
        picked: get("filter_picked") == Some(1.0),
        edited: get("filter_edited") == Some(1.0),
        search: String::new(),
        sort: Sort::ALL[get("sort").map_or(0, |v| (v as usize).min(2))],
    };
    if let Some(size) = get("cell_size") {
        app.set_cell_size(size.clamp(96.0, 240.0) as f32);
    }
    show_view(app, &s.browse.view);
    show_import_presets(app, s);
    app.set_copy_folder(copy_folder(s).display().to_string().into());
    if let Some(on) = crate::load_setting(s.settings_file.as_deref(), "histogram") {
        app.set_histogram_on(on != 0.0);
    }
}

/// The import's first choice of preset: the one new photos start from, whichever it is.
fn import_default(s: &State) -> String {
    format!("Default ({})", s.presets.library.for_new_photos().name)
}

/// The presets the import can start its photos from: the default, then every preset.
pub(crate) fn show_import_presets(app: &AppWindow, s: &State) {
    let default = import_default(s);
    let presets: Vec<slint::SharedString> = std::iter::once(default.as_str())
        .chain(s.presets.library.all().map(|p| p.name.as_str()))
        .map(Into::into)
        .collect();
    app.set_import_presets(ModelRc::from(Rc::new(VecModel::from(presets))));
}

/// The photo opened last time, if it is still in the catalog.
pub(crate) fn last_photo(s: &State) -> Option<PhotoId> {
    s.library
        .setting(PHOTO_KEY)
        .and_then(|v| v.parse().ok())
        .map(PhotoId)
        .filter(|id| s.library.photo(*id).is_some())
}

pub(crate) fn remember_photo(s: &mut State, id: PhotoId) {
    s.library.set_setting(PHOTO_KEY, &id.0.to_string());
}

/// The first folder (newest year, by name), else RECENT.
fn default_source(s: &State) -> Source {
    s.library
        .folders_by_year()
        .first()
        .and_then(|(_, f)| f.first().copied())
        .map_or(Source::Recent, Source::Folder)
}

fn show_view(app: &AppWindow, view: &View) {
    app.set_filter_rating(view.min_rating as i32);
    app.set_filter_picked(view.picked);
    app.set_filter_edited(view.edited);
    app.set_sort(Sort::ALL.iter().position(|s| *s == view.sort).unwrap_or(0) as i32);
    app.set_search(view.search.as_str().into());
}

/// Rebuilds the sidebar, the strip and the grid from the catalog (cheap: hundreds of rows).
pub(crate) fn refresh(app: &AppWindow, s: &mut State) {
    if !s.library.has(s.browse.source) {
        s.browse.source = default_source(s);
    }
    refresh_sources(app, s);
    refresh_list(app, s);
}

/// The sidebar: FOLDERS by year, GROUPS, RECENT.
pub(crate) fn refresh_sources(app: &AppWindow, s: &mut State) {
    let c = &s.library;
    let mut counts: HashMap<graft_library::FolderId, usize> = HashMap::new();
    for p in c.photos() {
        if let Some(f) = p.folder {
            *counts.entry(f).or_default() += 1;
        }
    }
    let mut folders = Vec::new();
    for (year, ids) in c.folders_by_year() {
        let open = !s.browse.closed_years.contains(&year);
        folders.push(SourceRow {
            kind: 0,
            id: year,
            name: year.to_string().into(),
            count: 0,
            selected: false,
            open,
        });
        if open {
            for id in ids {
                let Some(f) = c.folder(id) else { continue };
                folders.push(SourceRow {
                    kind: 1,
                    id: id.0 as i32,
                    name: f.name.as_str().into(),
                    count: counts.get(&id).copied().unwrap_or(0) as i32,
                    selected: s.browse.source == Source::Folder(id),
                    open: false,
                });
            }
        }
    }
    s.browse.folder_rows.set_vec(folders);
    let groups: Vec<SourceRow> = c
        .groups()
        .iter()
        .map(|g| SourceRow {
            kind: 2,
            id: g.id.0 as i32,
            name: g.name.as_str().into(),
            count: g.photos.len() as i32,
            selected: s.browse.source == Source::Group(g.id),
            open: false,
        })
        .collect();
    s.browse.group_rows.set_vec(groups);
    let recent: Vec<SourceRow> = c
        .recent()
        .map(|(name, photos)| SourceRow {
            kind: 3,
            id: 0,
            name: name.into(),
            count: photos.len() as i32,
            selected: s.browse.source == Source::Recent,
            open: false,
        })
        .into_iter()
        .collect();
    s.browse.recent_rows.set_vec(recent);
    app.set_source_name(c.source_name(s.browse.source).into());
    app.set_source_kind(match s.browse.source {
        Source::Folder(_) => 1,
        Source::Group(_) => 2,
        Source::Recent => 3,
    });
}

/// The strip's and the grid's photos, the counts, the selection.
pub(crate) fn refresh_list(app: &AppWindow, s: &mut State) {
    s.browse.list = s.library.query(s.browse.source, &s.browse.view);
    compare::update_pair(app, s);
    let pair = s.compare.pair;
    let b = &mut s.browse;
    let shown: HashSet<PhotoId> = b.list.iter().copied().collect();
    b.chosen.retain(|p| shown.contains(p));
    if b.focus.is_some_and(|f| !shown.contains(&f)) {
        b.focus = None;
    }
    let rows: Vec<PhotoData> = b
        .list
        .iter()
        .filter_map(|id| s.library.photo(*id))
        .map(|p| PhotoData {
            id: p.id.0 as i32,
            thumb: s.thumbs.get(&p.id).cloned().unwrap_or_default(),
            selected: s.photo == Some(p.id),
            picked: s.picked.len() > 1 && s.picked.contains(&p.id),
            chosen: b.chosen.contains(&p.id),
            name: p.name().into(),
            rating: p.rating as i32,
            flag: match p.flag {
                Flag::Picked => 1,
                Flag::Rejected => -1,
                Flag::None => 0,
            },
            edited: p.edited,
            letter: compare::letter(pair, p.id),
        })
        .collect();
    s.photos_model.set_vec(rows);
    let index = |id: Option<PhotoId>| {
        id.and_then(|p| b.list.iter().position(|q| *q == p))
            .map_or(-1, |i| i as i32)
    };
    app.set_current_index(index(s.photo));
    app.set_focus_index(index(b.focus));
    let total = s.library.photos_in(b.source).len();
    let shown = b.list.len();
    app.set_count_text(
        if b.view.filters() {
            format!("{shown} of {total}")
        } else {
            format!("{total} photo{}", if total == 1 { "" } else { "s" })
        }
        .into(),
    );
    let mut counts = format!("{total} photo{}", if total == 1 { "" } else { "s" });
    if b.view.filters() {
        counts += &format!(" · {shown} shown ({})", filter_words(&b.view));
    }
    if !b.chosen.is_empty() {
        counts += &format!(" · {} selected", b.chosen.len());
    }
    app.set_counts(counts.into());
    app.set_chosen_count(b.chosen.len() as i32);
    update_export_menu(app, s);
    // Thumbnails: those shown (others are let go: a folder of thousands stays light).
    let keep: HashSet<PhotoId> = s.browse.list.iter().copied().chain(s.photo).collect();
    if s.thumbs.len() > keep.len() + 200 {
        s.thumbs.retain(|id, _| keep.contains(id));
        s.thumbs_requested.retain(|id| keep.contains(id));
    }
    let wanted: Vec<(PhotoId, PathBuf)> = s
        .browse
        .list
        .iter()
        .filter(|id| !s.thumbs_requested.contains(id))
        .filter_map(|id| s.library.photo(*id).map(|p| (p.id, p.path.clone())))
        .collect();
    for (id, path) in wanted {
        s.thumbs_requested.insert(id);
        s.loader.thumbnail(id.0, path);
    }
    app.set_has_photo(s.photo.is_some());
}

/// "★ 3+, picked, “R00”".
fn filter_words(view: &View) -> String {
    let mut words = Vec::new();
    if view.min_rating > 0 {
        words.push(format!("★ {}+", view.min_rating));
    }
    if view.picked {
        words.push("picked".into());
    }
    if view.edited {
        words.push("edited".into());
    }
    let search = view.search.trim();
    if !search.is_empty() {
        words.push(format!("\u{201c}{search}\u{201d}"));
    }
    words.join(", ")
}

fn set_source(app: &AppWindow, s: &mut State, source: Source) {
    s.browse.source = source;
    s.browse.chosen.clear();
    s.browse.focus = None;
    s.browse.anchor = None;
    let value = match source {
        Source::Folder(f) => format!("folder:{}", f.0),
        Source::Group(g) => format!("group:{}", g.0),
        Source::Recent => "recent".into(),
    };
    s.library.set_setting(SOURCE_KEY, &value);
    refresh(app, s);
}

// ── Callbacks ───────────────────────────────────────────────────────────────────────────

pub(crate) fn wire(app: &AppWindow, state: &Rc<std::cell::RefCell<State>>) {
    app.set_folder_rows(ModelRc::from(state.borrow().browse.folder_rows.clone()));
    app.set_group_rows(ModelRc::from(state.borrow().browse.group_rows.clone()));
    app.set_recent_rows(ModelRc::from(state.borrow().browse.recent_rows.clone()));

    // `on` runs `f` with the window and the state.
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

    on!(on_drawer_changed, |app, s, open| {
        set_drawer(app, s, open);
    });
    on!(on_pick_source, |app, s, kind, id| {
        let source = match kind {
            1 => Source::Folder(graft_library::FolderId(id as u64)),
            2 => Source::Group(GroupId(id as u64)),
            _ => Source::Recent,
        };
        set_source(app, s, source);
    });
    on!(on_toggle_year, |app, s, year| {
        if !s.browse.closed_years.remove(&year) {
            s.browse.closed_years.insert(year);
        }
        refresh_sources(app, s);
    });
    on!(on_view_changed, |app, s| {
        view_changed(app, s);
    });
    on!(on_cell_size_changed, |app, s| {
        let size = app.get_cell_size();
        s.library.set_setting("cell_size", &format!("{size:.0}"));
    });
    on!(on_choose, |app, s, id, mode| {
        choose(app, s, id, mode);
    });
    on!(on_choose_all, |app, s| {
        s.browse.chosen = s.browse.list.clone();
        refresh_list(app, s);
    });
    on!(on_drawer_move, |app, s, step, shift| {
        drawer_move(app, s, step, shift);
    });
    on!(on_drawer_enter, |app, s| {
        if let Some(id) = s.browse.focus.or(s.browse.chosen.first().copied()) {
            open_photo(app, s, id);
        }
    });
    on!(on_open_photo, |app, s, id| {
        open_photo(app, s, PhotoId(id as u64));
    });
    on!(on_rate, |app, s, stars| {
        let photos = rating_targets(s);
        set_rating(app, s, &photos, stars);
    });
    on!(on_flag, |app, s, flag| {
        let photos = rating_targets(s);
        set_flag(app, s, &photos, flag);
    });
    on!(on_menu_rate, |app, s, stars| {
        let photos = s.browse.menu.clone();
        set_rating(app, s, &photos, stars);
    });
    on!(on_menu_flag, |app, s, flag| {
        let photos = s.browse.menu.clone();
        set_flag(app, s, &photos, flag);
    });
    on!(on_quick_look, |app, s| {
        quick_look(app, s);
    });
    on!(on_photo_menu_opening, |app, s, id, in_drawer| {
        menu_opening(app, s, id, in_drawer);
    });
    on!(on_add_chosen_to_group, |app, s, group| {
        add_to_group(app, s, group);
    });
    on!(on_remove_chosen_from_group, |app, s| {
        if let Source::Group(g) = s.browse.source {
            let photos = s.browse.menu.clone();
            crate::take_out(app, s, &photos, Some(g), None);
        }
    });
    on!(on_show_in_folder, |_app, s| {
        if let Some(p) = s.browse.menu.first().and_then(|id| s.library.photo(*id)) {
            reveal(&p.path, true);
        }
    });
    on!(on_export_chosen, |app, s| {
        let photos = s.browse.menu.clone();
        if photos.as_slice() == s.photo.as_slice() {
            app.invoke_open_export(0);
        } else if !photos.is_empty() {
            app.set_menu_count(photos.len() as i32);
            app.invoke_open_export(3);
        }
    });
    on!(on_show_folder, |_app, s, id| {
        if let Some(f) = s.library.folder(graft_library::FolderId(id as u64)) {
            reveal(&f.path, false);
        }
    });
    on!(on_remove_folder, |app, s, id| {
        let folder = graft_library::FolderId(id as u64);
        let name = s
            .library
            .folder(folder)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        let gone = s.library.photos_in(Source::Folder(folder));
        if let Some(p) = s.photo.filter(|p| gone.contains(p)) {
            save_edit_now(s, p);
        }
        s.library.remove_folder(folder);
        s.edits.retain(|id, _| !gone.contains(id));
        s.picked.retain(|id| !gone.contains(id));
        if s.photo.is_some_and(|p| gone.contains(&p)) {
            refresh(app, s);
            match s.browse.list.first().copied() {
                Some(first) => select_photo(app, s, first),
                None => clear_photo(app, s),
            }
        }
        refresh(app, s);
        show_message(
            app,
            s,
            format!("Removed {name} from Graft (the files stay)"),
        );
    });
    on!(on_new_group_here, |app, s| {
        let photos = s.browse.chosen.clone();
        new_group(app, s, &photos, (24.0, 120.0));
    });
    on!(on_add_folder, |app, s| {
        if let Some(folder) = rfd::FileDialog::new()
            .set_title("Add a folder")
            .pick_folder()
        {
            start_import(app, s, vec![folder], true);
        }
    });
    on!(on_import_keep, |app, s| {
        choose_import(app, s, false);
    });
    on!(on_import_copy_chosen, |app, s| {
        choose_import(app, s, true);
    });
    on!(on_import_cancel, |app, s| {
        cancel_import(app, s);
    });
    on!(on_import_into, |app, s, group| {
        if let Some(i) = &mut s.browse.import {
            i.group = (group >= 0).then_some(GroupId(group as u64));
        }
        show_import(app, s);
    });
    on!(on_import_preset_chosen, |app, s, index| {
        // Its id ("Default": none).
        let chosen = usize::try_from(index - 1)
            .ok()
            .and_then(|i| s.presets.library.all().nth(i))
            .map(|p| p.id.clone());
        if let Some(i) = &mut s.browse.import {
            i.preset = chosen;
        }
        show_import(app, s);
    });
    on!(on_histogram_changed, |app, s| {
        let on = app.get_histogram_on();
        crate::save_setting(
            s.settings_file.as_deref(),
            "histogram",
            if on { 1.0 } else { 0.0 },
        );
    });
    on!(on_preferences, |app, s| {
        app.set_copy_folder(copy_folder(s).display().to_string().into());
        app.invoke_show_preferences();
    });
    on!(on_change_copy_folder, |app, s| {
        if let Some(dir) = rfd::FileDialog::new()
            .set_title("Copy imported photos into")
            .set_directory(copy_folder(s))
            .pick_folder()
        {
            s.library.set_setting("copy_folder", &dir.to_string_lossy());
            app.set_copy_folder(dir.display().to_string().into());
            show_import(app, s);
        }
    });
    app.on_dashed(|w, h| dashed(w, h).into());
}

/// The filter, sort or search changed (the drawer's properties).
fn view_changed(app: &AppWindow, s: &mut State) {
    s.browse.view = View {
        min_rating: app.get_filter_rating().clamp(0, 5) as u8,
        picked: app.get_filter_picked(),
        edited: app.get_filter_edited(),
        search: app.get_search().to_string(),
        sort: Sort::ALL[app.get_sort().clamp(0, 2) as usize],
    };
    let v = &s.browse.view;
    let (rating, picked, edited) = (v.min_rating, v.picked, v.edited);
    let sort = app.get_sort();
    s.library.set_setting("filter_rating", &rating.to_string());
    s.library
        .set_setting("filter_picked", if picked { "1" } else { "0" });
    s.library
        .set_setting("filter_edited", if edited { "1" } else { "0" });
    s.library.set_setting("sort", &sort.to_string());
    refresh_list(app, s);
}

pub(crate) fn set_drawer(app: &AppWindow, s: &mut State, open: bool) {
    s.browse.drawer = open;
    if app.get_drawer_open() != open {
        app.set_drawer_open(open);
    }
    if open {
        // The open photo, selected, keys on it.
        if s.browse.chosen.is_empty()
            && let Some(p) = s.photo.filter(|p| s.browse.list.contains(p))
        {
            s.browse.chosen = vec![p];
            s.browse.focus = Some(p);
            s.browse.anchor = Some(p);
        }
    } else {
        s.browse.quick = None;
        app.set_quick_on(false);
        if s.browse.import.as_ref().is_some_and(|i| i.choice.is_none()) {
            s.browse.import = None;
            app.set_import_state(0);
        }
    }
    refresh_list(app, s);
}

/// A click in the grid: 0 alone, 1 Ctrl (toggles it), 2 Shift (the run from the anchor);
/// on the empty grid (id -1), nothing selected.
fn choose(app: &AppWindow, s: &mut State, id: i32, mode: i32) {
    let b = &mut s.browse;
    if id < 0 {
        b.chosen.clear();
        refresh_list(app, s);
        return;
    }
    let id = PhotoId(id as u64);
    match mode {
        1 => {
            if let Some(i) = b.chosen.iter().position(|p| *p == id) {
                b.chosen.remove(i);
            } else {
                b.chosen.push(id);
            }
            b.anchor = Some(id);
        }
        2 => {
            let from = b.anchor.or(b.focus).unwrap_or(id);
            b.chosen = run(&b.list, from, id);
        }
        _ => {
            b.chosen = vec![id];
            b.anchor = Some(id);
        }
    }
    b.focus = Some(id);
    if b.quick.is_some() {
        b.quick = Some(id);
        show_quick(app, s);
    }
    refresh_list(app, s);
}

/// The photos from `a` to `b` in the list's order.
fn run(list: &[PhotoId], a: PhotoId, b: PhotoId) -> Vec<PhotoId> {
    let (Some(i), Some(j)) = (
        list.iter().position(|p| *p == a),
        list.iter().position(|p| *p == b),
    ) else {
        return vec![b];
    };
    list[i.min(j)..=i.max(j)].to_vec()
}

fn drawer_move(app: &AppWindow, s: &mut State, step: i32, shift: bool) {
    let b = &mut s.browse;
    if b.list.is_empty() {
        return;
    }
    let from = b
        .focus
        .or(b.chosen.last().copied())
        .or(s.photo)
        .and_then(|p| b.list.iter().position(|q| *q == p));
    let to = match from {
        Some(i) => (i as i64 + step as i64).clamp(0, b.list.len() as i64 - 1) as usize,
        None => 0,
    };
    let id = b.list[to];
    if shift {
        let anchor = b.anchor.unwrap_or(id);
        b.anchor = Some(anchor);
        b.chosen = run(&b.list, anchor, id);
    } else {
        b.chosen = vec![id];
        b.anchor = Some(id);
    }
    b.focus = Some(id);
    if b.quick.is_some() {
        b.quick = Some(id);
        show_quick(app, s);
    }
    refresh_list(app, s);
}

/// Opens a photo from the drawer (Enter, a double-click) and closes it.
fn open_photo(app: &AppWindow, s: &mut State, id: PhotoId) {
    s.picked = vec![id];
    select_photo(app, s, id);
    app.set_drawer_open(false);
    set_drawer(app, s, false);
}

/// What the keys' stars and flags go to: the drawer's selection (or the photo the keys are
/// on), else the photos picked in the strip (or the open one).
fn rating_targets(s: &State) -> Vec<PhotoId> {
    if s.browse.drawer {
        if s.browse.chosen.is_empty() {
            s.browse.focus.into_iter().collect()
        } else {
            s.browse.chosen.clone()
        }
    } else {
        crate::targets(s)
    }
}

fn set_rating(app: &AppWindow, s: &mut State, photos: &[PhotoId], stars: i32) {
    if photos.is_empty() {
        return;
    }
    s.library.set_rating(photos, stars.clamp(0, 5) as u8);
    refresh(app, s);
    if !s.browse.drawer {
        let what = if stars <= 0 {
            "No stars".to_string()
        } else {
            "★".repeat(stars.min(5) as usize)
        };
        show_message(app, s, flag_note(photos.len(), &what));
    }
}

fn set_flag(app: &AppWindow, s: &mut State, photos: &[PhotoId], flag: i32) {
    if photos.is_empty() {
        return;
    }
    let f = match flag {
        1 => Flag::Picked,
        -1 => Flag::Rejected,
        _ => Flag::None,
    };
    s.library.set_flag(photos, f);
    refresh(app, s);
    if !s.browse.drawer {
        let what = match f {
            Flag::Picked => "Picked",
            Flag::Rejected => "Rejected",
            Flag::None => "Unflagged",
        };
        show_message(app, s, flag_note(photos.len(), what));
    }
}

fn flag_note(n: usize, what: &str) -> String {
    if n == 1 {
        what.to_string()
    } else {
        format!("{what} · {n} photos")
    }
}

fn photos_word(n: usize) -> String {
    format!("{n} photo{}", if n == 1 { "" } else { "s" })
}

/// A photo's menu is opening: whom it is for (the selection it is in, else it alone; id -1:
/// the drawer's selection, for the footer's Add to group).
fn menu_opening(app: &AppWindow, s: &mut State, id: i32, in_drawer: bool) {
    let b = &mut s.browse;
    b.menu = if id < 0 {
        b.chosen.clone()
    } else {
        let id = PhotoId(id as u64);
        if in_drawer {
            if !b.chosen.contains(&id) {
                b.chosen = vec![id];
                b.anchor = Some(id);
            }
            b.focus = Some(id);
            b.chosen.clone()
        } else if s.picked.len() > 1 && s.picked.contains(&id) {
            s.picked.clone()
        } else {
            vec![id]
        }
    };
    app.set_menu_count(s.browse.menu.len() as i32);
    app.set_menu_in_group(matches!(s.browse.source, Source::Group(_)));
    if in_drawer {
        refresh_list(app, s);
    }
}

/// Adds the menu's photos to a group (-1: a new one, named straight away).
fn add_to_group(app: &AppWindow, s: &mut State, group: i32) {
    let photos = s.browse.menu.clone();
    if group < 0 {
        new_group(app, s, &photos, (24.0, 120.0));
        return;
    }
    let g = GroupId(group as u64);
    let n = s.library.add_to_group(&photos, g);
    refresh(app, s);
    let name = s.library.source_name(Source::Group(g));
    let note = if n == 0 {
        format!("Already in {name}")
    } else {
        format!("Added {} to {name}", photos_word(n))
    };
    show_message(app, s, note);
}

/// A new group ("Group N", with `photos`), and its name box open.
fn new_group(app: &AppWindow, s: &mut State, photos: &[PhotoId], at: (f32, f32)) {
    let name = s.library.next_group_name();
    let id = s.library.create_group(name.clone());
    s.library.add_to_group(photos, id);
    refresh(app, s);
    // Over its row in the drawer's sidebar, if open.
    let (x, y) = if s.browse.drawer {
        let index = s.library.groups().len().saturating_sub(1);
        let rows: f32 = s
            .browse
            .folder_rows
            .iter()
            .map(|r| if r.kind == 0 { 24.0 } else { 28.0 })
            .sum();
        (
            12.0,
            32.0 + 6.0 + 30.0 + rows + 10.0 + 30.0 + index as f32 * 28.0,
        )
    } else {
        at
    };
    app.invoke_rename(id.0 as i32, name.into(), x, y);
}

// ── Quick look ──────────────────────────────────────────────────────────────────────────

fn quick_look(app: &AppWindow, s: &mut State) {
    if s.browse.quick.take().is_some() {
        app.set_quick_on(false);
        return;
    }
    let Some(id) = s
        .browse
        .focus
        .or(s.browse.chosen.first().copied())
        .or(s.photo)
    else {
        return;
    };
    s.browse.quick = Some(id);
    show_quick(app, s);
}

/// Shows the quick look's photo: its thumbnail now, the large preview when it comes.
fn show_quick(app: &AppWindow, s: &mut State) {
    let Some(id) = s.browse.quick else { return };
    let Some(p) = s.library.photo(id) else { return };
    app.set_quick_name(p.file_name().into());
    app.set_quick_image(s.thumbs.get(&id).cloned().unwrap_or_default());
    app.set_quick_on(true);
    s.loader.preview(id.0, p.path.clone());
}

/// The large preview arrived (if it is still the one wanted).
pub(crate) fn on_preview(app: &AppWindow, s: &mut State, id: PhotoId, image: slint::Image) {
    if s.browse.quick == Some(id) {
        app.set_quick_image(image);
    }
}

// ── Importing ───────────────────────────────────────────────────────────────────────────

/// A file dragged over the window (one event per file): gathered, then the drop target.
pub(crate) fn hovered(s: &mut State, path: PathBuf) {
    if s.browse.hovering.is_empty() {
        slint::Timer::single_shot(Duration::from_millis(30), || {
            with_ui(|app, s| {
                let paths = std::mem::take(&mut s.browse.hovering);
                if !paths.is_empty() {
                    start_import(app, s, paths, false);
                }
            });
        });
    }
    s.browse.hovering.push(path);
}

/// The drag left the window.
pub(crate) fn hover_cancelled(app: &AppWindow, s: &mut State) {
    s.browse.hovering.clear();
    if s.browse.import.as_ref().is_some_and(|i| !i.dropped) {
        cancel_import(app, s);
    }
}

/// A file dropped (one event per file): gathered, then the choices wait.
pub(crate) fn dropped(s: &mut State, path: PathBuf) {
    if s.browse.dropping.is_empty() {
        slint::Timer::single_shot(Duration::from_millis(50), || {
            with_ui(|app, s| {
                let paths = std::mem::take(&mut s.browse.dropping);
                if paths.is_empty() {
                    return;
                }
                match &mut s.browse.import {
                    Some(i) if !i.dropped && i.paths == paths => {
                        i.dropped = true;
                        show_import(app, s);
                    }
                    _ => start_import(app, s, paths, true),
                }
            });
        });
    }
    s.browse.dropping.push(path);
}

/// Files dropped, dragged over the window, or picked: the drawer opens with the drop target;
/// listing what they hold and reading the photos' dates go on in the background.
pub(crate) fn start_import(app: &AppWindow, s: &mut State, paths: Vec<PathBuf>, dropped: bool) {
    // One at a time: an import already under way (copying, say) runs to its end first.
    if s.browse.import.as_ref().is_some_and(|i| i.choice.is_some()) {
        if dropped {
            show_message(
                app,
                s,
                "Still importing: drop them again once it's done".into(),
            );
        }
        return;
    }
    let serial = s.browse.import.as_ref().map_or(0, |i| i.serial) + 1;
    let opened_drawer = !s.browse.drawer;
    let keep = s
        .browse
        .import
        .as_ref()
        .map(|i| (i.group, i.preset.clone()));
    let (group, preset) = keep.unwrap_or((None, None));
    s.browse.import = Some(Import {
        paths: paths.clone(),
        listed: None,
        found: None,
        dropped,
        choice: None,
        copying: None,
        group,
        preset,
        serial,
        opened_drawer,
    });
    s.browse.quick = None;
    app.set_quick_on(false);
    if !s.browse.drawer {
        app.set_drawer_open(true);
        s.browse.drawer = true;
        refresh_list(app, s);
    }
    show_import(app, s);
    std::thread::Builder::new()
        .name("import".into())
        .spawn(move || {
            let listed = import::list(&paths);
            post(ImportEvent::Listed(serial, listed.clone()));
            let found = import::examine(&listed);
            post(ImportEvent::Examined(serial, found));
        })
        .expect("spawn import thread");
}

fn post(event: ImportEvent) {
    let _ = slint::invoke_from_event_loop(move || {
        with_ui(|app, s| on_import_event(app, s, event));
    });
}

fn on_import_event(app: &AppWindow, s: &mut State, event: ImportEvent) {
    let Some(i) = &mut s.browse.import else {
        return;
    };
    match event {
        ImportEvent::Listed(serial, listed) if serial == i.serial => {
            i.listed = Some(listed);
            show_import(app, s);
        }
        ImportEvent::Examined(serial, found) if serial == i.serial => {
            i.found = Some(found);
            if let Some(copy) = i.choice {
                run_import(app, s, copy);
            } else {
                show_import(app, s);
            }
        }
        ImportEvent::Copied(serial, done, of) if serial == i.serial => {
            i.copying = Some((done, of));
            show_import(app, s);
        }
        ImportEvent::CopyDone(serial, copies, failed) if serial == i.serial => {
            let (group, preset) = (i.group, i.preset.clone());
            finish_import(app, s, &copies, group, preset.as_deref(), failed);
        }
        _ => {}
    }
}

/// Keep (false) or copy (true): starts once the photos have been read.
fn choose_import(app: &AppWindow, s: &mut State, copy: bool) {
    let Some(i) = &mut s.browse.import else {
        return;
    };
    if i.choice.is_some() {
        return;
    }
    i.dropped = true;
    i.choice = Some(copy);
    if i.found.is_some() {
        run_import(app, s, copy);
    } else {
        show_import(app, s);
    }
}

fn run_import(app: &AppWindow, s: &mut State, copy: bool) {
    let Some(i) = &mut s.browse.import else {
        return;
    };
    let found = i.found.clone().unwrap_or_default();
    let (group, preset) = (i.group, i.preset.clone());
    if !copy {
        finish_import(app, s, &found, group, preset.as_deref(), 0);
        return;
    }
    // Copies only of photos the catalog doesn't have already.
    let new: Vec<Found> = found
        .iter()
        .filter(|f| !s.library.has_photo(f))
        .cloned()
        .collect();
    let serial = i.serial;
    i.copying = Some((0, new.len()));
    let dest = copy_folder(s);
    show_import(app, s);
    std::thread::Builder::new()
        .name("import copy".into())
        .spawn(move || {
            let (copies, failed) = import::copy_into(&new, &dest, |done, of| {
                post(ImportEvent::Copied(serial, done, of));
            });
            for (path, e) in &failed {
                eprintln!("[graft] cannot copy {}: {e}", path.display());
            }
            post(ImportEvent::CopyDone(serial, copies, failed.len()));
        })
        .expect("spawn copy thread");
}

/// Adds what was found (or copied) to the catalog: RECENT shows them, selected.
fn finish_import(
    app: &AppWindow,
    s: &mut State,
    found: &[Found],
    group: Option<GroupId>,
    preset: Option<&str>,
    failed: usize,
) {
    let listed_other = s
        .browse
        .import
        .as_ref()
        .and_then(|i| i.listed.as_ref())
        .map_or(0, |l| l.other);
    let total_found = s
        .browse
        .import
        .as_ref()
        .and_then(|i| i.found.as_ref())
        .map_or(found.len(), Vec::len);
    s.browse.import = None;
    app.set_import_state(0);
    let raw = found.iter().filter(|f| f.raw).count();
    let imported = s.library.import(found, group, preset);
    let added = imported.photos.len();
    let skipped = total_found.saturating_sub(added + failed);
    let mut note = match added {
        0 if total_found > 0 => format!(
            "{} already in Graft",
            if total_found == 1 {
                "The photo is".to_string()
            } else {
                format!("All {total_found} photos are")
            }
        ),
        0 if listed_other > 0 => {
            "No photos in what was dropped (camera RAW, JPEG, PNG, TIFF or WebP)".into()
        }
        0 => "No photos found".into(),
        n => {
            let raw = match raw {
                0 => String::new(),
                r if r == n => " (RAW)".into(),
                r => format!(" ({r} RAW)"),
            };
            format!("Added {}{raw}", photos_word(n))
        }
    };
    if added > 0 && skipped > 0 {
        note += &format!(" · {skipped} already in Graft, skipped");
    }
    if failed > 0 {
        note += &format!(" · {failed} couldn't be copied");
    }
    if added > 0 {
        // The new photos must show: no filter (stars, picks, search) hides them.
        if s.browse.view.filters() {
            let sort = s.browse.view.sort;
            show_view(
                app,
                &View {
                    sort,
                    ..View::default()
                },
            );
            view_changed(app, s);
        }
        s.browse.source = Source::Recent;
        s.library.set_setting(SOURCE_KEY, "recent");
        s.browse.chosen = imported.photos.clone();
        s.browse.focus = imported.photos.first().copied();
        s.browse.anchor = s.browse.focus;
        if !s.browse.drawer {
            app.set_drawer_open(true);
            s.browse.drawer = true;
        }
    }
    refresh(app, s);
    if s.photo.is_none()
        && let Some(first) = s.browse.list.first().copied()
    {
        select_photo(app, s, first);
    }
    show_message(app, s, note);
    // Every new photo's thumbnail on disk now, so the drawer opens instantly later.
    let paths: Vec<PathBuf> = imported
        .photos
        .iter()
        .filter_map(|id| s.library.photo(*id).map(|p| p.path.clone()))
        .collect();
    s.loader.warm(paths);
}

fn cancel_import(app: &AppWindow, s: &mut State) {
    // Once chosen it runs to the end (a copy stopped halfway would leave files Graft doesn't
    // know about): Esc only closes the drawer, as Tab does.
    if s.browse.import.as_ref().is_some_and(|i| i.choice.is_some()) {
        set_drawer(app, s, false);
        return;
    }
    let Some(i) = s.browse.import.take() else {
        return;
    };
    app.set_import_state(0);
    if i.opened_drawer && i.choice.is_none() {
        app.set_drawer_open(false);
        set_drawer(app, s, false);
    }
}

/// The drop target's words.
pub(crate) fn show_import(app: &AppWindow, s: &State) {
    let Some(i) = &s.browse.import else {
        app.set_import_state(0);
        return;
    };
    let count = i.listed.as_ref().map(|l| l.files.len());
    let photos = |n: usize| photos_word(n);
    let state = if i.copying.is_some() || i.choice.is_some() {
        3
    } else if i.dropped {
        2
    } else {
        1
    };
    app.set_import_state(state);
    app.set_import_title(
        match (state, count) {
            (1, Some(n)) => format!("Drop to add {}", photos(n)),
            (1, None) => "Drop to add photos".into(),
            (_, Some(0)) => "No photos here".into(),
            (2, Some(n)) => format!("Add {}", photos(n)),
            (_, Some(n)) => format!("Adding {}", photos(n)),
            (_, None) => "Looking for photos…".into(),
        }
        .into(),
    );
    app.set_import_from(
        i.listed
            .as_ref()
            .map(|l| display_path(&l.from))
            .unwrap_or_default()
            .into(),
    );
    let year = i
        .found
        .as_ref()
        .and_then(|f| import::main_year(f))
        .unwrap_or_else(|| {
            use chrono::Datelike;
            chrono::Local::now().year()
        });
    app.set_import_copy(format!("Copy into {}/{year}/…", short_folder(&copy_folder(s))).into());
    app.set_import_group(
        i.group
            .and_then(|g| s.library.group(g))
            .map_or("none".into(), |g| g.name.clone())
            .into(),
    );
    app.set_import_preset(
        i.preset
            .as_deref()
            .and_then(|k| s.presets.library.preset(k))
            .map_or_else(|| import_default(s).into(), |p| p.name.as_str().into()),
    );
    let note = match (i.copying, &i.found) {
        (Some((done, of)), _) => format!("Copying {done} of {of}…"),
        (None, None) if i.choice.is_some() => "Reading the photos…".into(),
        (None, Some(found)) => {
            let known = found.iter().filter(|f| s.library.has_photo(f)).count();
            match known {
                0 => String::new(),
                n if n == found.len() => "All of them are in Graft already".into(),
                n => format!("{n} already in Graft (skipped)"),
            }
        }
        _ => String::new(),
    };
    app.set_import_note(note.into());
}

/// Where copied imports go: the user's choice, else Pictures/Graft.
pub(crate) fn copy_folder(s: &State) -> PathBuf {
    s.library
        .setting("copy_folder")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::picture_dir()
                .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Pictures"))
                .join("Graft")
        })
}

/// "Pictures/Graft" for a folder in the user's Pictures, else the whole path.
fn short_folder(dir: &Path) -> String {
    if let Some(pictures) = dirs::picture_dir()
        && let Ok(rest) = dir.strip_prefix(&pictures)
    {
        let rest = display_path(rest);
        return if rest.is_empty() {
            "Pictures".into()
        } else {
            format!("Pictures/{rest}")
        };
    }
    display_path(dir)
}

/// A path with forward slashes ("D:/Card/DCIM/100RICOH").
fn display_path(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

/// A dashed rectangle's outline (8 on, 6 off) in a `w` × `h` box, inset by half a stroke.
pub(crate) fn dashed(w: f32, h: f32) -> String {
    let (x0, y0, x1, y1) = (1.0, 1.0, (w - 1.0).max(1.0), (h - 1.0).max(1.0));
    let mut out = String::new();
    let mut edge = |(ax, ay): (f32, f32), (bx, by): (f32, f32)| {
        let len = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt();
        if len <= 0.0 {
            return;
        }
        let (dx, dy) = ((bx - ax) / len, (by - ay) / len);
        let mut t = 0.0;
        while t < len {
            let e = (t + 8.0).min(len);
            out += &format!(
                "M{:.1} {:.1}L{:.1} {:.1}",
                ax + dx * t,
                ay + dy * t,
                ax + dx * e,
                ay + dy * e
            );
            t += 14.0;
        }
    };
    edge((x0, y0), (x1, y0));
    edge((x1, y0), (x1, y1));
    edge((x1, y1), (x0, y1));
    edge((x0, y1), (x0, y0));
    out
}

/// Shows a file in its folder (selected, where the system can), or a folder.
pub(crate) fn reveal(path: &Path, select: bool) {
    let result = if cfg!(windows) {
        if select {
            let mut arg = std::ffi::OsString::from("/select,");
            arg.push(path);
            std::process::Command::new("explorer").arg(arg).spawn()
        } else {
            std::process::Command::new("explorer").arg(path).spawn()
        }
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        if select {
            c.arg("-R");
        }
        c.arg(path).spawn()
    } else {
        let dir = if select {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        std::process::Command::new("xdg-open").arg(dir).spawn()
    };
    if let Err(e) = result {
        eprintln!("[graft] cannot show {}: {e}", path.display());
    }
}

/// The current source's photos, filtered: what the strip shows (and Export's "folder").
pub(crate) fn shown(s: &State) -> Vec<PhotoId> {
    s.browse.list.clone()
}

/// Updates a photo's row in place (its thumbnail arrived).
pub(crate) fn set_thumb(s: &State, id: PhotoId, thumb: &slint::Image) {
    for row in 0..s.photos_model.row_count() {
        if let Some(mut data) = s.photos_model.row_data(row)
            && data.id == id.0 as i32
        {
            data.thumb = thumb.clone();
            s.photos_model.set_row_data(row, data);
        }
    }
}

/// Development aid for snapshots (`GRAFT_SNAPSHOT_PHOTOS`): steps separated by `;`.
/// `drawer`, `rating=3`, `picked`, `choose=0,6` (places in the list), `source=Portfolio`,
/// `addmenu`, `photomenu=6` (then `sub=1` its submenu), `import=<path>`, `dropped`, `keep`
/// or `copy` (the import's choice), `quick`, `zoom=1`, `pointer=x,y` (window, logical px).
pub(crate) fn script(app: &AppWindow, s: &mut State, script: &str) {
    for step in script.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let (name, arg) = step.split_once('=').unwrap_or((step, ""));
        let numbers: Vec<f32> = arg
            .split(',')
            .filter_map(|n| n.trim().parse().ok())
            .collect();
        match name {
            "drawer" => {
                app.set_drawer_open(true);
                set_drawer(app, s, true);
            }
            "rating" => {
                app.set_filter_rating(numbers.first().copied().unwrap_or(3.0) as i32);
                view_changed(app, s);
            }
            "picked" => {
                app.set_filter_picked(true);
                view_changed(app, s);
            }
            "source" => {
                let source = s
                    .library
                    .groups()
                    .iter()
                    .find(|g| g.name == arg)
                    .map(|g| Source::Group(g.id))
                    .or_else(|| {
                        s.library
                            .folders()
                            .iter()
                            .find(|f| f.name == arg)
                            .map(|f| Source::Folder(f.id))
                    })
                    .unwrap_or(Source::Recent);
                set_source(app, s, source);
            }
            "choose" => {
                s.browse.chosen = numbers
                    .iter()
                    .filter_map(|i| s.browse.list.get(*i as usize).copied())
                    .collect();
                s.browse.focus = s.browse.chosen.last().copied();
                s.browse.anchor = s.browse.focus;
                refresh_list(app, s);
            }
            "addmenu" => {
                menu_opening(app, s, -1, true);
                // Beside the footer's counts (Plex Mono 11 px: 6.6 px a character).
                let counts = app.get_counts().chars().count() as f32;
                let x = 200.0 + 16.0 + counts * 6.6 + 24.0;
                let y = app
                    .window()
                    .size()
                    .to_logical(app.window().scale_factor())
                    .height
                    - 24.0;
                app.invoke_show_add_group_menu(x, y);
            }
            "photomenu" => {
                let i = numbers.first().copied().unwrap_or(0.0) as usize;
                if let Some(id) = s.browse.list.get(i).copied() {
                    let columns = app.get_drawer_columns().max(1) as usize;
                    let cell = app.get_cell_size();
                    let x = 200.0 + 16.0 + (i % columns) as f32 * (cell + 14.0) + cell * 0.6;
                    let y = 32.0
                        + 48.0
                        + 16.0
                        + (i / columns) as f32 * (cell * 0.75 + 38.0)
                        + cell * 0.4;
                    menu_opening(app, s, id.0 as i32, true);
                    app.invoke_show_photo_menu(x, y);
                }
            }
            "sub" => app.invoke_show_photo_submenu(numbers.first().copied().unwrap_or(1.0) as i32),
            "import" => start_import(app, s, vec![PathBuf::from(arg)], false),
            "dropped" => {
                if let Some(i) = &mut s.browse.import {
                    i.dropped = true;
                }
                show_import(app, s);
            }
            "keep" => choose_import(app, s, false),
            "copy" => choose_import(app, s, true),
            "quick" => quick_look(app, s),
            "zoom" => {
                // Outside this borrow of the state.
                let z = numbers.first().copied().unwrap_or(1.0) as i32;
                slint::Timer::single_shot(Duration::ZERO, move || {
                    if let Some(app) = crate::app_handle() {
                        app.invoke_zoom_to(z);
                    }
                });
            }
            "pointer" => {
                if let [x, y] = numbers[..] {
                    app.set_pointer_x(x);
                    app.set_pointer_y(y);
                }
            }
            other => eprintln!("[graft] snapshot step {other}?"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_goes_either_way() {
        let list: Vec<PhotoId> = (1..=5).map(PhotoId).collect();
        assert_eq!(
            run(&list, PhotoId(2), PhotoId(4)),
            [PhotoId(2), PhotoId(3), PhotoId(4)]
        );
        assert_eq!(
            run(&list, PhotoId(4), PhotoId(2)),
            [PhotoId(2), PhotoId(3), PhotoId(4)]
        );
        assert_eq!(run(&list, PhotoId(9), PhotoId(2)), [PhotoId(2)]);
    }

    #[test]
    fn the_filter_in_words() {
        let view = View {
            min_rating: 3,
            picked: true,
            search: " R00 ".into(),
            ..View::default()
        };
        assert_eq!(filter_words(&view), "★ 3+, picked, \u{201c}R00\u{201d}");
    }

    #[test]
    fn dashes_go_round_the_box() {
        let path = dashed(100.0, 50.0);
        assert!(path.starts_with("M1.0 1.0L9.0 1.0M15.0 1.0"));
        // About (2·98 + 2·48) / 14 dashes.
        let n = path.matches('M').count();
        assert!((20..=24).contains(&n), "{n}");
    }
}
