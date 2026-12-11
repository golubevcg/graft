//! The presets' picker (docs/PRODUCT.md, "Presets"): one grouped list, opened from the Preset
//! card (presets for the whole edit) or from a Preset node (its preset), and from Add node ›
//! Preset… (a new Preset node). Its rows, which of them are in view (their thumbnails are
//! rendered), and the graphs a preset makes: hovered (the preview on the photo) or chosen.

use std::sync::Arc;

use graft_core::presets::Preset;
use graft_core::{Command, Document, Graph, NodeId, NodeKind, Params, PresetLink};

use crate::user_presets::Library;

/// The Favourites group's id (the starred presets, first).
pub const FAVOURITES: &str = "favourites";
/// Heights of the list's rows (logical px, as Slint draws them): a group's title, a preset.
pub const HEADER_H: f32 = 26.0;
pub const ROW_H: f32 = 40.0;
/// How wide thumbnails are rendered (pixels; shown at 56 × 34 logical, about 2× on screen).
pub const THUMB_W: u32 = 160;

/// What the picker was opened for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// The Preset card: a preset for the whole edit.
    Whole,
    /// Preset node `NodeId`: its preset.
    Node(NodeId),
    /// A new Preset node where the add menu was opened (its mode and target, as `add_node`).
    Insert { mode: i32, target: Option<NodeId> },
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// A group's title: its presets (that the search finds), and whether it is folded.
    Group {
        id: String,
        name: String,
        count: usize,
        collapsed: bool,
    },
    /// A preset, in group `group` (the same preset is in Favourites too, if starred).
    Preset { id: String, group: String },
}

/// The open picker.
pub struct Picker {
    pub target: Target,
    pub search: String,
    pub rows: Vec<Row>,
    /// The part of the list in view: its top and height (logical px).
    pub top: f32,
    pub height: f32,
}

/// The list: Favourites (if any are starred), then every group in order, each with its
/// presets (the built-ins, then the user's by name). Searching lists the presets whose names
/// have `search` in them (any case), every group open, and hides the groups with none.
pub fn rows(lib: &Library, search: &str) -> Vec<Row> {
    let query = search.trim().to_lowercase();
    let found = |p: &Preset| query.is_empty() || p.name.to_lowercase().contains(&query);
    let mut out = Vec::new();
    let group = |id: &str, name: &str, members: Vec<&Preset>, out: &mut Vec<Row>| {
        if members.is_empty() && (!query.is_empty() || id == FAVOURITES) {
            return;
        }
        let collapsed = query.is_empty() && lib.is_collapsed(id);
        out.push(Row::Group {
            id: id.to_string(),
            name: name.to_uppercase(),
            count: members.len(),
            collapsed,
        });
        if !collapsed {
            out.extend(members.into_iter().map(|p| Row::Preset {
                id: p.id.clone(),
                group: id.to_string(),
            }));
        }
    };
    let starred: Vec<&Preset> = lib
        .all()
        .filter(|p| lib.is_favourite(p) && found(p))
        .collect();
    // Its star is drawn before its title.
    group(FAVOURITES, "Favourites", starred, &mut out);
    for g in lib.groups() {
        let members: Vec<&Preset> = lib.all().filter(|p| p.group == g.id && found(p)).collect();
        group(&g.id, &g.name, members, &mut out);
    }
    out
}

/// Where each row starts in the list (logical px).
pub fn tops(rows: &[Row]) -> Vec<f32> {
    let mut y = 0.0;
    rows.iter()
        .map(|r| {
            let top = y;
            y += match r {
                Row::Group { .. } => HEADER_H,
                Row::Preset { .. } => ROW_H,
            };
            top
        })
        .collect()
}

/// The presets of the rows in view (`top` and `height` of the list's visible part), each once,
/// in order: whose thumbnails to render. Folded groups have none.
pub fn in_view(rows: &[Row], top: f32, height: f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (row, y) in rows.iter().zip(tops(rows)) {
        if let Row::Preset { id, .. } = row
            && y + ROW_H > top
            && y < top + height
            && !out.contains(id)
        {
            out.push(id.clone());
        }
    }
    out
}

/// A Preset node's copy of preset `p` (the chain it goes into already has the camera's part),
/// following the preset.
pub fn link(p: &Preset) -> PresetLink {
    PresetLink {
        id: p.id.clone(),
        name: p.name.clone(),
        version: p.version,
        linked: true,
        graph: p.node_graph(),
    }
}

/// The command that puts a Preset node (at Mix 100) where the add menu was: `mode` and
/// `target` as `add_node` takes them (0 after, 1 above, 2 on a Blend's second input, 3 a new
/// branch).
pub fn insert_command(mode: i32, target: Option<NodeId>) -> Command {
    let (kind, params) = (NodeKind::Preset, Params::default());
    match (mode, target) {
        (1, Some(below)) => Command::InsertAbove {
            below,
            kind,
            params,
        },
        (2, Some(blend)) => Command::InsertOnSecond {
            blend,
            kind,
            params,
        },
        (3, from) => Command::StartBranch { from, kind, params },
        (_, after) => Command::InsertNode {
            after,
            kind,
            params,
        },
    }
}

/// Where a Preset node of `p` goes when asked for at (`mode`, `target`): there, unless the
/// preset frames the image (Crop, Border, Label, Reformat): then at the end of that column; or
/// has a Film in it and the standard curve comes later in the column (a RAW photo's Look, or
/// its Film set to None): then after that (before it, the picture the film makes would get the
/// curve too).
pub fn place(
    graph: &Graph,
    p: &Preset,
    mode: i32,
    target: Option<NodeId>,
) -> (i32, Option<NodeId>) {
    let link = link(p);
    if !link.changes_geometry() {
        let later = match (mode, target) {
            (0, after) => graph.look_after(after),
            (1, Some(below)) => graph.look_after(target).or_else(|| {
                let n = graph.node(below)?;
                n.standard_curve().then_some(below)
            }),
            _ => None,
        };
        return match later.filter(|_| link.makes_display()) {
            Some(look) => (0, Some(look)),
            None => (mode, target),
        };
    }
    let column_of = match (mode, target) {
        (3, _) | (_, None) => graph.last(),
        (_, Some(t)) => Some(t),
    };
    match column_of {
        Some(at) => (0, Some(graph.column_end(at))),
        None => (0, None),
    }
}

/// `graph` (viewing `view`) with a new Preset node of `p` at (`mode`, `target`) (see
/// [`place`]): the graph, what it views (the new node, if the view was where it went in, as
/// when adding any node), and the new node.
pub fn with_new_node(
    graph: &Graph,
    view: Option<NodeId>,
    p: &Preset,
    mode: i32,
    target: Option<NodeId>,
) -> Option<(Graph, Option<NodeId>, NodeId)> {
    let (mode, target) = place(graph, p, mode, target);
    let mut doc = Document::new(graph.clone());
    doc.set_view(view).ok()?;
    let id = doc.apply(insert_command(mode, target)).ok()??;
    doc.apply(Command::SetPreset {
        id,
        link: Box::new(link(p)),
    })
    .ok()?;
    Some(((**doc.graph()).clone(), doc.view(), id))
}

/// `graph` with Preset node `id` running preset `p` instead (its Mix and masks as they are).
pub fn with_preset(graph: &Graph, id: NodeId, p: &Preset) -> Option<Graph> {
    let mut doc = Document::new(graph.clone());
    doc.apply(Command::SetPreset {
        id,
        link: Box::new(link(p)),
    })
    .ok()?;
    Some((**doc.graph()).clone())
}

/// After where the eye is: what "Add as Preset node" from the Preset card adds after (a mask's
/// node for a mask; `None`: the photo).
pub fn after_view(graph: &Graph, view: Option<NodeId>) -> Option<NodeId> {
    view.and_then(|v| match graph.node(v) {
        Some(n) if n.kind.is_mask() => graph.mask_target(v).map(|t| t.id),
        _ => Some(v),
    })
}

/// What the viewer shows while a row is hovered (or a preset chosen waits on the box asking
/// whether it replaces the edit).
#[derive(Clone)]
pub struct Preview {
    /// The preset's id and name.
    pub id: String,
    pub name: String,
    pub graph: Arc<Graph>,
    pub view: Option<NodeId>,
    /// The Preset node it shows inside the chain (its card is outlined), if any.
    pub node: Option<NodeId>,
    /// Replacing the whole edit (the graph dims behind the picker).
    pub whole: bool,
}

/// `graph`'s linked Preset nodes brought up to date: those following a preset
/// that is newer in `lib` now. `None`: none were behind.
pub fn refreshed(graph: &Graph, lib: &Library) -> Option<Graph> {
    let behind: Vec<(NodeId, &Preset)> = graph
        .nodes()
        .iter()
        .filter_map(|n| {
            let link = n.preset.as_ref().filter(|l| l.linked)?;
            let p = lib.preset(&link.id)?;
            (p.version != link.version || p.name != link.name).then_some((n.id, p))
        })
        .collect();
    if behind.is_empty() {
        return None;
    }
    let mut doc = Document::new(graph.clone());
    for (id, p) in behind {
        doc.apply(Command::SetPreset {
            id,
            link: Box::new(link(p)),
        })
        .ok()?;
    }
    Some((**doc.graph()).clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_core::presets::{Saved, Start};

    fn lib() -> Library {
        Library::load(None)
    }

    #[test]
    fn the_list_is_grouped_and_searched_across_groups() {
        let mut lib = lib();
        let rows = rows(&lib, "");
        // No Favourites until one is starred; every group open, with its presets.
        assert!(
            matches!(&rows[0], Row::Group { id, count, collapsed: false, .. }
            if id == "natural" && *count == 5)
        );
        assert!(matches!(&rows[1], Row::Preset { id, .. } if id == "develop"));
        lib.set_favourite("warm", true).unwrap();
        lib.set_collapsed("natural", true).unwrap();
        let rows = super::rows(&lib, "");
        assert!(matches!(&rows[0], Row::Group { id, name, count: 1, .. }
            if id == FAVOURITES && name == "FAVOURITES"));
        assert!(
            matches!(&rows[1], Row::Preset { id, group } if id == "warm" && group == FAVOURITES)
        );
        // Natural folded: its title alone.
        assert!(matches!(&rows[2], Row::Group { id, collapsed: true, .. } if id == "natural"));
        assert!(matches!(&rows[3], Row::Group { id, .. } if id == "cinematic"));
        // Searching opens every group and hides those with nothing found.
        let found = super::rows(&lib, "WAR");
        let ids: Vec<String> = found
            .iter()
            .map(|r| match r {
                Row::Group { id, .. } => format!("[{id}]"),
                Row::Preset { id, .. } => id.clone(),
            })
            .collect();
        assert_eq!(
            ids,
            [
                "[favourites]",
                "warm",
                "[natural]",
                "warm",
                "[cinematic]",
                "warm-night",
                "[film]",
                "warm-portrait-400"
            ]
        );
    }

    #[test]
    fn the_rows_in_view_are_whose_thumbnails_render() {
        let lib = lib();
        let rows = rows(&lib, "");
        // Natural's title, then Develop and Clean in the first 100 px; a row partly in view
        // counts.
        assert_eq!(in_view(&rows, 0.0, 100.0), ["develop", "clean"]);
        assert_eq!(
            in_view(&rows, 0.0, 107.0),
            ["develop", "clean", "bright-and-airy"]
        );
        let tops = tops(&rows);
        assert_eq!(tops[2], HEADER_H + ROW_H);
        // Further down: none of the first.
        let far = in_view(&rows, 300.0, 80.0);
        assert!(!far.contains(&"develop".to_string()) && !far.is_empty());
    }

    #[test]
    fn a_preset_node_goes_where_asked_unless_it_frames() {
        let lib = lib();
        let develop = lib.preset("develop").unwrap();
        let (graph, view) = develop.build(None, 1);
        let at = graph.chain_order()[2].id;
        let warm = lib.preset("warm").unwrap();
        let (g, v, id) = with_new_node(&graph, Some(at), warm, 0, Some(at)).unwrap();
        let node = g.node(id).unwrap();
        assert_eq!((node.kind, node.input), (NodeKind::Preset, Some(at)));
        assert_eq!(node.preset.as_ref().unwrap().id, "warm");
        assert_eq!(
            v,
            Some(id),
            "the eye moves on to it, as when adding any node"
        );
        // Viewing the end: the eye stays.
        let (_, v, _) = with_new_node(&graph, view, warm, 0, Some(at)).unwrap();
        assert_eq!(v, view);
        // A framing preset (a Border) goes at the end of the column.
        let framed = lib.preset("standard").unwrap();
        let (g, _, id) = with_new_node(&graph, view, framed, 0, Some(at)).unwrap();
        assert_eq!(g.node(id).unwrap().input, graph.last());
        // Swapped for another: the same node, its Mix kept.
        let mut g2 = g.clone();
        let mut doc = Document::new(g2.clone());
        doc.apply(Command::SetParam {
            id,
            key: "mix".into(),
            value: 40.0.into(),
        })
        .unwrap();
        g2 = (**doc.graph()).clone();
        let swapped = with_preset(&g2, id, warm).unwrap();
        let n = swapped.node(id).unwrap();
        assert_eq!(n.preset.as_ref().unwrap().name, "Warm");
        assert_eq!(n.params.float(NodeKind::Preset, "mix"), 40.0);
    }

    #[test]
    fn a_film_preset_goes_after_the_look() {
        let lib = lib();
        // A RAW photo's chain: its Look is last, or its Film set to None does that job.
        let start = Some(Start::Guess);
        let (develop, _) = lib.preset("develop").unwrap().build(start, 1);
        let (clean, _) = lib.preset("clean").unwrap().build(start, 1);
        let film = lib.preset("cine-500t").unwrap();
        let warm = lib.preset("warm").unwrap();
        for (raw, kind) in [(develop, NodeKind::Film), (clean, NodeKind::Look)] {
            let look = raw
                .chain_order()
                .iter()
                .find(|n| n.kind == kind)
                .map(|n| n.id);
            let first = raw.continuation(None).map(|n| n.id);
            for (mode, target) in [(0, None), (0, first), (1, first), (1, look), (0, look)] {
                assert_eq!(
                    place(&raw, film, mode, target),
                    (0, look),
                    "{mode} {target:?}"
                );
                assert_eq!(place(&raw, warm, mode, target), (mode, target));
            }
            // A branch of its own has no Look: where asked.
            assert_eq!(place(&raw, film, 3, first), (3, first));
        }
        // And so does a JPEG's chain.
        let (jpeg, _) = lib.preset("develop").unwrap().build(None, 1);
        let first = jpeg.continuation(None).map(|n| n.id);
        assert_eq!(place(&jpeg, film, 0, first), (0, first));
    }

    fn grain(amount: f64) -> Saved {
        let grain = (NodeKind::Grain, Params::with(&[("amount", amount.into())]));
        Saved {
            graph: Graph::chain(&[grain]).unwrap(),
            view: None,
            camera: false,
            raw_only: Vec::new(),
        }
    }

    #[test]
    fn linked_preset_nodes_follow_their_preset() {
        let dir = std::env::temp_dir().join(format!("graft-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut lib = Library::load(Some(&dir));
        let mine = lib.save_new("Mine", "mine", grain(30.0)).unwrap();
        let (graph, view) = lib.preset("develop").unwrap().build(None, 1);
        let p = lib.preset(&mine).unwrap().clone();
        let (g, _, id) = with_new_node(&graph, view, &p, 0, view).unwrap();
        assert!(refreshed(&g, &lib).is_none());
        let newer = grain(60.0);
        lib.update(&mine, newer.clone()).unwrap();
        let updated = refreshed(&g, &lib).unwrap();
        let link = updated.node(id).unwrap().preset.as_ref().unwrap();
        assert_eq!((link.version, &link.graph), (2, &newer.graph));
        // Detached: it stays as it was.
        let mut doc = Document::new(g.clone());
        let mut detached = (**g.node(id).unwrap().preset.as_ref().unwrap()).clone();
        detached.linked = false;
        doc.apply(Command::SetPreset {
            id,
            link: Box::new(detached),
        })
        .unwrap();
        assert!(refreshed(doc.graph(), &lib).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
