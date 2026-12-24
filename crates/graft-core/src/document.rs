//! Commands, undo/redo and saving: everything that changes a photo's edit goes through here.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use crate::graph::{Graph, GraphError, Node, NodeId, PresetLink, Shape};

use crate::node::{NodeKind, Params, Value};

/// An edit to the graph. The UI never mutates the graph directly.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Inserts a node reading from `after` (`None` = straight after the photo); the nodes that
    /// read from `after` now read from the new node. Unset settings take their defaults.
    InsertNode {
        after: Option<NodeId>,
        kind: NodeKind,
        params: Params,
    },
    /// Removes a node; its children are reconnected to its input.
    RemoveNode {
        id: NodeId,
    },
    SetParam {
        id: NodeId,
        key: String,
        value: Value,
    },
    SetEnabled {
        id: NodeId,
        enabled: bool,
    },
    /// Gives node `id` a new mask of `kind` (a mask that makes one), after its other masks;
    /// a Merge a new side input in place of its side.
    AddMask {
        id: NodeId,
        kind: NodeKind,
    },
    /// Node `id` also uses the mask whose root is `mask` (shares it).
    ShareMask {
        id: NodeId,
        mask: NodeId,
    },
    /// Takes the mask whose root is `mask` off node `id` (a Merge: its side). The mask is
    /// deleted if no other node uses it.
    RemoveMask {
        id: NodeId,
        mask: NodeId,
    },
    /// Gives node `id` a copy of its shared mask `mask` of its own.
    SeparateMask {
        id: NodeId,
        mask: NodeId,
    },
    /// Names image node `id` (`None` or empty: its type alone again).
    RenameNode {
        id: NodeId,
        name: Option<String>,
    },
    /// Renames the mask whose root is `mask`.
    RenameMask {
        mask: NodeId,
        name: String,
    },
    /// Puts a Mask Filter or Merge below mask node `above` in its column.
    AddMaskOp {
        above: NodeId,
        kind: NodeKind,
    },
    /// Sets a drawn mask's geometry.
    SetShape {
        id: NodeId,
        shape: Shape,
    },
    /// Moves an image node to after `after` in its column (`None`: the main column's top).
    MoveNode {
        id: NodeId,
        after: Option<NodeId>,
    },
    /// Moves an image node onto the wire into `below` (at the top of a branch, too).
    MoveAbove {
        id: NodeId,
        below: NodeId,
    },
    /// Inserts a node on the wire into image node `below`.
    InsertAbove {
        below: NodeId,
        kind: NodeKind,
        params: Params,
    },
    /// Starts a branch at `from` (`None`: the photo) with a new node.
    StartBranch {
        from: Option<NodeId>,
        kind: NodeKind,
        params: Params,
    },
    /// Starts a branch at `from` with a copy of everything below it in its column.
    CopyBranch {
        from: NodeId,
    },
    /// Merges the column ending at `second` back: a Blend after `after` in its column, reading
    /// `second` as its second input.
    AddBlend {
        after: NodeId,
        second: NodeId,
    },
    /// The same with a Switch: after `after`, showing its column or the branch ending at
    /// `second`.
    AddSwitch {
        after: NodeId,
        second: NodeId,
    },
    /// Connects Blend or Switch `id`'s second input to image node `second` (any that doesn't
    /// read it): what it read before keeps its open end.
    Connect {
        id: NodeId,
        second: NodeId,
    },
    /// Inserts a node on Blend `blend`'s second input.
    InsertOnSecond {
        blend: NodeId,
        kind: NodeKind,
        params: Params,
    },
    /// Gives Preset node `id` its preset (another one, a newer version, or detached: the same
    /// copy no longer following the preset).
    SetPreset {
        id: NodeId,
        link: Box<PresetLink>,
    },
}

/// Where things are on screen for one photo: the viewer's zoom and pan, the node canvas, and
/// where nodes were moved. Saved with the edit, but not part of its history.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// `None`: the photo fitted to the viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<ViewLayout>,
    /// `None`: the nodes in their column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<CanvasLayout>,
    /// Where nodes were moved by hand, before the layout became structured (nodes sit where
    /// their connections put them). Read so older files load; never written.
    #[serde(default, skip_serializing)]
    pub offsets: BTreeMap<NodeId, [f32; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewLayout {
    /// Screen pixels per image pixel, and the image point (0..1) at the viewer's centre.
    pub scale: f64,
    pub center: [f64; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanvasLayout {
    /// From the canvas's home position, logical pixels; and its zoom.
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}

#[derive(Debug, PartialEq)]
pub enum CommandError {
    Graph(GraphError),
    UnknownParam {
        kind: NodeKind,
        key: String,
    },
    BadValue(String),
    /// A gesture is open; finish it before undo/redo or a new gesture.
    GestureOpen,
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CommandError::Graph(e) => e.fmt(f),
            CommandError::UnknownParam { kind, key } => {
                write!(f, "{} has no setting {key:?}", kind.spec().label)
            }
            CommandError::BadValue(m) => f.write_str(m),
            CommandError::GestureOpen => f.write_str("a gesture is still open"),
        }
    }
}

impl std::error::Error for CommandError {}

impl From<GraphError> for CommandError {
    fn from(e: GraphError) -> Self {
        CommandError::Graph(e)
    }
}

impl Command {
    /// Short description for the history, e.g. "Contrast: Shadows".
    pub fn label(&self, graph: &Graph) -> String {
        // An image node by the name it was given, else its type.
        let name = |id: &NodeId| {
            graph
                .node(*id)
                .map_or("?", |n| match &n.name {
                    Some(name) if !n.kind.is_mask() => name,
                    _ => n.kind.spec().label,
                })
                .to_string()
        };
        match self {
            Command::InsertNode { kind, .. } => format!("Add {}", kind.spec().label),
            Command::RemoveNode { id } => format!("Remove {}", name(id)),
            Command::SetParam { id, key, .. } => {
                let label = graph
                    .node(*id)
                    .and_then(|n| n.kind.spec().param(key))
                    .map_or(key.as_str(), |p| p.label);
                format!("{}: {label}", name(id))
            }
            Command::SetEnabled { id, enabled } => {
                format!(
                    "{} {}",
                    if *enabled { "Enable" } else { "Disable" },
                    name(id)
                )
            }
            Command::AddMask { id, kind } => format!("{}: {}", name(id), kind.spec().label),
            Command::ShareMask { id, mask } => {
                format!("{}: use {}", name(id), graph.mask_name(*mask))
            }
            Command::RemoveMask { id, mask } => {
                format!("{}: remove {}", name(id), graph.mask_name(*mask))
            }
            Command::SeparateMask { id, mask } => {
                format!("{}: own copy of {}", name(id), graph.mask_name(*mask))
            }
            Command::RenameNode { id, .. } => format!("Rename {}", name(id)),
            Command::RenameMask { mask, .. } => format!("Rename {}", graph.mask_name(*mask)),
            Command::AddMaskOp { above, kind } => {
                format!("{}: add {}", name(above), kind.spec().label)
            }
            Command::SetShape { id, .. } => format!("{}: draw", name(id)),
            Command::MoveNode { id, .. } | Command::MoveAbove { id, .. } => {
                format!("Move {}", name(id))
            }
            Command::InsertAbove { kind, .. } | Command::InsertOnSecond { kind, .. } => {
                format!("Add {}", kind.spec().label)
            }
            Command::StartBranch { .. } | Command::CopyBranch { .. } => "Branch".into(),
            Command::AddBlend { .. } => "Merge branch".into(),
            Command::AddSwitch { .. } => "Add Switch".into(),
            Command::Connect { id, second } => format!("Connect {} to {}", name(id), name(second)),
            Command::SetPreset { id, link } => {
                let old = graph.node(*id).and_then(|n| n.preset.as_ref());
                match old {
                    Some(old) if old.linked && !link.linked && old.id == link.id => {
                        format!("Detach {}", link.name)
                    }
                    _ => format!("Preset: {}", link.name),
                }
            }
        }
    }

    /// Whether it can change which node reads which (checked after applying).
    fn structural(&self) -> bool {
        !matches!(
            self,
            Command::SetParam { .. }
                | Command::SetEnabled { .. }
                | Command::SetShape { .. }
                | Command::RenameNode { .. }
                | Command::RenameMask { .. }
        )
    }

    /// Applies the command to `graph`. Returns the node it added, if any (the first of a
    /// copied branch).
    fn apply(&self, graph: &mut Graph) -> Result<Option<NodeId>, CommandError> {
        let added = self.apply_unchecked(graph)?;
        if self.structural() {
            graph.check()?;
        }
        Ok(added)
    }

    fn apply_unchecked(&self, graph: &mut Graph) -> Result<Option<NodeId>, CommandError> {
        let missing = |id: NodeId| CommandError::Graph(GraphError::UnknownNode(id));
        // A new image node of `kind`, its settings completed.
        let image_node = |graph: &Graph, kind: NodeKind, params: &Params| {
            if kind.is_mask() {
                return Err(CommandError::BadValue(format!(
                    "{} is a mask: give it to a node instead",
                    kind.spec().label
                )));
            }
            let params = params.complete(kind).map_err(CommandError::BadValue)?;
            Ok(graph.fresh(kind, params))
        };
        let bad = |what: &str| CommandError::BadValue(what.to_string());
        match self {
            Command::MoveAbove { id, below } => {
                graph
                    .move_above(*id, *below)
                    .ok_or_else(|| bad("can't move it there"))?;
                Ok(None)
            }
            Command::InsertAbove {
                below,
                kind,
                params,
            } => {
                let node = image_node(graph, *kind, params)?;
                graph
                    .insert_above(node, *below)
                    .map(Some)
                    .ok_or_else(|| missing(*below))
            }
            Command::StartBranch { from, kind, params } => {
                if let Some(f) = from
                    && !graph.contains(*f)
                {
                    return Err(missing(*f));
                }
                let node = image_node(graph, *kind, params)?;
                Ok(Some(graph.start_branch(node, *from)))
            }
            Command::CopyBranch { from } => {
                if !graph.contains(*from) {
                    return Err(missing(*from));
                }
                graph
                    .copy_branch(*from)
                    .map(Some)
                    .ok_or_else(|| bad("nothing below to copy"))
            }
            Command::AddBlend { after, second } | Command::AddSwitch { after, second } => {
                for id in [after, second] {
                    if graph.node(*id).is_none_or(|n| n.kind.is_mask()) {
                        return Err(missing(*id));
                    }
                }
                let kind = match self {
                    Command::AddSwitch { .. } => NodeKind::Switch,
                    _ => NodeKind::Blend,
                };
                let mut node = graph.fresh(kind, Params::defaults(kind));
                node.input = Some(*after);
                node.second = Some(*second);
                Ok(Some(graph.insert(node)))
            }
            Command::SetPreset { id, link } => {
                if link
                    .graph
                    .nodes()
                    .iter()
                    .any(|n| n.kind == NodeKind::Preset)
                {
                    return Err(bad("presets don't nest"));
                }
                let node = graph.node_mut(*id).ok_or(missing(*id))?;
                if node.kind != NodeKind::Preset {
                    return Err(bad("not a Preset node"));
                }
                node.preset = Some(link.clone());
                Ok(None)
            }
            Command::Connect { id, second } => {
                if !graph.can_connect(*id, *second) {
                    return Err(bad("can't connect that"));
                }
                graph.connect(*id, *second);
                Ok(None)
            }
            Command::InsertOnSecond {
                blend,
                kind,
                params,
            } => {
                let node = image_node(graph, *kind, params)?;
                graph
                    .insert_on_second(node, *blend)
                    .map(Some)
                    .ok_or_else(|| bad("not a Blend"))
            }
            Command::InsertNode {
                after,
                kind,
                params,
            } => {
                if let Some(a) = after
                    && !graph.contains(*a)
                {
                    return Err(missing(*a));
                }
                let mut node = image_node(graph, *kind, params)?;
                node.input = *after;
                Ok(Some(graph.insert(node)))
            }
            Command::RemoveNode { id } => {
                graph.remove(*id).ok_or(missing(*id))?;
                Ok(None)
            }
            Command::SetParam { id, key, value } => {
                let node = graph.node_mut(*id).ok_or(missing(*id))?;
                let spec =
                    node.kind
                        .spec()
                        .param(key)
                        .ok_or_else(|| CommandError::UnknownParam {
                            kind: node.kind,
                            key: key.clone(),
                        })?;
                let value = spec.check(value).map_err(CommandError::BadValue)?;
                let follow = node.kind.follow_ups(&node.params, key, &value);
                node.params.insert(key.clone(), value);
                for (key, value) in follow {
                    if let Some(spec) = node.kind.spec().param(key)
                        && let Ok(value) = spec.check(&value)
                    {
                        node.params.insert(key.to_string(), value);
                    }
                }
                Ok(None)
            }
            Command::SetEnabled { id, enabled } => {
                graph.node_mut(*id).ok_or(missing(*id))?.enabled = *enabled;
                Ok(None)
            }
            Command::AddMask { id, kind } => {
                let target = graph.node(*id).ok_or(missing(*id))?;
                if !target.kind.maskable() {
                    return Err(CommandError::BadValue(format!(
                        "{} can't take a mask",
                        target.kind.spec().label
                    )));
                }
                if !kind.is_mask_source() {
                    return Err(CommandError::BadValue(format!(
                        "{} is not a mask",
                        kind.spec().label
                    )));
                }
                graph.add_mask(*id, *kind).map(Some).ok_or(missing(*id))
            }
            Command::ShareMask { id, mask } => {
                graph
                    .share_mask(*id, *mask)
                    .ok_or_else(|| bad("can't use that mask there"))?;
                Ok(None)
            }
            Command::RemoveMask { id, mask } => {
                graph
                    .unuse_mask(*id, *mask)
                    .ok_or_else(|| bad("not one of its masks"))?;
                Ok(None)
            }
            Command::SeparateMask { id, mask } => graph
                .separate_mask(*id, *mask)
                .map(Some)
                .ok_or_else(|| bad("not a shared mask of it")),
            Command::RenameNode { id, name } => {
                graph
                    .rename_node(*id, name.as_deref())
                    .ok_or_else(|| bad("not an image node"))?;
                Ok(None)
            }
            Command::RenameMask { mask, name } => {
                graph
                    .rename_mask(*mask, name)
                    .ok_or_else(|| bad("not a mask's name"))?;
                Ok(None)
            }
            Command::AddMaskOp { above, kind } => {
                graph.add_mask_op(*above, *kind).map(Some).ok_or_else(|| {
                    CommandError::BadValue(format!("can't put {} there", kind.spec().label))
                })
            }
            Command::SetShape { id, shape } => {
                let node = graph.node_mut(*id).ok_or(missing(*id))?;
                if !shape.fits(node.kind) {
                    return Err(CommandError::BadValue(format!(
                        "{} isn't drawn that way",
                        node.kind.spec().label
                    )));
                }
                node.shape = Some(shape.clone());
                Ok(None)
            }
            Command::MoveNode { id, after } => {
                graph.move_node(*id, *after).ok_or_else(|| {
                    CommandError::BadValue(format!("can't move node {} there", id.0))
                })?;
                Ok(None)
            }
        }
    }
}

/// One undoable step.
#[derive(Clone, Debug)]
pub struct HistoryEntry {
    pub label: String,
    before: Arc<Graph>,
    after: Arc<Graph>,
    /// The preset before and after, when the step chose one.
    preset: Option<(Option<String>, Option<String>)>,
    /// When it was made ([`stamp`]).
    stamp: u64,
}

impl HistoryEntry {
    /// When it was made: a [`stamp`].
    pub fn stamp(&self) -> u64 {
        self.stamp
    }
}

static CLOCK: AtomicU64 = AtomicU64::new(1);

/// A number after every one handed out before: when an undo step was made, so steps kept apart
/// (each photo's history, the app's own, such as a photo taken out of the library) can be
/// undone newest first.
pub fn stamp() -> u64 {
    CLOCK.fetch_add(1, Ordering::Relaxed)
}

struct Gesture {
    label: Option<String>,
    before: Arc<Graph>,
}

/// A photo's edit: the graph, which node the viewer shows, and the undo history.
///
/// Every change produces a new immutable `Arc<Graph>` snapshot, which the renderer can hold
/// without locks. Undo and redo swap snapshots. A *gesture* (one slider drag) groups all its
/// changes into one undo step. The viewed node is not part of the history: undo never moves
/// the eye, except off a node that no longer exists.
pub struct Document {
    graph: Arc<Graph>,
    view: Option<NodeId>,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    gesture: Option<Gesture>,
    /// Increments on every change to the graph or the view.
    revision: u64,
    layout: Layout,
    /// Increments on every change to the layout.
    layout_revision: u64,
    /// The preset the graph was made from (`None`: none known, e.g. an older file). Whether
    /// the graph still matches it is the app's to work out (it builds the preset again).
    preset: Option<String>,
}

/// Saved form of a [`Document`] (the per-photo edit file).
#[derive(Serialize, Deserialize)]
struct DocumentFile {
    format: u32,
    nodes: Vec<Node>,
    #[serde(default)]
    view: Option<NodeId>,
    #[serde(default, skip_serializing_if = "is_default")]
    layout: Layout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preset: Option<String>,
}

fn is_default(layout: &Layout) -> bool {
    *layout == Layout::default()
}

const FORMAT: u32 = 1;

#[derive(Debug)]
pub enum LoadError {
    Json(serde_json::Error),
    Format(u32),
    Graph(GraphError),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Json(e) => write!(f, "not a Graft edit file: {e}"),
            LoadError::Format(v) => write!(f, "edit file format {v} is newer than this build"),
            LoadError::Graph(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {}

impl Document {
    /// A document viewing the end of the main chain.
    pub fn new(graph: Graph) -> Self {
        let view = graph.last();
        Document {
            graph: Arc::new(graph),
            view,
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
            revision: 0,
            layout: Layout::default(),
            layout_revision: 0,
            preset: None,
        }
    }

    /// A document made from preset `name`: its graph, viewing `view`.
    pub fn from_preset(graph: Graph, view: Option<NodeId>, name: &str) -> Self {
        let mut doc = Document::new(graph);
        if view.is_some_and(|v| doc.graph.contains(v)) {
            doc.view = view;
        }
        doc.preset = Some(name.to_string());
        doc
    }

    /// The preset the graph was made from.
    pub fn preset(&self) -> Option<&str> {
        self.preset.as_deref()
    }

    /// Names the preset the graph now is (saved from it), without an undo step.
    pub fn set_preset_name(&mut self, name: Option<String>) {
        if self.preset != name {
            self.preset = name;
            self.revision += 1;
        }
    }

    /// Replaces the graph with preset `name`'s, viewing `view`: one undo step (undo brings the
    /// old graph and preset back). Choosing the preset the graph already is does nothing.
    pub fn apply_preset(
        &mut self,
        name: &str,
        graph: Graph,
        view: Option<NodeId>,
    ) -> Result<(), CommandError> {
        if self.preset.as_deref() == Some(name) && self.graph.same_as(&graph) {
            return Ok(());
        }
        self.replace(
            format!("Preset: {name}"),
            graph,
            view,
            Some(Some(name.to_string())),
        )
    }

    /// Replaces the graph (a paste, a sync, nodes added from a preset) as one undo step
    /// labelled `label`, viewing `view` (or its end); `preset`, if given, becomes the preset it
    /// was made from (`Some(None)`: none; undo brings the old one back).
    pub fn replace(
        &mut self,
        label: String,
        graph: Graph,
        view: Option<NodeId>,
        preset: Option<Option<String>>,
    ) -> Result<(), CommandError> {
        if self.gesture.is_some() {
            return Err(CommandError::GestureOpen);
        }
        graph.check()?;
        if *self.graph == graph && preset.as_ref().is_none_or(|p| *p == self.preset) {
            return Ok(());
        }
        let graph = Arc::new(graph);
        let preset = preset.map(|p| (self.preset.clone(), p));
        self.undo.push(HistoryEntry {
            label,
            before: self.graph.clone(),
            after: graph.clone(),
            preset: preset.clone(),
            stamp: stamp(),
        });
        self.redo.clear();
        self.view = view
            .or(self.view)
            .filter(|v| graph.contains(*v))
            .or_else(|| graph.last());
        self.graph = graph;
        if let Some((_, after)) = preset {
            self.preset = after;
        }
        self.revision += 1;
        Ok(())
    }

    /// The graph with its linked Preset nodes following their presets' newer versions
    /// (`graph`): no undo step, as a preset changing is no edit of this photo.
    pub fn follow(&mut self, graph: Graph) -> Result<(), CommandError> {
        if self.gesture.is_some() {
            return Err(CommandError::GestureOpen);
        }
        graph.check()?;
        if *self.graph == graph {
            return Ok(());
        }
        self.view = self
            .view
            .filter(|v| graph.contains(*v))
            .or_else(|| graph.last());
        self.graph = Arc::new(graph);
        self.revision += 1;
        Ok(())
    }

    /// The photo is measured to start at `ev` stops: the exposures built on a guess put right,
    /// in the undo history too (see `presets::measured`). No undo step, as it is no edit.
    /// Returns whether anything changed.
    pub fn measured(&mut self, ev: f64) -> bool {
        let right = |graph: &mut Arc<Graph>| match crate::presets::measured(graph, ev) {
            Some(g) => {
                *graph = Arc::new(g);
                true
            }
            None => false,
        };
        let changed = right(&mut self.graph);
        for e in self.undo.iter_mut().chain(&mut self.redo) {
            right(&mut e.before);
            right(&mut e.after);
        }
        if let Some(g) = &mut self.gesture {
            right(&mut g.before);
        }
        self.revision += changed as u64;
        changed
    }

    /// Where things are on screen for this photo.
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn set_layout(&mut self, layout: Layout) {
        if layout != self.layout {
            self.layout = layout;
            self.layout_revision += 1;
        }
    }

    pub fn layout_revision(&self) -> u64 {
        self.layout_revision
    }

    pub fn graph(&self) -> &Arc<Graph> {
        &self.graph
    }

    /// The node the viewer shows; `None` is the photo itself.
    pub fn view(&self) -> Option<NodeId> {
        self.view
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn set_view(&mut self, view: Option<NodeId>) -> Result<(), CommandError> {
        if let Some(id) = view
            && !self.graph.contains(id)
        {
            return Err(GraphError::UnknownNode(id).into());
        }
        if self.view != view {
            self.view = view;
            self.revision += 1;
        }
        Ok(())
    }

    /// Applies `command`. Outside a gesture it becomes its own undo step.
    ///
    /// Inserting after the viewed node moves the eye to the new node; removing the viewed node
    /// moves it to the removed node's input.
    pub fn apply(&mut self, command: Command) -> Result<Option<NodeId>, CommandError> {
        let mut graph = (*self.graph).clone();
        let label = command.label(&graph);
        let inserted = command.apply(&mut graph)?;
        if graph == *self.graph {
            return Ok(inserted); // No-op (e.g. the same value again): no history entry.
        }
        // Added right after the viewed node in its column (a column's merge too): the eye moves
        // on to it.
        let after = match &command {
            Command::InsertNode { after, .. } => Some(*after),
            Command::AddBlend { after, .. } | Command::AddSwitch { after, .. } => {
                Some(Some(*after))
            }
            _ => None,
        };
        if after.is_some_and(|a| a == self.view) {
            self.view = inserted;
        }
        // Off a node that is gone: to its input, or from a mask to its node.
        while let Some(id) = self.view.filter(|id| !graph.contains(*id)) {
            self.view = match self.graph.node(id) {
                Some(n) if n.kind.is_mask() => self.graph.mask_target(id).map(|t| t.id),
                Some(n) => n.input,
                None => None,
            };
        }
        let graph = Arc::new(graph);
        match &mut self.gesture {
            Some(g) => {
                g.label.get_or_insert(label);
            }
            None => {
                self.undo.push(HistoryEntry {
                    label,
                    before: self.graph.clone(),
                    after: graph.clone(),
                    preset: None,
                    stamp: stamp(),
                });
                self.redo.clear();
            }
        }
        self.graph = graph;
        self.revision += 1;
        Ok(inserted)
    }

    /// Starts grouping changes into one undo step (call on slider press).
    pub fn begin_gesture(&mut self) -> Result<(), CommandError> {
        if self.gesture.is_some() {
            return Err(CommandError::GestureOpen);
        }
        self.gesture = Some(Gesture {
            label: None,
            before: self.graph.clone(),
        });
        Ok(())
    }

    /// Ends the gesture (call on release). Records one step if anything changed.
    pub fn end_gesture(&mut self) {
        let Some(g) = self.gesture.take() else { return };
        if *g.before != *self.graph {
            self.undo.push(HistoryEntry {
                label: g.label.unwrap_or_else(|| "Edit".into()),
                before: g.before,
                after: self.graph.clone(),
                preset: None,
                stamp: stamp(),
            });
            self.redo.clear();
        }
    }

    pub fn in_gesture(&self) -> bool {
        self.gesture.is_some()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|e| e.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|e| e.label.as_str())
    }

    /// When the step undo would take back was made ([`stamp`]).
    pub fn undo_stamp(&self) -> Option<u64> {
        self.undo.last().map(|e| e.stamp)
    }

    /// When the step redo would make again was first made ([`stamp`]).
    pub fn redo_stamp(&self) -> Option<u64> {
        self.redo.last().map(|e| e.stamp)
    }

    pub fn history(&self) -> &[HistoryEntry] {
        &self.undo
    }

    /// Undoes the last step. Returns false if there is nothing to undo.
    pub fn undo(&mut self) -> Result<bool, CommandError> {
        if self.gesture.is_some() {
            return Err(CommandError::GestureOpen);
        }
        let Some(entry) = self.undo.pop() else {
            return Ok(false);
        };
        self.graph = entry.before.clone();
        if let Some((before, _)) = &entry.preset {
            self.preset = before.clone();
        }
        self.redo.push(entry);
        self.after_history_move();
        Ok(true)
    }

    /// Redoes the last undone step. Returns false if there is nothing to redo.
    pub fn redo(&mut self) -> Result<bool, CommandError> {
        if self.gesture.is_some() {
            return Err(CommandError::GestureOpen);
        }
        let Some(entry) = self.redo.pop() else {
            return Ok(false);
        };
        self.graph = entry.after.clone();
        if let Some((_, after)) = &entry.preset {
            self.preset = after.clone();
        }
        self.undo.push(entry);
        self.after_history_move();
        Ok(true)
    }

    fn after_history_move(&mut self) {
        if let Some(id) = self.view
            && !self.graph.contains(id)
        {
            self.view = self.graph.last();
        }
        self.revision += 1;
    }

    pub fn to_json(&self) -> String {
        let file = DocumentFile {
            format: FORMAT,
            nodes: self.graph.nodes().to_vec(),
            view: self.view,
            layout: self.layout_to_save(),
            preset: self.preset.clone(),
        };
        serde_json::to_string_pretty(&file).expect("graph serialises")
    }

    /// Loads a saved edit. History starts empty.
    pub fn from_json(json: &str) -> Result<Self, LoadError> {
        let file: DocumentFile = serde_json::from_str(json).map_err(LoadError::Json)?;
        if file.format > FORMAT {
            return Err(LoadError::Format(file.format));
        }
        let graph = Graph::from_nodes(file.nodes).map_err(LoadError::Graph)?;
        let mut doc = Document::new(graph);
        if let Some(id) = file.view
            && doc.graph.contains(id)
        {
            doc.view = Some(id);
        }
        doc.layout = file.layout;
        doc.preset = file.preset;
        Ok(doc)
    }

    /// The layout without offsets of nodes that are gone.
    fn layout_to_save(&self) -> Layout {
        let mut layout = self.layout.clone();
        layout.offsets.retain(|id, _| self.graph.contains(*id));
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard() -> Document {
        Document::new(
            Graph::chain(&[
                (NodeKind::Exposure, Params::default()),
                (
                    NodeKind::Contrast,
                    Params::with(&[("contrast", 15.0.into())]),
                ),
                (NodeKind::Grain, Params::with(&[("amount", 15.0.into())])),
                (NodeKind::Border, Params::default()),
            ])
            .unwrap(),
        )
    }

    fn set(id: u32, key: &str, value: Value) -> Command {
        Command::SetParam {
            id: NodeId(id),
            key: key.into(),
            value,
        }
    }

    fn ev(doc: &Document) -> f64 {
        doc.graph()
            .node(NodeId(1))
            .unwrap()
            .params
            .float(NodeKind::Exposure, "ev")
    }

    #[test]
    fn undo_redo_single_steps() {
        let mut doc = standard();
        assert_eq!(doc.view(), Some(NodeId(4)));
        let original = doc.graph().clone();
        doc.apply(set(1, "ev", 0.5.into())).unwrap();
        doc.apply(Command::SetEnabled {
            id: NodeId(3),
            enabled: false,
        })
        .unwrap();
        assert_eq!(doc.undo_label(), Some("Disable Grain"));
        assert!(doc.undo().unwrap());
        assert!(doc.graph().node(NodeId(3)).unwrap().enabled);
        assert_eq!(doc.undo_label(), Some("Exposure: Exposure"));
        assert!(doc.undo().unwrap());
        assert_eq!(**doc.graph(), *original);
        assert!(!doc.undo().unwrap());
        assert!(doc.redo().unwrap());
        assert_eq!(ev(&doc), 0.5);
        // A new change clears the redo stack.
        doc.apply(set(1, "ev", 1.0.into())).unwrap();
        assert!(!doc.redo().unwrap());
    }

    #[test]
    fn gesture_is_one_step() {
        let mut doc = standard();
        let rev = doc.revision();
        doc.begin_gesture().unwrap();
        for v in [0.1, 0.2, 0.35, 0.4] {
            doc.apply(set(1, "ev", Value::Float(v))).unwrap();
        }
        assert_eq!(doc.undo().unwrap_err(), CommandError::GestureOpen);
        doc.end_gesture();
        assert_eq!(doc.revision(), rev + 4);
        assert_eq!(doc.history().len(), 1);
        assert!(doc.undo().unwrap());
        assert_eq!(ev(&doc), 0.0);
        assert!(doc.redo().unwrap());
        assert_eq!(ev(&doc), 0.4);
        // A gesture that changes nothing leaves no step.
        doc.begin_gesture().unwrap();
        doc.end_gesture();
        assert_eq!(doc.history().len(), 1);
    }

    #[test]
    fn same_value_is_not_a_step() {
        let mut doc = standard();
        doc.apply(set(2, "contrast", 15.0.into())).unwrap();
        assert!(doc.history().is_empty());
    }

    #[test]
    fn bad_commands_change_nothing() {
        let mut doc = standard();
        assert!(doc.apply(set(1, "gamma", 1.0.into())).is_err());
        assert!(doc.apply(set(1, "ev", "high".into())).is_err());
        assert!(doc.apply(set(9, "ev", 1.0.into())).is_err());
        assert!(doc.apply(Command::RemoveNode { id: NodeId(9) }).is_err());
        assert!(doc.history().is_empty());
        assert_eq!(doc.revision(), 0);
        // Out-of-range values are clamped, not rejected.
        doc.apply(set(1, "ev", 7.0.into())).unwrap();
        assert_eq!(ev(&doc), 3.0);
    }

    #[test]
    fn eye_follows_insert_and_remove() {
        let mut doc = standard();
        // Insert after the viewed node: the eye moves to the new one.
        let new = doc
            .apply(Command::InsertNode {
                after: Some(NodeId(4)),
                kind: NodeKind::Grain,
                params: Params::default(),
            })
            .unwrap()
            .unwrap();
        assert_eq!(doc.view(), Some(new));
        // Insert elsewhere: the eye stays.
        doc.apply(Command::InsertNode {
            after: None,
            kind: NodeKind::Exposure,
            params: Params::default(),
        })
        .unwrap();
        assert_eq!(doc.view(), Some(new));
        // Remove the viewed node: the eye moves upstream.
        doc.apply(Command::RemoveNode { id: new }).unwrap();
        assert_eq!(doc.view(), Some(NodeId(4)));
        // Undo the removal and the insert-at-top; the eye is not part of history...
        doc.undo().unwrap();
        assert_eq!(doc.view(), Some(NodeId(4)));
        // ...unless its node disappears.
        doc.set_view(Some(new)).unwrap();
        doc.undo().unwrap();
        doc.undo().unwrap();
        assert_eq!(doc.view(), Some(NodeId(4)));
        assert!(doc.set_view(Some(NodeId(42))).is_err());
        doc.set_view(None).unwrap();
        assert_eq!(doc.view(), None);
    }

    #[test]
    fn json_round_trip() {
        let mut doc = standard();
        doc.apply(set(3, "roughness", 80.0.into())).unwrap();
        doc.apply(set(2, "response", "soft".into())).unwrap();
        doc.apply(set(4, "link", false.into())).unwrap();
        doc.apply(set(4, "bottom", 6.0.into())).unwrap();
        doc.apply(Command::SetEnabled {
            id: NodeId(1),
            enabled: false,
        })
        .unwrap();
        doc.set_view(Some(NodeId(2))).unwrap();
        let json = doc.to_json();
        let loaded = Document::from_json(&json).unwrap();
        assert_eq!(**loaded.graph(), **doc.graph());
        assert_eq!(loaded.view(), Some(NodeId(2)));
        assert!(loaded.history().is_empty());
        assert!(json.contains("\"type\": \"contrast\""), "{json}");
    }

    #[test]
    fn json_fills_defaults_and_rejects_bad_files() {
        let minimal = r#"{"format":1,"nodes":[
            {"id":7,"type":"grain","version":1,"enabled":true,"input":null,"params":{"amount":40}}
        ]}"#;
        let doc = Document::from_json(minimal).unwrap();
        let grain = &doc.graph().node(NodeId(7)).unwrap().params;
        assert_eq!(grain.float(NodeKind::Grain, "amount"), 40.0);
        assert_eq!(grain.float(NodeKind::Grain, "size"), 40.0);
        assert_eq!(doc.view(), Some(NodeId(7)));
        // New nodes don't reuse ids.
        let mut doc = doc;
        let id = doc
            .apply(Command::InsertNode {
                after: Some(NodeId(7)),
                kind: NodeKind::Border,
                params: Params::default(),
            })
            .unwrap();
        assert_eq!(id, Some(NodeId(8)));

        assert!(matches!(
            Document::from_json(r#"{"format":2,"nodes":[]}"#),
            Err(LoadError::Format(2))
        ));
        assert!(matches!(Document::from_json("{"), Err(LoadError::Json(_))));
        let newer = r#"{"format":1,"nodes":[
            {"id":1,"type":"grain","version":5,"enabled":true,"input":null,"params":{}}]}"#;
        assert!(matches!(
            Document::from_json(newer),
            Err(LoadError::Graph(GraphError::NewerVersion { .. }))
        ));
        let unknown_type = r#"{"format":1,"nodes":[
            {"id":1,"type":"sepia","version":1,"enabled":true,"input":null,"params":{}}]}"#;
        assert!(Document::from_json(unknown_type).is_err());
    }

    #[test]
    fn masks_come_and_go_with_undo_and_files() {
        let mut doc = standard();
        let mask = doc
            .apply(Command::AddMask {
                id: NodeId(2),
                kind: NodeKind::LinearMask,
            })
            .unwrap()
            .expect("the new mask");
        assert_eq!(doc.graph().mask_of(NodeId(2)).map(|n| n.id), Some(mask));
        // Border can't take one; a mask can't go in the chain.
        let border_mask = Command::AddMask {
            id: NodeId(4),
            kind: NodeKind::LinearMask,
        };
        assert!(doc.apply(border_mask).is_err());
        let in_chain = Command::InsertNode {
            after: None,
            kind: NodeKind::RadialMask,
            params: Params::default(),
        };
        assert!(doc.apply(in_chain).is_err());
        // Saved and loaded with it.
        let loaded = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(loaded.graph().mask_of(NodeId(2)).map(|n| n.id), Some(mask));
        // Viewing the mask, then removing it: the eye goes to the masked node.
        doc.set_view(Some(mask)).unwrap();
        doc.apply(Command::RemoveMask {
            id: NodeId(2),
            mask,
        })
        .unwrap();
        assert_eq!(doc.view(), Some(NodeId(2)));
        assert!(doc.graph().mask_of(NodeId(2)).is_none());
        doc.undo().unwrap();
        assert_eq!(doc.graph().mask_of(NodeId(2)).map(|n| n.id), Some(mask));
    }

    #[test]
    fn steps_are_stamped_in_the_order_made() {
        let (mut a, mut b) = (standard(), standard());
        let contrast = |v: f64| Command::SetParam {
            id: NodeId(2),
            key: "contrast".into(),
            value: v.into(),
        };
        assert_eq!(a.undo_stamp(), None);
        a.apply(contrast(10.0)).unwrap();
        let outside = stamp();
        b.apply(contrast(20.0)).unwrap();
        let (first, second) = (a.undo_stamp().unwrap(), b.undo_stamp().unwrap());
        // Across documents, and anything else stamped between them.
        assert!(first < outside && outside < second);
        // A step keeps its stamp as it is undone and redone.
        b.undo().unwrap();
        assert_eq!((b.undo_stamp(), b.redo_stamp()), (None, Some(second)));
        b.redo().unwrap();
        assert_eq!(b.undo_stamp(), Some(second));
        // A gesture's step is stamped when it ends.
        a.begin_gesture().unwrap();
        a.apply(contrast(30.0)).unwrap();
        let during = stamp();
        a.end_gesture();
        assert!(a.undo_stamp().unwrap() > during);
    }

    #[test]
    fn nodes_are_renamed_and_back() {
        let mut doc = standard();
        doc.apply(Command::RenameNode {
            id: NodeId(2),
            name: Some(" Sky darken ".into()),
        })
        .unwrap();
        assert_eq!(
            doc.graph().node(NodeId(2)).unwrap().name.as_deref(),
            Some("Sky darken")
        );
        assert_eq!(doc.undo_label(), Some("Rename Contrast"));
        let loaded = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(
            loaded.graph().node(NodeId(2)).unwrap().name.as_deref(),
            Some("Sky darken")
        );
        // Its edits are labelled with its name.
        doc.apply(Command::SetParam {
            id: NodeId(2),
            key: "contrast".into(),
            value: 20.0.into(),
        })
        .unwrap();
        assert_eq!(doc.undo_label(), Some("Sky darken: Contrast"));
        // Empty: back to its type alone.
        doc.apply(Command::RenameNode {
            id: NodeId(2),
            name: Some("  ".into()),
        })
        .unwrap();
        assert_eq!(doc.graph().node(NodeId(2)).unwrap().name, None);
        doc.undo().unwrap();
        assert_eq!(
            doc.graph().node(NodeId(2)).unwrap().name.as_deref(),
            Some("Sky darken")
        );
        // A mask node is renamed as its mask.
        let sky = doc
            .apply(Command::AddMask {
                id: NodeId(2),
                kind: NodeKind::LinearMask,
            })
            .unwrap()
            .unwrap();
        assert!(
            doc.apply(Command::RenameNode {
                id: sky,
                name: Some("Sky".into()),
            })
            .is_err()
        );
    }

    #[test]
    fn shared_masks_through_commands_undo_and_files() {
        let mut doc = standard();
        let sky = doc
            .apply(Command::AddMask {
                id: NodeId(2),
                kind: NodeKind::LinearMask,
            })
            .unwrap()
            .unwrap();
        doc.apply(Command::RenameMask {
            mask: sky,
            name: "Sky".into(),
        })
        .unwrap();
        assert_eq!(doc.undo_label(), Some("Rename Grad 1"));
        doc.apply(Command::ShareMask {
            id: NodeId(3),
            mask: sky,
        })
        .unwrap();
        assert_eq!(doc.undo_label(), Some("Grain: use Sky"));
        // Saved and loaded shared and named.
        let loaded = Document::from_json(&doc.to_json()).unwrap();
        let users: Vec<_> = loaded
            .graph()
            .mask_users(sky)
            .iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(users, [NodeId(2), NodeId(3)]);
        assert_eq!(loaded.graph().mask_name(sky), "Sky");
        // Removed from one node it stays; a copy of its own for the other.
        doc.apply(Command::RemoveMask {
            id: NodeId(2),
            mask: sky,
        })
        .unwrap();
        assert!(doc.graph().contains(sky));
        assert!(
            doc.apply(Command::SeparateMask {
                id: NodeId(3),
                mask: sky
            })
            .is_err(),
            "no longer shared"
        );
        doc.undo().unwrap();
        let copy = doc
            .apply(Command::SeparateMask {
                id: NodeId(3),
                mask: sky,
            })
            .unwrap()
            .unwrap();
        assert_eq!(doc.graph().mask_name(copy), "Sky copy");
        assert_eq!(doc.undo_label(), Some("Grain: own copy of Sky"));
        // A second mask on Contrast; both undo away.
        doc.apply(Command::AddMask {
            id: NodeId(2),
            kind: NodeKind::ColourRangeMask,
        })
        .unwrap();
        assert_eq!(doc.graph().masks_of(NodeId(2)).len(), 2);
        while doc.undo().unwrap() {}
        assert!(doc.graph().nodes().iter().all(|n| !n.kind.is_mask()));
    }

    #[test]
    fn drawn_masks_and_layout_are_saved() {
        let mut doc = standard();
        let paint = doc
            .apply(Command::AddMask {
                id: NodeId(1),
                kind: NodeKind::PaintMask,
            })
            .unwrap()
            .unwrap();
        assert_eq!(
            doc.graph().node(paint).unwrap().shape,
            Some(Shape::Paint(Vec::new()))
        );
        let stroke = crate::Stroke {
            points: vec![[0.1, 0.2], [0.3, 0.4]],
            radius: 0.05,
            hardness: 0.5,
            opacity: 1.0,
            erase: false,
        };
        doc.apply(Command::SetShape {
            id: paint,
            shape: Shape::Paint(vec![stroke.clone()]),
        })
        .unwrap();
        // The wrong kind of shape, or a shape on a node that isn't drawn, is refused.
        let bezier = Shape::Bezier(Vec::new());
        assert!(
            doc.apply(Command::SetShape {
                id: paint,
                shape: bezier.clone()
            })
            .is_err()
        );
        assert!(
            doc.apply(Command::SetShape {
                id: NodeId(2),
                shape: bezier
            })
            .is_err()
        );
        // Layout: not in the history; saved, without node offsets (from before the layout was
        // structured: older files' still load).
        let mut layout = Layout::default();
        layout.offsets.insert(NodeId(2), [10.0, -4.0]);
        layout.offsets.insert(NodeId(3), [0.0, 30.0]);
        layout.view = Some(ViewLayout {
            scale: 0.5,
            center: [0.4, 0.6],
        });
        let history = doc.history().len();
        doc.set_layout(layout.clone());
        assert_eq!(doc.history().len(), history);
        assert_eq!(doc.layout_revision(), 1);
        doc.apply(Command::RemoveNode { id: NodeId(3) }).unwrap();
        let loaded = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(
            loaded.graph().node(paint).unwrap().shape,
            Some(Shape::Paint(vec![stroke]))
        );
        assert_eq!(loaded.layout().view, layout.view);
        assert!(loaded.layout().offsets.is_empty());
        let older = doc.to_json().replace(
            "\"layout\": {",
            "\"layout\": {\n    \"offsets\": { \"2\": [10.0, -4.0] },",
        );
        let loaded = Document::from_json(&older).unwrap();
        assert_eq!(loaded.layout().offsets.len(), 1);
    }

    #[test]
    fn mask_trees_through_commands_undo_and_files() {
        let mut doc = standard();
        let mask = |doc: &mut Document, id, kind| {
            doc.apply(Command::AddMask { id, kind }).unwrap().unwrap()
        };
        let op = |doc: &mut Document, above, kind| {
            doc.apply(Command::AddMaskOp { above, kind })
                .unwrap()
                .unwrap()
        };
        let radial = mask(&mut doc, NodeId(2), NodeKind::RadialMask);
        let filter = op(&mut doc, radial, NodeKind::MaskFilter);
        let merge = op(&mut doc, filter, NodeKind::MaskMerge);
        let side = mask(&mut doc, merge, NodeKind::LinearMask);
        // Only a mask that makes one goes in a Merge's side; no Merge in a side column; a
        // chain node can't be put below a mask.
        assert!(
            doc.apply(Command::AddMask {
                id: merge,
                kind: NodeKind::MaskFilter,
            })
            .is_err()
        );
        assert!(
            doc.apply(Command::AddMaskOp {
                above: side,
                kind: NodeKind::MaskMerge,
            })
            .is_err()
        );
        assert!(
            doc.apply(Command::AddMaskOp {
                above: radial,
                kind: NodeKind::Exposure,
            })
            .is_err()
        );
        assert_eq!(doc.undo_label(), Some("Merge: Linear Gradient"));
        // Saved and loaded whole.
        let loaded = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(loaded.graph(), doc.graph());
        // Viewing the side mask, then removing the merge: the eye goes to the masked node.
        doc.set_view(Some(side)).unwrap();
        doc.apply(Command::RemoveNode { id: merge }).unwrap();
        assert_eq!(doc.view(), Some(NodeId(2)));
        assert_eq!(doc.graph().mask_of(NodeId(2)).map(|n| n.id), Some(filter));
        assert!(!doc.graph().contains(side));
        // Undo brings the merge and its side back.
        doc.undo().unwrap();
        assert_eq!(doc.graph().mask_of(NodeId(2)).map(|n| n.id), Some(merge));
        assert!(doc.graph().contains(side));
        // Remove mask: the whole tree.
        doc.apply(Command::RemoveMask {
            id: NodeId(2),
            mask: merge,
        })
        .unwrap();
        assert!(doc.graph().nodes().iter().all(|n| !n.kind.is_mask()));
    }

    #[test]
    fn branch_and_merge_commands() {
        let mut doc = standard();
        doc.set_view(Some(NodeId(4))).unwrap();
        let top = doc
            .apply(Command::CopyBranch { from: NodeId(2) })
            .unwrap()
            .unwrap();
        assert_eq!(doc.undo_label(), Some("Branch"));
        let end = doc.graph().column_end(top);
        // Merging after the viewed node moves the eye onto the Blend.
        let blend = doc
            .apply(Command::AddBlend {
                after: NodeId(4),
                second: end,
            })
            .unwrap()
            .unwrap();
        assert_eq!(doc.view(), Some(blend));
        assert_eq!(doc.graph().node(blend).unwrap().kind, NodeKind::Blend);
        // A node at the top of the branch, and one started from Exposure.
        let wb = doc
            .apply(Command::InsertAbove {
                below: top,
                kind: NodeKind::WhiteBalance,
                params: Params::default(),
            })
            .unwrap()
            .unwrap();
        assert!(doc.graph().node(wb).unwrap().branch);
        let started = doc
            .apply(Command::StartBranch {
                from: Some(NodeId(1)),
                kind: NodeKind::Vibrance,
                params: Params::default(),
            })
            .unwrap()
            .unwrap();
        assert_eq!(doc.graph().branches(Some(NodeId(1))).count(), 1);
        // Moving a node so that the Blend would read itself is refused.
        assert!(
            doc.apply(Command::MoveAbove {
                id: blend,
                below: top,
            })
            .is_err()
        );
        doc.apply(Command::MoveAbove {
            id: NodeId(3),
            below: started,
        })
        .unwrap();
        assert_eq!(doc.graph().node(NodeId(3)).unwrap().input, Some(NodeId(1)));
        // Saved and loaded whole; undo takes it all back.
        let loaded = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(loaded.graph(), doc.graph());
        while doc.undo().unwrap() {}
        assert_eq!(doc.graph().nodes().len(), 4);
        assert!(doc.graph().nodes().iter().all(|n| !n.branch));
    }

    #[test]
    fn switch_between_a_branch_and_the_main_column() {
        let mut doc = standard();
        doc.set_view(Some(NodeId(4))).unwrap();
        let top = doc
            .apply(Command::CopyBranch { from: NodeId(2) })
            .unwrap()
            .unwrap();
        let end = doc.graph().column_end(top);
        let switch = doc
            .apply(Command::AddSwitch {
                after: NodeId(4),
                second: end,
            })
            .unwrap()
            .unwrap();
        assert_eq!(doc.undo_label(), Some("Add Switch"));
        // Where a Blend would go, the eye moved onto it; it starts on this column (changing
        // nothing) with the branch wired to its second input.
        assert_eq!(doc.view(), Some(switch));
        let node = doc.graph().node(switch).unwrap().clone();
        assert_eq!(node.kind, NodeKind::Switch);
        assert_eq!((node.input, node.second), (Some(NodeId(4)), Some(end)));
        assert!(node.kind.is_neutral(&node.params));
        assert!(node.kind.joins() && !node.kind.maskable() && !node.kind.mixable());
        doc.apply(Command::SetParam {
            id: switch,
            key: "input".into(),
            value: "branch".into(),
        })
        .unwrap();
        assert!(
            !node
                .kind
                .is_neutral(&doc.graph().node(switch).unwrap().params)
        );
        // Saved and loaded whole (as "switch"); undo takes it back.
        let json = doc.to_json();
        assert!(json.contains("\"switch\""), "{json}");
        assert_eq!(Document::from_json(&json).unwrap().graph(), doc.graph());
        doc.undo().unwrap();
        doc.undo().unwrap();
        assert!(doc.graph().node(switch).is_none());
        assert_eq!(doc.view(), Some(NodeId(4)));
    }

    #[test]
    fn a_second_input_connects_to_any_node_above_it() {
        let mut doc = standard();
        let top = doc
            .apply(Command::CopyBranch { from: NodeId(2) })
            .unwrap()
            .unwrap();
        let end = doc.graph().column_end(top);
        let switch = doc
            .apply(Command::AddSwitch {
                after: NodeId(4),
                second: end,
            })
            .unwrap()
            .unwrap();
        // To the middle of the branch: its end stays, open again.
        assert_ne!(top, end);
        doc.apply(Command::Connect {
            id: switch,
            second: top,
        })
        .unwrap();
        assert_eq!(doc.graph().node(switch).unwrap().second, Some(top));
        assert!(doc.graph().contains(end));
        assert!(doc.graph().blends_of(end).next().is_none());
        // To a node of its own column, too, the one it reads among them; saved and loaded.
        for id in [NodeId(4), NodeId(1)] {
            doc.apply(Command::Connect {
                id: switch,
                second: id,
            })
            .unwrap();
            let json = doc.to_json();
            assert_eq!(Document::from_json(&json).unwrap().graph(), doc.graph());
        }
        let label = doc.undo_label().unwrap().to_string();
        assert_eq!(label, "Connect Switch to Exposure");
        // Not to itself, a node below it, or a mask; nothing but a Blend or Switch has one.
        let below = doc
            .apply(Command::InsertNode {
                after: Some(switch),
                kind: NodeKind::Grain,
                params: Params::default(),
            })
            .unwrap()
            .unwrap();
        let mask = doc
            .apply(Command::AddMask {
                id: NodeId(1),
                kind: NodeKind::RadialMask,
            })
            .unwrap()
            .unwrap();
        let before = doc.graph().clone();
        for (id, second) in [
            (switch, switch),
            (switch, below),
            (switch, mask),
            (NodeId(2), NodeId(1)),
            (switch, NodeId(999)),
        ] {
            assert!(!doc.graph().can_connect(id, second), "{id:?} {second:?}");
            assert!(doc.apply(Command::Connect { id, second }).is_err());
        }
        assert_eq!(doc.graph(), &before);
        // Undo goes back a connection at a time.
        for _ in 0..3 {
            doc.undo().unwrap();
        }
        assert_eq!(doc.graph().node(switch).unwrap().second, Some(NodeId(4)));
    }

    #[test]
    fn nodes_copied_and_pasted_as_one_step() {
        let mut doc = standard();
        // Contrast with a mask, and Grain: a chain of their own, the mask with them.
        let m = doc
            .apply(Command::AddMask {
                id: NodeId(2),
                kind: NodeKind::RadialMask,
            })
            .unwrap()
            .unwrap();
        let copied = doc.graph().extract(&[NodeId(3), NodeId(2), m]);
        let kinds: Vec<_> = copied.chain_order().iter().map(|n| n.kind).collect();
        assert_eq!(kinds, [NodeKind::Contrast, NodeKind::Grain]);
        assert!(copied.chain_order()[0].input.is_none());
        assert_eq!(copied.nodes().len(), 3, "the mask came along");
        copied.check().unwrap();
        // Pasted onto another edit after its end: new ids, one undo step.
        let mut other = standard();
        let end = other.graph().last();
        let pasted = other.graph().with_chain(end, &copied).unwrap();
        assert_eq!(pasted.nodes().len(), 4 + 3);
        other.replace("Paste".into(), pasted, None, None).unwrap();
        let kinds: Vec<_> = other.graph().chain_order().iter().map(|n| n.kind).collect();
        assert_eq!(kinds[4..], [NodeKind::Contrast, NodeKind::Grain]);
        assert_eq!(other.undo_label(), Some("Paste"));
        other.undo().unwrap();
        assert_eq!(other.graph().nodes().len(), 4);
        // In the middle: what came after reads the pasted chain's end.
        let mut third = standard();
        let pasted = third.graph().with_chain(Some(NodeId(1)), &copied).unwrap();
        let kinds: Vec<_> = pasted.chain_order().iter().map(|n| n.kind).collect();
        assert_eq!(
            kinds[..3],
            [NodeKind::Exposure, NodeKind::Contrast, NodeKind::Grain]
        );
        assert_eq!(kinds.len(), 6);
        third.replace("Paste".into(), pasted, None, None).unwrap();
    }

    #[test]
    fn a_whole_graph_pasted_in_the_middle_keeps_its_branches() {
        // Copied whole (every node selected): a branch from Exposure merged back, and one
        // from the photo itself.
        let mut doc = standard();
        let top = doc
            .apply(Command::CopyBranch { from: NodeId(2) })
            .unwrap()
            .unwrap();
        let end = doc.graph().column_end(top);
        doc.apply(Command::AddBlend {
            after: NodeId(4),
            second: end,
        })
        .unwrap();
        doc.apply(Command::StartBranch {
            from: None,
            kind: NodeKind::Vibrance,
            params: Params::default(),
        })
        .unwrap();
        let copied = doc.graph().as_ref().clone();
        // Into another edit after its Exposure (where its eye is): everything comes along, the
        // branch from the photo now from Exposure, and what followed reads the pasted end.
        let other = standard();
        let (pasted, last) = other.graph().pasted(Some(NodeId(1)), &copied).unwrap();
        assert_eq!(pasted.nodes().len(), 4 + copied.nodes().len());
        let last = last.unwrap();
        assert_eq!(pasted.node(last).unwrap().kind, NodeKind::Blend);
        assert_eq!(pasted.continuation(Some(last)).unwrap().id, NodeId(2));
        let from_photo: Vec<_> = pasted.branches(Some(NodeId(1))).map(|n| n.kind).collect();
        assert_eq!(from_photo, [NodeKind::Vibrance]);
        assert_eq!(pasted.branches(None).count(), 0);
        assert!(
            pasted
                .nodes()
                .iter()
                .any(|n| n.kind == NodeKind::Blend && n.second.is_some_and(|s| s.0 > 4))
        );
        // Onto an edit with no nodes: at the photo, as it was.
        let (onto_empty, _) = Graph::default().pasted(None, &copied).unwrap();
        assert_eq!(onto_empty.nodes().len(), copied.nodes().len());
        assert_eq!(onto_empty.branches(None).count(), 1);
    }

    #[test]
    fn presets_replace_the_graph_as_one_step() {
        use crate::presets;
        let mut doc = standard();
        assert_eq!(doc.preset(), None);
        let next = doc.graph().nodes().len() as u32 + 1;
        let (graph, view) = presets::build("Two ways", None, next).unwrap();
        doc.apply_preset("Two ways", graph.clone(), view).unwrap();
        assert_eq!(doc.preset(), Some("Two ways"));
        assert_eq!(doc.view(), view);
        assert!(doc.graph().same_as(&graph));
        assert_eq!(doc.undo_label(), Some("Preset: Two ways"));
        // Choosing it again changes nothing; after an edit, it puts the preset back.
        doc.apply_preset("Two ways", graph.clone(), view).unwrap();
        assert_eq!(doc.history().len(), 1);
        let id = view.unwrap();
        doc.apply(set(id.0, "top", 5.0.into())).unwrap();
        assert!(!doc.graph().same_as(&graph));
        doc.apply_preset("Two ways", graph.clone(), view).unwrap();
        assert!(doc.graph().same_as(&graph));
        assert_eq!(doc.history().len(), 3);
        // Undo brings the old graph and preset back; redo the new.
        while doc.undo().unwrap() {}
        assert_eq!(doc.preset(), None);
        assert_eq!(doc.graph().nodes().len(), 4);
        doc.redo().unwrap();
        assert_eq!(doc.preset(), Some("Two ways"));
        // Saved with the edit.
        let loaded = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!(loaded.preset(), Some("Two ways"));
        let made = Document::from_preset(graph, view, "Two ways");
        assert_eq!((made.preset(), made.view()), (Some("Two ways"), view));
        // A document from no preset saves none.
        let file: serde_json::Value = serde_json::from_str(&standard().to_json()).unwrap();
        assert!(file.get("preset").is_none());
    }

    #[test]
    fn a_measured_photo_puts_its_guess_right_without_an_undo_step() {
        use crate::presets::{self, Start};
        let (graph, view) = presets::build("develop", Some(Start::Guess), 1).unwrap();
        let k = NodeKind::Exposure;
        let id = graph.nodes().iter().find(|n| n.kind == k).unwrap().id;
        let ev = |d: &Document| d.graph().node(id).unwrap().params.float(k, "ev");
        let mut doc = Document::from_preset(graph, view, "develop");
        // Raised by half a stop before the photo is read.
        doc.apply(Command::SetParam {
            id,
            key: "ev".into(),
            value: (Start::Guess.ev() + 0.5).into(),
        })
        .unwrap();
        let revision = doc.revision();
        assert!(doc.measured(0.2) && doc.revision() > revision);
        assert_eq!((ev(&doc), doc.history().len()), (0.7, 1));
        // Undone: the photo's own start, not the guess.
        doc.undo().unwrap();
        assert_eq!(ev(&doc), 0.2);
        assert!(!doc.measured(1.0), "measured once");
    }
}
