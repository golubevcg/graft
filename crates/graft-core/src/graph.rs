//! The per-photo node graph.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::film;
use crate::node::{NodeKind, Params, Value};

/// Stable node identity, unique within a graph and saved with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeId(pub u32);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    #[serde(rename = "type")]
    pub kind: NodeKind,
    /// Version of the node's maths this edit was made with (see [`NodeSpec::version`]).
    ///
    /// [`NodeSpec::version`]: crate::NodeSpec::version
    pub version: u32,
    /// Disabled nodes are bypassed: their output is their input.
    pub enabled: bool,
    /// Upstream node; `None` means the photo itself. Mask nodes have none.
    pub input: Option<NodeId>,
    /// The masks limiting where this node applies (its mask input), combined as their union:
    /// each the bottom of a mask tree, which other nodes may share. A Merge's is its side
    /// input (at most one). Files from before several masks have one `mask`.
    #[serde(
        default,
        alias = "mask",
        deserialize_with = "one_or_many",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub masks: Vec<NodeId>,
    /// Blend's second image input: the end of a branch merged back in (`None`: not connected,
    /// and the Blend passes its input through).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second: Option<NodeId>,
    /// It starts a branch: a column of its own beside its input's column, rather than the next
    /// node of its input's column.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub branch: bool,
    pub params: Params,
    /// What a drawn mask (Bezier, Paint) looks like.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
    /// A mask's name ("Sky"), kept on the first node of its tree's main column (see
    /// [`Graph::mask_name`]); on an image node, the name the user gave it ("Sky darken"), shown
    /// before its type (`None`: its type alone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A Preset node's preset: a copy of its graph (only on Preset nodes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<Box<PresetLink>>,
}

/// A Preset node's preset: a copy of the preset's graph, run as one step on the node's input
/// (see [`Graph::expanded`]). Linked, it follows the preset: a newer version replaces the copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PresetLink {
    /// The preset's id (a built-in's, or one of the user's).
    pub id: String,
    /// Its name when copied (the node shows it).
    pub name: String,
    /// The preset's version when copied.
    pub version: u32,
    /// Whether it follows the preset; `false`: detached, a copy of this photo's own.
    #[serde(default = "yes")]
    pub linked: bool,
    /// The preset's graph (no Preset nodes in it: presets don't nest).
    #[serde(with = "graph_nodes")]
    pub graph: Graph,
}

fn yes() -> bool {
    true
}

/// A graph saved as its nodes.
mod graph_nodes {
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    use super::{Graph, Node};

    pub fn serialize<S: Serializer>(graph: &Graph, s: S) -> Result<S::Ok, S::Error> {
        graph.nodes.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Graph, D::Error> {
        let nodes = Vec::<Node>::deserialize(d)?;
        Graph::from_nodes(nodes).map_err(D::Error::custom)
    }
}

/// What a graph takes from the photo it runs on (see [`Graph::for_photo`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PhotoFacts {
    /// The file's name without its extension: `{filename}` in a Label.
    pub filename: String,
    /// The day it was taken, as written: `{date}` in a Label.
    pub date: String,
    /// A RAW file: scene light, until a Look or Film makes it a picture.
    pub raw: bool,
}

impl PhotoFacts {
    /// `text` with `{filename}` and `{date}` filled in. A separator left at an end by a fact
    /// the photo doesn't have goes with it.
    fn fill(&self, text: &str) -> String {
        let facts = [("{filename}", &self.filename), ("{date}", &self.date)];
        let mut out = text.to_string();
        let mut missing = false;
        for (token, fact) in facts {
            missing |= fact.is_empty() && out.contains(token);
            out = out.replace(token, fact);
        }
        match missing {
            true => out
                .trim_matches(|c: char| c.is_whitespace() || "·|-–—,/".contains(c))
                .to_string(),
            false => out,
        }
    }
}

/// Whether a Label's text has something of the photo's in it.
fn has_facts(n: &Node) -> bool {
    n.kind == NodeKind::Label
        && ["{filename}", "{date}"]
            .iter()
            .any(|t| n.params.text(n.kind, "text").contains(t))
}

impl PresetLink {
    /// Whether the preset makes a picture of scene light (a Look or Film in it).
    pub fn makes_display(&self) -> bool {
        self.graph.nodes.iter().any(Node::makes_display)
    }

    /// Whether the preset changes the image's size or frames it (Crop, Border, Label,
    /// Reformat, but those at rest): then it can't be mixed over its input, and its output is
    /// its own size.
    pub fn changes_geometry(&self) -> bool {
        self.graph.nodes.iter().any(|n| {
            n.enabled
                && !n.kind.is_neutral(&n.params)
                && matches!(
                    n.kind,
                    NodeKind::Crop | NodeKind::Border | NodeKind::Label | NodeKind::Reformat
                )
        })
    }
}

impl Node {
    /// Whether it is a Film with no film in it (Stock: None).
    pub fn no_film(&self) -> bool {
        self.kind == NodeKind::Film && self.params.choice(self.kind, "stock") == film::NO_FILM
    }

    /// Whether it gives scene light the standard curve: a Look, or a Film with no film in it
    /// that reads scene light. A film after it takes that curve back first.
    pub fn standard_curve(&self) -> bool {
        self.enabled
            && (self.kind == NodeKind::Look
                || self.no_film() && self.params.choice(self.kind, "input") == "scene")
    }

    /// Whether it maps scene light to the display (Look, Film, or a preset with one): what
    /// comes after it is a picture, as a JPEG is.
    pub fn makes_display(&self) -> bool {
        self.enabled
            && match self.kind {
                NodeKind::Look => true,
                NodeKind::Film => !self.no_film() || self.standard_curve(),
                NodeKind::Preset => self.preset.as_ref().is_some_and(|l| l.makes_display()),
                _ => false,
            }
    }

    /// Size of this node's output for an input of `input` pixels (a Preset node's: its
    /// preset's, if that frames the image).
    pub fn output_size(&self, input: (u32, u32)) -> (u32, u32) {
        match &self.preset {
            Some(link) if self.kind == NodeKind::Preset => {
                if link.changes_geometry() {
                    link.graph.output_size(link.graph.last(), input)
                } else {
                    input
                }
            }
            _ => self.kind.output_size(&self.params, input),
        }
    }

    /// How this node moves pixels (see [`NodeKind::geometry`]); a Preset node: as its
    /// preset's nodes do, one after another.
    pub fn geometry(&self, input: (u32, u32)) -> Option<crate::Affine> {
        match &self.preset {
            Some(link) if self.kind == NodeKind::Preset => link
                .changes_geometry()
                .then(|| link.graph.geometry_to(link.graph.last(), input)),
            _ => self.kind.geometry(&self.params, input),
        }
    }
}

/// `masks` as saved: a list, or one id (files from before several masks).
fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<NodeId>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(NodeId),
        Many(Vec<NodeId>),
    }
    Ok(match Option::<OneOrMany>::deserialize(d)? {
        None => Vec::new(),
        Some(OneOrMany::One(id)) => vec![id],
        Some(OneOrMany::Many(ids)) => ids,
    })
}

/// Geometry drawn on the photo for the Bezier and Paint masks, in fractions of the masked
/// node's image (0..1 across, 0..1 down), so it holds at every resolution.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// A closed path of cubic Bézier segments through the points, in order.
    Bezier(Vec<BezierPoint>),
    /// Brush strokes, painted (or erased) in order.
    Paint(Vec<Stroke>),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BezierPoint {
    pub at: [f32; 2],
    /// The handles, relative to `at` (zero: a corner).
    #[serde(default)]
    pub before: [f32; 2],
    #[serde(default)]
    pub after: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub points: Vec<[f32; 2]>,
    /// Brush radius as a fraction of the image's short side; hardness and opacity 0..1.
    pub radius: f32,
    pub hardness: f32,
    pub opacity: f32,
    #[serde(default)]
    pub erase: bool,
}

impl Shape {
    /// The empty shape of a drawn mask kind.
    pub fn empty(kind: NodeKind) -> Option<Shape> {
        match kind {
            NodeKind::BezierMask => Some(Shape::Bezier(Vec::new())),
            NodeKind::PaintMask => Some(Shape::Paint(Vec::new())),
            _ => None,
        }
    }

    /// Whether it is the kind of shape `kind` draws.
    pub fn fits(&self, kind: NodeKind) -> bool {
        matches!(
            (self, kind),
            (Shape::Bezier(_), NodeKind::BezierMask) | (Shape::Paint(_), NodeKind::PaintMask)
        )
    }
}

/// A directed acyclic graph of nodes fed by the photo.
///
/// Each node has one input (the photo or another node) and sits in a **column**: the main
/// column starts at the photo, and a node read by several is a fork, each of its other readers
/// starting a **branch** (`Node::branch`), a column of its own. Every node (and the photo) has
/// at most one next node in its column. A branch can be merged back by a Blend, whose `second`
/// input reads the branch's end. `nodes` is kept in column order (each column top to bottom,
/// then its branches) so saved files read top to bottom.
///
/// A node can also have masks: mask nodes ([`NodeKind::is_mask`]) feeding its mask input,
/// combined as their union. Mask nodes stay outside the chain. A mask is a small tree: a
/// column of mask nodes read top to bottom, starting with a mask that makes one (a gradient, a
/// drawn shape…; no input), each one below reading the one above (`input`): Mask Filters, and
/// Merges, whose `masks` is a second column beside them (one without Merges). Inside a tree
/// every mask node feeds exactly one mask node; a tree's bottom (its **root**) is used by one
/// or more image nodes (a shared mask), and has a name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    nodes: Vec<Node>,
}

#[derive(Debug, PartialEq)]
pub enum GraphError {
    DuplicateId(NodeId),
    MissingInput {
        node: NodeId,
        input: NodeId,
    },
    Cycle(NodeId),
    UnknownNode(NodeId),
    /// The file was saved by a newer Graft whose maths this build doesn't have.
    NewerVersion {
        node: NodeId,
        kind: NodeKind,
        version: u32,
    },
    Params {
        node: NodeId,
        message: String,
    },
    /// A mask that isn't a mask node, feeds a node that can't take one or more than one node,
    /// or a mask node inside the chain.
    BadMask(NodeId),
    /// Two next nodes in one column, or a second input on anything but a Blend (or reading a
    /// mask).
    BadBranch(NodeId),
    /// A preset on anything but a Preset node, or a Preset node inside a preset.
    BadPreset(NodeId),
}

impl std::fmt::Display for GraphError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GraphError::DuplicateId(id) => write!(f, "node id {} is used twice", id.0),
            GraphError::MissingInput { node, input } => {
                write!(f, "node {} reads from missing node {}", node.0, input.0)
            }
            GraphError::Cycle(id) => write!(f, "node {} is part of a cycle", id.0),
            GraphError::UnknownNode(id) => write!(f, "no node {}", id.0),
            GraphError::NewerVersion {
                node,
                kind,
                version,
            } => write!(
                f,
                "node {} is {kind:?} version {version}, newer than this build supports ({})",
                node.0,
                kind.spec().version
            ),
            GraphError::Params { node, message } => write!(f, "node {}: {message}", node.0),
            GraphError::BadMask(id) => write!(f, "node {}: misplaced mask", id.0),
            GraphError::BadBranch(id) => write!(f, "node {}: misplaced branch", id.0),
            GraphError::BadPreset(id) => write!(f, "node {}: misplaced preset", id.0),
        }
    }
}

impl std::error::Error for GraphError {}

/// What a mask of `kind` is called until it is named, short ("Grad 1", "Paint 2").
pub fn mask_label(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::LinearMask => "Grad",
        NodeKind::RadialMask => "Radial",
        NodeKind::LuminanceMask => "Luma",
        NodeKind::ColourRangeMask => "Colour",
        NodeKind::BezierMask => "Shape",
        NodeKind::PaintMask => "Paint",
        _ => "Mask",
    }
}

/// First id of the nodes a Preset node is expanded into: far above any graph's own.
const EXPANDED_IDS: u32 = 0x4000_0000;
/// Most nodes in one Preset node's expansion.
const EXPANDED_SPAN: u32 = 0x1000;

/// Preset node `node` as a Blend with nothing merged in: its input, passed on.
fn pass_through(node: &Node) -> Node {
    Node {
        kind: NodeKind::Blend,
        version: NodeKind::Blend.spec().version,
        enabled: false,
        masks: Vec::new(),
        second: None,
        params: Params::defaults(NodeKind::Blend),
        preset: None,
        ..node.clone()
    }
}

/// Preset node `node`'s nodes in the graph the renderer runs (see [`Graph::expanded`]):
/// `None` if it passes its input on.
fn expand_preset(node: &Node) -> Option<Vec<Node>> {
    let link = node.preset.as_ref()?;
    let geometry = link.changes_geometry();
    let mix = node.params.float(NodeKind::Preset, "mix");
    if !node.enabled || (!geometry && mix <= 0.0) || link.graph.nodes.is_empty() {
        return None;
    }
    if link.graph.nodes.len() as u32 >= EXPANDED_SPAN {
        return None;
    }
    let base = node
        .id
        .0
        .checked_mul(EXPANDED_SPAN)?
        .checked_add(EXPANDED_IDS)?;
    let sub = link.graph.renumbered(base);
    let end = sub.last()?;
    let mut out = Vec::with_capacity(sub.nodes.len() + 1);
    let main_top = sub.continuation(None).map(|n| n.id);
    for mut n in sub.nodes {
        if n.kind == NodeKind::Preset {
            return None; // Presets don't nest.
        }
        if n.input.is_none() && !n.kind.is_mask() {
            n.input = node.input;
            if Some(n.id) == main_top {
                // Framing: it continues the node's column (or starts its branch); mixed: a
                // branch, merged back by the Blend.
                n.branch = if geometry { node.branch } else { true };
            }
        }
        if geometry && n.id == end {
            n.id = node.id;
        }
        out.push(n);
    }
    if !geometry {
        let mut params = Params::defaults(NodeKind::Blend);
        params.insert("mix".into(), mix.into());
        out.push(Node {
            id: node.id,
            kind: NodeKind::Blend,
            version: NodeKind::Blend.spec().version,
            enabled: true,
            input: node.input,
            masks: node.masks.clone(),
            second: Some(end),
            branch: node.branch,
            params,
            shape: None,
            name: node.name.clone(),
            preset: None,
        });
    }
    Some(out)
}

impl Graph {
    /// A chain `photo → nodes[0] → nodes[1] → …`; settings not given take their defaults.
    pub fn chain(nodes: &[(NodeKind, Params)]) -> Result<Self, GraphError> {
        let mut graph = Graph::default();
        let mut input = None;
        for (kind, params) in nodes {
            let id = graph.next_id();
            graph.nodes.push(Node {
                id,
                kind: *kind,
                version: kind.spec().version,
                enabled: true,
                input,
                masks: Vec::new(),
                second: None,
                branch: false,
                params: params.clone(),
                shape: None,
                name: None,
                preset: None,
            });
            input = Some(id);
        }
        graph.validated()
    }

    /// Checks structure and versions and completes every node's settings.
    pub fn from_nodes(nodes: Vec<Node>) -> Result<Self, GraphError> {
        Graph { nodes }.validated()
    }

    fn validated(mut self) -> Result<Self, GraphError> {
        self.check()?;
        for node in &mut self.nodes {
            if node.version > node.kind.spec().version || node.version == 0 {
                return Err(GraphError::NewerVersion {
                    node: node.id,
                    kind: node.kind,
                    version: node.version,
                });
            }
            // Saved by an older version: in today's terms (it renders the same).
            if node.version < node.kind.spec().version {
                node.params = node
                    .kind
                    .upgrade(node.version, &node.params)
                    .map_err(|message| GraphError::Params {
                        node: node.id,
                        message,
                    })?;
                node.version = node.kind.spec().version;
            }
            node.params =
                node.params
                    .complete(node.kind)
                    .map_err(|message| GraphError::Params {
                        node: node.id,
                        message,
                    })?;
        }
        self.name_masks();
        Ok(self)
    }

    /// Checks the structure: ids, inputs, masks, columns and branches, and that nothing reads
    /// itself (through inputs or a Blend's second input).
    pub(crate) fn check(&self) -> Result<(), GraphError> {
        let mut ids = HashSet::new();
        for node in &self.nodes {
            if !ids.insert(node.id) {
                return Err(GraphError::DuplicateId(node.id));
            }
        }
        for node in &self.nodes {
            for input in [node.input, node.second].into_iter().flatten() {
                if !ids.contains(&input) {
                    return Err(GraphError::MissingInput {
                        node: node.id,
                        input,
                    });
                }
            }
        }
        self.check_masks()?;
        self.check_branches()?;
        // A preset only on a Preset node, and none inside a preset.
        for node in &self.nodes {
            let bad = match &node.preset {
                Some(link) => {
                    node.kind != NodeKind::Preset
                        || link.graph.nodes.iter().any(|n| n.kind == NodeKind::Preset)
                }
                None => false,
            };
            if bad {
                return Err(GraphError::BadPreset(node.id));
            }
        }
        // Every node must reach the photo within `len` steps.
        for node in &self.nodes {
            let mut steps = 0;
            let mut at = node.input;
            while let Some(id) = at {
                steps += 1;
                if steps > self.nodes.len() {
                    return Err(GraphError::Cycle(node.id));
                }
                at = self.node(id).and_then(|n| n.input);
            }
        }
        self.topo_order().map_err(GraphError::Cycle)?;
        Ok(())
    }

    /// One next node per column (and for the photo); second inputs only on Blends, reading
    /// images; masks never branch.
    fn check_branches(&self) -> Result<(), GraphError> {
        let mut continued = HashSet::new();
        for node in &self.nodes {
            let bad = if node.kind.is_mask() {
                node.branch || node.second.is_some()
            } else {
                node.second.is_some() && !node.kind.joins()
                    || node
                        .second
                        .and_then(|s| self.node(s))
                        .is_some_and(|s| s.kind.is_mask())
                    || !node.branch && !continued.insert(node.input)
            };
            if bad {
                return Err(GraphError::BadBranch(node.id));
            }
        }
        Ok(())
    }

    /// The image nodes in an order where each comes after its inputs (its input, and a
    /// Blend's second). `Err`: a node in a cycle.
    pub fn topo_order(&self) -> Result<Vec<NodeId>, NodeId> {
        let image: Vec<&Node> = self.nodes.iter().filter(|n| !n.kind.is_mask()).collect();
        let mut done: HashSet<NodeId> = HashSet::new();
        let mut out = Vec::with_capacity(image.len());
        while out.len() < image.len() {
            let before = out.len();
            for n in &image {
                let ready = [n.input, n.second]
                    .into_iter()
                    .flatten()
                    .all(|d| done.contains(&d));
                if ready && !done.contains(&n.id) {
                    done.insert(n.id);
                    out.push(n.id);
                }
            }
            if out.len() == before {
                let stuck = image.iter().find(|n| !done.contains(&n.id));
                return Err(stuck.map_or(NodeId(0), |n| n.id));
            }
        }
        Ok(out)
    }

    /// Each mask node inside a tree feeds exactly one mask node (the one below it, or the
    /// Merge it is the side of); a tree's root feeds one or more nodes that can take a mask,
    /// and no mask node. Masks that make one have no input, the others one mask above them; a
    /// Merge has at most one side, a column without Merges; chain nodes never read from masks.
    fn check_masks(&self) -> Result<(), GraphError> {
        let mut used = HashSet::new();
        let mut roots = HashSet::new();
        for node in &self.nodes {
            let merge = node.kind == NodeKind::MaskMerge;
            if !node.masks.is_empty() && !node.kind.maskable() || merge && node.masks.len() > 1 {
                return Err(GraphError::BadMask(node.id));
            }
            let mut own = HashSet::new();
            for &m in &node.masks {
                let Some(mask) = self.node(m) else {
                    return Err(GraphError::MissingInput {
                        node: node.id,
                        input: m,
                    });
                };
                let fresh = if merge {
                    used.insert(m)
                } else {
                    roots.insert(m);
                    own.insert(m)
                };
                if !mask.kind.is_mask() || !fresh {
                    return Err(GraphError::BadMask(node.id));
                }
                if merge
                    && self
                        .mask_column(m)
                        .iter()
                        .any(|n| n.kind == NodeKind::MaskMerge)
                {
                    return Err(GraphError::BadMask(node.id));
                }
            }
            // A drawn mask has its kind of shape; nothing else has one.
            let shape_ok = match &node.shape {
                Some(shape) => shape.fits(node.kind),
                None => !node.kind.is_drawn(),
            };
            if !shape_ok {
                return Err(GraphError::BadMask(node.id));
            }
            let reads_mask = node
                .input
                .and_then(|i| self.node(i))
                .is_some_and(|n| n.kind.is_mask());
            if node.kind.is_mask() {
                // A mask's input is the mask above it, used by nothing else.
                if node.kind.is_mask_source() != node.input.is_none()
                    || node.input.is_some() && (!reads_mask || !used.insert(node.input.unwrap()))
                {
                    return Err(GraphError::BadMask(node.id));
                }
            } else if reads_mask {
                return Err(GraphError::BadMask(node.id));
            }
        }
        for node in self.nodes.iter().filter(|n| n.kind.is_mask()) {
            let (read, root) = (used.contains(&node.id), roots.contains(&node.id));
            if read == root || self.mask_target(node.id).is_none() {
                return Err(GraphError::BadMask(node.id));
            }
        }
        Ok(())
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// The first mask limiting `id` (the root of its tree), if any.
    pub fn mask_of(&self, id: NodeId) -> Option<&Node> {
        self.node(id)?.masks.first().and_then(|m| self.node(*m))
    }

    /// The masks limiting `id` (their roots), in its order.
    pub fn masks_of(&self, id: NodeId) -> Vec<&Node> {
        self.node(id).map_or_else(Vec::new, |n| {
            n.masks.iter().filter_map(|m| self.node(*m)).collect()
        })
    }

    /// The image nodes using the mask whose root is `root`, in file order.
    pub fn mask_users(&self, root: NodeId) -> Vec<&Node> {
        self.nodes
            .iter()
            .filter(|n| !n.kind.is_mask() && n.masks.contains(&root))
            .collect()
    }

    /// Every mask of the graph (their roots), in file order.
    pub fn mask_roots(&self) -> Vec<NodeId> {
        let roots: HashSet<NodeId> = self
            .nodes
            .iter()
            .filter(|n| !n.kind.is_mask())
            .flat_map(|n| n.masks.iter().copied())
            .collect();
        self.nodes
            .iter()
            .filter(|n| roots.contains(&n.id))
            .map(|n| n.id)
            .collect()
    }

    /// The root of the mask tree mask node `mask` is in: down its column, from a Merge's side
    /// to the Merge, and so on.
    pub fn mask_root(&self, mask: NodeId) -> NodeId {
        let mut at = mask;
        for _ in 0..=self.nodes.len() {
            at = self.mask_column_bottom(at);
            match self.mask_reader(at) {
                Some(merge) => at = merge.id,
                None => break,
            }
        }
        at
    }

    /// The node mask node `mask` limits: the first node using its tree (the one a shared
    /// mask is shown and drawn on).
    pub fn mask_target(&self, mask: NodeId) -> Option<&Node> {
        self.mask_users(self.mask_root(mask)).into_iter().next()
    }

    /// The mask node reading mask node `mask`: the one below it, or the Merge it is the side
    /// of (`None`: a tree's root, or not a mask).
    pub fn mask_reader(&self, mask: NodeId) -> Option<&Node> {
        self.nodes.iter().find(|n| {
            n.kind.is_mask()
                && (n.input == Some(mask)
                    || n.kind == NodeKind::MaskMerge && n.masks.contains(&mask))
        })
    }

    /// The name of the mask whose root is `root` (on its main column's first node), or its
    /// kind's when it has none.
    pub fn mask_name(&self, root: NodeId) -> String {
        let top = self.mask_column(root).first().copied();
        match top {
            Some(Node {
                name: Some(name), ..
            }) => name.clone(),
            Some(n) => mask_label(n.kind).to_string(),
            None => String::new(),
        }
    }

    /// A name for a new mask of `kind` no other has: "Paint 1", "Grad 2"….
    pub fn fresh_mask_name(&self, kind: NodeKind) -> String {
        let taken: HashSet<String> = self
            .mask_roots()
            .into_iter()
            .map(|r| self.mask_name(r))
            .collect();
        let label = mask_label(kind);
        (1..)
            .map(|i| format!("{label} {i}"))
            .find(|n| !taken.contains(n))
            .unwrap_or_default()
    }

    /// `base` made unique among the masks' names: `base`, else numbered on ("Sky 2",
    /// "Paint 1" → "Paint 2").
    fn unique_mask_name(&self, base: &str) -> String {
        let taken: HashSet<String> = self
            .mask_roots()
            .into_iter()
            .map(|r| self.mask_name(r))
            .collect();
        if !taken.contains(base) {
            return base.to_string();
        }
        let stem = match base.rsplit_once(' ') {
            Some((stem, n)) if n.parse::<u32>().is_ok() => stem,
            _ => base,
        };
        (2..)
            .map(|i| format!("{stem} {i}"))
            .find(|n| !taken.contains(n))
            .unwrap_or_default()
    }

    /// Names every mask that has none (files from before names).
    fn name_masks(&mut self) {
        for root in self.mask_roots() {
            let Some(top) = self
                .mask_column(root)
                .first()
                .map(|n| (n.id, n.name.is_none()))
            else {
                continue;
            };
            if top.1 {
                let kind = self.node(top.0).map_or(NodeKind::LinearMask, |n| n.kind);
                let name = self.fresh_mask_name(kind);
                if let Some(n) = self.node_mut(top.0) {
                    n.name = Some(name);
                }
            }
        }
    }

    /// The column of mask nodes ending at `bottom`, top to bottom (following `input`).
    pub fn mask_column(&self, bottom: NodeId) -> Vec<&Node> {
        let mut out = Vec::new();
        let mut at = Some(bottom);
        while let Some(node) = at.and_then(|id| self.node(id)) {
            if out.len() > self.nodes.len() {
                break;
            }
            out.push(node);
            at = node.input;
        }
        out.reverse();
        out
    }

    /// Every mask node of the tree ending at `bottom`, in file order: each column top to
    /// bottom, a Merge's side column just before it.
    pub fn mask_subtree(&self, bottom: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        for node in self.mask_column(bottom) {
            if node.kind == NodeKind::MaskMerge
                && let Some(&side) = node.masks.first()
                && side != node.id
                && out.len() <= self.nodes.len()
            {
                out.extend(self.mask_subtree(side));
            }
            out.push(node.id);
        }
        out
    }

    /// The bottom of the column mask node `mask` is in: a tree's root, or a Merge's side.
    pub fn mask_column_bottom(&self, mask: NodeId) -> NodeId {
        let mut at = mask;
        for _ in 0..=self.nodes.len() {
            match self.mask_reader(at) {
                Some(c) if c.input == Some(at) => at = c.id,
                _ => break,
            }
        }
        at
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub(crate) fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    pub(crate) fn nodes_mut(&mut self) -> impl Iterator<Item = &mut Node> {
        self.nodes.iter_mut()
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.node(id).is_some()
    }

    /// Nodes reading from `input` (`None` = the photo): the next in its column and the
    /// branches; mask nodes aren't anyone's children.
    pub fn children(&self, input: Option<NodeId>) -> impl Iterator<Item = &Node> {
        self.nodes
            .iter()
            .filter(move |n| n.input == input && !n.kind.is_mask())
    }

    /// The node after `of` in its column (`None`: the photo's, the main column's first).
    pub fn continuation(&self, of: Option<NodeId>) -> Option<&Node> {
        self.children(of).find(|n| !n.branch)
    }

    /// The branches starting at `of` (`None`: at the photo), left to right.
    pub fn branches(&self, of: Option<NodeId>) -> impl Iterator<Item = &Node> {
        self.children(of).filter(|n| n.branch)
    }

    /// The Blends (and Switches) reading `id` as their second input.
    pub fn blends_of(&self, id: NodeId) -> impl Iterator<Item = &Node> {
        self.nodes.iter().filter(move |n| n.second == Some(id))
    }

    /// The main column, from the photo down.
    pub fn chain_order(&self) -> Vec<&Node> {
        self.column_below(None)
    }

    /// The nodes after `from` in its column, to the column's end (`None`: the main column).
    pub fn column_below(&self, from: Option<NodeId>) -> Vec<&Node> {
        let mut out: Vec<&Node> = Vec::new();
        let mut at = from;
        while let Some(next) = self.continuation(at) {
            if out.len() > self.nodes.len() {
                break;
            }
            out.push(next);
            at = Some(next.id);
        }
        out
    }

    /// The first node of the column image node `id` is in.
    pub fn column_top(&self, id: NodeId) -> NodeId {
        let mut at = id;
        for _ in 0..=self.nodes.len() {
            match self.node(at) {
                Some(n) if !n.branch && !n.kind.is_mask() => match n.input {
                    Some(input) => at = input,
                    None => break,
                },
                _ => break,
            }
        }
        at
    }

    /// The column image node `id` is in, top to bottom.
    pub fn column(&self, id: NodeId) -> Vec<&Node> {
        let top = self.column_top(id);
        let mut out: Vec<&Node> = self.node(top).into_iter().collect();
        out.extend(self.column_below(Some(top)));
        out
    }

    /// The last node of the column `id` is in, from `id` down.
    pub fn column_end(&self, id: NodeId) -> NodeId {
        self.column_below(Some(id)).last().map_or(id, |n| n.id)
    }

    /// Last node of the main column, or `None` if the graph is empty.
    pub fn last(&self) -> Option<NodeId> {
        self.chain_order().last().map(|n| n.id)
    }

    /// Where the image at `view` ends up: down its column, through the Blend that merges that
    /// column back, down the Blend's column, and so on (from a mask: from its node; from the
    /// photo: the main column's end). What an export renders.
    pub fn output_end(&self, view: Option<NodeId>) -> Option<NodeId> {
        let Some(mut at) = view else {
            return self.last();
        };
        if self.node(at)?.kind.is_mask() {
            at = self.mask_target(at)?.id;
        }
        for _ in 0..=self.nodes.len() {
            let end = self.column_end(at);
            match self.blends_of(end).next() {
                Some(blend) if blend.id != end => at = blend.id,
                _ => return Some(end),
            }
        }
        Some(at)
    }

    /// Nodes from the photo to `view` inclusive, in processing order (disabled ones included).
    /// `None` is the photo itself (empty path). For a mask node, the path to the image its node
    /// reads (which the mask is shown on). Panics if `view` is not in the graph.
    pub fn path_to(&self, view: Option<NodeId>) -> Vec<&Node> {
        let mut path = Vec::new();
        let mut at = view;
        if let Some(id) = view
            && self.node(id).is_some_and(|n| n.kind.is_mask())
        {
            at = self.mask_target(id).and_then(|t| t.input);
        }
        while let Some(id) = at {
            let node = self
                .node(id)
                .unwrap_or_else(|| panic!("node {} not in graph", id.0));
            path.push(node);
            at = node.input;
        }
        path.reverse();
        path
    }

    /// Output size at `view` for a photo of `source` pixels.
    pub fn output_size(&self, view: Option<NodeId>, source: (u32, u32)) -> (u32, u32) {
        self.path_to(view)
            .iter()
            .filter(|n| n.enabled)
            .fold(source, |size, n| n.output_size(size))
    }

    pub(crate) fn next_id(&self) -> NodeId {
        NodeId(self.nodes.iter().map(|n| n.id.0 + 1).max().unwrap_or(1))
    }

    /// A new node of `kind` with `params` (complete them first), not yet in the graph.
    pub(crate) fn fresh(&self, kind: NodeKind, params: Params) -> Node {
        Node {
            id: self.next_id(),
            kind,
            version: kind.spec().version,
            enabled: true,
            input: None,
            masks: Vec::new(),
            second: None,
            branch: false,
            params,
            shape: Shape::empty(kind),
            name: None,
            preset: None,
        }
    }

    /// Puts `nodes` in column order: each column top to bottom (each node followed by its mask
    /// tree), then the branches of its nodes, in their order; anything else after.
    pub(crate) fn normalize_order(&mut self) {
        let mut order: Vec<NodeId> = Vec::with_capacity(self.nodes.len());
        let mut seen = HashSet::new();
        let tops: Vec<NodeId> = self
            .continuation(None)
            .into_iter()
            .chain(self.branches(None))
            .map(|n| n.id)
            .collect();
        for top in tops {
            self.visit_column(top, &mut order, &mut seen);
        }
        let mut index: HashMap<NodeId, usize> = HashMap::new();
        for (i, id) in order.iter().enumerate() {
            index.entry(*id).or_insert(i);
        }
        // Stable: anything not reached keeps its place after the rest.
        self.nodes
            .sort_by_key(|n| index.get(&n.id).copied().unwrap_or(usize::MAX));
    }

    /// The Border whose image node `id` reads, through nodes that keep the size (a Label in
    /// the border's band): `None` past a Crop or Reformat, or without one.
    pub fn border_before(&self, id: NodeId) -> Option<&Node> {
        let mut at = self.node(id)?.input;
        while let Some(node) = at.and_then(|i| self.node(i)) {
            if node.enabled {
                match node.kind {
                    NodeKind::Border => return Some(node),
                    NodeKind::Crop | NodeKind::Reformat => return None,
                    _ => {}
                }
            }
            at = node.input;
        }
        None
    }

    /// The image nodes `ids` (in this graph's column order) as a chain of their own, each
    /// reading the one before, the first the photo, with their masks: what copying or saving
    /// selected nodes keeps. Branch and merge structure is not kept.
    pub fn extract(&self, ids: &[NodeId]) -> Graph {
        let mut order: Vec<NodeId> = Vec::new();
        let mut seen = HashSet::new();
        let tops: Vec<NodeId> = self
            .continuation(None)
            .into_iter()
            .chain(self.branches(None))
            .map(|n| n.id)
            .collect();
        for top in tops {
            self.visit_column(top, &mut order, &mut seen);
        }
        let wanted: HashSet<NodeId> = ids.iter().copied().collect();
        let mut nodes: Vec<Node> = Vec::new();
        let mut masks = HashSet::new();
        let mut previous = None;
        for id in order {
            let Some(node) = self
                .node(id)
                .filter(|n| wanted.contains(&n.id) && !n.kind.is_mask())
            else {
                continue;
            };
            let mut copy = node.clone();
            copy.input = previous;
            copy.branch = false;
            copy.second = None;
            // A mask shared with nodes left behind comes along once.
            for &m in &node.masks {
                nodes.extend(
                    self.mask_subtree(m)
                        .iter()
                        .filter(|i| masks.insert(**i))
                        .filter_map(|i| self.node(*i))
                        .cloned(),
                );
            }
            previous = Some(copy.id);
            nodes.push(copy);
        }
        let mut out = Graph { nodes };
        out.normalize_order();
        out
    }

    /// The same graph with its node ids from `first` on (in its order).
    pub fn renumbered(&self, first: u32) -> Graph {
        let map: HashMap<NodeId, NodeId> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id, NodeId(first + i as u32)))
            .collect();
        let id = |i: Option<NodeId>| i.and_then(|i| map.get(&i).copied());
        Graph {
            nodes: self
                .nodes
                .iter()
                .map(|n| Node {
                    id: map[&n.id],
                    input: id(n.input),
                    masks: n.masks.iter().filter_map(|m| map.get(m).copied()).collect(),
                    second: id(n.second),
                    ..n.clone()
                })
                .collect(),
        }
    }

    /// This graph with `chain`'s main column (and its masks) inserted after `after` (`None`:
    /// at the photo), what read `after` reading the chain's last node; new ids.
    pub fn with_chain(&self, after: Option<NodeId>, chain: &Graph) -> Result<Graph, GraphError> {
        self.pasted(after, chain).map(|(graph, _)| graph)
    }

    /// `with_chain`, for a whole copied graph too: its branches (and their merges) come along,
    /// those from its photo starting at `after`. Also the id its main column's last node got
    /// (where the image now comes out; `None` if it had none).
    pub fn pasted(
        &self,
        after: Option<NodeId>,
        chain: &Graph,
    ) -> Result<(Graph, Option<NodeId>), GraphError> {
        let chain = chain.renumbered(self.next_id().0);
        let column: Vec<NodeId> = chain.chain_order().iter().map(|n| n.id).collect();
        let (Some(&first), Some(&last)) = (column.first(), column.last()) else {
            return Ok((self.clone(), None));
        };
        let mut out = self.clone();
        if let Some(next) = out.continuation(after).map(|n| n.id)
            && let Some(n) = out.node_mut(next)
        {
            n.input = Some(last);
        }
        for mut node in chain.nodes {
            if node.id == first || (node.branch && node.input.is_none() && !node.kind.is_mask()) {
                node.input = after;
            }
            out.nodes.push(node);
        }
        out.normalize_order();
        out.check()?;
        Ok((out, Some(last)))
    }

    /// A copy with only the nodes that move pixels or change the size on (Lens, Crop,
    /// Transform, Border, Reformat): the photo before its edit, framed as after it (the split
    /// compare's "before", which lines up with the edit).
    pub fn geometry_only(&self) -> Graph {
        let mut out = self.clone();
        for n in out.nodes.iter_mut() {
            let keeps = matches!(
                n.kind,
                NodeKind::Lens
                    | NodeKind::Crop
                    | NodeKind::Transform
                    | NodeKind::Border
                    | NodeKind::Reformat
            );
            if n.kind == NodeKind::Preset
                && let Some(link) = n.preset.as_mut().filter(|l| l.changes_geometry())
            {
                link.graph = link.graph.geometry_only();
                continue;
            }
            if !keeps && !n.kind.is_mask() {
                n.enabled = false;
            }
        }
        out
    }

    /// A copy without the nodes `gone` picks (image nodes), and what `view` becomes: the input
    /// of one that went.
    pub(crate) fn without(
        &self,
        view: Option<NodeId>,
        gone: impl Fn(&Node) -> bool,
    ) -> (Graph, Option<NodeId>) {
        let (mut out, mut view) = (self.clone(), view);
        while let Some(id) = out.nodes.iter().find(|n| gone(n)).map(|n| n.id) {
            let node = out.remove(id);
            if view == Some(id) {
                view = node.and_then(|n| n.input);
            }
        }
        (out, view)
    }

    /// The last standard curve ([`Node::standard_curve`]: a Look, or a Film set to None)
    /// further down the column than `after` (`None`: than the photo), if any.
    pub fn look_after(&self, after: Option<NodeId>) -> Option<NodeId> {
        let (mut at, mut look) = (after, None);
        while let Some(node) = self.continuation(at) {
            if node.standard_curve() {
                look = Some(node.id);
            }
            at = Some(node.id);
        }
        look
    }

    /// Whether what reaches node `id` (`display`: the photo itself) is a picture rather than
    /// scene light: something on its way there maps it to the display.
    pub fn display_before(&self, id: NodeId, display: bool) -> bool {
        let mut at = self.node(id).and_then(|n| n.input);
        while let Some(node) = at.and_then(|i| self.node(i)) {
            if node.makes_display() {
                return true;
            }
            at = node.input;
        }
        display
    }

    /// Tells every Film what it reads: scene light, or a picture whose curve it takes back
    /// first (`display`: the photo is one). A preset doesn't know its photo, nor does an edit
    /// pasted from another.
    pub fn set_film_inputs(&mut self, display: bool) {
        // Top to bottom: whether a Film set to None makes a picture is for what it reads.
        let order = (self.nodes.iter().filter(|n| n.kind == NodeKind::Film)).map(|n| n.id);
        for id in order.collect::<Vec<_>>() {
            let input = match self.display_before(id, display) {
                true => "display",
                false => "scene",
            };
            if let Some(n) = self.node_mut(id) {
                n.params.insert("input".into(), input.into());
            }
        }
    }

    /// The graph as it runs on a photo: `{filename}` and `{date}` filled in in its Labels, and
    /// its Films, those inside its Preset nodes too, told whether they read scene light or a
    /// picture (there: the photo, and the chain before them). The edit keeps what it says.
    /// Borrowed when nothing depends on the photo.
    pub fn for_photo(&self, photo: &PhotoFacts) -> Cow<'_, Graph> {
        let depends = |n: &Node| {
            has_facts(n)
                || n.kind == NodeKind::Film
                || n.preset.as_ref().is_some_and(|l| {
                    l.graph
                        .nodes
                        .iter()
                        .any(|n| has_facts(n) || n.kind == NodeKind::Film)
                })
        };
        if !self.nodes.iter().any(depends) {
            return Cow::Borrowed(self);
        }
        let fill = |n: &mut Node| {
            if has_facts(n) {
                let text = photo.fill(n.params.text(n.kind, "text"));
                n.params.insert("text".into(), Value::Text(text));
            }
        };
        let mut out = self.clone();
        out.set_film_inputs(!photo.raw);
        let reads: Vec<bool> = (out.nodes.iter())
            .map(|n| out.display_before(n.id, !photo.raw))
            .collect();
        for (n, display) in out.nodes.iter_mut().zip(reads) {
            fill(n);
            if let Some(link) = &mut n.preset {
                link.graph.nodes.iter_mut().for_each(fill);
                link.graph.set_film_inputs(display);
            }
        }
        Cow::Owned(out)
    }

    /// The graph the renderer runs: each Preset node replaced by its preset's nodes (new ids,
    /// the same for the same node every time, so their outputs stay cached) reading the node's
    /// input, then a Blend with the node's id, Mix and masks over the input (a preset that
    /// frames the image has no Mix: its last node takes the node's id instead). A Preset node
    /// that is off, at Mix 0, or empty passes its input on. And a Film with no film in it, on
    /// scene light, is the Look it stands for. Borrowed when there are none of these.
    pub fn expanded(&self) -> Cow<'_, Graph> {
        let as_look = |n: &Node| n.no_film() && n.params.choice(n.kind, "input") == "scene";
        if !self
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Preset || as_look(n))
        {
            return Cow::Borrowed(self);
        }
        // Not validated again: the preset's graph was, and the Blend that carries the node's
        // masks is one the renderer masks like any node (the editor never masks a Blend).
        let mut nodes = Vec::with_capacity(self.nodes.len());
        for node in &self.nodes {
            if node.kind != NodeKind::Preset {
                nodes.push(node.clone());
                continue;
            }
            match expand_preset(node) {
                Some(expanded) => nodes.extend(expanded),
                None => nodes.push(pass_through(node)),
            }
        }
        for n in nodes.iter_mut().filter(|n| as_look(n)) {
            let mut params = Params::defaults(NodeKind::Look);
            params.insert("mix".into(), n.params.float(n.kind, "mix").into());
            (n.kind, n.version) = (NodeKind::Look, NodeKind::Look.spec().version);
            n.params = params;
        }
        Cow::Owned(Graph { nodes })
    }

    /// A copy with node `id`'s settings replaced (complete ones): what the viewer renders while
    /// a tool shows a node differently (the crop tool, the whole turned photo).
    pub fn with_params(&self, id: NodeId, params: Params) -> Graph {
        let mut out = self.clone();
        if let Some(node) = out.node_mut(id) {
            node.params = params;
        }
        out
    }

    /// Whether `other` is this graph up to node ids: the same nodes, settings and connections
    /// (a photo's graph against the preset it was made from).
    pub fn same_as(&self, other: &Graph) -> bool {
        if self.nodes.len() != other.nodes.len() {
            return false;
        }
        let (mut a, mut b) = (self.clone(), other.clone());
        a.normalize_order();
        b.normalize_order();
        let map: HashMap<NodeId, NodeId> = a
            .nodes
            .iter()
            .zip(&b.nodes)
            .map(|(x, y)| (x.id, y.id))
            .collect();
        let same = |x: Option<NodeId>, y: Option<NodeId>| match (x, y) {
            (None, None) => true,
            (Some(x), Some(y)) => map.get(&x) == Some(&y),
            _ => false,
        };
        a.nodes.iter().zip(&b.nodes).all(|(x, y)| {
            x.kind == y.kind
                && x.version == y.version
                && x.enabled == y.enabled
                && x.branch == y.branch
                && x.params == y.params
                && x.shape == y.shape
                && same(x.input, y.input)
                && x.name == y.name
                && x.masks.len() == y.masks.len()
                && x.masks
                    .iter()
                    .zip(&y.masks)
                    .all(|(p, q)| same(Some(*p), Some(*q)))
                && same(x.second, y.second)
                && x.preset == y.preset
        })
    }

    fn visit_column(&self, top: NodeId, order: &mut Vec<NodeId>, seen: &mut HashSet<NodeId>) {
        let Some(first) = self.node(top) else { return };
        let mut column = vec![first];
        column.extend(self.column_below(Some(top)));
        for n in &column {
            if seen.insert(n.id) {
                order.push(n.id);
                // A shared mask after its first user.
                for &m in &n.masks {
                    for id in self.mask_subtree(m) {
                        if seen.insert(id) {
                            order.push(id);
                        }
                    }
                }
            }
        }
        for n in &column {
            let branches: Vec<NodeId> = self.branches(Some(n.id)).map(|b| b.id).collect();
            for b in branches {
                if !seen.contains(&b) {
                    self.visit_column(b, order, seen);
                }
            }
        }
    }

    /// Inserts `node` after `node.input` in its column: the node that came next there now
    /// reads it (branches stay where they are). Appended to a column's end, it also takes over
    /// the Blends merging that end. Returns `node.id`.
    pub(crate) fn insert(&mut self, mut node: Node) -> NodeId {
        let id = node.id;
        let after = node.input;
        node.branch = false;
        match self.continuation(after).map(|n| n.id) {
            Some(next) => {
                if let Some(n) = self.node_mut(next) {
                    n.input = Some(id);
                }
            }
            None => {
                if let Some(a) = after {
                    for b in self.nodes.iter_mut().filter(|n| n.second == Some(a)) {
                        b.second = Some(id);
                    }
                }
            }
        }
        self.nodes.push(node);
        self.normalize_order();
        id
    }

    /// Inserts `node` on the wire into image node `below`: where `below` was (at the top of a
    /// branch, too), with `below` reading it. Returns `node.id`.
    pub(crate) fn insert_above(&mut self, mut node: Node, below: NodeId) -> Option<NodeId> {
        let b = self.node(below)?;
        if b.kind.is_mask() || node.id == below {
            return None;
        }
        node.input = b.input;
        node.branch = b.branch;
        let id = node.id;
        let b = self.node_mut(below)?;
        b.input = Some(id);
        b.branch = false;
        self.nodes.push(node);
        self.normalize_order();
        Some(id)
    }

    /// Starts a branch at `from` (`None`: at the photo) with `node`. Returns `node.id`.
    pub(crate) fn start_branch(&mut self, mut node: Node, from: Option<NodeId>) -> NodeId {
        let id = node.id;
        node.input = from;
        node.branch = true;
        self.nodes.push(node);
        self.normalize_order();
        id
    }

    /// Starts a branch at `from` with a copy of everything below it in its column, settings
    /// and masks included (not Blends: their second input belongs to another branch). Returns
    /// the branch's first node, or `None` if nothing is below `from`.
    pub(crate) fn copy_branch(&mut self, from: NodeId) -> Option<NodeId> {
        let below: Vec<Node> = self
            .column_below(Some(from))
            .into_iter()
            .filter(|n| !n.kind.joins())
            .cloned()
            .collect();
        let mut next = self.next_id().0;
        let mut fresh = || {
            next += 1;
            NodeId(next - 1)
        };
        let (mut prev, mut first) = (Some(from), None);
        let mut added: Vec<Node> = Vec::new();
        // Each mask is copied once (a mask the copied nodes share stays shared by the copies).
        let mut copied: HashMap<NodeId, NodeId> = HashMap::new();
        for n in &below {
            let mut copy = n.clone();
            copy.id = fresh();
            copy.input = prev;
            copy.branch = first.is_none();
            copy.second = None;
            copy.masks.clear();
            for &m in &n.masks {
                let root = *copied.entry(m).or_insert_with(|| {
                    let (mut nodes, root) = self.copy_mask(m, &mut fresh);
                    let taken = Graph {
                        nodes: self.nodes.iter().chain(&added).cloned().collect(),
                    };
                    if let Some(top) = nodes.iter_mut().find(|n| n.name.is_some()) {
                        top.name = Some(taken.unique_mask_name(&self.mask_name(m)));
                    }
                    added.extend(nodes);
                    root
                });
                copy.masks.push(root);
            }
            prev = Some(copy.id);
            first.get_or_insert(copy.id);
            added.push(copy);
        }
        self.nodes.extend(added);
        self.normalize_order();
        first
    }

    /// A copy of the mask tree ending at `root` with ids from `fresh`, not yet in the graph,
    /// and its new root.
    fn copy_mask(&self, root: NodeId, fresh: &mut impl FnMut() -> NodeId) -> (Vec<Node>, NodeId) {
        let tree = self.mask_subtree(root);
        let map: HashMap<NodeId, NodeId> = tree.iter().map(|old| (*old, fresh())).collect();
        let nodes = tree
            .iter()
            .filter_map(|old| self.node(*old).cloned())
            .map(|mut mask| {
                mask.id = map[&mask.id];
                mask.input = mask.input.and_then(|i| map.get(&i).copied());
                mask.masks = mask
                    .masks
                    .iter()
                    .filter_map(|i| map.get(i).copied())
                    .collect();
                mask
            })
            .collect();
        (nodes, map[&root])
    }

    /// Whether the image out of `from` depends on image node `on`: `from` itself, or anything it
    /// reads, through inputs and second inputs.
    pub fn depends_on(&self, from: NodeId, on: NodeId) -> bool {
        let mut seen = HashSet::new();
        let mut stack = vec![from];
        while let Some(at) = stack.pop() {
            if at == on {
                return true;
            }
            if seen.insert(at)
                && let Some(n) = self.node(at)
            {
                stack.extend([n.input, n.second].into_iter().flatten());
            }
        }
        false
    }

    /// Whether Blend or Switch `join`'s second input can read node `from`: an image node that
    /// doesn't itself come after `join`.
    pub fn can_connect(&self, join: NodeId, from: NodeId) -> bool {
        self.node(join).is_some_and(|n| n.kind.joins())
            && self.node(from).is_some_and(|n| !n.kind.is_mask())
            && !self.depends_on(from, join)
    }

    /// Points Blend or Switch `join`'s second input at `from` (see [`Graph::can_connect`]).
    pub(crate) fn connect(&mut self, join: NodeId, from: NodeId) {
        if let Some(n) = self.node_mut(join) {
            n.second = Some(from);
        }
        self.normalize_order();
    }

    /// Inserts `node` on Blend `blend`'s second input, after the node it reads: next in that
    /// node's column if it ends one, else starting a branch there. Returns `node.id`.
    pub(crate) fn insert_on_second(&mut self, mut node: Node, blend: NodeId) -> Option<NodeId> {
        let b = self.node(blend)?;
        if !b.kind.joins() {
            return None;
        }
        let source = b.second;
        node.input = source;
        node.branch = self.continuation(source).is_some();
        let id = node.id;
        self.node_mut(blend)?.second = Some(id);
        self.nodes.push(node);
        self.normalize_order();
        Some(id)
    }

    /// Takes image node `id` out of its place, keeping its settings, mask and second input:
    /// the nodes and Blends reading it read its input instead (the next node takes its place
    /// at the top of a branch).
    fn detach(&mut self, id: NodeId) -> Option<Node> {
        let index = self.nodes.iter().position(|n| n.id == id)?;
        let node = self.nodes.remove(index);
        for child in self
            .nodes
            .iter_mut()
            .filter(|n| n.input == Some(id) && !n.kind.is_mask())
        {
            child.input = node.input;
            child.branch |= node.branch;
        }
        for b in self.nodes.iter_mut().filter(|n| n.second == Some(id)) {
            b.second = node.input;
        }
        Some(node)
    }

    /// Removes `id` and reconnects its children to its input. A node's masks go with it,
    /// unless another node shares them. Removing a mask that makes one removes its column (and
    /// so the mask, from every node using it, or a Merge's side input); a Mask Filter or Merge
    /// comes out of its column (a Merge with its side column).
    pub(crate) fn remove(&mut self, id: NodeId) -> Option<Node> {
        let node = self.node(id)?.clone();
        if node.kind.is_mask() {
            if node.kind.is_mask_source() {
                let bottom = self.mask_column_bottom(id);
                let gone = self.mask_subtree(bottom);
                self.nodes.retain(|n| !gone.contains(&n.id));
                for n in self.nodes.iter_mut() {
                    n.masks.retain(|m| *m != bottom);
                }
                return Some(node);
            }
            let gone = node
                .masks
                .first()
                .map_or_else(Vec::new, |side| self.mask_subtree(*side));
            self.nodes.retain(|n| n.id != id && !gone.contains(&n.id));
            for reader in self.nodes.iter_mut() {
                for m in reader.masks.iter_mut().filter(|m| **m == id) {
                    *m = node.input?;
                }
                if reader.kind.is_mask() && reader.input == Some(id) {
                    reader.input = node.input;
                }
            }
            return Some(node);
        }
        self.detach(id)?;
        for &mask in &node.masks {
            if self.mask_users(mask).is_empty() {
                let gone = self.mask_subtree(mask);
                self.nodes.retain(|n| !gone.contains(&n.id));
            }
        }
        self.normalize_order();
        Some(node)
    }

    /// Moves image node `id` to after `after` in its column (`None`: the main column's top):
    /// the nodes reading it read its old input, and the node that came after `after` reads it.
    /// It keeps its id, settings and mask.
    pub(crate) fn move_node(&mut self, id: NodeId, after: Option<NodeId>) -> Option<()> {
        let node = self.node(id)?;
        if node.kind.is_mask() || after == Some(id) || after.is_some_and(|a| !self.contains(a)) {
            return None;
        }
        let mut node = self.detach(id)?;
        node.input = after;
        self.insert(node);
        Some(())
    }

    /// Moves image node `id` onto the wire into `below` (see [`Graph::move_node`]).
    pub(crate) fn move_above(&mut self, id: NodeId, below: NodeId) -> Option<()> {
        let (node, target) = (self.node(id)?, self.node(below)?);
        if node.kind.is_mask() || target.kind.is_mask() || id == below {
            return None;
        }
        let node = self.detach(id)?;
        self.insert_above(node, below)?;
        Some(())
    }

    /// How pixels of the photo (`source` pixels) land in `view`'s output: through Border,
    /// Crop and anything else that moves pixels.
    pub fn geometry_to(&self, view: Option<NodeId>, source: (u32, u32)) -> crate::Affine {
        let mut size = source;
        let mut map = crate::Affine::IDENTITY;
        for n in self.path_to(view).into_iter().filter(|n| n.enabled) {
            if let Some(g) = n.geometry(size) {
                map = map.then(&g);
            }
            size = n.output_size(size);
        }
        map
    }

    /// The photo itself in `view`'s output: all of it, less the frame a Border put round it
    /// (left, top, right, bottom, as fractions of the output). A Crop or Reformat after the
    /// Border makes one picture of the two: all of it again.
    pub fn inside_frame(&self, view: Option<NodeId>, source: (u32, u32)) -> [f64; 4] {
        let mut size = source;
        let whole = |(w, h): (u32, u32)| [(0.0, 0.0), (w as f64, h as f64)];
        let mut photo = whole(size);
        for n in self.path_to(view).into_iter().filter(|n| n.enabled) {
            let out = n.output_size(size);
            if let Some(g) = n.geometry(size) {
                photo = match n.kind {
                    NodeKind::Border => photo.map(|corner| g.apply(corner)),
                    _ => whole(out),
                };
            }
            size = out;
        }
        let [(x0, y0), (x1, y1)] = photo;
        let (w, h) = (size.0.max(1) as f64, size.1.max(1) as f64);
        [x0 / w, y0 / h, x1 / w, y1 / h]
    }

    /// Puts a Mask Filter or Merge (`kind`) below mask node `above` in its column: it reads
    /// `above`, and whatever read `above` reads it (every node sharing the mask). No Merge in
    /// a Merge's side column. Returns the new node's id.
    pub(crate) fn add_mask_op(&mut self, above: NodeId, kind: NodeKind) -> Option<NodeId> {
        if !NodeKind::MASK_OPS.contains(&kind) || !self.node(above)?.kind.is_mask() {
            return None;
        }
        let bottom = self.mask_column_bottom(above);
        let in_side = self
            .mask_reader(bottom)
            .is_some_and(|n| n.kind == NodeKind::MaskMerge);
        if kind == NodeKind::MaskMerge && in_side {
            return None;
        }
        let id = self.next_id();
        for reader in self.nodes.iter_mut() {
            for m in reader.masks.iter_mut().filter(|m| **m == above) {
                *m = id;
            }
            if reader.kind.is_mask() && reader.input == Some(above) {
                reader.input = Some(id);
            }
        }
        let at = self.nodes.iter().position(|n| n.id == above)? + 1;
        let mut node = self.fresh(kind, Params::defaults(kind));
        node.id = id;
        node.input = Some(above);
        self.nodes.insert(at, node);
        Some(id)
    }

    /// Gives `target` a new mask of `kind` (default settings, a fresh name) after its others;
    /// a Merge a new side mask in place of its side. Returns the mask node's id.
    pub(crate) fn add_mask(&mut self, target: NodeId, kind: NodeKind) -> Option<NodeId> {
        if !kind.is_mask_source() || !self.node(target)?.kind.maskable() {
            return None;
        }
        // A fresh id, never the replaced mask's (the UI and cache tell nodes apart by id).
        let id = self.next_id();
        let merge = self.node(target)?.kind == NodeKind::MaskMerge;
        if merge && let Some(&old) = self.node(target)?.masks.first() {
            let gone = self.mask_subtree(old);
            self.nodes.retain(|n| !gone.contains(&n.id));
            self.node_mut(target)?.masks.clear();
        }
        let mut node = self.fresh(kind, Params::defaults(kind));
        node.id = id;
        node.name = (!merge).then(|| self.fresh_mask_name(kind));
        let at = self.nodes.iter().position(|n| n.id == target)? + 1;
        self.nodes.insert(at, node);
        self.node_mut(target)?.masks.push(id);
        self.normalize_order();
        Some(id)
    }

    /// Image node `target` also uses the mask whose root is `root` (after its others).
    pub(crate) fn share_mask(&mut self, target: NodeId, root: NodeId) -> Option<()> {
        let node = self.node(target)?;
        if node.kind.is_mask()
            || !node.kind.maskable()
            || node.masks.contains(&root)
            || self.mask_users(root).is_empty()
        {
            return None;
        }
        self.node_mut(target)?.masks.push(root);
        self.normalize_order();
        Some(())
    }

    /// Takes the mask whose root is `root` off `target` (a Merge: its side): kept if another
    /// node still uses it, else removed with its tree.
    pub(crate) fn unuse_mask(&mut self, target: NodeId, root: NodeId) -> Option<()> {
        let node = self.node_mut(target)?;
        let before = node.masks.len();
        node.masks.retain(|m| *m != root);
        if node.masks.len() == before {
            return None;
        }
        if self.mask_users(root).is_empty() {
            let gone = self.mask_subtree(root);
            self.nodes.retain(|n| !gone.contains(&n.id));
        }
        self.normalize_order();
        Some(())
    }

    /// Gives `target` its own copy of the mask whose root is `root`, which other nodes still
    /// use, in the same place among its masks and named after it ("Sky copy"). Returns the
    /// copy's root.
    pub(crate) fn separate_mask(&mut self, target: NodeId, root: NodeId) -> Option<NodeId> {
        let at = self.node(target)?.masks.iter().position(|m| *m == root)?;
        if self.mask_users(root).len() < 2 {
            return None;
        }
        let mut next = self.next_id().0;
        let mut fresh = || {
            next += 1;
            NodeId(next - 1)
        };
        let (mut nodes, copy) = self.copy_mask(root, &mut fresh);
        let name = self.unique_mask_name(&format!("{} copy", self.mask_name(root)));
        if let Some(top) = nodes.iter_mut().find(|n| n.name.is_some()) {
            top.name = Some(name);
        }
        self.nodes.extend(nodes);
        self.node_mut(target)?.masks[at] = copy;
        self.normalize_order();
        Some(copy)
    }

    /// Names image node `id` (`None`, or only spaces: back to its type alone).
    pub(crate) fn rename_node(&mut self, id: NodeId, name: Option<&str>) -> Option<()> {
        let node = self.node_mut(id)?;
        if node.kind.is_mask() {
            return None;
        }
        node.name = name
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string);
        Some(())
    }

    /// Renames the mask whose root is `root`.
    pub(crate) fn rename_mask(&mut self, root: NodeId, name: &str) -> Option<()> {
        let name = name.trim();
        if name.is_empty() || self.mask_users(root).is_empty() {
            return None;
        }
        let top = self.mask_column(root).first()?.id;
        self.node_mut(top)?.name = Some(name.to_string());
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard() -> Graph {
        Graph::chain(&[
            (NodeKind::Exposure, Params::default()),
            (
                NodeKind::Contrast,
                Params::with(&[("contrast", 15.0.into())]),
            ),
            (NodeKind::Grain, Params::with(&[("amount", 15.0.into())])),
            (NodeKind::Border, Params::default()),
        ])
        .unwrap()
    }

    /// Exposure, then a Preset node (its preset `preset`, at `mix`), then Vignette.
    fn with_preset_node(preset: Graph, mix: f64) -> Graph {
        let mut g = Graph::chain(&[
            (NodeKind::Exposure, Params::with(&[("ev", 0.3.into())])),
            (NodeKind::Preset, Params::with(&[("mix", mix.into())])),
            (
                NodeKind::Vignette,
                Params::with(&[("amount", (-20.0).into())]),
            ),
        ])
        .unwrap();
        g.node_mut(NodeId(2)).unwrap().preset = Some(Box::new(PresetLink {
            id: "test".into(),
            name: "Test".into(),
            version: 1,
            linked: true,
            graph: preset,
        }));
        g.check().unwrap();
        g
    }

    fn look() -> Graph {
        Graph::chain(&[
            (
                NodeKind::Contrast,
                Params::with(&[("contrast", 30.0.into())]),
            ),
            (NodeKind::Grain, Params::with(&[("amount", 20.0.into())])),
        ])
        .unwrap()
    }

    #[test]
    fn a_preset_node_expands_into_its_nodes_and_a_blend() {
        // Nothing to expand: the graph itself.
        let plain = standard();
        assert!(matches!(plain.expanded(), Cow::Borrowed(_)));

        let g = with_preset_node(look(), 60.0);
        let flat = g.expanded().into_owned();
        assert!(flat.nodes().iter().all(|n| n.kind != NodeKind::Preset));
        // Its id is now a Blend at its Mix over its input, the preset's end merged in.
        let blend = flat.node(NodeId(2)).unwrap();
        assert_eq!(blend.kind, NodeKind::Blend);
        assert_eq!(blend.input, Some(NodeId(1)));
        assert_eq!(blend.params.float(NodeKind::Blend, "mix"), 60.0);
        let end = flat.node(blend.second.unwrap()).unwrap();
        assert_eq!(end.kind, NodeKind::Grain);
        let top = flat.node(end.input.unwrap()).unwrap();
        assert_eq!(
            (top.kind, top.input, top.branch),
            (NodeKind::Contrast, Some(NodeId(1)), true)
        );
        // What read the Preset node reads the Blend; the same ids every time (cached).
        assert_eq!(flat.node(NodeId(3)).unwrap().input, Some(NodeId(2)));
        assert_eq!(g.expanded().into_owned(), flat);
        // Off, or at Mix 0: its input passes on.
        for g in [
            {
                let mut g = g.clone();
                g.node_mut(NodeId(2)).unwrap().enabled = false;
                g
            },
            with_preset_node(look(), 0.0),
        ] {
            let flat = g.expanded().into_owned();
            let n = flat.node(NodeId(2)).unwrap();
            assert!(!n.enabled && n.second.is_none(), "{n:?}");
            assert_eq!(flat.nodes().len(), 3);
        }
    }

    #[test]
    fn a_graph_takes_the_photos_name_day_and_light() {
        let caption = |text: &str| {
            Graph::chain(&[
                (NodeKind::Border, Params::default()),
                (
                    NodeKind::Label,
                    Params::with(&[("text", Value::Text(text.into()))]),
                ),
            ])
            .unwrap()
        };
        let text = |g: &Graph| {
            let n = g.nodes().iter().find(|n| n.kind == NodeKind::Label);
            n.unwrap().params.text(NodeKind::Label, "text").to_string()
        };
        let jpeg = PhotoFacts {
            filename: "R0000451".into(),
            date: "2026-03-14".into(),
            raw: false,
        };
        // Nothing of the photo's in it: the graph itself.
        assert!(matches!(
            caption("Southbank").for_photo(&jpeg),
            Cow::Borrowed(_)
        ));
        let g = caption("{filename} · {date}");
        assert_eq!(text(&g.for_photo(&jpeg)), "R0000451 · 2026-03-14");
        let undated = PhotoFacts {
            date: String::new(),
            ..jpeg.clone()
        };
        assert_eq!(text(&g.for_photo(&undated)), "R0000451");
        // In a Preset node too.
        let node = with_preset_node(g, 100.0);
        let link = |g: &Graph| g.node(NodeId(2)).unwrap().preset.clone().unwrap();
        assert_eq!(
            text(&link(&node.for_photo(&jpeg)).graph),
            "R0000451 · 2026-03-14"
        );
        assert_eq!(text(&link(&node).graph), "{filename} · {date}");

        // A preset's Film reads a JPEG's picture, a RAW's scene light, or what a Look made.
        let film = Graph::chain(&[(NodeKind::Film, Params::default())]).unwrap();
        let reads = |g: &Graph| {
            let l = link(g);
            l.graph.nodes()[0]
                .params
                .choice(NodeKind::Film, "input")
                .to_string()
        };
        let node = with_preset_node(film, 100.0);
        let raw = PhotoFacts {
            raw: true,
            ..jpeg.clone()
        };
        assert_eq!(reads(&node.for_photo(&jpeg)), "display");
        assert_eq!(reads(&node.for_photo(&raw)), "scene");
        let mut looked = node.clone();
        looked.insert(Node {
            id: NodeId(9),
            kind: NodeKind::Look,
            version: 1,
            enabled: true,
            input: Some(NodeId(1)),
            masks: Vec::new(),
            second: None,
            branch: false,
            params: Params::defaults(NodeKind::Look),
            shape: None,
            name: None,
            preset: None,
        });
        assert_eq!(reads(&looked.for_photo(&raw)), "display");
    }

    #[test]
    fn a_framing_preset_has_its_own_size_and_no_blend() {
        let framed = Graph::chain(&[
            (
                NodeKind::Contrast,
                Params::with(&[("contrast", 30.0.into())]),
            ),
            (NodeKind::Border, Params::default()),
        ])
        .unwrap();
        let g = with_preset_node(framed.clone(), 40.0);
        let link = g.node(NodeId(2)).unwrap().preset.as_ref().unwrap();
        assert!(
            link.changes_geometry()
                && !with_preset_node(look(), 50.0)
                    .node(NodeId(2))
                    .unwrap()
                    .preset
                    .as_ref()
                    .unwrap()
                    .changes_geometry()
        );
        let photo = (1000, 800);
        let bordered = framed.output_size(framed.last(), photo);
        assert_ne!(bordered, photo);
        assert_eq!(g.output_size(Some(NodeId(2)), photo), bordered);
        assert_eq!(g.output_size(g.last(), photo), bordered);
        // Its last node takes its id (its Mix is ignored); the Border moves pixels.
        let flat = g.expanded().into_owned();
        assert_eq!(flat.node(NodeId(2)).unwrap().kind, NodeKind::Border);
        assert_eq!(flat.output_size(flat.last(), photo), bordered);
        assert!(flat.nodes().iter().all(|n| n.kind != NodeKind::Blend));
        let moved = g.geometry_to(g.last(), photo).apply((0.5, 0.5));
        assert_eq!(
            moved,
            flat.geometry_to(flat.last(), photo).apply((0.5, 0.5))
        );
        assert_ne!(moved, (0.5, 0.5));
        // An unframed one keeps the size.
        let g = with_preset_node(look(), 50.0);
        assert_eq!(g.output_size(g.last(), photo), photo);
    }

    #[test]
    fn presets_only_on_preset_nodes_and_never_nested() {
        let inner = with_preset_node(look(), 50.0);
        let mut g = with_preset_node(look(), 50.0);
        g.node_mut(NodeId(2))
            .unwrap()
            .preset
            .as_mut()
            .unwrap()
            .graph = inner;
        assert!(matches!(g.check(), Err(GraphError::BadPreset(NodeId(2)))));
        let mut g = standard();
        g.node_mut(NodeId(1)).unwrap().preset = with_preset_node(look(), 50.0)
            .node(NodeId(2))
            .unwrap()
            .preset
            .clone();
        assert!(matches!(g.check(), Err(GraphError::BadPreset(NodeId(1)))));
    }

    #[test]
    fn a_preset_node_saves_its_preset_and_compares_by_it() {
        let g = with_preset_node(look(), 60.0);
        let json = serde_json::to_string(g.nodes()).unwrap();
        let back = Graph::from_nodes(serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(back, g);
        let mut other = g.clone();
        other
            .node_mut(NodeId(2))
            .unwrap()
            .preset
            .as_mut()
            .unwrap()
            .linked = false;
        assert!(g.same_as(&g.renumbered(7)) && !g.same_as(&other));
    }

    #[test]
    fn chain_paths_and_sizes() {
        let g = standard();
        let ids: Vec<_> = g.chain_order().iter().map(|n| n.id).collect();
        assert_eq!(ids, [NodeId(1), NodeId(2), NodeId(3), NodeId(4)]);
        assert_eq!(g.last(), Some(NodeId(4)));
        assert!(g.path_to(None).is_empty());
        let path: Vec<_> = g.path_to(Some(NodeId(3))).iter().map(|n| n.id).collect();
        assert_eq!(path, [NodeId(1), NodeId(2), NodeId(3)]);
        // Settings were completed with defaults.
        assert_eq!(
            g.node(NodeId(2))
                .unwrap()
                .params
                .float(NodeKind::Contrast, "shadows"),
            0.0
        );
        assert!(g.node(NodeId(1)).unwrap().params.get("whites").is_some());
        // Border adds 2.5 % of the short edge on every side.
        assert_eq!(g.output_size(Some(NodeId(4)), (4000, 5000)), (4200, 5200));
        assert_eq!(g.output_size(Some(NodeId(3)), (4000, 5000)), (4000, 5000));
    }

    #[test]
    fn the_photo_inside_its_frame() {
        let mut g = standard();
        let size = (4000, 5000);
        assert_eq!(g.inside_frame(Some(NodeId(3)), size), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(g.inside_frame(None, size), [0.0, 0.0, 1.0, 1.0]);
        // The border's 100 px each side of 4200 × 5200.
        let [x0, y0, x1, y1] = g.inside_frame(Some(NodeId(4)), size);
        assert!((x0 * 4200.0 - 100.0).abs() < 1e-6 && (y0 * 5200.0 - 100.0).abs() < 1e-6);
        assert!((x1 * 4200.0 - 4100.0).abs() < 1e-6 && (y1 * 5200.0 - 5100.0).abs() < 1e-6);
        g.node_mut(NodeId(4)).unwrap().enabled = false;
        assert_eq!(g.inside_frame(Some(NodeId(4)), size), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn disabled_border_keeps_size() {
        let mut g = standard();
        g.node_mut(NodeId(4)).unwrap().enabled = false;
        assert_eq!(g.output_size(Some(NodeId(4)), (4000, 5000)), (4000, 5000));
    }

    #[test]
    fn insert_and_remove_rewire() {
        let mut g = standard();
        let id = g.next_id();
        g.insert(Node {
            id,
            kind: NodeKind::Grain,
            version: 1,
            enabled: true,
            input: Some(NodeId(1)),
            masks: Vec::new(),
            second: None,
            branch: false,
            params: Params::defaults(NodeKind::Grain),
            shape: None,
            name: None,
            preset: None,
        });
        let order: Vec<_> = g.chain_order().iter().map(|n| n.id.0).collect();
        assert_eq!(order, [1, 5, 2, 3, 4]);
        assert_eq!(g.nodes()[1].id, id, "kept in chain order");
        g.remove(NodeId(2));
        let order: Vec<_> = g.chain_order().iter().map(|n| n.id.0).collect();
        assert_eq!(order, [1, 5, 3, 4]);
        // Insert at the top (after the photo).
        let top = g.next_id();
        g.insert(Node {
            id: top,
            kind: NodeKind::Exposure,
            version: 1,
            enabled: true,
            input: None,
            masks: Vec::new(),
            second: None,
            branch: false,
            params: Params::defaults(NodeKind::Exposure),
            shape: None,
            name: None,
            preset: None,
        });
        assert_eq!(g.chain_order()[0].id, top);
        assert_eq!(g.chain_order()[1].id, NodeId(1));
    }

    #[test]
    fn validation_errors() {
        let node = |id: u32, input: Option<u32>| Node {
            id: NodeId(id),
            kind: NodeKind::Exposure,
            version: 1,
            enabled: true,
            input: input.map(NodeId),
            masks: Vec::new(),
            second: None,
            branch: false,
            params: Params::default(),
            shape: None,
            name: None,
            preset: None,
        };
        assert_eq!(
            Graph::from_nodes(vec![node(1, None), node(1, None)]),
            Err(GraphError::DuplicateId(NodeId(1)))
        );
        assert_eq!(
            Graph::from_nodes(vec![node(1, Some(7))]),
            Err(GraphError::MissingInput {
                node: NodeId(1),
                input: NodeId(7)
            })
        );
        assert!(matches!(
            Graph::from_nodes(vec![node(1, Some(2)), node(2, Some(1))]),
            Err(GraphError::Cycle(_))
        ));
        let mut newer = node(1, None);
        newer.version = 99;
        assert!(matches!(
            Graph::from_nodes(vec![newer]),
            Err(GraphError::NewerVersion { .. })
        ));
    }

    #[test]
    fn nodes_move_within_the_chain() {
        let mut g = standard();
        g.add_mask(NodeId(2), NodeKind::LinearMask);
        // Contrast (2) to the end, after Border (4).
        g.move_node(NodeId(2), Some(NodeId(4))).unwrap();
        let order: Vec<_> = g.chain_order().iter().map(|n| n.id.0).collect();
        assert_eq!(order, [1, 3, 4, 2]);
        assert!(g.mask_of(NodeId(2)).is_some(), "keeps its mask");
        let g = Graph::from_nodes(g.nodes().to_vec()).expect("still valid");
        // To the top.
        let mut g2 = g.clone();
        g2.move_node(NodeId(4), None).unwrap();
        let order: Vec<_> = g2.chain_order().iter().map(|n| n.id.0).collect();
        assert_eq!(order, [4, 1, 3, 2]);
        assert!(
            g2.clone().move_node(NodeId(5), None).is_none(),
            "not a mask"
        );
    }

    #[test]
    fn masks_sit_beside_the_chain() {
        let mut g = standard();
        let mask = g.add_mask(NodeId(2), NodeKind::RadialMask).unwrap();
        assert_eq!(mask, NodeId(5));
        let g = Graph::from_nodes(g.nodes().to_vec()).expect("valid");
        // Not in the chain, not anyone's child; the path to it is its node's input.
        let order: Vec<_> = g.chain_order().iter().map(|n| n.id.0).collect();
        assert_eq!(order, [1, 2, 3, 4]);
        assert_eq!(g.mask_of(NodeId(2)).map(|n| n.id), Some(mask));
        assert_eq!(g.mask_target(mask).map(|n| n.id), Some(NodeId(2)));
        let path: Vec<_> = g.path_to(Some(mask)).iter().map(|n| n.id.0).collect();
        assert_eq!(path, [1]);
        assert_eq!(g.output_size(Some(mask), (40, 30)), (40, 30));
        // Inserting at the top leaves the mask alone.
        let mut g2 = g.clone();
        let top = g2.next_id();
        g2.insert(Node {
            id: top,
            kind: NodeKind::Grain,
            version: 1,
            enabled: true,
            input: None,
            masks: Vec::new(),
            second: None,
            branch: false,
            params: Params::defaults(NodeKind::Grain),
            shape: None,
            name: None,
            preset: None,
        });
        assert_eq!(g2.node(mask).unwrap().input, None);
        assert!(Graph::from_nodes(g2.nodes().to_vec()).is_ok());
        // Removing the node takes its mask; removing the mask unmasks the node.
        let mut g3 = g.clone();
        g3.remove(NodeId(2));
        assert!(!g3.contains(mask));
        let mut g4 = g.clone();
        g4.remove(mask);
        assert!(g4.node(NodeId(2)).unwrap().masks.is_empty());
        // A new mask goes after the others.
        let mut g5 = g.clone();
        let linear = g5.add_mask(NodeId(2), NodeKind::LinearMask).unwrap();
        assert_eq!(ids(g5.masks_of(NodeId(2))), [mask.0, linear.0]);
        assert!(Graph::from_nodes(g5.nodes().to_vec()).is_ok());
    }

    #[test]
    fn masks_are_named_shared_and_separated() {
        let mut g = standard();
        let sky = g.add_mask(NodeId(2), NodeKind::LinearMask).unwrap();
        let paint = g.add_mask(NodeId(2), NodeKind::PaintMask).unwrap();
        assert_eq!(g.mask_name(sky), "Grad 1");
        assert_eq!(g.mask_name(paint), "Paint 1");
        assert_eq!(g.fresh_mask_name(NodeKind::LinearMask), "Grad 2");
        g.rename_mask(sky, " Sky ").unwrap();
        assert_eq!(g.mask_name(sky), "Sky");
        assert_eq!(g.rename_mask(sky, "  "), None, "a name can't be empty");
        // Grain shares Sky: one tree, two users; the first is where it is shown.
        g.share_mask(NodeId(3), sky).unwrap();
        assert_eq!(g.share_mask(NodeId(3), sky), None, "already there");
        assert_eq!(g.share_mask(NodeId(4), sky), None, "Border takes no mask");
        let g = Graph::from_nodes(g.nodes().to_vec()).expect("a shared mask is valid");
        assert_eq!(ids(g.mask_users(sky)), [2, 3]);
        assert_eq!(g.mask_target(sky).map(|n| n.id), Some(NodeId(2)));
        assert_eq!(g.mask_roots(), [sky, paint]);
        // A filter below it is below it for both.
        let mut g2 = g.clone();
        let filter = g2.add_mask_op(sky, NodeKind::MaskFilter).unwrap();
        assert_eq!(ids(g2.masks_of(NodeId(3))), [filter.0]);
        assert_eq!(g2.mask_root(sky), filter);
        assert_eq!(
            g2.mask_name(filter),
            "Sky",
            "the name stays on the column's top"
        );
        // Taken off one node it stays for the other; off the last, it goes.
        let mut g3 = g.clone();
        g3.unuse_mask(NodeId(2), sky).unwrap();
        assert!(g3.contains(sky));
        assert_eq!(ids(g3.mask_users(sky)), [3]);
        g3.unuse_mask(NodeId(3), sky).unwrap();
        assert!(!g3.contains(sky));
        assert!(Graph::from_nodes(g3.nodes().to_vec()).is_ok());
        // Removing a user keeps a shared mask; removing its source takes it off both.
        let mut g4 = g.clone();
        g4.remove(NodeId(2));
        assert!(g4.contains(sky) && !g4.contains(paint));
        let mut g5 = g.clone();
        g5.remove(sky);
        assert!(g5.node(NodeId(3)).unwrap().masks.is_empty());
        assert_eq!(ids(g5.masks_of(NodeId(2))), [paint.0]);
        // A separate copy for Grain, in Sky's place among its masks.
        let mut g6 = g.clone();
        let copy = g6.separate_mask(NodeId(3), sky).unwrap();
        assert_eq!(g6.separate_mask(NodeId(2), sky), None, "no longer shared");
        assert_eq!(ids(g6.masks_of(NodeId(3))), [copy.0]);
        assert_eq!(ids(g6.mask_users(sky)), [2]);
        assert_eq!(g6.mask_name(copy), "Sky copy");
        assert!(Graph::from_nodes(g6.nodes().to_vec()).is_ok());
        // Copying a branch copies its masks once each, named apart.
        let mut g7 = g.clone();
        let top = g7.copy_branch(NodeId(1)).unwrap();
        let g7 = Graph::from_nodes(g7.nodes().to_vec()).expect("valid");
        let copied = g7.masks_of(top);
        let below = g7.column_below(Some(top))[0].id;
        assert_eq!(ids(g7.masks_of(below)), ids(copied.clone())[..1]);
        assert_eq!(g7.mask_name(copied[0].id), "Sky 2");
        assert_eq!(g7.mask_name(copied[1].id), "Paint 2");
    }

    #[test]
    fn old_files_with_one_mask_load_named() {
        let json = r#"[
            {"id": 1, "type": "exposure", "version": 1, "enabled": true, "input": null,
             "mask": 2, "params": {}},
            {"id": 2, "type": "radial_mask", "version": 1, "enabled": true, "input": null,
             "params": {}}
        ]"#;
        let nodes: Vec<Node> = serde_json::from_str(json).unwrap();
        let g = Graph::from_nodes(nodes).unwrap();
        assert_eq!(g.node(NodeId(1)).unwrap().masks, [NodeId(2)]);
        assert_eq!(g.mask_name(NodeId(2)), "Radial 1");
        let saved = serde_json::to_string(g.node(NodeId(1)).unwrap()).unwrap();
        assert!(saved.contains("\"masks\":[2]"), "{saved}");
    }

    #[test]
    fn masks_make_trees() {
        let mut g = standard();
        let radial = g.add_mask(NodeId(2), NodeKind::RadialMask).unwrap();
        let filter = g.add_mask_op(radial, NodeKind::MaskFilter).unwrap();
        let merge = g.add_mask_op(filter, NodeKind::MaskMerge).unwrap();
        let bezier = g.add_mask(merge, NodeKind::BezierMask).unwrap();
        let soften = g.add_mask_op(bezier, NodeKind::MaskFilter).unwrap();
        let g = Graph::from_nodes(g.nodes().to_vec()).expect("valid");
        assert_eq!(g.mask_of(NodeId(2)).map(|n| n.id), Some(merge));
        let column: Vec<_> = g.mask_column(merge).iter().map(|n| n.id).collect();
        assert_eq!(column, [radial, filter, merge]);
        assert_eq!(
            g.mask_subtree(merge),
            [radial, filter, bezier, soften, merge]
        );
        for m in [radial, filter, merge, bezier, soften] {
            assert_eq!(g.mask_target(m).map(|n| n.id), Some(NodeId(2)));
        }
        assert_eq!(g.mask_column_bottom(bezier), soften);
        assert_eq!(g.mask_column_bottom(radial), merge);
        // No Merge in a side column.
        let mut g2 = g.clone();
        assert_eq!(g2.add_mask_op(bezier, NodeKind::MaskMerge), None);
        // Moving the node keeps its tree beside it in the file.
        let mut g3 = g.clone();
        g3.move_node(NodeId(2), Some(NodeId(3))).unwrap();
        let g3 = Graph::from_nodes(g3.nodes().to_vec()).expect("valid");
        assert_eq!(g3.mask_of(NodeId(2)).map(|n| n.id), Some(merge));
        // Taking a filter or merge out closes the column; a merge takes its side column.
        let mut g4 = g.clone();
        g4.remove(filter);
        assert_eq!(g4.node(merge).unwrap().input, Some(radial));
        g4.remove(merge);
        assert_eq!(g4.mask_of(NodeId(2)).map(|n| n.id), Some(radial));
        assert!(!g4.contains(bezier) && !g4.contains(soften));
        assert!(Graph::from_nodes(g4.nodes().to_vec()).is_ok());
        // Removing a side column's source leaves the merge without a side input.
        let mut g5 = g.clone();
        g5.remove(bezier);
        assert!(g5.node(merge).unwrap().masks.is_empty());
        assert!(!g5.contains(soften));
        // Removing the column's source removes the whole mask; so does removing the node.
        let mut g6 = g.clone();
        g6.remove(radial);
        assert!(g6.node(NodeId(2)).unwrap().masks.is_empty());
        assert_eq!(g6.nodes().len(), 4);
        let mut g7 = g.clone();
        g7.remove(NodeId(2));
        assert_eq!(g7.nodes().len(), 3);
        assert!(Graph::from_nodes(g7.nodes().to_vec()).is_ok());
        // A new mask goes beside the tree; a Merge's new side replaces its side.
        let mut g8 = g.clone();
        let linear = g8.add_mask(NodeId(2), NodeKind::LinearMask).unwrap();
        assert_eq!(g8.nodes().len(), 10);
        assert_eq!(ids(g8.masks_of(NodeId(2))), [merge.0, linear.0]);
        let radial2 = g8.add_mask(merge, NodeKind::RadialMask).unwrap();
        assert!(!g8.contains(bezier) && !g8.contains(soften));
        assert_eq!(g8.node(merge).unwrap().masks, [radial2]);
        assert_eq!(g8.node(radial2).unwrap().name, None, "a side has no name");
        assert!(Graph::from_nodes(g8.nodes().to_vec()).is_ok());
        // A merge in a side column is rejected on load.
        let mut nodes = g.nodes().to_vec();
        let i = nodes.iter().position(|n| n.id == soften).unwrap();
        nodes[i].kind = NodeKind::MaskMerge;
        nodes[i].params = Params::defaults(NodeKind::MaskMerge);
        assert_eq!(Graph::from_nodes(nodes), Err(GraphError::BadMask(merge)));
    }

    #[test]
    fn misplaced_masks_are_rejected() {
        let g = standard();
        let mut nodes = g.nodes().to_vec();
        // A chain node used as a mask.
        nodes[1].masks = vec![NodeId(1)];
        assert_eq!(
            Graph::from_nodes(nodes),
            Err(GraphError::BadMask(NodeId(2)))
        );
        // Border can't take a mask (not even a shared one).
        let mut g2 = standard();
        assert_eq!(g2.add_mask(NodeId(4), NodeKind::LinearMask), None);
        let mask = g2.add_mask(NodeId(2), NodeKind::LinearMask).unwrap();
        let mut nodes = g2.nodes().to_vec();
        let border = nodes.iter().position(|n| n.id == NodeId(4)).unwrap();
        nodes[border].masks = vec![mask];
        assert_eq!(
            Graph::from_nodes(nodes),
            Err(GraphError::BadMask(NodeId(4)))
        );
        // A mask inside a tree used by a node too.
        let filter = g2.add_mask_op(mask, NodeKind::MaskFilter).unwrap();
        let mut nodes = g2.nodes().to_vec();
        let grain = nodes.iter().position(|n| n.id == NodeId(3)).unwrap();
        nodes[grain].masks = vec![mask];
        assert_eq!(Graph::from_nodes(nodes), Err(GraphError::BadMask(mask)));
        assert!(g2.contains(filter));
        // A mask feeding nothing.
        let mut nodes = g.nodes().to_vec();
        nodes.push(Node {
            id: NodeId(9),
            kind: NodeKind::LinearMask,
            version: 1,
            enabled: true,
            input: None,
            masks: Vec::new(),
            second: None,
            branch: false,
            params: Params::default(),
            shape: None,
            name: None,
            preset: None,
        });
        assert_eq!(
            Graph::from_nodes(nodes),
            Err(GraphError::BadMask(NodeId(9)))
        );
    }

    fn ids(nodes: Vec<&Node>) -> Vec<u32> {
        nodes.iter().map(|n| n.id.0).collect()
    }

    #[test]
    fn branches_copy_merge_and_come_apart() {
        let mut g = standard();
        let mask = g.add_mask(NodeId(3), NodeKind::LinearMask).unwrap();
        // A copy of everything below Contrast, as a branch beside it, masks and all.
        let top = g.copy_branch(NodeId(2)).unwrap();
        let g = Graph::from_nodes(g.nodes().to_vec()).expect("valid");
        let kinds: Vec<_> = g.column(top).iter().map(|n| n.kind).collect();
        assert_eq!(kinds, [NodeKind::Grain, NodeKind::Border]);
        let first = g.node(top).unwrap();
        assert!(first.branch);
        assert_eq!(first.input, Some(NodeId(2)));
        let copied = g.mask_of(top).unwrap();
        assert_ne!(copied.id, mask);
        assert_eq!(copied.kind, NodeKind::LinearMask);
        assert_eq!(ids(g.chain_order()), [1, 2, 3, 4], "the main column stays");
        assert_eq!(g.branches(Some(NodeId(2))).count(), 1);
        assert_eq!(g.column_top(g.column_end(top)), top);
        // The file reads column by column.
        let order: Vec<u32> = g.nodes().iter().map(|n| n.id.0).collect();
        assert_eq!(&order[..5], &[1, 2, 3, mask.0, 4]);
        // Merged back: a Blend after the main column's end, reading the branch's end.
        let end = g.column_end(top);
        let mut g2 = g.clone();
        let mut b = g2.fresh(NodeKind::Blend, Params::defaults(NodeKind::Blend));
        b.input = Some(NodeId(4));
        b.second = Some(end);
        let blend = g2.insert(b);
        g2.check().unwrap();
        assert_eq!(g2.last(), Some(blend));
        assert_eq!(g2.output_end(Some(top)), Some(blend));
        assert_eq!(g2.output_end(Some(NodeId(1))), Some(blend));
        assert_eq!(g2.output_end(None), Some(blend));
        // Appending to the branch moves the merge onto the new end.
        let mut v = g2.fresh(NodeKind::Vignette, Params::defaults(NodeKind::Vignette));
        v.input = Some(end);
        let vignette = g2.insert(v);
        assert_eq!(g2.node(blend).unwrap().second, Some(vignette));
        // Removing the branch leaves the Blend reading the fork (an empty branch).
        for id in ids(g2.column(top)) {
            g2.remove(NodeId(id));
        }
        assert_eq!(g2.node(blend).unwrap().second, Some(NodeId(2)));
        g2.check().unwrap();
        // A node on that input starts a branch again.
        let n = g2.fresh(NodeKind::Grain, Params::defaults(NodeKind::Grain));
        let grain = g2.insert_on_second(n, blend).unwrap();
        let grain_node = g2.node(grain).unwrap();
        assert!(grain_node.branch && grain_node.input == Some(NodeId(2)));
        assert_eq!(g2.node(blend).unwrap().second, Some(grain));
        g2.check().unwrap();
        // A cycle through a second input, and two next nodes in a column, are rejected.
        let mut nodes = g2.nodes().to_vec();
        let i = nodes.iter().position(|n| n.id == blend).unwrap();
        nodes[i].second = Some(blend);
        assert!(matches!(
            Graph::from_nodes(nodes),
            Err(GraphError::Cycle(_))
        ));
        let mut nodes = g2.nodes().to_vec();
        let i = nodes.iter().position(|n| n.id == grain).unwrap();
        nodes[i].branch = false;
        assert!(matches!(
            Graph::from_nodes(nodes),
            Err(GraphError::BadBranch(_))
        ));
        // Only a Blend has a second input.
        let mut nodes = g2.nodes().to_vec();
        nodes[0].second = Some(NodeId(2));
        assert!(matches!(
            Graph::from_nodes(nodes),
            Err(GraphError::BadBranch(_))
        ));
    }

    #[test]
    fn inserting_and_moving_around_branches() {
        let mut g = standard();
        let top = g.copy_branch(NodeId(2)).unwrap();
        let copy_end = g.column_end(top);
        // On the wire into the branch's top: the new node starts the branch.
        let n = g.fresh(NodeKind::Vignette, Params::defaults(NodeKind::Vignette));
        let v = g.insert_above(n, top).unwrap();
        assert!(g.node(v).unwrap().branch);
        assert_eq!(g.node(v).unwrap().input, Some(NodeId(2)));
        assert!(!g.node(top).unwrap().branch);
        assert_eq!(g.node(top).unwrap().input, Some(v));
        // After the fork, in its column: the branch stays on the fork.
        let mut n = g.fresh(NodeKind::Clarity, Params::defaults(NodeKind::Clarity));
        n.input = Some(NodeId(2));
        let c = g.insert(n);
        assert_eq!(g.node(NodeId(3)).unwrap().input, Some(c));
        assert_eq!(g.node(v).unwrap().input, Some(NodeId(2)));
        g.check().unwrap();
        // Exposure into the branch, after its old top.
        g.move_node(NodeId(1), Some(top)).unwrap();
        assert_eq!(ids(g.chain_order()), [2, c.0, 3, 4]);
        assert_eq!(ids(g.column(top)), [v.0, top.0, 1, copy_end.0]);
        g.check().unwrap();
        // Border onto the wire into the branch's top: it starts the branch.
        g.move_above(NodeId(4), v).unwrap();
        assert_eq!(ids(g.chain_order()), [2, c.0, 3]);
        assert_eq!(ids(g.column(v)), [4, v.0, top.0, 1, copy_end.0]);
        assert!(g.node(NodeId(4)).unwrap().branch);
        g.check().unwrap();
        // Removing a branch's top: the next node starts it.
        g.remove(NodeId(4));
        assert!(g.node(v).unwrap().branch);
        assert_eq!(g.node(v).unwrap().input, Some(NodeId(2)));
        assert!(Graph::from_nodes(g.nodes().to_vec()).is_ok());
    }
}
