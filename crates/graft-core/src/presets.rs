//! Presets (docs/PRODUCT.md, "Presets"): a saved graph with a name, a group, a version and a
//! favourite flag, one JSON file each (the nodes as in edit files). The built-in presets are
//! files shipped inside the app (`presets/*.json`, read-only); the user's own are files in
//! the app's `presets` folder (graft-app's `user_presets`), in the same format.
//!
//! **Develop** is a photo's edit laid out and at rest: framing, light, colour, effects, film,
//! border, label, every node at its neutral setting (they cost nothing until moved: see
//! [`NodeKind::is_neutral`]), its Film set to None.
//!
//! RAW photos get a built-in's graph plus what a camera does to its own JPEGs: the Lens node
//! first, the exposure it starts from ([`Start`]) on the main column's first Exposure, and the
//! Look node (scene light to the display) before each open column's Border, or at its end
//! (unless a Film does its job: one set to None too); and the nodes that are only for RAW
//! photos (`raw_only`: Develop's noise reduction and sharpening).

use std::sync::OnceLock;

use serde_json::json;

use crate::graph::{Graph, Node, NodeId};
use crate::node::{NodeKind, Params};

/// The preset file format this build writes (1: the first user presets, read too).
pub const FORMAT: u64 = 2;

/// What a new photo starts from.
pub const DEFAULT: &str = "develop";

/// The groups there are to start with: id and name. Users add, rename and reorder them.
pub const GROUPS: [(&str, &str); 6] = [
    ("natural", "Natural"),
    ("cinematic", "Cinematic"),
    ("film", "Film"),
    ("bw", "B&W"),
    ("frames", "Frames"),
    ("mine", "Mine"),
];

/// What most RAW photos' exposure starts near (stops): cameras meter middle grey about that
/// much below where a screen shows it.
const RAW_EV: f64 = 0.7;

/// Stops as the Exposure node holds them (its range), without the dust of adding and taking the
/// camera's part.
fn stops(ev: f64) -> f64 {
    ((ev * 1e6).round() / 1e6).clamp(-3.0, 3.0)
}

/// What a RAW photo's exposure starts at: the camera's part of it, which the first Exposure
/// node keeps (hidden) next to its value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    /// Measured: the stops that make the photo as bright as the camera's own picture of it.
    Measured(f64),
    /// Not measured yet: [`RAW_EV`] until the photo is first read ([`measured`]).
    Guess,
}

impl Start {
    /// In stops.
    pub fn ev(self) -> f64 {
        match self {
            Start::Measured(ev) => ev,
            Start::Guess => RAW_EV,
        }
    }

    /// What `graph`, a RAW photo's, was built with: its first Exposure says (`None`: it has
    /// none).
    pub fn of(graph: &Graph) -> Option<Start> {
        let n = graph.node(first_exposure(graph)?)?;
        Some(match n.params.bool(n.kind, "camera_guess") {
            true => Start::Guess,
            false => Start::Measured(n.params.float(n.kind, "camera")),
        })
    }
}

/// The main column's first Exposure.
fn first_exposure(graph: &Graph) -> Option<NodeId> {
    let chain = graph.chain_order();
    let n = chain.iter().find(|n| n.kind == NodeKind::Exposure)?;
    Some(n.id)
}

/// `graph` now that its photo is measured to start at `ev` stops: an exposure built on the
/// guess moves by what the guess was off, what was done to it kept. `None`: nothing guessed.
pub fn measured(graph: &Graph, ev: f64) -> Option<Graph> {
    let k = NodeKind::Exposure;
    let guessed = |n: &&Node| n.kind == k && n.params.bool(k, "camera_guess");
    let ids: Vec<NodeId> = graph.nodes().iter().filter(guessed).map(|n| n.id).collect();
    if ids.is_empty() {
        return None;
    }
    let mut out = graph.clone();
    for id in ids {
        if let Some(n) = out.node_mut(id) {
            let now = n.params.float(k, "ev") + ev - n.params.float(k, "camera");
            n.params.insert("ev".into(), stops(now).into());
            n.params.insert("camera".into(), ev.into());
            n.params.insert("camera_guess".into(), false.into());
        }
    }
    Some(out)
}

/// Where the user's presets go unless they choose a group.
pub const MINE: &str = "mine";

/// The built-in presets' files, in the picker's order within each group.
const BUILT_IN: [&str; 26] = [
    include_str!("../presets/develop.json"),
    include_str!("../presets/clean.json"),
    include_str!("../presets/bright-and-airy.json"),
    include_str!("../presets/warm.json"),
    include_str!("../presets/cool.json"),
    include_str!("../presets/teal-and-orange.json"),
    include_str!("../presets/warm-night.json"),
    include_str!("../presets/neon-night.json"),
    include_str!("../presets/moody.json"),
    include_str!("../presets/warm-portrait-400.json"),
    include_str!("../presets/fine-grain-100.json"),
    include_str!("../presets/cine-500t.json"),
    include_str!("../presets/faded-expired.json"),
    include_str!("../presets/classic-bw.json"),
    include_str!("../presets/high-contrast-bw.json"),
    include_str!("../presets/soft-matte-bw.json"),
    include_str!("../presets/gritty-400-bw.json"),
    include_str!("../presets/street-mono.json"),
    include_str!("../presets/gallery-white.json"),
    include_str!("../presets/instant.json"),
    include_str!("../presets/thin-black-line.json"),
    include_str!("../presets/caption.json"),
    include_str!("../presets/standard.json"),
    include_str!("../presets/soft-print.json"),
    include_str!("../presets/hard-light.json"),
    include_str!("../presets/two-ways.json"),
];

/// A preset: a graph to start an edit from (or run inside one, as a Preset node).
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    /// Stable id: a built-in's file name; a user preset's, given when it is first saved.
    pub id: String,
    pub name: String,
    /// The group's id (see [`GROUPS`]).
    pub group: String,
    /// Goes up each time the preset is updated (linked Preset nodes follow it).
    pub version: u32,
    /// Starred: also listed under Favourites (a built-in's is the user's, kept elsewhere).
    pub favourite: bool,
    pub graph: Graph,
    /// The node a photo made from it views (`None`: the main column's end).
    pub view: Option<NodeId>,
    /// Nodes only RAW photos get (cameras do that to their own JPEGs).
    pub raw_only: Vec<NodeId>,
    /// Whether a RAW photo gets the camera's part with it (a built-in, or a preset saved from
    /// an edit that had it: see [`from_edit`]).
    pub camera: bool,
    /// Shipped with the app: read-only.
    pub builtin: bool,
}

impl Preset {
    /// Reads a preset file. A user preset from before ids (format 1) has an empty id, for the
    /// caller to give it one.
    pub fn from_json(text: &str, builtin: bool) -> Result<Preset, String> {
        let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let format = v.get("format").and_then(|f| f.as_u64()).unwrap_or(1);
        if format > FORMAT {
            return Err(format!("preset format {format} is newer than this build"));
        }
        let nodes: Vec<Node> = serde_json::from_value(v.get("nodes").cloned().unwrap_or_default())
            .map_err(|e| e.to_string())?;
        let graph = Graph::from_nodes(nodes).map_err(|e| e.to_string())?;
        if graph.nodes().is_empty() {
            return Err("no nodes".into());
        }
        let text = |key: &str| v.get(key).and_then(|s| s.as_str()).map(str::to_string);
        let name = text("name").ok_or("no name")?;
        let view = v
            .get("view")
            .and_then(|n| n.as_u64())
            .map(|n| NodeId(n as u32))
            .filter(|id| graph.contains(*id));
        let raw_only = v
            .get("raw_only")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
            .filter_map(|n| Some(NodeId(n.as_u64()? as u32)))
            .filter(|id| graph.contains(*id))
            .collect();
        Ok(Preset {
            id: text("id").unwrap_or_default(),
            name,
            group: text("group").unwrap_or_else(|| MINE.to_string()),
            version: v
                .get("version")
                .and_then(|n| n.as_u64())
                .map_or(1, |n| n.max(1) as u32),
            favourite: v.get("favourite").and_then(|f| f.as_bool()) == Some(true),
            graph,
            view,
            raw_only,
            camera: v.get("camera").and_then(|c| c.as_bool()).unwrap_or(builtin),
            builtin,
        })
    }

    /// The preset as a file.
    pub fn to_json(&self) -> String {
        let mut file = json!({
            "format": FORMAT,
            "id": self.id,
            "name": self.name,
            "group": self.group,
            "version": self.version,
            "favourite": self.favourite,
            "nodes": self.graph.nodes(),
        });
        if let Some(view) = self.view {
            file["view"] = view.0.into();
        }
        if self.camera {
            file["camera"] = true.into();
        }
        if !self.raw_only.is_empty() {
            file["raw_only"] = json!(self.raw_only);
        }
        format!("{file:#}\n")
    }

    /// This preset's graph for a photo (a RAW, starting from `raw`, or `None`: a picture; see
    /// `camera`), its node ids from `first_id` on (above a graph's it replaces, so nothing
    /// still pointing at an old node finds a new one), and the node to view.
    pub fn build(&self, raw: Option<Start>, first_id: u32) -> (Graph, Option<NodeId>) {
        let (mut graph, mut view) = (self.graph.clone(), self.view);
        match raw {
            Some(start) if self.camera => (graph, view) = for_raw(&graph, view, start),
            Some(_) => {}
            // Saved from a RAW photo, for a picture: without the camera's part.
            None => {
                (graph, view) = graph.without(view, |n| {
                    self.raw_only.contains(&n.id) || self.camera && n.kind == NodeKind::Look
                });
            }
        }
        // A Film reads what this photo is, whatever the preset was saved from.
        graph.set_film_inputs(raw.is_none());
        let index = view.and_then(|v| graph.nodes().iter().position(|n| n.id == v));
        let graph = graph.renumbered(first_id.max(1));
        let view = index.map(|i| graph.nodes()[i].id).or_else(|| graph.last());
        (graph, view)
    }
}

impl Preset {
    /// Its graph as a Preset node runs it: the chain it goes into already has the camera's
    /// part, so without the Look of the RAW photo it was saved from, what only RAWs get, and
    /// a Film set to None.
    pub fn node_graph(&self) -> Graph {
        let gone = |n: &Node| {
            self.raw_only.contains(&n.id) || n.no_film() || self.camera && n.kind == NodeKind::Look
        };
        self.graph.without(None, gone).0
    }
}

/// An edit as a preset keeps it ([`from_edit`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub graph: Graph,
    pub view: Option<NodeId>,
    /// See [`Preset::camera`] and [`Preset::raw_only`].
    pub camera: bool,
    pub raw_only: Vec<NodeId>,
}

/// What a photo's edit (`graph`, viewing `view`) is saved as: the nodes `keep` as a chain
/// (`None`: the whole graph, with its view), and whether a RAW photo gets the camera's part
/// with it ([`Preset::camera`]). From an edit that had that part it does: a RAW's (the first
/// Exposure is saved without the camera's part of it, which every RAW gets its own of, with
/// its Lens and Look), or a JPEG's, as the camera did it already. So it looks the same on
/// another photo, RAW or JPEG, whatever was kept. A RAW's noise reduction and sharpening as
/// they came are the camera's part too: JPEGs don't get them.
pub fn from_edit(graph: &Graph, view: Option<NodeId>, keep: Option<&[NodeId]>, raw: bool) -> Saved {
    let camera = match raw {
        true => graph.last().is_some_and(|end| {
            graph.node(end).is_some_and(|n| n.makes_display()) || graph.display_before(end, false)
        }),
        // A Look on a JPEG was put there on purpose.
        false => graph.nodes().iter().all(|n| n.kind != NodeKind::Look),
    };
    let start = Start::of(graph).unwrap_or(Start::Guess);
    // This photo's start isn't the preset's.
    let k = NodeKind::Exposure;
    let mut plain = graph.clone();
    let exposures: Vec<NodeId> = (graph.nodes().iter().filter(|n| n.kind == k))
        .map(|n| n.id)
        .collect();
    for id in exposures {
        for key in ["camera", "camera_guess"] {
            if let (Some(n), Some(spec)) = (plain.node_mut(id), k.spec().param(key)) {
                n.params.insert(key.into(), spec.default_value());
            }
        }
    }
    let mut out = plain.clone();
    if raw
        && camera
        && let Some(n) = first_exposure(graph).and_then(|id| out.node_mut(id))
    {
        let ev = n.params.float(k, "ev") - start.ev();
        n.params.insert("ev".into(), stops(ev).into());
    }
    let as_it_came = |n: &&Node| {
        raw && camera
            && matches!(n.kind, NodeKind::NoiseReduction | NodeKind::Sharpen)
            && (n.enabled && n.masks.is_empty())
            && n.params == Params::defaults(n.kind)
    };
    let saved = |graph: Graph, view| Saved {
        raw_only: (graph.nodes().iter().filter(as_it_came))
            .map(|n| n.id)
            .collect(),
        graph,
        view,
        camera,
    };
    match keep {
        Some(ids) => saved(out.extract(ids), None),
        None if !(raw && camera) => saved(out, view),
        None => {
            let whole = Preset {
                id: String::new(),
                name: String::new(),
                group: String::new(),
                version: 1,
                favourite: false,
                graph: out,
                view,
                raw_only: Vec::new(),
                camera,
                builtin: false,
            };
            // An edit without all of the camera's part (its Lens removed, say) is kept as it is.
            match whole.build(Some(start), 1).0.same_as(graph) {
                true => saved(whole.graph, view),
                false => Saved {
                    graph: plain,
                    view,
                    camera: false,
                    raw_only: Vec::new(),
                },
            }
        }
    }
}

/// The built-in presets, in the picker's order.
pub fn builtins() -> &'static [Preset] {
    static ALL: OnceLock<Vec<Preset>> = OnceLock::new();
    ALL.get_or_init(|| {
        BUILT_IN
            .iter()
            .map(|text| Preset::from_json(text, true).expect("a built-in preset reads"))
            .collect()
    })
}

/// A built-in preset by id, or by name (edits saved before ids name it).
pub fn builtin(key: &str) -> Option<&'static Preset> {
    let all = builtins();
    all.iter()
        .find(|p| p.id == key)
        .or_else(|| all.iter().find(|p| p.name == key))
}

/// Built-in preset `key`'s graph for a photo (see [`Preset::build`]).
pub fn build(key: &str, raw: Option<Start>, first_id: u32) -> Option<(Graph, Option<NodeId>)> {
    builtin(key).map(|p| p.build(raw, first_id))
}

/// What a camera does to its own JPEGs, added to a built-in for a RAW photo: the Lens node
/// first, the photo's start on the main column's first Exposure (one added after the Lens if
/// there is none), and a Look before each open column's closing Border (and the Labels and Borders
/// after it, whose colours are the display's), or at its end. A column with a Film (or a Look)
/// is a picture already. The view moves with a Look added after it.
fn for_raw(graph: &Graph, view: Option<NodeId>, start: Start) -> (Graph, Option<NodeId>) {
    let mut nodes: Vec<Node> = graph.nodes().to_vec();
    let mut next = graph.next_id().0;
    let mut fresh = |kind: NodeKind, params: Params, input: Option<NodeId>| {
        let id = NodeId(next);
        next += 1;
        Node {
            id,
            kind,
            version: kind.spec().version,
            enabled: true,
            input,
            masks: Vec::new(),
            second: None,
            branch: false,
            params: params.complete(kind).expect("valid settings"),
            shape: None,
            name: None,
            preset: None,
        }
    };
    let find = |nodes: &mut Vec<Node>, id: NodeId| nodes.iter().position(|n| n.id == id);
    // The Lens, first: whatever read the photo reads it.
    let lens = match nodes.iter().find(|n| n.kind == NodeKind::Lens) {
        Some(l) => l.id,
        None => {
            let lens = fresh(NodeKind::Lens, Params::default(), None);
            for n in nodes.iter_mut() {
                if n.input.is_none() && !n.kind.is_mask() {
                    n.input = Some(lens.id);
                }
            }
            let id = lens.id;
            nodes.push(lens);
            id
        }
    };
    // The photo's start on the main column's first Exposure, else a new one after the Lens.
    let start_from = |params: &mut Params| {
        let ev = params.float(NodeKind::Exposure, "ev") + start.ev();
        params.insert("ev".into(), stops(ev).into());
        params.insert("camera".into(), start.ev().into());
        params.insert("camera_guess".into(), (start == Start::Guess).into());
    };
    match first_exposure(graph).and_then(|id| find(&mut nodes, id)) {
        Some(i) => start_from(&mut nodes[i].params),
        None => {
            let mut e = fresh(NodeKind::Exposure, Params::default(), Some(lens));
            start_from(&mut e.params);
            for n in nodes.iter_mut() {
                if n.input == Some(lens) && !n.branch {
                    n.input = Some(e.id);
                }
            }
            nodes.push(e);
        }
    }
    // A Look before each open column's Border, or after its end.
    let tops: Vec<NodeId> = graph
        .continuation(None)
        .into_iter()
        .chain(graph.nodes().iter().filter(|n| n.branch))
        .map(|n| n.id)
        .collect();
    let mut view = view;
    for top in tops {
        let end = graph.column_end(top);
        if graph.blends_of(end).next().is_some() {
            continue; // Merged back: the Look goes after the merge, in that column.
        }
        if graph
            .node(end)
            .is_some_and(|n| n.makes_display() || graph.display_before(end, false))
        {
            continue;
        }
        // The first of the Borders and Labels that close the column.
        let framing = |id: NodeId| {
            graph
                .node(id)
                .filter(|n| matches!(n.kind, NodeKind::Border | NodeKind::Label))
        };
        let mut close = end;
        while let Some(before) = framing(close)
            .filter(|n| !n.branch)
            .and_then(|n| n.input)
            .filter(|id| framing(*id).is_some())
        {
            close = before;
        }
        let Some(i) = find(&mut nodes, close) else {
            continue;
        };
        if framing(close).is_some() {
            let mut look = fresh(NodeKind::Look, Params::default(), nodes[i].input);
            look.branch = nodes[i].branch;
            nodes[i].input = Some(look.id);
            nodes[i].branch = false;
            nodes.push(look);
        } else {
            let look = fresh(NodeKind::Look, Params::default(), Some(end));
            if view == Some(end) {
                view = Some(look.id);
            }
            nodes.push(look);
        }
    }
    let mut out = Graph::from_nodes(nodes).expect("a RAW preset stays valid");
    out.normalize_order();
    (out, view)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_builds_for_jpegs_and_raws() {
        let mut ids = std::collections::HashSet::new();
        for p in builtins() {
            assert!(ids.insert(p.id.as_str()), "{} twice", p.id);
            assert!(GROUPS.iter().any(|(g, _)| *g == p.group), "{}", p.id);
            for raw in [false, true] {
                let (graph, view) = p.build(raw.then_some(Start::Guess), 1);
                assert!(view.is_some_and(|v| graph.contains(v)), "{}", p.id);
                let kinds: Vec<_> = graph.chain_order().iter().map(|n| n.kind).collect();
                assert_eq!(
                    kinds.first() == Some(&NodeKind::Lens),
                    raw,
                    "{} {raw}",
                    p.id
                );
                // A RAW file's light is made a picture once: by the Look, or by a Film.
                let film = graph.nodes().iter().find(|n| n.kind == NodeKind::Film);
                let look = kinds.contains(&NodeKind::Look);
                assert_eq!(look, raw && film.is_none(), "{} {raw}", p.id);
                if let Some(f) = film {
                    let input = if raw { "scene" } else { "display" };
                    assert_eq!(f.params.choice(NodeKind::Film, "input"), input, "{}", p.id);
                }
                // Borders and Labels are in the display's colours: after the Look.
                if raw {
                    let framing = |k: &NodeKind| matches!(k, NodeKind::Border | NodeKind::Label);
                    let first = kinds.iter().position(framing).unwrap_or(kinds.len());
                    assert!(kinds[first..].iter().all(framing), "{} {kinds:?}", p.id);
                }
            }
        }
        assert!(build("Nope", None, 1).is_none());
        assert!(builtin(DEFAULT).is_some());
        // Edits saved before ids name their preset.
        assert_eq!(
            builtin("Street mono").map(|p| p.id.as_str()),
            Some("street-mono")
        );
    }

    #[test]
    fn the_shipped_presets_are_all_there() {
        let count = |group: &str| builtins().iter().filter(|p| p.group == group).count();
        assert_eq!(
            GROUPS.map(|(id, _)| count(id)),
            [5, 4, 4, 5, 8, 0],
            "natural, cinematic, film, bw, frames, mine"
        );
        // Only the frames can't be mixed over an edit (and the older ones with a Border).
        for p in builtins() {
            let frames = p.graph.nodes().iter().any(|n| {
                matches!(
                    n.kind,
                    NodeKind::Crop | NodeKind::Border | NodeKind::Label | NodeKind::Reformat
                )
            });
            let allowed = p.group == "frames" || ["develop", "street-mono"].contains(&&*p.id);
            assert_eq!(frames, allowed, "{}", p.id);
            let link = crate::graph::PresetLink {
                id: p.id.clone(),
                name: p.name.clone(),
                version: 1,
                linked: true,
                graph: p.node_graph(),
            };
            // A frame at rest (Develop's) doesn't frame anything.
            let framing = frames && p.id != "develop";
            assert_eq!(link.changes_geometry(), framing, "{}", p.id);
            // As saved: nothing left at a value the node would clamp or refuse.
            assert!(Graph::from_nodes(p.graph.nodes().to_vec()).is_ok());
        }
    }

    /// `graph`'s settings by node: the first of `kind`, its `key`.
    fn value(graph: &Graph, kind: NodeKind, key: &str) -> Option<f64> {
        let chain = graph.chain_order();
        let n = chain.iter().find(|n| n.kind == kind)?;
        Some(n.params.float(kind, key))
    }

    #[test]
    fn develop_is_an_edit_at_rest() {
        use NodeKind::*;
        let kinds = |g: &Graph| g.chain_order().iter().map(|n| n.kind).collect::<Vec<_>>();
        let (graph, view) = build("develop", None, 1).unwrap();
        let picture = [
            Crop,
            Exposure,
            WhiteBalance,
            ColourCorrect,
            Grade,
            Clarity,
            Vignette,
            Film,
            Border,
            Label,
        ];
        assert_eq!(kinds(&graph), picture);
        assert_eq!(view, graph.last());
        // Every node is there and changes nothing until it is moved.
        for n in graph.nodes() {
            assert!(n.kind.is_neutral(&n.params), "{:?} is not neutral", n.kind);
        }
        assert_eq!(graph.output_size(graph.last(), (600, 400)), (600, 400));
        // A RAW file: the camera's part (Lens, its exposure, colour noise, sharpening), and
        // the Film, set to None, gives its light the standard curve: no Look.
        let (raw, _) = build("develop", Some(Start::Measured(0.95)), 1).unwrap();
        assert_eq!(
            kinds(&raw),
            [
                Lens,
                Crop,
                NoiseReduction,
                Exposure,
                WhiteBalance,
                ColourCorrect,
                Grade,
                Clarity,
                Vignette,
                Sharpen,
                Film,
                Border,
                Label,
            ]
        );
        assert_eq!(value(&raw, Exposure, "ev"), Some(0.95));
        assert_eq!(value(&raw, Sharpen, "amount"), Some(40.0));
        assert_eq!(value(&raw, NoiseReduction, "colour"), Some(25.0));
        let film = |g: &Graph| g.nodes().iter().find(|n| n.kind == Film).unwrap().clone();
        assert!(film(&raw).standard_curve() && film(&raw).makes_display());
        assert!(!film(&graph).makes_display());
        let flat = raw.expanded().into_owned();
        assert_eq!(flat.node(film(&raw).id).unwrap().kind, Look);
    }

    #[test]
    fn a_start_is_kept_and_put_right_once_measured() {
        let k = NodeKind::Exposure;
        let warm = builtin("bright-and-airy").unwrap();
        let own = value(&warm.graph, k, "ev").unwrap();
        // Built before its photo is read: a guess, then what it measures at.
        let (guessed, _) = warm.build(Some(Start::Guess), 1);
        assert_eq!(Start::of(&guessed), Some(Start::Guess));
        assert_eq!(value(&guessed, k, "ev"), Some(stops(own + RAW_EV)));
        let right = measured(&guessed, 0.2).unwrap();
        assert_eq!(right, warm.build(Some(Start::Measured(0.2)), 1).0);
        assert_eq!(Start::of(&right), Some(Start::Measured(0.2)));
        // Once only, and never an edit from before starts were kept.
        assert!(measured(&right, 1.0).is_none());
        let (old, _) = warm.build(Some(Start::Measured(RAW_EV)), 1);
        assert!(measured(&old, 1.0).is_none());
        // What was done to it meanwhile is kept.
        let id = first_exposure(&guessed).unwrap();
        let mut moved = guessed.clone();
        let n = moved.node_mut(id).unwrap();
        n.params.insert("ev".into(), (RAW_EV + 0.5).into());
        assert_eq!(value(&measured(&moved, 0.2).unwrap(), k, "ev"), Some(0.7));
    }

    #[test]
    fn two_ways_branches_after_contrast_and_views_the_branch() {
        for raw in [false, true] {
            let start = raw.then_some(Start::Guess);
            let (graph, view) = build("two-ways", start, 1).unwrap();
            let branch: Vec<_> = graph.nodes().iter().filter(|n| n.branch).collect();
            assert_eq!(branch.len(), 1);
            let fork = branch[0].input.and_then(|f| graph.node(f)).unwrap();
            assert_eq!(fork.kind, NodeKind::Contrast);
            assert_eq!(view, Some(graph.column_end(branch[0].id)));
            // RAW: a Look before each column's Border.
            let ends: Vec<_> = [graph.last().unwrap(), view.unwrap()]
                .iter()
                .map(|e| {
                    let n = graph.node(*e).unwrap();
                    (n.kind, n.input.and_then(|i| graph.node(i)).unwrap().kind)
                })
                .collect();
            let before = if raw { NodeKind::Look } else { NodeKind::Grain };
            assert_eq!(ends, vec![(NodeKind::Border, before); 2]);
        }
    }

    #[test]
    fn a_preset_matches_itself_whatever_its_ids() {
        let raw = Some(Start::Measured(0.4));
        let (a, _) = build("two-ways", raw, 1).unwrap();
        let (b, _) = build("two-ways", raw, 40).unwrap();
        assert!(a.same_as(&b));
        let (c, _) = build("two-ways", None, 1).unwrap();
        assert!(!a.same_as(&c));
        let (d, _) = build("standard", None, 1).unwrap();
        assert!(!c.same_as(&d));
    }

    fn preset(saved: Saved) -> Preset {
        Preset {
            graph: saved.graph,
            view: saved.view,
            camera: saved.camera,
            raw_only: saved.raw_only,
            builtin: false,
            ..builtin("clean").unwrap().clone()
        }
    }

    fn count(g: &Graph, kind: NodeKind) -> usize {
        g.nodes().iter().filter(|n| n.kind == kind).count()
    }

    #[test]
    fn a_preset_saved_from_a_raw_photo_fits_raws_and_jpegs() {
        use NodeKind::*;
        // A RAW photo that starts at +0.4, its exposure raised by 0.35, with a Contrast.
        let start = Some(Start::Measured(0.4));
        let set = |g: &mut Graph, kind: NodeKind, key: &str, v: f64| {
            let id = g.nodes().iter().find(|n| n.kind == kind).unwrap().id;
            g.node_mut(id).unwrap().params.insert(key.into(), v.into());
        };
        for id in ["develop", "clean"] {
            let (mut edit, _) = build(id, start, 1).unwrap();
            set(&mut edit, Exposure, "ev", 0.75);
            let (looks, looked) = (count(&edit, Look), id == "clean");
            assert_eq!(looks, looked as usize);

            // All of it: on that RAW, the edit as it was; on another, from its own start; on a
            // JPEG, without the camera's part.
            let whole = preset(from_edit(&edit, edit.last(), None, true));
            assert!(whole.camera);
            let (on_raw, view) = whole.build(start, 50);
            assert!(on_raw.same_as(&edit) && view == on_raw.last(), "{id}");
            let (other, _) = whole.build(Some(Start::Measured(1.1)), 50);
            assert_eq!(value(&other, Exposure, "ev"), Some(1.45));
            let (on_jpeg, view) = whole.build(None, 50);
            assert_eq!(value(&on_jpeg, Exposure, "ev"), Some(0.35));
            for camera in [Look, Sharpen, NoiseReduction] {
                assert_eq!(count(&on_jpeg, camera), 0, "{id} {camera:?}");
            }
            assert_eq!(view, on_jpeg.last());

            // Without the per-photo nodes (the save box's default): a RAW still gets its part.
            let keep: Vec<NodeId> = edit
                .nodes()
                .iter()
                .filter(|n| ![Lens, Exposure].contains(&n.kind))
                .map(|n| n.id)
                .collect();
            let look = preset(from_edit(&edit, edit.last(), Some(&keep), true));
            let (on_raw, _) = look.build(start, 50);
            assert_eq!(value(&on_raw, Exposure, "ev"), Some(0.4));
            assert_eq!((count(&on_raw, Look), count(&on_raw, Lens)), (looks, 1));
            let (on_jpeg, _) = look.build(None, 50);
            assert_eq!(value(&on_jpeg, Exposure, "ev"), None);
            // As a Preset node: what the chain it goes into has already isn't done twice.
            let node = look.node_graph();
            for camera in [Look, Film, Sharpen, NoiseReduction] {
                assert_eq!(count(&node, camera), 0, "{id} {camera:?}");
            }
        }
        // Sharpening that was changed is part of the look: JPEGs get it too.
        let (mut edit, _) = build("develop", start, 1).unwrap();
        set(&mut edit, Sharpen, "amount", 80.0);
        let sharp = preset(from_edit(&edit, edit.last(), None, true));
        let (on_jpeg, _) = sharp.build(None, 1);
        assert_eq!(
            (count(&on_jpeg, Sharpen), count(&on_jpeg, NoiseReduction)),
            (1, 0)
        );
        assert!(sharp.build(start, 1).0.same_as(&edit));
    }

    #[test]
    fn a_preset_saved_from_a_jpeg_fits_raws() {
        use NodeKind::*;
        // The camera did its part of a JPEG: a RAW gets that part, then the same edit.
        let (jpeg, view) = build("standard", None, 1).unwrap();
        let saved = from_edit(&jpeg, view, None, false);
        assert_eq!(
            (&saved.graph, saved.view, saved.camera),
            (&jpeg, view, true)
        );
        let start = Some(Start::Measured(0.4));
        let on_raw = preset(saved).build(start, 1).0;
        assert!(on_raw.same_as(&build("standard", start, 1).unwrap().0));
        // With a Look put there on purpose, or from a RAW edit without the camera's part: as
        // it is.
        let looked = Graph::chain(&[(Look, Params::default())]).unwrap();
        let saved = preset(from_edit(&looked, None, None, false));
        assert!(!saved.camera && saved.build(None, 1).0.same_as(&looked));
        let saved = from_edit(&jpeg, None, None, true);
        assert_eq!((saved.graph, saved.camera), (jpeg, false));
    }

    #[test]
    fn a_preset_file_reads_back_as_written() {
        // A copy of a built-in keeps the camera's part (and Develop its nodes for RAWs).
        for id in ["bright-and-airy", "develop"] {
            let mut p = builtin(id).unwrap().clone();
            p.builtin = false;
            p.favourite = true;
            p.version = 3;
            let back = Preset::from_json(&p.to_json(), false).unwrap();
            assert_eq!(back, p);
            for raw in [None, Some(Start::Guess)] {
                assert_eq!(back.build(raw, 1), builtin(id).unwrap().build(raw, 1));
            }
        }
        // A first-format user preset (no id, group or version).
        let old = r#"{"format": 1, "name": "Mine", "kind": "graph",
            "nodes": [{"id": 1, "type": "exposure", "version": 1, "enabled": true,
                       "input": null, "params": {"ev": 0.4}}]}"#;
        let old = Preset::from_json(old, false).unwrap();
        assert_eq!(
            (old.id.as_str(), old.group.as_str(), old.version),
            ("", MINE, 1)
        );
        assert!(!old.camera && old.build(Some(Start::Guess), 1).0.same_as(&old.graph));
        assert!(Preset::from_json(r#"{"format": 9, "name": "x", "nodes": []}"#, false).is_err());
    }
}
