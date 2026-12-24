//! Slint models for the node canvas, built from the document, the node catalog and the
//! layout (`layout.rs`): every card where the layout puts it, the wires, sockets and ⊕s.
//!
//! Updates are incremental: a slider step changes one row of one card, so only that row is
//! replaced. Replacing whole cards (or rebuilding the list) would recreate the slider under the
//! mouse and break the drag; so would a new rows model.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use graft_core::{Document, Graph, Node, NodeId, NodeKind, ParamKind, ParamSpec, Value};
use graft_render::Clipped;
use slint::{Model, ModelRc, SharedString, VecModel};

use crate::layout::{self, BadgeKind, Layout, SocketKind, Target};
use crate::summary;
use crate::{
    BadgeData, CardData, ColumnData, CurvePoint, HistogramShapes, PlugData, RowData, SocketData,
    SummaryItem, WireData,
};

/// What the canvas shows besides the graph: which cards are selected, which one is expanded,
/// and an empty branch being started.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CanvasState {
    pub selection: HashSet<NodeId>,
    pub expanded: Option<NodeId>,
    pub ghost: Option<Option<NodeId>>,
    /// A tool of a node in use on the photo (its button row lit): Crop's "straighten", White
    /// Balance's "pick".
    pub tool: Option<(NodeId, &'static str)>,
    /// The open mask (mask focus), if any.
    pub focus: Option<MaskFocus>,
    /// The mask (its root) whose badge the pointer is on: every node using it is outlined.
    pub hover_mask: Option<NodeId>,
    /// The column a tab glided to (one of its nodes), with what was selected then (as
    /// `selected_node` has it): the tabs are placed as seen from it until the selection
    /// changes.
    pub shown: Option<(NodeId, Option<NodeId>)>,
    /// The Blend or Switch whose second input is being connected by hand: the nodes it can't
    /// read are dimmed.
    pub wiring: Option<NodeId>,
    /// A Preset node whose picker has a preset hovered: that preset's name (the card shows it,
    /// outlined and dashed, while the photo previews it).
    pub previewing: Option<(NodeId, String)>,
}

impl CanvasState {
    /// The one node selected: the open card, or the only one selected.
    pub fn selected_node(&self) -> Option<NodeId> {
        self.expanded.or_else(|| {
            let mut one = self.selection.iter();
            one.next().filter(|_| one.next().is_none()).copied()
        })
    }
}

/// The open mask: its chain laid out beside the graph, the view panned to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaskFocus {
    /// A node of its tree: the first of its main column, which stays while nodes are added
    /// below (and so the root changes).
    pub mask: NodeId,
    /// The node it was opened from (the breadcrumb's).
    pub user: NodeId,
}

impl MaskFocus {
    /// The open mask's root and the node it is shown for, while both are in `graph` (a user
    /// that no longer uses it gives way to the first that does).
    pub fn resolve(&self, graph: &Graph) -> Option<(NodeId, NodeId)> {
        if !graph.contains(self.mask) {
            return None;
        }
        let root = graph.mask_root(self.mask);
        let users = graph.mask_users(root);
        let user = users
            .iter()
            .find(|n| n.id == self.user)
            .or(users.first())?
            .id;
        Some((root, user))
    }
}

/// Header and settings sizes (base units), as `ui/app.slint` draws them.
const SECTION: f32 = 22.0;
const ROW: f32 = 28.0;
const PAD_X: f32 = 10.0;
const PAD_BOTTOM: f32 = 8.0;
/// Where the name and the summary start: on an image node's row after its chevron and icon,
/// on a mask card (no chevron) after its icon; and the flags' width at the right.
const TEXT_X: f32 = 56.0;
const MASK_TEXT_X: f32 = 36.0;
const FLAGS: f32 = layout::FLAGS_W;
/// A closed mask card's summary runs to its end (the flags cover it only while hovered; an
/// open one's makes room for them).
const MASK_FLAGS: f32 = 8.0;
/// Cards narrower than this (masks') put each slider under its label and field
/// (`SettingRow.narrow`), `NARROW_SLIDER` tall.
const NARROW: f32 = 200.0;
const NARROW_SLIDER: f32 = 16.0;
/// The curve editor: the row's width, at most this tall (with the card's padding).
const CURVE_MAX: f32 = 320.0;
/// A collapsed row whose settings change nothing: shorter (about 30 px at rest), a fainter
/// fill, its icon and name dimmer, no chevron, no summary, so the graph reads as a map of the
/// edit.
pub const QUIET: f32 = 33.0;

pub struct NodeModels {
    cards: Rc<VecModel<CardData>>,
    wires: Rc<VecModel<WireData>>,
    sockets: Rc<VecModel<SocketData>>,
    plugs: Rc<VecModel<PlugData>>,
    columns: Rc<VecModel<ColumnData>>,
    badges: Rc<VecModel<BadgeData>>,
    /// Every card's rows.
    rows: HashMap<NodeId, Rc<VecModel<RowData>>>,
    /// Every card's summary, as placed, with its model.
    summaries: HashMap<NodeId, (Vec<summary::Placed>, ModelRc<SummaryItem>)>,
    /// The last layout (where cards are, for selecting by rectangle).
    layout: Layout,
    /// The folded sections (`fold_key`): a preference of the app's, the same on every node of
    /// a kind and every photo.
    folded: HashSet<String>,
}

impl NodeModels {
    pub fn new() -> Self {
        NodeModels {
            cards: Rc::new(VecModel::default()),
            wires: Rc::new(VecModel::default()),
            sockets: Rc::new(VecModel::default()),
            plugs: Rc::new(VecModel::default()),
            columns: Rc::new(VecModel::default()),
            badges: Rc::new(VecModel::default()),
            rows: HashMap::new(),
            summaries: HashMap::new(),
            layout: Layout::default(),
            folded: HashSet::new(),
        }
    }

    pub fn folded(&self) -> &HashSet<String> {
        &self.folded
    }

    pub fn set_folded(&mut self, folded: HashSet<String>) {
        self.folded = folded;
    }

    /// Folds the section `key` (`fold_key`), or opens it again.
    pub fn toggle_fold(&mut self, key: &str) {
        if !self.folded.remove(key) {
            self.folded.insert(key.to_string());
        }
    }

    /// No photo: nothing on the canvas.
    pub fn clear(&mut self) {
        self.cards.set_vec(Vec::new());
        self.wires.set_vec(Vec::new());
        self.sockets.set_vec(Vec::new());
        self.plugs.set_vec(Vec::new());
        self.columns.set_vec(Vec::new());
        self.badges.set_vec(Vec::new());
        self.rows.clear();
        self.summaries.clear();
        self.layout = Layout::default();
    }

    pub fn cards(&self) -> ModelRc<CardData> {
        ModelRc::from(self.cards.clone())
    }

    pub fn wires(&self) -> ModelRc<WireData> {
        ModelRc::from(self.wires.clone())
    }

    pub fn sockets(&self) -> ModelRc<SocketData> {
        ModelRc::from(self.sockets.clone())
    }

    pub fn plugs(&self) -> ModelRc<PlugData> {
        ModelRc::from(self.plugs.clone())
    }

    pub fn columns(&self) -> ModelRc<ColumnData> {
        ModelRc::from(self.columns.clone())
    }

    pub fn badges(&self) -> ModelRc<BadgeData> {
        ModelRc::from(self.badges.clone())
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// The summary piece of card `id` at column `col` of line `line`: its setting's key.
    pub fn summary_key_at(&self, id: NodeId, col: usize, line: usize) -> Option<String> {
        let (placed, _) = self.summaries.get(&id)?;
        placed
            .iter()
            .find(|p| {
                p.line == line
                    && !p.key.is_empty()
                    && (p.col..p.col + p.text.chars().count()).contains(&col)
            })
            .map(|p| p.key.clone())
    }

    /// Brings the models in line with `doc`, touching only what changed. `lens` names the
    /// lens profile the photo's Lens node uses (shown as its section title); `working` is the
    /// photo's size (for the sizes Crop and Reformat show), once loaded; `histograms` are the
    /// Tone Curves' inputs'.
    pub fn sync(
        &mut self,
        doc: &Document,
        canvas: &CanvasState,
        lens: Option<&str>,
        working: Option<(u32, u32)>,
        histograms: &HashMap<NodeId, Vec<u32>>,
    ) {
        let graph = doc.graph();
        // Rows and summaries, in place; each card's height from them.
        let mut heights = HashMap::new();
        let ids: HashSet<NodeId> = graph.nodes().iter().map(|n| n.id).collect();
        self.rows.retain(|id, _| ids.contains(id));
        self.summaries.retain(|id, _| ids.contains(id));
        for node in graph.nodes() {
            let image = !node.kind.is_mask();
            let mut new = if image {
                let input = working.map(|w| graph.output_size(node.input, w));
                let tool = canvas.tool.filter(|(id, _)| *id == node.id).map(|(_, t)| t);
                let mut rows = rows(node, lens, input, tool, &self.folded);
                if let Some((_, name)) = canvas.previewing.as_ref().filter(|(id, _)| *id == node.id)
                    && let Some(row) = rows.iter_mut().find(|r| r.kind == 8)
                {
                    row.text = name.as_str().into();
                }
                rows
            } else {
                rows(node, None, None, None, &self.folded)
            };
            if let Some(bins) = histograms.get(&node.id) {
                for row in new.iter_mut().filter(|r| r.kind == 3) {
                    row.histogram = histogram_path(bins).into();
                }
            }
            let expanded = canvas.expanded == Some(node.id);
            // A mask card's flags cover its summary's end only while shown.
            let (width, flags) = if image {
                (layout::node_w(), FLAGS)
            } else if expanded {
                (layout::MASK_W, FLAGS)
            } else {
                (layout::MASK_W, MASK_FLAGS)
            };
            let text_x = if image { TEXT_X } else { MASK_TEXT_X };
            let cols = summary::columns(width - 2.0 - text_x - flags);
            // One line, open or closed: an open card's header doesn't grow while its settings
            // change, so the setting being worked on stays where it is (its tooltip has every
            // change). A mask's is cut cleanly, with no "+N".
            let mut items = summary::items(node);
            if canvas
                .previewing
                .as_ref()
                .is_some_and(|(id, _)| *id == node.id)
            {
                items.push(summary::Item::plain("previewing".into()));
            }
            let mut placed = if image {
                summary::place(&items, cols, 1)
            } else {
                summary::place_cut(&items, cols)
            };
            // A shared mask says so on a line of its own, never cut: the card draws the ⧉ in
            // the two columns before the count.
            let users = graph.mask_users(node.id).len();
            if users > 1 {
                let line = summary::line_count(&placed);
                placed.push(summary::Placed {
                    key: SHARED_KEY.into(),
                    text: format!("  {users} nodes"),
                    col: 0,
                    line,
                });
            }
            let header = if quiet(node, expanded) {
                QUIET
            } else {
                header_height(summary::line_count(&placed))
            };
            let settings = if expanded {
                settings_height(&new, width)
            } else {
                0.0
            };
            heights.insert(node.id, header + settings);
            match self.rows.get(&node.id) {
                Some(model) => update_rows(model, new),
                None => {
                    self.rows.insert(node.id, Rc::new(VecModel::from(new)));
                }
            }
            if self
                .summaries
                .get(&node.id)
                .is_none_or(|(p, _)| *p != placed)
            {
                let model: Vec<SummaryItem> = placed
                    .iter()
                    .map(|p| SummaryItem {
                        key: p.key.as_str().into(),
                        text: p.text.as_str().into(),
                        col: p.col as i32,
                        line: p.line as i32,
                    })
                    .collect();
                self.summaries
                    .insert(node.id, (placed, ModelRc::new(VecModel::from(model))));
            }
        }

        let open = canvas.focus.and_then(|f| f.resolve(graph)).map(|(r, _)| r);
        let layout = layout::layout(graph, &heights, canvas.ghost, open);
        let lit: HashSet<NodeId> = canvas
            .hover_mask
            .map(|r| graph.mask_users(r).iter().map(|n| n.id).collect())
            .unwrap_or_default();
        let cards: Vec<CardData> = layout
            .cards
            .iter()
            .filter_map(|place| {
                let node = graph.node(place.id)?;
                let mut card = self.card(graph, doc, canvas, node, place);
                card.highlight = lit.contains(&node.id);
                Some(card)
            })
            .collect();
        sync_cards(&self.cards, cards);
        sync_list(
            &self.badges,
            layout
                .badges
                .iter()
                .map(|b| badge_data(graph, b, &canvas.selection))
                .collect(),
        );
        sync_list(&self.wires, layout.wires.iter().map(wire_data).collect());
        sync_list(
            &self.sockets,
            layout
                .sockets
                .iter()
                .map(|s| socket_data(s, &canvas.selection))
                .collect(),
        );
        sync_list(&self.plugs, layout.plugs.iter().map(plug_data).collect());
        // The tabs to columns out of view, seen from the column a tab went to (while the
        // selection stays as it was), else from the selected node (a mask: the node using it).
        let selected = canvas.selected_node();
        let shown = canvas
            .shown
            .filter(|(id, at)| *at == selected && graph.contains(*id))
            .map(|(id, _)| id);
        let from = shown.or(selected).map(|id| match graph.node(id) {
            Some(n) if n.kind.is_mask() => canvas
                .focus
                .and_then(|f| f.resolve(graph))
                .map(|(_, user)| user)
                .or(graph.mask_target(id).map(|t| t.id))
                .unwrap_or(id),
            _ => id,
        });
        sync_list(
            &self.columns,
            (0..layout.columns.len())
                .map(|i| column_data(graph, &layout.columns[i], layout.tab_row(i, from)))
                .collect(),
        );
        self.layout = layout;
    }

    fn card(
        &self,
        graph: &Graph,
        doc: &Document,
        canvas: &CanvasState,
        node: &Node,
        place: &layout::CardPlace,
    ) -> CardData {
        let spec = node.kind.spec();
        let (items, model) = self
            .summaries
            .get(&node.id)
            .map_or((Vec::new(), ModelRc::default()), |(p, m)| {
                (p.clone(), m.clone())
            });
        let lines = summary::line_count(&items);
        let image = !node.kind.is_mask();
        let expanded = canvas.expanded == Some(node.id);
        let quiet = quiet(node, expanded);
        let users = graph.mask_users(node.id).len();
        // Where it can move in its column.
        let first = image && graph.column_top(node.id) == node.id;
        let last = image && graph.column_end(node.id) == node.id;
        CardData {
            id: node.id.0 as i32,
            x: place.x,
            y: place.y,
            w: place.w,
            h: place.h,
            header: if quiet { QUIET } else { header_height(lines) },
            quiet,
            name: match (custom_name(node), &node.preset) {
                (Some(name), _) => name.to_string(),
                // "Preset · Faded" (the one previewed in it, while one is).
                (None, Some(link)) => {
                    let shown = canvas
                        .previewing
                        .as_ref()
                        .filter(|(id, _)| *id == node.id)
                        .map_or(link.name.as_str(), |(_, n)| n.as_str());
                    format!("Preset · {shown}")
                }
                (None, None) => card_name(node.kind).to_string(),
            }
            .into(),
            type_name: custom_name(node)
                .map_or("", |_| card_name(node.kind))
                .into(),
            linked: node.preset.as_ref().is_some_and(|l| l.linked),
            previewing: canvas
                .previewing
                .as_ref()
                .is_some_and(|(id, _)| *id == node.id),
            icon: spec.icon.into(),
            enabled: node.enabled,
            viewed: doc.view() == Some(node.id),
            selected: canvas.selection.contains(&node.id),
            expanded,
            mask: !image,
            source: node.kind.is_mask_source()
                && graph
                    .mask_column(graph.mask_column_bottom(node.id))
                    .first()
                    .is_some_and(|n| n.id == node.id),
            side: !image && in_side_column(graph, node.id),
            shared: users > 1,
            maskable: image && node.kind.maskable(),
            highlight: false,
            barred: canvas
                .wiring
                .is_some_and(|join| !graph.can_connect(join, node.id)),
            image,
            first,
            last,
            rows: self
                .rows
                .get(&node.id)
                .map_or_else(ModelRc::default, |r| ModelRc::from(r.clone())),
            summary: model,
            summary_full: summary::full_text(&card_items(graph, node)).into(),
        }
    }
}

/// Whether `node`'s card is a quiet one: an image node, closed, whose settings change nothing.
fn quiet(node: &Node, expanded: bool) -> bool {
    !expanded && !node.kind.is_mask() && node.kind.is_neutral(&node.params)
}

/// Whether mask node `id` is in a Merge's side column.
fn in_side_column(graph: &Graph, id: NodeId) -> bool {
    let bottom = graph.mask_column_bottom(id);
    graph
        .mask_reader(bottom)
        .is_some_and(|n| n.kind == NodeKind::MaskMerge)
}

/// The summary item of a shared mask's count ("⧉ 2 nodes"; the card draws the ⧉).
pub const SHARED_KEY: &str = "shared";

/// A card's summary in full (its tooltip): its settings, and on a mask's root shared by
/// several nodes, which.
fn card_items(graph: &Graph, node: &Node) -> Vec<summary::Item> {
    let mut items = summary::items(node);
    let users = graph.mask_users(node.id);
    if users.len() > 1 {
        let names: Vec<&str> = users.iter().map(|n| node_title(n)).collect();
        items.push(summary::Item::plain(format!(
            "Used by {}",
            names.join(", ")
        )));
    }
    items
}

/// The name the user gave image node `node`, if any.
fn custom_name(node: &Node) -> Option<&str> {
    node.name.as_deref().filter(|_| !node.kind.is_mask())
}

/// What a node is called in the status line, tooltips and menus: the name the user gave it,
/// else its type.
pub fn node_title(node: &Node) -> &str {
    custom_name(node).unwrap_or(node.kind.spec().label)
}

/// A card's name: a mask's short (its card is about half as wide).
pub fn card_name(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::LinearMask => "Gradient",
        NodeKind::RadialMask => "Radial",
        NodeKind::LuminanceMask => "Luminance",
        NodeKind::BezierMask => "Shape",
        NodeKind::PaintMask => "Paint",
        NodeKind::MaskFilter => "Filter",
        k => k.spec().label,
    }
}

/// What a badge's tooltip says: the mask and every node using it ("Sky · used by Clarity,
/// Colour Grading"), or the masks "+N" stands for.
fn badge_tip(graph: &Graph, b: &layout::BadgePlace) -> String {
    let label = |id: &NodeId| graph.node(*id).map_or("?", node_title);
    match (b.kind, b.root) {
        (BadgeKind::Mask | BadgeKind::Open, Some(root)) => {
            let users: Vec<&str> = graph
                .mask_users(root)
                .iter()
                .map(|n| label(&n.id))
                .collect();
            format!("{} · used by {}", graph.mask_name(root), users.join(", "))
        }
        (BadgeKind::More(_), _) => {
            let hidden: Vec<String> = b.hidden.iter().map(|r| graph.mask_name(*r)).collect();
            hidden.join(", ")
        }
        _ => String::new(),
    }
}

fn badge_data(graph: &Graph, b: &layout::BadgePlace, selection: &HashSet<NodeId>) -> BadgeData {
    BadgeData {
        node: b.node.0 as i32,
        root: b.root.map_or(-1, |r| r.0 as i32),
        kind: match b.kind {
            BadgeKind::Mask => 0,
            BadgeKind::Open => 1,
            BadgeKind::More(_) => 2,
            BadgeKind::Add => 3,
        },
        x: b.x,
        y: b.y,
        w: b.w,
        text: b.text.as_str().into(),
        shared: b.shared,
        selected: selection.contains(&b.node),
        tip: badge_tip(graph, b).into(),
    }
}

/// A card's header: the name, and its summary's lines under it (the first fits in it).
pub fn header_height(summary_lines: usize) -> f32 {
    layout::HEADER + summary::LINE * summary_lines.saturating_sub(1) as f32
}

/// An expanded card's settings under its header, as `SettingRow` lays them out.
fn settings_height(rows: &[RowData], width: f32) -> f32 {
    rows.iter()
        .map(|r| {
            let title = if r.section.is_empty() { 0.0 } else { SECTION };
            let body = match r.kind {
                // A folded section: its title only.
                7 => 0.0,
                // A narrow card's slider: under its label and field.
                0 if width < NARROW => ROW + NARROW_SLIDER,
                // The curve: its label's row, then the row's width (a square, up to a height).
                3 => ROW + width.min(CURVE_MAX) - 2.0 * PAD_X - 2.0,
                _ => ROW,
            };
            title + body
        })
        .sum::<f32>()
        + PAD_BOTTOM
}

fn wire_data(w: &layout::WirePlace) -> WireData {
    let (kind, target) = match w.target {
        Target::None => (0, -1),
        Target::Above(id) => (1, id.0 as i32),
        Target::Second(id) => (2, id.0 as i32),
        Target::Mask(id) => (3, id.0 as i32),
    };
    WireData {
        commands: w.path.as_str().into(),
        x: w.bounds[0],
        y: w.bounds[1],
        w: w.bounds[2],
        h: w.bounds[3],
        mask: w.mask,
        drawn: w.drawn,
        mx: w.mid[0],
        my: w.mid[1],
        kind,
        target,
        from: w.from.map_or(-1, |n| n.0 as i32),
    }
}

fn socket_data(s: &layout::SocketPlace, selection: &HashSet<NodeId>) -> SocketData {
    let (kind, node, has, from) = match s.kind {
        SocketKind::Second { join } => (1, Some(join), true, None),
        SocketKind::MergeSide { merge, has } => (2, Some(merge), has, None),
        SocketKind::First { join, from } => (3, Some(join), true, from),
    };
    SocketData {
        x: s.x,
        y: s.y,
        mask: s.mask,
        kind,
        node: node.map_or(-1, |n| n.0 as i32),
        has,
        from: from.map_or(-1, |n| n.0 as i32),
        selected: node.is_some_and(|n| selection.contains(&n)),
    }
}

fn plug_data(p: &layout::PlugPlace) -> PlugData {
    PlugData {
        x: p.x,
        y: p.y,
        after: p.after.map_or(-1, |n| n.0 as i32),
        branch: p.branch,
        ghost: p.ghost,
    }
}

/// The other branches a Switch at column end `end` can show instead ("Switch with …" in its
/// ⊕ menu, so two branches can be compared): every branch's open end (nothing below it,
/// nothing merging it) but `end`'s own and that of the column `end`'s comes off (that one is
/// "Switch with main column"), each with its branch's name (its first node's). None unless
/// `end` is an open end itself.
pub fn switch_targets(graph: &Graph, end: NodeId) -> Vec<(NodeId, String)> {
    let open = |id: NodeId| {
        graph.node(id).is_some_and(|n| !n.kind.is_mask())
            && graph.continuation(Some(id)).is_none()
            && graph.blends_of(id).next().is_none()
    };
    if !open(end) {
        return Vec::new();
    }
    // A branch's first node.
    let branch_top = |id: NodeId| graph.node(graph.column_top(id)).filter(|t| t.branch);
    let parent_end = branch_top(end)
        .and_then(|t| t.input)
        .map(|fork| graph.column_end(fork));
    graph
        .nodes()
        .iter()
        .filter(|n| n.id != end && Some(n.id) != parent_end && open(n.id))
        .filter_map(|n| Some((n.id, node_title(branch_top(n.id)?).to_string())))
        .collect()
}

/// A column's tab: where the column is, and the row (`top`, `height`) its tab is level with.
fn column_data(graph: &Graph, c: &layout::ColumnPlace, (top, height): (f32, f32)) -> ColumnData {
    let name = match c.first.and_then(|id| graph.node(id)) {
        Some(n) => node_title(n),
        None => "Empty branch",
    };
    ColumnData {
        x0: c.x0,
        x1: c.x1,
        y0: top,
        h0: height,
        name: name.into(),
    }
}

/// The cards into `model`, each node's card in the entry it had (a node new here takes one left
/// free, or one added at the end; the extra are removed from the end), so a card is the same
/// item wherever it goes: opening a mask's chain, or a node put in above others, leaves every
/// other card as it was, and they can slide to their new places.
fn sync_cards(model: &VecModel<CardData>, items: Vec<CardData>) {
    let old = model.row_count();
    let had: HashMap<i32, usize> = (0..old)
        .filter_map(|j| model.row_data(j).map(|c| (c.id, j)))
        .collect();
    let mut slots: Vec<Option<CardData>> = vec![None; items.len()];
    let mut moved = Vec::new();
    for item in items {
        match had.get(&item.id) {
            Some(&j) if j < slots.len() && slots[j].is_none() => slots[j] = Some(item),
            _ => moved.push(item),
        }
    }
    let mut moved = moved.into_iter();
    let items: Vec<CardData> = slots
        .into_iter()
        .filter_map(|slot| slot.or_else(|| moved.next()))
        .collect();
    while model.row_count() > items.len() {
        model.remove(model.row_count() - 1);
    }
    for (j, item) in items.into_iter().enumerate() {
        if j >= old {
            model.push(item);
        } else if model.row_data(j).as_ref() != Some(&item) {
            model.set_row_data(j, item);
        }
    }
}

/// Puts `items` into `model`, changing only the entries that differ (a different length
/// replaces them all).
fn sync_list<T: Clone + PartialEq + 'static>(model: &VecModel<T>, items: Vec<T>) {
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

/// Replaces only the rows that changed (a slider under the mouse must survive); a different
/// number of rows (settings shown or hidden) replaces them all.
fn update_rows(model: &VecModel<RowData>, rows: Vec<RowData>) {
    if model.row_count() != rows.len() {
        model.set_vec(rows);
        return;
    }
    for (j, row) in rows.into_iter().enumerate() {
        if model.row_data(j).as_ref() != Some(&row) {
            model.set_row_data(j, row);
        }
    }
}

/// The slider's track (docs/UI_SPEC.md): 0 plain, 1 dark to light, 2 low to high contrast,
/// 3 blue to yellow, 4 green to magenta, 5 grey to colour.
fn gradient(kind: NodeKind, key: &str) -> i32 {
    match (kind, key) {
        (NodeKind::Exposure, "ev" | "whites" | "blacks")
        | (NodeKind::Contrast, "shadows" | "highlights") => 1,
        (NodeKind::Contrast, "contrast") => 2,
        (NodeKind::ColourCorrect, k) if k.ends_with("_contrast") => 2,
        (NodeKind::WhiteBalance, "temperature") => 3,
        (NodeKind::WhiteBalance, "tint") => 4,
        (NodeKind::Vibrance, "vibrance" | "saturation") => 5,
        (NodeKind::ColourCorrect, k) if k.ends_with("_saturation") => 5,
        _ => 0,
    }
}

/// A button row (kind 5): a tool used on the photo; `value` 1 while it is in use.
fn button(key: &str, label: &str, on: bool) -> RowData {
    RowData {
        key: key.into(),
        kind: 5,
        label: label.into(),
        value: if on { 1.0 } else { 0.0 },
        ..RowData::default()
    }
}

/// The key a section is folded by: its node's kind and its title.
pub fn fold_key(kind: NodeKind, title: &str) -> String {
    format!("{kind:?}/{title}")
}

/// A node's rows: its settings (those that apply), each section's title on its first row; a
/// node of one section (a simple one) shows no title, as its rows are the node's, unless the
/// title carries something (a checkbox; the Lens's profile). A titled section in `folded`
/// (`fold_key`) is its title alone (kind 7). Nodes that change the image's size end with it,
/// for an input of `input` pixels.
fn rows(
    node: &Node,
    lens: Option<&str>,
    input: Option<(u32, u32)>,
    tool: Option<&str>,
    folded: &HashSet<String>,
) -> Vec<RowData> {
    let spec = node.kind.spec();
    let mut out = Vec::new();
    // The sections with rows to show.
    let shown = spec
        .sections
        .iter()
        .filter(|section| {
            let switch = section.switch();
            section.params.iter().any(|p| {
                node.kind.shows(&node.params, p.key) && switch.is_none_or(|s| s.key != p.key)
            })
        })
        .count();
    let titled = shown > 1 || node.kind == NodeKind::Lens;
    for (s, section) in spec.sections.iter().enumerate() {
        let start = out.len();
        let mut first = true;
        // A section's own checkbox sits on its title line; off, its rows are dimmed.
        let switch = section.switch();
        let on = switch.is_none_or(|p| node.params.bool(node.kind, p.key));
        for param in section.params {
            if !node.kind.shows(&node.params, param.key)
                || switch.is_some_and(|p| p.key == param.key)
            {
                continue;
            }
            let value = node
                .params
                .get(param.key)
                .cloned()
                .unwrap_or_else(|| param.default_value());
            let title = match (first, s, node.kind, lens) {
                (true, 0, NodeKind::Lens, Some(lens)) => lens,
                (true, _, _, _) if titled || switch.is_some() => section.title,
                _ => "",
            };
            let mut r = row(param, title, &value);
            if first && let Some(p) = switch {
                r.switch = p.key.into();
                r.switched = on;
            }
            first = false;
            r.dim = !on;
            r.gradient = gradient(node.kind, param.key);
            out.push(r);
            // Crop's straighten tool, under the angle.
            if (node.kind, param.key) == (NodeKind::Crop, "angle") {
                out.push(button(
                    "straighten",
                    "Straighten",
                    tool == Some("straighten"),
                ));
            }
        }
        // A titled section folds by its title; folded, the title stays (with its checkbox).
        if let Some(head) = out.get_mut(start)
            && !head.section.is_empty()
        {
            let key = fold_key(node.kind, section.title);
            if folded.contains(&key) {
                let head = RowData {
                    kind: 7,
                    section: head.section.clone(),
                    switch: head.switch.clone(),
                    switched: head.switched,
                    fold: key.into(),
                    folded: true,
                    ..RowData::default()
                };
                out.truncate(start);
                out.push(head);
            } else {
                head.fold = key.into();
            }
        }
    }
    if node.kind == NodeKind::WhiteBalance {
        out.push(button("pick", "Pick neutral", tool == Some("pick")));
    }
    // A Preset node's preset: a box that opens the presets' picker under it.
    if let Some(link) = &node.preset {
        out.push(RowData {
            key: "preset".into(),
            kind: 8,
            label: "Preset".into(),
            text: link.name.as_str().into(),
            ..RowData::default()
        });
    }
    // Mix, last (after its sections: it is every mixable node's); off on a Preset node that
    // frames the image (its Crop, Border… can't be mixed over the input).
    let frames = node.preset.as_ref().is_some_and(|l| l.changes_geometry());
    if let Some(mix) = (node.kind.mixable() && node.kind.shows(&node.params, "mix"))
        .then(|| node.kind.spec().param("mix"))
        .flatten()
    {
        if frames {
            // Its Crop, Border… frame the image: nothing to mix over.
            out.push(RowData {
                kind: 4,
                label: "Mix".into(),
                text: "off: it frames the photo".into(),
                ..RowData::default()
            });
            return out;
        }
        let value = node
            .params
            .get("mix")
            .cloned()
            .unwrap_or_else(|| mix.default_value());
        out.push(row(mix, "", &value));
    }
    if let Some(input) = input
        && matches!(node.kind, NodeKind::Crop | NodeKind::Reformat)
    {
        let (w, h) = node.kind.output_size(&node.params, input);
        out.push(RowData {
            kind: 4,
            label: "Size".into(),
            text: format!("{w} × {h} px").into(),
            ..RowData::default()
        });
    }
    out
}

fn row(param: &ParamSpec, section: &str, value: &Value) -> RowData {
    let mut row = RowData {
        key: param.key.into(),
        kind: 0,
        label: param.label.into(),
        section: section.into(),
        minimum: 0.0,
        maximum: 1.0,
        step: 1.0,
        centre: 0.5,
        origin: 0.0,
        value: 0.0,
        text: SharedString::default(),
        options: ModelRc::default(),
        points: ModelRc::default(),
        curve: SharedString::default(),
        histogram: SharedString::default(),
        gradient: 0,
        switch: SharedString::default(),
        switched: false,
        dim: false,
        fold: SharedString::default(),
        folded: false,
        log: false,
    };
    match (&param.kind, value) {
        (
            ParamKind::Float {
                min,
                max,
                step,
                default,
                pivot,
            },
            Value::Float(v),
        ) => {
            row.minimum = *min as f32;
            row.maximum = *max as f32;
            row.step = *step as f32;
            // The slider snaps to the middle of its range (docs/PRODUCT.md), and fills from
            // zero; a factor's from and to its neutral default.
            if *pivot {
                row.centre = *default as f32;
                row.origin = *default as f32;
                // A multiplying factor (Gain, Gamma, Saturation…): 1 in the middle, halving
                // and doubling as far either way.
                row.log = *default == 1.0 && *max > 1.0;
            } else {
                row.centre = ((min + max) / 2.0) as f32;
            }
            row.value = *v as f32;
            row.text = format_value(*v, *step).into();
        }
        (ParamKind::Choice { options, .. }, Value::Choice(id)) => {
            row.kind = 1;
            row.value = options.iter().position(|o| o.id == id).unwrap_or(0) as f32;
            let labels: Vec<SharedString> = options.iter().map(|o| o.label.into()).collect();
            row.options = ModelRc::new(VecModel::from(labels));
        }
        (ParamKind::Bool { .. }, Value::Bool(b)) => {
            row.kind = 2;
            row.value = if *b { 1.0 } else { 0.0 };
        }
        (ParamKind::Text { .. }, Value::Text(s) | Value::Choice(s)) => {
            row.kind = 6;
            row.text = s.as_str().into();
        }
        // The fonts there are (found once; one model for every row, so rows compare equal).
        (ParamKind::Font { .. }, Value::Text(s) | Value::Choice(s)) => {
            row.kind = 1;
            let families = graft_render::text::families();
            row.value = families.iter().position(|f| f == s).unwrap_or(0) as f32;
            row.options = FONTS.with(|m| {
                m.get_or_init(|| {
                    let names: Vec<SharedString> = families.iter().map(|f| f.into()).collect();
                    ModelRc::new(VecModel::from(names))
                })
                .clone()
            });
        }
        (ParamKind::Curve, Value::Points(points)) => {
            row.kind = 3;
            let dots: Vec<CurvePoint> = points
                .iter()
                .map(|p| CurvePoint {
                    x: p[0] as f32,
                    y: p[1] as f32,
                })
                .collect();
            row.points = ModelRc::new(VecModel::from(dots));
            row.curve = curve_path(points).into();
        }
        _ => {}
    }
    row
}

/// A histogram behind a curve: a filled shape in its 1000 × 1000 box (y down), each bin's
/// height relative to the tallest but the few highest (so a spike, such as a white border,
/// doesn't flatten the rest), at most 90% of the box.
fn histogram_path(bins: &[u32]) -> String {
    if bins.is_empty() {
        return String::new();
    }
    let mut sorted = bins.to_vec();
    sorted.sort_unstable();
    let reference =
        sorted[sorted.len() - 1 - (sorted.len() / 16).min(sorted.len() - 1)].max(1) as f64;
    let n = bins.len() as f64;
    let mut out = String::from("M 0 1000");
    for (i, &b) in bins.iter().enumerate() {
        let h = (b as f64 / reference).min(1.0) * 900.0;
        let (x0, x1) = (i as f64 / n * 1000.0, (i + 1) as f64 / n * 1000.0);
        out += &format!(" L {x0:.1} {:.1} L {x1:.1} {:.1}", 1000.0 - h, 1000.0 - h);
    }
    out + " L 1000 1000 Z"
}

/// The end of the range a setting pushes into clipping: with Alt held while its slider is
/// dragged, the viewer shows only that (Lightroom's Exposure, Highlights and Whites; Shadows and
/// Blacks; and Grade's levels).
pub fn clipped_by(kind: NodeKind, key: &str) -> Option<Clipped> {
    match (kind, key) {
        (NodeKind::Exposure, "ev" | "whites")
        | (NodeKind::Contrast, "highlights")
        | (NodeKind::Grade, "whitepoint" | "gain" | "multiply") => Some(Clipped::Highlights),
        (NodeKind::Exposure, "blacks")
        | (NodeKind::Contrast, "shadows")
        | (NodeKind::Grade, "blackpoint" | "lift" | "offset") => Some(Clipped::Shadows),
        _ => None,
    }
}

/// The viewed image's histogram (the node area's top) in a 256 × 76 box (y down): red's, green's
/// and blue's on top of each other, as Lightroom draws them. What lies under all three is grey,
/// under two their mix, under one its own colour; a line follows the highest. Each bin's square
/// root, lightly smoothed, the tallest of the three 68 high.
///
/// The colours are pieces side by side, each from the next channel down to its own height, not
/// whole shapes on top of each other: they are see-through, like the grey. A black-and-white
/// photo has only the grey.
pub fn view_histogram(channels: &[Vec<u32>; 3]) -> HistogramShapes {
    let n = channels[0].len();
    if n < 2 || channels.iter().any(|c| c.len() != n) {
        return HistogramShapes::default();
    }
    let smooth = channels.each_ref().map(|bins| {
        let at = |j: isize| (bins[j.clamp(0, n as isize - 1) as usize] as f64).sqrt();
        (0..n as isize)
            .map(|i| (at(i - 1) + 2.0 * at(i) + at(i + 1)) / 4.0)
            .collect::<Vec<_>>()
    });
    let top = smooth.iter().flatten().copied().fold(0.0, f64::max);
    if top <= 0.0 {
        return HistogramShapes::default();
    }
    // The three heights at `STEPS` places in each bin: a curve through the middles between the
    // bins (as wide as the node area, straight pieces from bin to bin would show their corners).
    const STEPS: usize = 4;
    let height = |c: usize, k: usize| {
        let i = (k / STEPS).min(n - 1);
        let u = (k - i * STEPS) as f64 / STEPS as f64;
        let v = &smooth[c];
        let (before, here, after) = (v[i.saturating_sub(1)], v[i], v[(i + 1).min(n - 1)]);
        let (from, to) = ((before + here) / 2.0, (here + after) / 2.0);
        let bent = (1.0 - u) * (1.0 - u) * from + 2.0 * u * (1.0 - u) * here + u * u * to;
        bent / top * 68.0
    };
    let last = n * STEPS;
    let place = |k: usize| k as f64 * 256.0 / last as f64;
    let mut at: Vec<(f64, [f64; 3])> = Vec::with_capacity(last + 32);
    for k in 0..=last {
        let here = (place(k), [0, 1, 2].map(|c| height(c, k)));
        if let Some(&(x0, h0)) = at.last() {
            // Where two of them cross on the way, exactly: the colours meet there.
            let mut crossings: Vec<f64> = [(0, 1), (1, 2), (0, 2)]
                .into_iter()
                .filter_map(|(a, b)| {
                    let (d0, d1) = (h0[a] - h0[b], here.1[a] - here.1[b]);
                    (d0 * d1 < 0.0).then(|| d0 / (d0 - d1))
                })
                .collect();
            crossings.sort_by(f64::total_cmp);
            for t in crossings {
                let mix = |a: f64, b: f64| a + (b - a) * t;
                let h = [0, 1, 2].map(|c| mix(h0[c], here.1[c]));
                at.push((mix(x0, here.0), h));
            }
        }
        at.push(here);
    }

    let lowest = |h: &[f64; 3]| h[0].min(h[1]).min(h[2]);
    let highest = |h: &[f64; 3]| h[0].max(h[1]).max(h[2]);
    let mut grey = String::from("M 0 76");
    let mut line = String::new();
    for (x, h) in &at {
        grey += &format!(" L {x:.1} {:.1}", 76.0 - lowest(h));
        let verb = if line.is_empty() { "M" } else { " L" };
        line += &format!("{verb} {x:.1} {:.1}", 76.0 - highest(h));
    }
    grey += " L 256 76 Z";
    // Channel `a` alone, or `a` and `b` over the third.
    let alone = |a: usize| {
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        histogram_piece(&at, |h| (h[b].max(h[c]), h[a]))
    };
    let both = |a: usize, b: usize| {
        let c = 3 - a - b;
        histogram_piece(&at, |h| (h[c], h[a].min(h[b])))
    };
    HistogramShapes {
        grey: grey.into(),
        red: alone(0).into(),
        green: alone(1).into(),
        blue: alone(2).into(),
        yellow: both(0, 1).into(),
        cyan: both(1, 2).into(),
        magenta: both(0, 2).into(),
        line: line.into(),
    }
}

/// Where `span` (from, to) of the heights at each place is open: closed shapes, one for each
/// stretch. Stretches too thin to see are left out.
fn histogram_piece(at: &[(f64, [f64; 3])], span: impl Fn(&[f64; 3]) -> (f64, f64)) -> String {
    const THIN: f64 = 0.1;
    let spans: Vec<(f64, f64, f64)> = at
        .iter()
        .map(|(x, h)| {
            let (from, to) = span(h);
            (*x, from, to.max(from))
        })
        .collect();
    let mut out = String::new();
    // From one closed place to the next, both in it.
    let mut start = 0;
    for end in 1..spans.len() {
        let closed = spans[end].2 <= spans[end].1;
        if !closed && end + 1 < spans.len() {
            continue;
        }
        let stretch = &spans[start..=end];
        start = end;
        if stretch.iter().all(|(_, from, to)| to - from < THIN) {
            continue;
        }
        for (i, (x, _, to)) in stretch.iter().enumerate() {
            let verb = match (i, out.is_empty()) {
                (0, true) => "M",
                (0, false) => " M",
                _ => " L",
            };
            out += &format!("{verb} {x:.1} {:.1}", 76.0 - to);
        }
        for (x, from, _) in stretch.iter().rev() {
            out += &format!(" L {x:.1} {:.1}", 76.0 - from);
        }
        out += " Z";
    }
    out
}

/// The curve as path commands in a 1000 × 1000 box, y down.
fn curve_path(points: &[[f64; 2]]) -> String {
    const STEPS: usize = 128;
    let mut out = String::with_capacity(STEPS * 14);
    for i in 0..=STEPS {
        let x = i as f64 / STEPS as f64;
        let y = graft_core::curve_at(points, x).clamp(0.0, 1.0);
        let verb = if i == 0 { "M" } else { " L" };
        out += &format!("{verb} {:.1} {:.1}", x * 1000.0, (1.0 - y) * 1000.0);
    }
    out
}

/// Formats a value with as many decimals as its slider step uses.
fn format_value(v: f64, step: f64) -> String {
    let decimals = if step >= 1.0 {
        0
    } else if step >= 0.1 {
        1
    } else if step >= 0.01 {
        2
    } else {
        3
    };
    let s = format!("{v:.decimals$}");
    // Avoid "-0" / "-0.00".
    if s.trim_start_matches('-')
        .chars()
        .all(|c| c == '0' || c == '.')
    {
        s.trim_start_matches('-').to_string()
    } else {
        s
    }
}

/// The value ladder's steps for a setting spanning `span` (from the mockup's `ladderSteps`).
pub fn ladder_steps(span: f64) -> &'static [f64] {
    if span >= 1000.0 {
        &[1000.0, 100.0, 10.0, 1.0]
    } else if span >= 100.0 {
        &[10.0, 1.0, 0.1, 0.01, 0.001]
    } else {
        &[1.0, 0.1, 0.01, 0.001]
    }
}

/// A value as the ladder shows it: up to four decimals, without trailing zeros.
pub fn ladder_text(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

thread_local! {
    // The font list's model (the Label's Font dropdown).
    static FONTS: std::cell::OnceCell<ModelRc<SharedString>> = const { std::cell::OnceCell::new() };
}

/// Converts a UI value (slider float, dropdown index or checkbox 0/1) into a setting value.
/// Curves aren't one number: their editor has its own callbacks; nor is text (its field's).
pub fn value_from_ui(param: &ParamSpec, v: f32) -> Option<Value> {
    Some(match &param.kind {
        // Slider positions arrive as f32; keep 4 decimals so 0.05 steps stay 0.05.
        ParamKind::Float { .. } => Value::Float((v as f64 * 1e4).round() / 1e4),
        ParamKind::Choice { options, default } => {
            let id = options
                .get(v.round().max(0.0) as usize)
                .map_or(*default, |o| o.id);
            Value::Choice(id.to_string())
        }
        ParamKind::Bool { .. } => Value::Bool(v > 0.5),
        ParamKind::Font { default } => Value::Text(
            graft_render::text::families()
                .get(v.round().max(0.0) as usize)
                .map_or(*default, |f| f.as_str())
                .to_string(),
        ),
        ParamKind::Curve | ParamKind::Text { .. } => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_core::NodeKind;

    #[test]
    fn a_switch_can_show_another_branch() {
        use graft_core::{Command, Document, Graph, Params};
        let mut doc = Document::new(
            Graph::chain(&[
                (NodeKind::Exposure, Params::default()),
                (NodeKind::Contrast, Params::default()),
            ])
            .unwrap(),
        );
        let mut branch = |from: u32, kind| {
            doc.apply(Command::StartBranch {
                from: Some(NodeId(from)),
                kind,
                params: Params::default(),
            })
            .unwrap()
            .unwrap()
        };
        let a = branch(1, NodeKind::Grain);
        let b = branch(2, NodeKind::Vignette);
        let c = branch(a.0, NodeKind::Clarity);
        let g = doc.graph().clone();
        let names = |end| -> Vec<(NodeId, String)> { switch_targets(&g, end) };
        let main_end = NodeId(2);
        // From the main column's end: every branch (in the graph's order: a branch's own
        // branches after it).
        assert_eq!(
            names(main_end),
            [
                (a, "Grain".to_string()),
                (c, "Clarity".to_string()),
                (b, "Vignette".to_string())
            ]
        );
        // From a branch: the others, not the column it comes off (that is "with main
        // column"); from C (off A): B, not A, and not the main column.
        assert_eq!(
            names(a),
            [(c, "Clarity".to_string()), (b, "Vignette".to_string())]
        );
        assert_eq!(names(c), [(b, "Vignette".to_string())]);
        // Not from the middle of a column.
        assert!(names(NodeId(1)).is_empty());
        // A branch switched (or merged) already is no longer offered, nor offers.
        doc.apply(Command::AddSwitch {
            after: a,
            second: b,
        })
        .unwrap();
        let g = doc.graph().clone();
        assert!(switch_targets(&g, b).is_empty());
        assert!(switch_targets(&g, main_end).iter().all(|(id, _)| *id != b));
    }

    #[test]
    fn cards_keep_their_entries() {
        let card = |id: i32, y: f32| CardData {
            id,
            y,
            ..Default::default()
        };
        let ids = |m: &VecModel<CardData>| -> Vec<i32> { m.iter().map(|c| c.id).collect() };
        let model = VecModel::from(vec![card(1, 0.0), card(2, 40.0), card(3, 80.0)]);
        // One put in above 2: 2 and 3 stay in their entries, at their new places; the new one
        // takes an entry at the end.
        sync_cards(
            &model,
            vec![card(1, 0.0), card(4, 40.0), card(2, 80.0), card(3, 120.0)],
        );
        assert_eq!(ids(&model), [1, 2, 3, 4]);
        assert_eq!(model.row_data(1).unwrap().y, 80.0);
        // 1 gone: 4 takes its entry, the rest stay; one fewer.
        sync_cards(&model, vec![card(4, 0.0), card(2, 40.0), card(3, 80.0)]);
        assert_eq!(ids(&model), [4, 2, 3]);
        // A card whose entry is past the new end takes one left free, in order with the new.
        sync_cards(&model, vec![card(3, 0.0), card(5, 40.0)]);
        assert_eq!(ids(&model), [3, 5]);
    }

    #[test]
    fn values_format_by_step() {
        assert_eq!(format_value(0.7, 0.05), "0.70");
        assert_eq!(format_value(-0.0, 0.05), "0.00");
        assert_eq!(format_value(15.0, 1.0), "15");
        assert_eq!(format_value(2.5, 0.5), "2.5");
        assert_eq!(format_value(-35.0, 1.0), "-35");
        assert_eq!(format_value(1.25, 0.001), "1.250");
    }

    #[test]
    fn lens_node_shows_its_lens() {
        let node = |kind| graft_core::Node {
            id: NodeId(1),
            kind,
            version: kind.spec().version,
            enabled: true,
            input: None,
            masks: Vec::new(),
            second: None,
            branch: false,
            params: graft_core::Params::defaults(kind),
            shape: None,
            name: None,
            preset: None,
        };
        let open = HashSet::new();
        let lens = rows(
            &node(NodeKind::Lens),
            Some("Sony FE 16-35mm f/2.8 GM"),
            None,
            None,
            &open,
        );
        assert_eq!(lens[0].section, "Sony FE 16-35mm f/2.8 GM");
        assert_eq!(lens[1].section, "");
        // Before the photo is loaded: the catalog's title. Other nodes never change.
        assert_eq!(
            rows(&node(NodeKind::Lens), None, None, None, &open)[0].section,
            "Profile"
        );
        // A node of one section has no title (nor folds), one of several titles each.
        for kind in [NodeKind::Exposure, NodeKind::Vibrance, NodeKind::Grain] {
            let simple = rows(&node(kind), Some("x"), None, None, &open);
            assert!(
                simple
                    .iter()
                    .all(|r| r.section.is_empty() && r.fold.is_empty()),
                "{kind:?}"
            );
            // Even folded once (when it had a title): its rows show.
            let title = kind.spec().sections[0].title;
            let folded = HashSet::from([fold_key(kind, title)]);
            assert_eq!(rows(&node(kind), None, None, None, &folded), simple);
        }
        let contrast = rows(&node(NodeKind::Contrast), None, None, None, &open);
        let titles: Vec<&str> = contrast
            .iter()
            .map(|r| r.section.as_str())
            .filter(|t| !t.is_empty())
            .collect();
        assert_eq!(titles, ["Tone", "Curve"]);
        // Reformat: a preset hides the custom size; the size it makes shows last.
        let mut reformat = node(NodeKind::Reformat);
        let custom = rows(&reformat, None, Some((3000, 2000)), None, &open);
        assert!(custom.iter().any(|r| r.key == "long_edge"));
        assert_eq!(custom.last().unwrap().text, "2048 × 1365 px");
        reformat.params = graft_core::Params::with(&[("preset", "uhd".into())]);
        let uhd = rows(&reformat, None, Some((3000, 2000)), None, &open);
        // Tools used on the photo: buttons (kind 5), lit while in use.
        let crop = rows(&node(NodeKind::Crop), None, None, Some("straighten"), &open);
        assert_eq!(
            (crop[1].kind, crop[1].key.as_str(), crop[1].value),
            (5, "straighten", 1.0)
        );
        assert!(
            crop.iter().all(|r| r.key != "zoom"),
            "the frame is edited on the photo"
        );
        // The button, then Mix last (every mixable node's).
        let wb = rows(&node(NodeKind::WhiteBalance), None, None, None, &open);
        let (button, mix) = (&wb[wb.len() - 2], &wb[wb.len() - 1]);
        assert_eq!((button.kind, button.value), (5, 0.0));
        assert_eq!((mix.key.as_str(), mix.value), ("mix", 100.0));
        assert!(
            rows(&node(NodeKind::Crop), None, None, None, &open)
                .iter()
                .all(|r| r.key != "mix")
        );
        assert!(
            !uhd.iter()
                .any(|r| r.key == "long_edge" || r.key == "aspect")
        );
        assert_eq!(uhd[0].section, "Format");
        assert_eq!(uhd.last().unwrap().text, "3840 × 2160 px");
    }

    #[test]
    fn a_sections_checkbox_sits_on_its_title_and_dims_it() {
        let film = |values: &[(&str, graft_core::Value)]| graft_core::Node {
            id: NodeId(1),
            kind: NodeKind::Film,
            version: NodeKind::Film.spec().version,
            enabled: true,
            input: None,
            masks: Vec::new(),
            second: None,
            branch: false,
            params: graft_core::Params::with(values)
                .complete(NodeKind::Film)
                .unwrap(),
            shape: None,
            name: None,
            preset: None,
        };
        let open = HashSet::new();
        let on = rows(&film(&[]), None, None, None, &open);
        // No checkbox rows: each is on its section's title line, its first row.
        assert!(on.iter().all(|r| r.kind != 2));
        let first = on.iter().find(|r| r.section == "Grain").unwrap();
        assert_eq!(
            (first.key.as_str(), first.switch.as_str(), first.switched),
            ("grain_amount", "grain", true)
        );
        assert!(on.iter().all(|r| !r.dim));
        // Off: that section's rows dimmed, the others not; the hidden input never shows.
        let off = rows(&film(&[("grain", false.into())]), None, None, None, &open);
        for r in &off {
            assert_eq!(r.dim, r.key.starts_with("grain_"), "{}", r.key);
        }
        assert!(off.iter().any(|r| r.switch == "grain" && !r.switched));
        assert!(off.iter().all(|r| r.key != "input"));
        // Sections without one have none.
        let exposure = rows(&film(&[]), None, None, None, &open);
        let r = exposure.iter().find(|r| r.section == "Exposure").unwrap();
        assert_eq!(r.switch, "");
    }

    #[test]
    fn multiplying_factors_are_on_a_log_scale() {
        let node = |kind| graft_core::Node {
            id: NodeId(1),
            kind,
            version: kind.spec().version,
            enabled: true,
            input: None,
            masks: Vec::new(),
            second: None,
            branch: false,
            params: graft_core::Params::defaults(kind),
            shape: None,
            name: None,
            preset: None,
        };
        let logs = |kind| -> Vec<(String, bool)> {
            rows(&node(kind), None, None, None, &HashSet::new())
                .iter()
                .filter(|r| r.kind == 0)
                .map(|r| (r.key.to_string(), r.log))
                .collect()
        };
        // Grade: those around 1 (multiplying) are, those around 0 (adding) are not.
        for (key, log) in logs(NodeKind::Grade) {
            let multiplies = ["whitepoint", "gain", "multiply", "gamma"].contains(&key.as_str());
            assert_eq!(log, multiplies, "{key}");
        }
        assert!(
            logs(NodeKind::ColourCorrect)
                .iter()
                .filter(|(_, log)| *log)
                .count()
                == 4 * 4,
            "saturation, contrast, gamma and gain of each range"
        );
        // Plain sliders, and a factor around 100 (Transform's scale), stay linear.
        assert!(logs(NodeKind::Exposure).iter().all(|(_, log)| !log));
        assert!(logs(NodeKind::Transform).iter().all(|(_, log)| !log));
    }

    #[test]
    fn a_folded_section_is_its_title_alone() {
        let film = graft_core::Node {
            id: NodeId(1),
            kind: NodeKind::Film,
            version: NodeKind::Film.spec().version,
            enabled: true,
            input: None,
            masks: Vec::new(),
            second: None,
            branch: false,
            params: graft_core::Params::defaults(NodeKind::Film),
            shape: None,
            name: None,
            preset: None,
        };
        let open = rows(&film, None, None, None, &HashSet::new());
        // Every titled section's first row carries its key; none is folded.
        let grain = open.iter().find(|r| r.section == "Grain").unwrap();
        assert_eq!((grain.fold.as_str(), grain.folded), ("Film/Grain", false));
        assert!(
            open.iter()
                .all(|r| r.section.is_empty() == r.fold.is_empty())
        );
        let folded = rows(
            &film,
            None,
            None,
            None,
            &HashSet::from([fold_key(NodeKind::Film, "Grain")]),
        );
        // Grain's rows gone but its title (kind 7, with its checkbox); the rest as they were.
        let head = folded.iter().find(|r| r.section == "Grain").unwrap();
        assert_eq!(
            (head.kind, head.folded, head.switch.as_str(), head.switched),
            (7, true, "grain", true)
        );
        assert!(folded.iter().all(|r| !r.key.starts_with("grain_")));
        let others = |rows: &[RowData]| {
            rows.iter()
                .filter(|r| !r.key.starts_with("grain_") && r.kind != 7)
                .count()
        };
        assert_eq!(others(&folded), others(&open));
        // Its height: the title only.
        let cut = settings_height(&open, 280.0) - settings_height(&folded, 280.0);
        let grain_rows = open.iter().filter(|r| r.key.starts_with("grain_")).count();
        assert_eq!(cut, ROW * grain_rows as f32);
    }

    #[test]
    fn ladder_steps_and_text() {
        assert_eq!(ladder_steps(4.0), &[1.0, 0.1, 0.01, 0.001]);
        assert_eq!(ladder_steps(200.0)[0], 10.0);
        assert_eq!(ladder_steps(360.0)[0], 10.0);
        assert_eq!(ladder_text(0.7), "0.7");
        assert_eq!(ladder_text(-12.0), "-12");
        assert_eq!(ladder_text(0.12345), "0.1235");
        assert_eq!(ladder_text(-0.00001), "0");
    }

    #[test]
    fn ui_values_convert() {
        let ev = NodeKind::Exposure.spec().param("ev").unwrap();
        assert_eq!(value_from_ui(ev, 0.05f32), Some(Value::Float(0.05)));
        let response = NodeKind::Contrast.spec().param("response").unwrap();
        assert_eq!(
            value_from_ui(response, 2.0),
            Some(Value::Choice("soft".into()))
        );
        let link = NodeKind::Border.spec().param("link").unwrap();
        assert_eq!(value_from_ui(link, 0.0), Some(Value::Bool(false)));
        // The font list starts with the built-in ones; text is typed, not converted.
        let font = NodeKind::Label.spec().param("font").unwrap();
        assert_eq!(
            value_from_ui(font, 1.0),
            Some(Value::Text("IBM Plex Mono".into()))
        );
        let text = NodeKind::Label.spec().param("text").unwrap();
        assert_eq!(value_from_ui(text, 0.0), None);
        let curve = NodeKind::ToneCurve.spec().param("points").unwrap();
        assert_eq!(value_from_ui(curve, 1.0), None);
    }

    #[test]
    fn masks_open_beside_the_graph_and_light_their_users() {
        use graft_core::{Command, Graph, Params};
        let mut doc = Document::new(
            Graph::chain(&[
                (NodeKind::Exposure, Params::with(&[("ev", 0.35.into())])),
                (NodeKind::Contrast, Params::default()),
                (NodeKind::Grain, Params::default()),
            ])
            .unwrap(),
        );
        let sky = doc
            .apply(Command::AddMask {
                id: NodeId(1),
                kind: NodeKind::LinearMask,
            })
            .unwrap()
            .unwrap();
        doc.apply(Command::ShareMask {
            id: NodeId(3),
            mask: sky,
        })
        .unwrap();
        doc.apply(Command::RenameMask {
            mask: sky,
            name: "Sky".into(),
        })
        .unwrap();
        let rows = |m: &ModelRc<BadgeData>| -> Vec<BadgeData> {
            (0..m.row_count()).filter_map(|i| m.row_data(i)).collect()
        };
        let mut models = NodeModels::new();
        // Closed: the three nodes only; a shared badge on each user, its tooltip naming them.
        models.sync(&doc, &CanvasState::default(), None, None, &HashMap::new());
        assert_eq!(models.cards().row_count(), 3);
        let skies: Vec<_> = rows(&models.badges())
            .into_iter()
            .filter(|b| b.kind == 0)
            .collect();
        assert_eq!(skies.len(), 2);
        assert!(skies.iter().all(|b| b.text == "Sky" && b.shared));
        assert_eq!(skies[0].tip, "Sky · used by Exposure, Grain");
        // Its badge hovered: both users lit, Contrast not.
        let hover = CanvasState {
            hover_mask: Some(sky),
            ..Default::default()
        };
        models.sync(&doc, &hover, None, None, &HashMap::new());
        let lit: Vec<bool> = (0..3)
            .map(|i| models.cards().row_data(i).unwrap().highlight)
            .collect();
        assert_eq!(lit, [true, false, true]);
        // Opened from Grain: its card after the nodes', saying how many nodes use it; the
        // badges where its wire comes in.
        let open = CanvasState {
            focus: Some(MaskFocus {
                mask: sky,
                user: NodeId(3),
            }),
            ..Default::default()
        };
        models.sync(&doc, &open, None, None, &HashMap::new());
        assert_eq!(models.cards().row_count(), 4);
        let m = models.cards().row_data(3).unwrap();
        assert!(m.mask && m.shared && !m.highlight);
        assert_eq!(m.w, layout::MASK_W);
        assert!(
            m.summary_full.contains("Used by Exposure, Grain"),
            "{}",
            m.summary_full
        );
        assert_eq!(
            models.summary_key_at(sky, 0, 1).as_deref(),
            Some(SHARED_KEY),
            "the count on a line of its own"
        );
        let open_badges = rows(&models.badges())
            .into_iter()
            .filter(|b| b.kind == 1)
            .count();
        assert_eq!(open_badges, 2);
        // A focus whose mask is gone resolves to nothing.
        doc.apply(Command::RemoveNode { id: sky }).unwrap();
        assert!(open.focus.unwrap().resolve(doc.graph()).is_none());
    }

    #[test]
    fn cards_follow_the_layout() {
        use graft_core::{Graph, Params};
        let doc = Document::new(
            Graph::chain(&[
                (NodeKind::Exposure, Params::with(&[("ev", 0.35.into())])),
                (NodeKind::Contrast, Params::default()),
            ])
            .unwrap(),
        );
        let mut models = NodeModels::new();
        let canvas = CanvasState {
            selection: [NodeId(1)].into(),
            expanded: Some(NodeId(1)),
            ghost: None,
            tool: None,
            ..Default::default()
        };
        models.sync(&doc, &canvas, None, None, &HashMap::new());
        let cards = models.cards();
        assert_eq!(cards.row_count(), 2);
        let e = cards.row_data(0).unwrap();
        // Exposure, open: its header, three rows (one section: no title), Mix, the padding.
        assert_eq!(e.h, 44.0 + 4.0 * 28.0 + 8.0);
        assert!(e.expanded && e.selected && e.first && !e.last);
        assert_eq!(e.summary.row_count(), 1);
        assert_eq!(
            models.summary_key_at(NodeId(1), 2, 0).as_deref(),
            Some("ev")
        );
        assert_eq!(models.summary_key_at(NodeId(1), 12, 0), None);
        let c = cards.row_data(1).unwrap();
        // Below the Preset card, 16 px apart at rest; as wide as the node area makes them.
        assert_eq!(e.y, layout::PRESET_H + layout::SPACING);
        assert_eq!(c.y, e.y + e.h + layout::SPACING);
        assert_eq!((e.w, c.w), (layout::NODE_W, layout::NODE_W));
        // Contrast changes nothing: a quiet card, shorter, no summary. Exposure (changed, and
        // open) is not.
        assert_eq!(c.h, QUIET);
        assert!(c.quiet && !e.quiet);
        assert!(c.last && !c.selected && c.summary.row_count() == 0);
        // The wires from the Preset card and between them, the ⊕ under Contrast; no sockets
        // (both inputs connected).
        assert_eq!(models.wires().row_count(), 2);
        assert_eq!(models.plugs().row_count(), 1);
        assert_eq!(models.sockets().row_count(), 0);
        // No masks: the empty mask inputs know whether their node is selected (they show
        // while it is).
        let adds: Vec<_> = (0..models.badges().row_count())
            .filter_map(|i| models.badges().row_data(i))
            .filter(|b| b.kind == 3)
            .map(|b| (b.node, b.selected))
            .collect();
        assert_eq!(adds, [(1, true), (2, false)]);
        // Slider tracks with a look: Exposure dark to light, Contrast's contrast.
        assert_eq!(e.rows.row_data(0).unwrap().gradient, 1);
        assert_eq!(gradient(NodeKind::Contrast, "contrast"), 2);
        assert_eq!(gradient(NodeKind::Grain, "amount"), 0);
    }

    #[test]
    fn alt_shows_what_a_slider_clips() {
        use Clipped::{Highlights, Shadows};
        let ends = [
            (NodeKind::Exposure, "whites", Some(Highlights)),
            (NodeKind::Exposure, "blacks", Some(Shadows)),
            (NodeKind::Grade, "whitepoint", Some(Highlights)),
            (NodeKind::Grade, "blackpoint", Some(Shadows)),
            (NodeKind::Contrast, "contrast", None),
            (NodeKind::Grain, "amount", None),
        ];
        for (kind, key, end) in ends {
            assert!(kind.spec().param(key).is_some(), "{kind:?} {key}");
            assert_eq!(clipped_by(kind, key), end, "{kind:?} {key}");
        }
        for key in ["gain", "multiply", "lift", "offset"] {
            assert!(NodeKind::Grade.spec().param(key).is_some(), "{key}");
        }
    }

    #[test]
    fn the_viewed_histogram_is_a_soft_shape() {
        let grey = |bins: &[u32]| view_histogram(&[bins.to_vec(), bins.to_vec(), bins.to_vec()]);
        let flat = grey(&[100; 64]);
        // From edge to edge of the box, standing on its bottom.
        assert!(
            flat.grey.starts_with("M 0 76 L 0.0 8.0 L 1.0 8.0"),
            "{}",
            flat.grey
        );
        assert!(flat.grey.ends_with(" L 256.0 8.0 L 256 76 Z"));
        assert!(flat.line.starts_with("M 0.0 8.0 L 1.0 8.0"));
        assert!(flat.line.ends_with(" L 256.0 8.0"));
        // No colours in a black-and-white photo.
        for colour in [
            &flat.red,
            &flat.green,
            &flat.blue,
            &flat.yellow,
            &flat.cyan,
            &flat.magenta,
        ] {
            assert_eq!(colour, "");
        }
        // Square roots: a quarter of the count stands half as tall (then smoothed with its
        // neighbours).
        let mut bins = [400u32; 64];
        bins[10] = 100;
        let dip = grey(&bins);
        assert!(dip.line.contains("L 42.0 22.9"), "{}", dip.line);
        assert_eq!(grey(&[]), HistogramShapes::default());
        assert_eq!(grey(&[0; 64]), HistogramShapes::default());
    }

    #[test]
    fn the_viewed_histogram_shows_which_channel_stands_out() {
        // Red has the right half, green all of it, blue none.
        let red: Vec<u32> = (0..64).map(|i| if i < 32 { 0 } else { 100 }).collect();
        let shapes = view_histogram(&[red, vec![100; 64], vec![0; 64]]);
        // Green alone on the left, with red (yellow) on the right.
        assert!(shapes.green.starts_with("M 0.0 8.0"), "{}", shapes.green);
        assert!(!shapes.green.contains(" 200.0 "), "{}", shapes.green);
        assert!(shapes.yellow.contains(" 200.0 8.0"), "{}", shapes.yellow);
        assert!(!shapes.yellow.contains(" 60.0 8.0"), "{}", shapes.yellow);
        for none in [&shapes.red, &shapes.blue, &shapes.cyan, &shapes.magenta] {
            assert_eq!(none, "");
        }
        // Two that cross meet in one place, nothing between them.
        let up: Vec<u32> = (0..64).map(|i| i * i).collect();
        let down: Vec<u32> = up.iter().rev().copied().collect();
        let crossed = view_histogram(&[up, down.clone(), down]);
        assert!(crossed.red.contains(" 128.0 "), "{}", crossed.red);
        assert!(crossed.cyan.contains(" 128.0 "), "{}", crossed.cyan);
        assert_eq!(crossed.green, "");
    }

    #[test]
    fn curves_show_as_points_and_a_path() {
        let spec = NodeKind::ToneCurve.spec().param("points").unwrap();
        let row = row(
            spec,
            "Curve",
            &Value::Points(vec![[0.0, 0.0], [0.5, 0.6], [1.0, 1.0]]),
        );
        assert_eq!(row.kind, 3);
        assert_eq!(row.points.row_count(), 3);
        assert!(row.curve.starts_with("M 0.0 1000.0 L"));
        assert!(row.curve.ends_with("L 1000.0 0.0"));
    }
}
