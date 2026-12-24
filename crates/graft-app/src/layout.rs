//! Where everything on the node canvas goes (docs/UI_SPEC.md, "Node area"). Users connect
//! nodes; the layout places them: the Preset card at the top is where the graph starts (the
//! photo), the main column runs straight down from it through every node's image input, and
//! each branch is a column to the right of the column it starts from. Masks stay out of the
//! way: a node's masks are badges on its top border, and only the open mask's chain (mask
//! focus) is laid out, right of the column of the first node using it, its bottom above every
//! node using it (they drop below it), its wire fanning out to each of them.
//! Base units (the canvas zoom multiplies them), from the Preset card's top-left corner: nothing
//! is above it.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use graft_core::{Graph, Node, NodeId, NodeKind};

use crate::paths::{self, Seg};

/// Card widths: an image node (as wide as the node area makes it, see [`node_w`]; this until it
/// does: a 392 px area at rest), a mask node (fixed, so the spine's names stay in view beside
/// an open chain).
pub const NODE_W: f32 = 394.0;
pub const MASK_W: f32 = 160.0;
/// The narrowest an image card gets (a 312 px node area at rest).
pub const MIN_NODE_W: f32 = 305.0;
/// Between columns, and between a column and the open chain.
pub const GAP: f32 = 28.0;
/// Between rows in a column (about 6 px at rest): a straight chain draws no wires, the list's
/// order is the chain.
pub const SPACING: f32 = 7.0;
/// Between cards in the open mask's chain (its dashed wires show).
pub const CHAIN_SPACING: f32 = 18.0;
/// Between nodes where a wire runs across the gap: under a node a branch starts from, above a
/// Blend taking a branch, above a node the open mask's wire turns into, and above a mask
/// chain's side column.
pub const WIDE_SPACING: f32 = 32.0;
/// Between the open chain's bottom and the top of the nodes it feeds.
pub const MASK_DROP: f32 = 32.0;
/// How far above a node the open chain's wire turns towards it.
pub const FAN_DROP: f32 = 16.0;
/// How far below a fork its wire turns towards the branch.
pub const FORK_DROP: f32 = 20.0;
/// An empty branch's lane (its wire only).
pub const EMPTY_W: f32 = 24.0;
/// Corner radii: wires, forks.
pub const WIRE_R: f32 = 14.0;
pub const FORK_R: f32 = 8.0;
/// Where a Merge's side input sits along a mask card's top edge.
pub const SIDE_AT: f32 = 0.8;
/// A collapsed card's height (`ui_model` makes the real heights).
pub const HEADER: f32 = 44.0;
/// The Preset card at (0, 0), as wide as a node: what reads "the photo" (`None`) wires from
/// its bottom, at [`image_at`].
pub const PRESET_H: f32 = 44.0;
/// The ⊕ circle.
pub const PLUS: f32 = 17.0;
/// Mask wires' dashes.
pub const DASH: (f32, f32) = (4.0, 3.5);
/// Mask badges on a node's top border (half above it): between two, and the widest one gets
/// (its name elided past that; about 120 px at rest).
pub const BADGE_GAP: f32 = 4.0;
pub const BADGE_MAX: f32 = 132.0;
/// The header's buttons at a card's right end (viewer, disable): badges stop short of them.
pub const FLAGS_W: f32 = 58.0;
/// The empty mask input (a strip where a badge would go), and the open mask's contact strip
/// (where its wire comes in).
pub const ADD_W: f32 = 24.0;
pub const OPEN_W: f32 = 24.0;
/// The open chain's name above it.
pub const LABEL_H: f32 = 16.0;

thread_local! {
    static WIDTH: Cell<f32> = const { Cell::new(NODE_W) };
}

/// An image card's width: the node area's at rest, less a margin either side.
pub fn node_w() -> f32 {
    WIDTH.with(Cell::get)
}

/// Sets the image cards' width (whole base units, at least [`MIN_NODE_W`]); whether it
/// changed.
pub fn set_node_w(w: f32) -> bool {
    let w = w.round().max(MIN_NODE_W);
    WIDTH.with(|c| c.replace(w) != w)
}

/// The image input on a node's top edge, 35 left of the centre: the column's wire runs
/// straight through it on every node.
pub fn image_at() -> f32 {
    node_w() / 2.0 - 35.0
}

/// The second input (its masks, a Blend's branch): halfway from the image input to the right
/// edge.
pub fn second_at() -> f32 {
    (image_at() + node_w()) / 2.0
}

/// How far right a node's badges reach (the rest as "+N"): short of the header's buttons.
pub fn badge_end() -> f32 {
    node_w() - FLAGS_W - 4.0
}

/// How far left a row of badges too long to sit centred may start: clear of the column's
/// wire.
pub fn badge_min() -> f32 {
    image_at() + 14.0
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardPlace {
    pub id: NodeId,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub mask: bool,
}

/// What adding on a wire means.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// Nothing (the wire to a branch about to start, a second wire out of the open chain).
    None,
    /// A node on the wire into image node `below`.
    Above(NodeId),
    /// A node on Blend `blend`'s second input.
    Second(NodeId),
    /// A mask wire: a mask operation below mask node `above`.
    Mask(NodeId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct WirePlace {
    /// Path commands, and where they are (x, y, width, height, with a margin).
    pub path: String,
    pub bounds: [f32; 4],
    pub mask: bool,
    /// It is drawn: a fork's, both into a Blend or Switch, a mask's. Any other straight run down
    /// a column is not (the order of the rows says it); it is only where its ⊕ and a dropped
    /// node go.
    pub drawn: bool,
    /// Where its ⊕ shows on hover.
    pub mid: [f32; 2],
    pub target: Target,
    /// The node it comes from.
    pub from: Option<NodeId>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SocketKind {
    /// A Blend's or Switch's first input, its own column's (what it reads): a click for the ⊕
    /// menu of the wire into it.
    First { join: NodeId, from: Option<NodeId> },
    /// A Blend's or Switch's second input: click for its ⊕ menu, drag to connect it.
    Second { join: NodeId },
    /// A Merge's side input (click: choose its mask).
    MergeSide { merge: NodeId, has: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SocketPlace {
    /// Its centre.
    pub x: f32,
    pub y: f32,
    pub mask: bool,
    pub kind: SocketKind,
}

/// What sits on a node's top border at its mask input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BadgeKind {
    /// A mask, by name (click: open it).
    Mask,
    /// The open mask: its wire comes in here.
    Open,
    /// The masks that don't fit, counted.
    More(usize),
    /// The empty mask input, after the masks (click: a new mask, or one already made).
    Add,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BadgePlace {
    pub node: NodeId,
    pub kind: BadgeKind,
    /// The mask (its root): `Mask` and `Open`; for "+N", the first it hides.
    pub root: Option<NodeId>,
    /// "+N": the masks it stands for.
    pub hidden: Vec<NodeId>,
    /// Its left end and width; `y` is the node's top border, its centre line.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub text: String,
    /// Other nodes use the mask too.
    pub shared: bool,
}

/// The open mask's chain: where it is, and its name above it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChainPlace {
    pub root: NodeId,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// The name's left end and top.
    pub label: [f32; 2],
}

/// An output with nothing connected (a column's end), where the chain continues.
#[derive(Clone, Debug, PartialEq)]
pub struct PlugPlace {
    /// Its centre.
    pub x: f32,
    pub y: f32,
    /// The node it continues (`None`: an empty graph, or a branch from the photo).
    pub after: Option<NodeId>,
    /// It ends a branch (which can be merged back).
    pub branch: bool,
    /// An empty branch from `after`, waiting for its first node.
    pub ghost: bool,
}

/// A column of image cards, or an empty branch's ⊕: where it is (the graph moves sideways only
/// by itself, so one out of view gets a tab at the node area's edge that glides to it).
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnPlace {
    /// Its cards' left and right edges.
    pub x0: f32,
    pub x1: f32,
    /// Its first card's top and height (an empty branch: its ⊕'s).
    pub y0: f32,
    pub h0: f32,
    /// Its first node (`None`: an empty branch waiting for one).
    pub first: Option<NodeId>,
    /// The node it branches from (`None`: the main column, or a branch from the photo), and its
    /// nodes, top to bottom.
    pub fork: Option<NodeId>,
    pub nodes: Vec<NodeId>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// The image nodes first (so opening a chain only adds cards after them), then the open
    /// chain's.
    pub cards: Vec<CardPlace>,
    pub wires: Vec<WirePlace>,
    pub sockets: Vec<SocketPlace>,
    pub plugs: Vec<PlugPlace>,
    /// The main column first, then the branches (and an empty one being started).
    pub columns: Vec<ColumnPlace>,
    pub badges: Vec<BadgePlace>,
    pub chain: Option<ChainPlace>,
    /// From x 0, and from `top` to `bottom`.
    pub width: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Layout {
    pub fn card(&self, id: NodeId) -> Option<&CardPlace> {
        self.cards.iter().find(|c| c.id == id)
    }

    /// The image card at `at` (base units), or the nearest one within `reach` of it: what a wire
    /// dropped there means.
    pub fn image_card_near(&self, at: [f32; 2], reach: f32) -> Option<&CardPlace> {
        let away = |c: &CardPlace| {
            let dx = (c.x - at[0]).max(at[0] - c.x - c.w).max(0.0);
            let dy = (c.y - at[1]).max(at[1] - c.y - c.h).max(0.0);
            dx.hypot(dy)
        };
        self.cards
            .iter()
            .filter(|c| !c.mask)
            .map(|c| (c, away(c)))
            .filter(|(_, d)| *d <= reach)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(c, _)| c)
    }

    /// The row (top, height) column `i`'s tab is level with, seen from node `from` (one in the
    /// column in view): its first card's header, or, when `from`'s column comes off column `i`
    /// (through any columns between), the header of the first card of the branch it takes off
    /// `i`: where that branch's own tab was, so going over and back is one place.
    pub fn tab_row(&self, i: usize, from: Option<NodeId>) -> (f32, f32) {
        let row = |c: &ColumnPlace| (c.y0, c.h0.min(HEADER));
        let column_of = |id: NodeId| self.columns.iter().position(|c| c.nodes.contains(&id));
        let Some(mut at) = from.and_then(column_of) else {
            return row(&self.columns[i]);
        };
        // Up the columns `from` descends through, at most once each.
        for _ in 0..self.columns.len() {
            let Some(fork) = self.columns[at].fork else {
                break;
            };
            let Some(parent) = column_of(fork) else {
                break;
            };
            if parent == i {
                return row(&self.columns[at]);
            }
            at = parent;
        }
        row(&self.columns[i])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Main,
    Branch,
    /// An empty branch merged back: only the wire to Blend `.0`.
    Empty(NodeId),
    /// An empty branch about to start.
    Ghost,
}

#[derive(Debug)]
struct Column {
    nodes: Vec<NodeId>,
    /// The node it starts from (`None`: the photo).
    fork: Option<NodeId>,
    kind: Kind,
    children: Vec<usize>,
    x: f32,
    width: f32,
    lane: f32,
}

impl Column {
    fn total(&self) -> f32 {
        self.width + self.lane
    }
}

/// Lays out `graph`, its cards `heights` tall (a missing one: collapsed), with an empty branch
/// from `ghost` (`Some(None)`: from the photo) if one is being started, and the chain of the
/// mask whose root is `open` (mask focus), if any.
pub fn layout(
    graph: &Graph,
    heights: &HashMap<NodeId, f32>,
    ghost: Option<Option<NodeId>>,
    open: Option<NodeId>,
) -> Layout {
    let height = |id: NodeId| heights.get(&id).copied().unwrap_or(HEADER);
    let (node_w, image_at, second_at) = (node_w(), image_at(), second_at());
    let mut cols = columns(graph, ghost);
    let col_of: HashMap<NodeId, usize> = cols
        .iter()
        .enumerate()
        .flat_map(|(i, c)| c.nodes.iter().map(move |n| (*n, i)))
        .collect();
    let order = graph.topo_order().unwrap_or_default();
    // What branches start from (`None`: the photo): their wires run across the gap below.
    let forks: HashSet<Option<NodeId>> = cols.iter().skip(1).map(|c| c.fork).collect();

    // The open mask: the nodes using it, and the first placed (its chain goes beside it).
    let users: HashSet<NodeId> = open
        .map(|r| graph.mask_users(r).iter().map(|n| n.id).collect())
        .unwrap_or_default();
    let first_user = order.iter().copied().find(|id| users.contains(id));
    let chain = open
        .filter(|_| first_user.is_some())
        .map(|r| (r, mask_chain(graph, &height, r)));

    // Widths: the open chain's lane beside its first user's column; then x, each column's
    // branches to its right.
    for c in cols.iter_mut() {
        c.width = match c.kind {
            Kind::Empty(_) => EMPTY_W,
            _ => node_w,
        };
    }
    if let (Some((root, _)), Some(c)) = (&chain, first_user.and_then(|u| col_of.get(&u))) {
        let sides = graph
            .mask_subtree(*root)
            .iter()
            .any(|m| graph.mask_column_bottom(*m) != *root);
        cols[*c].lane = if sides { 2.0 } else { 1.0 } * (GAP + MASK_W);
    }
    let mut subtree = vec![0.0f32; cols.len()];
    for i in (0..cols.len()).rev() {
        subtree[i] = cols[i].total()
            + cols[i]
                .children
                .iter()
                .map(|c| GAP + subtree[*c])
                .sum::<f32>();
    }
    let mut stack = vec![0usize];
    while let Some(i) = stack.pop() {
        let mut x = cols[i].x + cols[i].total() + GAP;
        for c in cols[i].children.clone() {
            cols[c].x = x;
            x += subtree[c] + GAP;
            stack.push(c);
        }
    }

    let mut out = Layout {
        width: subtree.first().copied().unwrap_or(node_w),
        ..Layout::default()
    };
    // The open chain's cards, wires and sockets (after the image nodes').
    let mut opened = Layout::default();
    let mut chain_bottom: Option<f32> = None;
    // Where the open mask comes into each of its users.
    let mut entries: Vec<[f32; 2]> = Vec::new();
    let mut top: HashMap<NodeId, f32> = HashMap::new();
    let mut bottom: HashMap<NodeId, f32> = HashMap::new();
    for id in order {
        let (Some(&c), Some(node)) = (col_of.get(&id), graph.node(id)) else {
            continue;
        };
        let col = &cols[c];
        let cx = col.x;
        let is_top = col.nodes.first() == Some(&id);
        // What it reads (or the fork its branch starts from): a node, or the Preset card.
        let from = if is_top { col.fork } else { node.input };
        // A wire running across the gap above it (out of a fork, into a Blend's second input,
        // the open mask's) needs the wider one.
        let across = forks.contains(&from) || node.second.is_some() || users.contains(&id);
        let mut y = end_of(&bottom, from) + if across { WIDE_SPACING } else { SPACING };
        if let Some(s) = node.second
            && let Some(b) = bottom.get(&s)
        {
            // Below the branch it merges (an empty one's wire needs room to turn twice).
            let empty = graph.continuation(Some(s)).is_some();
            y = y.max(b + WIDE_SPACING + if empty { 2.0 * FORK_DROP } else { 0.0 });
        }
        // A node using the open mask: below its chain. The first one placed sets the chain
        // beside its column, ending just above it, starting no higher than the first node.
        if users.contains(&id) {
            match (chain_bottom, &chain) {
                (Some(b), _) => y = y.max(b + MASK_DROP),
                (None, Some((root, (cards, h)))) => {
                    y = y.max(PRESET_H + SPACING + h + MASK_DROP);
                    let b = y - MASK_DROP;
                    chain_bottom = Some(b);
                    out.chain = Some(place_chain(
                        graph,
                        &mut opened,
                        cards,
                        [cx + node_w + GAP, b],
                        *root,
                    ));
                }
                (None, None) => {}
            }
        }
        let h = height(id);
        top.insert(id, y);
        bottom.insert(id, y + h);
        out.cards.push(CardPlace {
            id,
            x: cx,
            y,
            w: node_w,
            h,
            mask: false,
        });

        // The wire from the node above (or the fork, or the Preset card) into its image input:
        // straight down the column, in the gap only (a connected input shows no socket).
        let input_at = [cx + image_at, y];
        let fx = from.map_or(image_at, |f| cols[col_of[&f]].x + image_at);
        let start = [fx, end_of(&bottom, from)];
        let fork = is_top && (fx - input_at[0]).abs() > 0.5;
        let segs = if fork {
            paths::wire(start, input_at, start[1] + FORK_DROP, FORK_R)
        } else {
            paths::wire(start, input_at, (start[1] + y) / 2.0, WIRE_R)
        };
        let mut wire = image_wire(&segs, input_at, Target::Above(id), from);
        // Into a Blend or Switch too: with only the branch's, it would look like the one input.
        wire.drawn = fork || node.kind.joins();
        out.wires.push(wire);

        // A Blend's two inputs side by side, their sockets always shown (the second can be
        // dragged to another node), and the wire from the branch's end (or, for an empty
        // branch, out of the node it starts at and back).
        if node.kind.joins() {
            out.sockets.push(SocketPlace {
                x: input_at[0],
                y,
                mask: false,
                kind: SocketKind::First { join: id, from },
            });
            let at = [cx + second_at, y];
            out.sockets.push(SocketPlace {
                x: at[0],
                y,
                mask: false,
                kind: SocketKind::Second { join: id },
            });
            if let Some(s) = node.second
                && let (Some(&sc), Some(&sb)) = (col_of.get(&s), bottom.get(&s))
            {
                let sx = cols[sc].x + image_at;
                let lane = cols
                    .iter()
                    .find(|l| l.kind == Kind::Empty(id))
                    .map(|l| l.x + l.width / 2.0);
                let segs = match lane {
                    Some(lx) => paths::rounded(
                        &[
                            [sx, sb],
                            [sx, sb + FORK_DROP],
                            [lx, sb + FORK_DROP],
                            [lx, y - FORK_DROP],
                            [at[0], y - FORK_DROP],
                            at,
                        ],
                        FORK_R,
                    ),
                    None => paths::wire([sx, sb], at, y - WIDE_SPACING / 2.0, WIRE_R),
                };
                out.wires
                    .push(image_wire(&segs, at, Target::Second(id), Some(s)));
            }
        }

        // Its masks: badges on the top border (the open one's wire comes in instead).
        if node.kind.maskable() {
            for badge in badges(graph, node, cx, y, open) {
                if badge.kind == BadgeKind::Open {
                    entries.push([badge.x + badge.w / 2.0, y]);
                }
                out.badges.push(badge);
            }
        }
    }

    // The open chain's wire, out of its bottom and fanning out to every node using it.
    if let Some(place) = &out.chain
        && let Some(root) = opened.card(place.root)
    {
        let from = [root.x + root.w / 2.0, root.y + root.h];
        for (i, to) in entries.iter().enumerate() {
            let turn = to[1] - FAN_DROP;
            let segs = if (from[0] - to[0]).abs() < 0.5 {
                vec![Seg::Line(from, *to)]
            } else {
                paths::rounded(&[from, [from[0], turn], [to[0], turn], *to], FORK_R)
            };
            // One ⊕ (a mask operation below the chain), on the first.
            let mut wire = mask_wire(&segs, *to, place.root);
            if i > 0 {
                wire.target = Target::None;
            }
            opened.wires.push(wire);
        }
    }

    // The ends of columns with nothing below: where the chain continues. And where each column
    // is.
    for col in &cols {
        if let Some(&first) = col.nodes.first()
            && let (Some(&y0), Some(&y1)) = (top.get(&first), bottom.get(&first))
        {
            out.columns.push(ColumnPlace {
                x0: col.x,
                x1: col.x + node_w,
                y0,
                h0: y1 - y0,
                first: Some(first),
                fork: col.fork,
                nodes: col.nodes.clone(),
            });
        }
        match col.kind {
            Kind::Main | Kind::Branch => {
                let Some(&end) = col.nodes.last() else {
                    if col.kind == Kind::Main {
                        out.plugs.push(PlugPlace {
                            x: image_at,
                            y: PRESET_H,
                            after: None,
                            branch: false,
                            ghost: false,
                        });
                    }
                    continue;
                };
                if graph.blends_of(end).next().is_none() && bottom.contains_key(&end) {
                    out.plugs.push(PlugPlace {
                        x: col.x + image_at,
                        y: bottom[&end],
                        after: Some(end),
                        branch: col.kind == Kind::Branch,
                        ghost: false,
                    });
                }
            }
            Kind::Ghost => {
                let b = end_of(&bottom, col.fork);
                let y = b + WIDE_SPACING;
                let at = [col.x + image_at, y + PLUS / 2.0];
                let fx = col.fork.map_or(image_at, |f| cols[col_of[&f]].x + image_at);
                let segs = paths::wire([fx, b], [at[0], y], b + FORK_DROP, FORK_R);
                out.wires
                    .push(image_wire(&segs, [at[0], y], Target::None, col.fork));
                out.plugs.push(PlugPlace {
                    x: at[0],
                    y: at[1],
                    after: col.fork,
                    branch: true,
                    ghost: true,
                });
                out.columns.push(ColumnPlace {
                    x0: col.x,
                    x1: col.x + node_w,
                    y0: y,
                    h0: PLUS,
                    first: None,
                    fork: col.fork,
                    nodes: Vec::new(),
                });
            }
            Kind::Empty(_) => {}
        }
    }

    out.cards.extend(opened.cards);
    out.wires.extend(opened.wires);
    out.sockets.extend(opened.sockets);
    let tops = out
        .cards
        .iter()
        .map(|c| c.y)
        .chain(out.wires.iter().map(|w| w.bounds[1]))
        .chain(out.chain.iter().map(|c| c.label[1]));
    let bottoms = out
        .cards
        .iter()
        .map(|c| c.y + c.h)
        .chain(out.plugs.iter().map(|p| p.y + PLUS));
    out.top = tops.fold(0.0, f32::min);
    out.bottom = bottoms.fold(0.0, f32::max);
    out
}

/// Where the output of `from` ends: its card's bottom, or the Preset card's (the photo).
fn end_of(bottom: &HashMap<NodeId, f32>, from: Option<NodeId>) -> f32 {
    from.and_then(|f| bottom.get(&f).copied())
        .unwrap_or(PRESET_H)
}

/// A badge's width for mask `name`: padding, the ◆, the name, the ⧉ of a shared mask; at most
/// [`BADGE_MAX`] (the name elided).
pub fn badge_width(name: &str, shared: bool) -> f32 {
    (25.0 + text_width(name) + if shared { 12.0 } else { 0.0 }).min(BADGE_MAX)
}

/// "+N"'s width.
fn more_width(n: usize) -> f32 {
    14.0 + text_width(&format!("+{n}"))
}

/// About how wide `text` is in the badges' font (IBM Plex Sans, 11.5 base units): the badges
/// elide what this underestimates.
pub fn text_width(text: &str) -> f32 {
    11.5 / 10.5
        * text
            .chars()
            .map(|c| match c {
                'i' | 'l' | 'j' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 2.6,
                ' ' => 2.7,
                'f' | 't' | 'r' | '(' | ')' | '-' => 3.8,
                'm' | 'w' => 8.7,
                'M' | 'W' => 9.0,
                c if c.is_ascii_uppercase() => 6.6,
                c if c.is_ascii_digit() => 6.2,
                _ => 5.7,
            })
            .sum::<f32>()
}

/// `node`'s mask badges at its top border (`x`, `y`: the card's corner): each mask by name,
/// left to right in a row centred on the second input (halfway from the column's wire to the
/// right edge; a row too long for that starts further left, as far as [`badge_min`], and ends
/// by [`badge_end`]), "+N" for those that don't fit, then the empty mask input where the next
/// would go (if there is room). The open mask is a contact strip where its wire comes in:
/// after the node's other masks (at the mask input if it has none), never hidden, so every
/// node using it shows its wire, at its right side, the side nearest the open chain.
fn badges(graph: &Graph, node: &Node, x: f32, y: f32, open: Option<NodeId>) -> Vec<BadgePlace> {
    let (second_at, end) = (second_at(), badge_end());
    let mut out = Vec::new();
    let place = |kind, root, at: f32, w, text: String, shared| BadgePlace {
        node: node.id,
        kind,
        root,
        hidden: Vec::new(),
        x: x + at,
        y,
        w,
        text,
        shared,
    };
    let opened = open.filter(|r| node.masks.contains(r));
    let named: Vec<(NodeId, String, bool)> = node
        .masks
        .iter()
        .filter(|&&root| Some(root) != opened)
        .map(|&root| {
            let shared = graph.mask_users(root).len() > 1;
            (root, graph.mask_name(root), shared)
        })
        .collect();
    let n = named.len();
    // Room kept at the end for the open mask's strip.
    let tail = if opened.is_some() {
        OPEN_W + BADGE_GAP
    } else {
        0.0
    };
    let row = named
        .iter()
        .map(|(_, name, shared)| badge_width(name, *shared) + BADGE_GAP)
        .sum::<f32>()
        + tail
        - BADGE_GAP;
    let mut at = (second_at - row / 2.0).min(end - row).max(badge_min());
    for (i, (root, name, shared)) in named.iter().enumerate() {
        let rest = n - i - 1;
        let more = if rest > 0 {
            more_width(rest) + BADGE_GAP
        } else {
            0.0
        };
        let mut w = badge_width(name, *shared);
        // The first gives way (its name elided) rather than hide.
        if i == 0 {
            w = w.min(end - at - more - tail).max(40.0);
        }
        if at + w + more + tail > end {
            let mut badge = place(
                BadgeKind::More(n - i),
                Some(*root),
                at,
                more_width(n - i),
                format!("+{}", n - i),
                false,
            );
            badge.hidden = named[i..].iter().map(|(r, ..)| *r).collect();
            at += badge.w + BADGE_GAP;
            out.push(badge);
            break;
        }
        out.push(place(
            BadgeKind::Mask,
            Some(*root),
            at,
            w,
            name.clone(),
            *shared,
        ));
        at += w + BADGE_GAP;
    }
    if let Some(root) = opened {
        if n == 0 {
            at = second_at - OPEN_W / 2.0;
        }
        out.push(place(
            BadgeKind::Open,
            Some(root),
            at,
            OPEN_W,
            graph.mask_name(root),
            graph.mask_users(root).len() > 1,
        ));
        at += OPEN_W + BADGE_GAP;
    }
    // After the masks if it fits, else before them (a centred row leaves little room after).
    let full = out.iter().any(|b| matches!(b.kind, BadgeKind::More(_)));
    let first = out.first().map_or(second_at, |b| b.x - x);
    let start = if node.masks.is_empty() {
        Some(second_at - ADD_W / 2.0)
    } else if at + ADD_W <= end {
        Some(at)
    } else if first - BADGE_GAP - ADD_W >= badge_min() {
        Some(first - BADGE_GAP - ADD_W)
    } else {
        None
    };
    if !full && let Some(start) = start {
        out.push(place(
            BadgeKind::Add,
            None,
            start,
            ADD_W,
            String::new(),
            false,
        ));
    }
    out
}

/// The columns: the main one, then each node's branches, empty merged branches and an empty
/// branch being started, as columns of the column they start from. A column's branches are
/// ordered from its lowest fork (nearest) to its highest, so a fork's wire, running across
/// just under its node, never crosses another branch: those of lower forks start lower.
fn columns(graph: &Graph, ghost: Option<Option<NodeId>>) -> Vec<Column> {
    let column = |nodes: Vec<NodeId>, fork, kind| Column {
        nodes,
        fork,
        kind,
        children: Vec::new(),
        x: 0.0,
        width: 0.0,
        lane: 0.0,
    };
    let mut cols = vec![column(
        graph.chain_order().iter().map(|n| n.id).collect(),
        None,
        Kind::Main,
    )];
    let mut i = 0;
    while i < cols.len() {
        let mut forks: Vec<Option<NodeId>> = if i == 0 { vec![None] } else { Vec::new() };
        forks.extend(cols[i].nodes.iter().map(|n| Some(*n)));
        // Groups of branches, one per fork, top to bottom.
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for fork in forks {
            let mut group = Vec::new();
            for b in graph.branches(fork) {
                let mut nodes = vec![b.id];
                nodes.extend(graph.column_below(Some(b.id)).iter().map(|n| n.id));
                cols.push(column(nodes, fork, Kind::Branch));
                group.push(cols.len() - 1);
            }
            if let Some(f) = fork
                && graph.continuation(Some(f)).is_some()
            {
                for blend in graph.blends_of(f) {
                    cols.push(column(Vec::new(), fork, Kind::Empty(blend.id)));
                    group.push(cols.len() - 1);
                }
            }
            if ghost == Some(fork) {
                cols.push(column(Vec::new(), fork, Kind::Ghost));
                group.push(cols.len() - 1);
            }
            groups.push(group);
        }
        cols[i].children = groups.into_iter().rev().flatten().collect();
        i += 1;
    }
    cols
}

/// A mask chain card: its id, x offset, top (from the chain's bottom) and height.
type ChainCard = (NodeId, f32, f32, f32);

/// A mask chain ending at `bottom`, stacked upwards from 0 (its side columns to the right of
/// the Merges they feed, ending just above them), and the chain's height.
fn mask_chain(
    graph: &Graph,
    height: &dyn Fn(NodeId) -> f32,
    bottom: NodeId,
) -> (Vec<ChainCard>, f32) {
    let mut placed = Vec::new();
    let mut cur = 0.0f32;
    let mut min_top = 0.0f32;
    for card in graph.mask_column(bottom).iter().rev() {
        let h = height(card.id);
        let top = cur - h;
        placed.push((card.id, 0.0, top, h));
        min_top = min_top.min(top);
        if card.kind == NodeKind::MaskMerge
            && let Some(&side) = card.masks.first()
        {
            let mut sb = top - WIDE_SPACING;
            for s in graph.mask_column(side).iter().rev() {
                let sh = height(s.id);
                let st = sb - sh;
                placed.push((s.id, MASK_W + GAP, st, sh));
                min_top = min_top.min(st);
                sb = st - CHAIN_SPACING;
            }
        }
        cur = top - CHAIN_SPACING;
    }
    (placed, -min_top)
}

/// Places the open chain's cards (offsets from `chain`, its bottom at `origin`), their sockets
/// and dashed wires into `out`; returns where it is and where its name goes (above its main
/// column).
fn place_chain(
    graph: &Graph,
    out: &mut Layout,
    cards: &[ChainCard],
    origin: [f32; 2],
    root: NodeId,
) -> ChainPlace {
    let mut rect: HashMap<NodeId, [f32; 4]> = HashMap::new();
    for (id, dx, rel, h) in cards {
        rect.insert(*id, [origin[0] + dx, origin[1] + rel, MASK_W, *h]);
    }
    // Draw order: top to bottom.
    let mut ordered: Vec<_> = cards.to_vec();
    ordered.sort_by(|a, b| a.2.total_cmp(&b.2));
    for (id, ..) in &ordered {
        let [x, y, w, h] = rect[id];
        out.cards.push(CardPlace {
            id: *id,
            x,
            y,
            w,
            h,
            mask: true,
        });
        let Some(node) = graph.node(*id) else {
            continue;
        };
        if node.kind == NodeKind::MaskMerge {
            out.sockets.push(SocketPlace {
                x: x + SIDE_AT * w,
                y,
                mask: true,
                kind: SocketKind::MergeSide {
                    merge: *id,
                    has: !node.masks.is_empty(),
                },
            });
        }
        // The wire in from the card above it in its column, and a Merge's side column's.
        if let Some(above) = node.input
            && let Some(&[ax, ay, aw, ah]) = rect.get(&above)
        {
            let segs = paths::wire(
                [ax + aw / 2.0, ay + ah],
                [x + w / 2.0, y],
                (ay + ah + y) / 2.0,
                WIRE_R,
            );
            out.wires.push(mask_wire(&segs, [x + w / 2.0, y], above));
        }
        if node.kind == NodeKind::MaskMerge
            && let Some(side) = node.masks.first()
            && let Some(&[sx, sy, sw, sh]) = rect.get(side)
        {
            let to = [x + SIDE_AT * w, y];
            let segs = paths::wire([sx + sw / 2.0, sy + sh], to, (sy + sh + y) / 2.0, WIRE_R);
            out.wires.push(mask_wire(&segs, to, *side));
        }
    }
    let all = rect.values();
    let x0 = all.clone().map(|r| r[0]).fold(f32::MAX, f32::min);
    let x1 = all.clone().map(|r| r[0] + r[2]).fold(f32::MIN, f32::max);
    let y0 = all.clone().map(|r| r[1]).fold(f32::MAX, f32::min);
    let y1 = all.map(|r| r[1] + r[3]).fold(f32::MIN, f32::max);
    let main_top = graph
        .mask_column(root)
        .iter()
        .filter_map(|n| rect.get(&n.id))
        .map(|r| r[1])
        .fold(f32::MAX, f32::min);
    ChainPlace {
        root,
        x0,
        y0,
        x1,
        y1,
        label: [origin[0], main_top - LABEL_H],
    }
}

/// The ⊕ of a wire into `end`: halfway down its drop into `end` when that is long enough to
/// hold it clear of the socket, else halfway along its longest straight part.
fn mid_of(segs: &[Seg], end: [f32; 2]) -> [f32; 2] {
    let lines: Vec<([f32; 2], [f32; 2], f32)> = segs
        .iter()
        .filter_map(|s| match *s {
            Seg::Line(a, b) => Some((a, b, ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt())),
            Seg::Quad(..) => None,
        })
        .collect();
    let half = |(a, b, _): ([f32; 2], [f32; 2], f32)| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    match (segs.last(), lines.last()) {
        (Some(Seg::Line(..)), Some(last)) if last.2 >= 1.5 * CHAIN_SPACING => half(*last),
        _ => lines
            .iter()
            .copied()
            .max_by(|a, b| a.2.total_cmp(&b.2))
            .map_or(end, half),
    }
}

fn image_wire(segs: &[Seg], end: [f32; 2], target: Target, from: Option<NodeId>) -> WirePlace {
    WirePlace {
        path: paths::solid(segs),
        bounds: paths::bounds(segs, 2.0),
        mask: false,
        drawn: true,
        mid: mid_of(segs, end),
        target,
        from,
    }
}

fn mask_wire(segs: &[Seg], end: [f32; 2], from: NodeId) -> WirePlace {
    WirePlace {
        path: paths::dashed(segs, DASH.0, DASH.1),
        bounds: paths::bounds(segs, 2.0),
        mask: true,
        drawn: true,
        mid: mid_of(segs, end),
        target: Target::Mask(from),
        from: Some(from),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_core::{Command, Document, Params};

    fn doc() -> Document {
        Document::new(
            Graph::chain(&[
                (NodeKind::Exposure, Params::default()),
                (NodeKind::Contrast, Params::default()),
                (NodeKind::Grain, Params::default()),
                (NodeKind::Border, Params::default()),
            ])
            .unwrap(),
        )
    }

    fn card(l: &Layout, id: NodeId) -> &CardPlace {
        l.card(id).unwrap()
    }

    fn add_mask(d: &mut Document, id: u32, kind: NodeKind) -> NodeId {
        d.apply(Command::AddMask {
            id: NodeId(id),
            kind,
        })
        .unwrap()
        .unwrap()
    }

    #[test]
    fn the_main_column_is_straight() {
        let d = doc();
        let mut heights = HashMap::new();
        heights.insert(NodeId(2), 200.0);
        let l = layout(d.graph(), &heights, None, None);
        let xs: Vec<f32> = (1..=4).map(|i| card(&l, NodeId(i)).x).collect();
        assert_eq!(xs, [0.0; 4]);
        let ys: Vec<f32> = (1..=4).map(|i| card(&l, NodeId(i)).y).collect();
        // Below the Preset card; an expanded node pushes the ones below it down.
        assert_eq!(ys, [51.0, 102.0, 309.0, 360.0]);
        assert_eq!(l.width, NODE_W);
        assert_eq!(l.top, 0.0);
        // Straight wires through every image input, 35 left of the centre: from the Preset
        // card to the first node, between them; a ⊕ under the last. None drawn: a straight
        // chain is the rows' order.
        assert_eq!(l.wires.len(), 4);
        assert!(l.wires.iter().all(|w| !w.mask && !w.path.contains('Q')));
        assert!(l.wires.iter().all(|w| !w.drawn));
        assert_eq!(
            (l.wires[0].target, l.wires[0].from),
            (Target::Above(NodeId(1)), None)
        );
        assert_eq!(l.wires[0].mid, [image_at(), 47.5]);
        assert_eq!(l.wires[1].target, Target::Above(NodeId(2)));
        assert_eq!(l.wires[1].mid, [image_at(), 98.5]);
        // In the gaps only, and no sockets: every input is connected.
        assert_eq!(l.wires[1].bounds[1], 44.0 + 51.0 - 2.0);
        assert!(l.sockets.is_empty());
        assert_eq!(l.plugs.len(), 1);
        assert_eq!(l.plugs[0].after, Some(NodeId(4)));
        assert_eq!(l.plugs[0].x, image_at());
        assert_eq!(l.plugs[0].y, 360.0 + HEADER);
        assert!(!l.plugs[0].branch);
        // No masks: the empty mask input on each node that takes one, halfway from the wire to
        // the right edge (Border takes none).
        let adds: Vec<_> = l.badges.iter().map(|b| (b.node, b.kind)).collect();
        assert_eq!(
            adds,
            [1, 2, 3].map(|i| (NodeId(i), BadgeKind::Add)).to_vec()
        );
        let b = &l.badges[1];
        assert_eq!((b.x + b.w / 2.0, b.y), (second_at(), 102.0));
        assert_eq!(second_at(), (image_at() + NODE_W) / 2.0);
        assert!(l.chain.is_none());
    }

    #[test]
    fn the_preset_card_is_the_top() {
        // Nothing yet: the ⊕ under the Preset card.
        let empty = layout(&Graph::default(), &HashMap::new(), None, None);
        assert_eq!(empty.plugs.len(), 1);
        assert_eq!((empty.plugs[0].y, empty.plugs[0].after), (PRESET_H, None));
        // The first node's mask, open: its chain starts level with the node's old place,
        // never above, and the node drops below it.
        let mut d = doc();
        let radial = add_mask(&mut d, 1, NodeKind::RadialMask);
        let l = layout(d.graph(), &HashMap::new(), None, None);
        assert_eq!(
            card(&l, NodeId(1)).y,
            PRESET_H + SPACING,
            "closed: in place"
        );
        let l = layout(d.graph(), &HashMap::new(), None, Some(radial));
        assert_eq!(card(&l, radial).y, PRESET_H + SPACING);
        assert_eq!(
            card(&l, NodeId(1)).y,
            PRESET_H + SPACING + HEADER + MASK_DROP
        );
        let filter = d
            .apply(Command::AddMaskOp {
                above: radial,
                kind: NodeKind::MaskFilter,
            })
            .unwrap()
            .unwrap();
        let l = layout(d.graph(), &HashMap::new(), None, Some(filter));
        assert_eq!(card(&l, radial).y, PRESET_H + SPACING);
        assert_eq!(
            card(&l, NodeId(1)).y,
            PRESET_H + SPACING + 2.0 * HEADER + CHAIN_SPACING + MASK_DROP
        );
        // Its name above it, beside the Preset card, still below the top.
        let chain = l.chain.as_ref().unwrap();
        assert_eq!(chain.label, [NODE_W + GAP, PRESET_H + SPACING - LABEL_H]);
        assert_eq!(l.top, 0.0);
        // A branch from the photo: a fork from the card, level with the first node, both a
        // wider gap below it (the fork's wire runs across it).
        let top = d
            .apply(Command::StartBranch {
                from: None,
                kind: NodeKind::Grain,
                params: Params::default(),
            })
            .unwrap()
            .unwrap();
        let l = layout(d.graph(), &HashMap::new(), None, None);
        assert_eq!(card(&l, top).y, PRESET_H + WIDE_SPACING);
        assert_eq!(card(&l, NodeId(1)).y, PRESET_H + WIDE_SPACING);
        let fork = l.wires.iter().find(|w| w.target == Target::Above(top));
        assert!(fork.is_some_and(|w| w.from.is_none() && w.path.contains('Q') && w.drawn));
        // An empty branch being started from the photo.
        let l = layout(d.graph(), &HashMap::new(), Some(None), None);
        let ghost = l.plugs.iter().find(|p| p.ghost).unwrap();
        assert_eq!(ghost.y, PRESET_H + WIDE_SPACING + PLUS / 2.0);
    }

    #[test]
    fn masks_are_badges_on_the_top_border() {
        let mut d = doc();
        let plain = layout(d.graph(), &HashMap::new(), None, None);
        let radial = add_mask(&mut d, 2, NodeKind::RadialMask);
        d.apply(Command::AddMaskOp {
            above: radial,
            kind: NodeKind::MaskFilter,
        })
        .unwrap();
        let paint = add_mask(&mut d, 2, NodeKind::PaintMask);
        let root = d.graph().mask_root(radial);
        d.apply(Command::ShareMask {
            id: NodeId(3),
            mask: root,
        })
        .unwrap();
        let l = layout(d.graph(), &HashMap::new(), None, None);
        // Nothing moves, nothing widens: no mask cards, no mask wires, no mask sockets.
        assert_eq!(l.cards, plain.cards);
        assert_eq!(l.width, NODE_W);
        assert!(l.wires.iter().all(|w| !w.mask));
        assert!(l.sockets.iter().all(|s| !s.mask));
        // Contrast: its two masks by name side by side, the shared one marked; too long to sit
        // centred, the row starts further left (clear of the wire) to end short of the
        // header's buttons.
        let c2 = card(&l, NodeId(2));
        let on2: Vec<_> = l.badges.iter().filter(|b| b.node == NodeId(2)).collect();
        assert_eq!(on2.len(), 2, "{on2:?}");
        assert_eq!(
            (
                on2[0].kind,
                on2[0].root,
                on2[0].text.as_str(),
                on2[0].shared
            ),
            (BadgeKind::Mask, Some(root), "Radial 1", true)
        );
        assert_eq!(on2[0].w, badge_width("Radial 1", true));
        assert_eq!(
            (
                on2[1].kind,
                on2[1].root,
                on2[1].text.as_str(),
                on2[1].shared
            ),
            (BadgeKind::Mask, Some(paint), "Paint 1", false)
        );
        assert_eq!(on2[1].x, on2[0].x + on2[0].w + BADGE_GAP);
        let row = on2[1].x + on2[1].w - on2[0].x;
        assert!(on2[0].x < second_at() - row / 2.0 && on2[0].x >= badge_min());
        assert!((on2[1].x + on2[1].w - badge_end()).abs() < 1e-3);
        assert!(badge_end() < NODE_W - FLAGS_W);
        assert!(on2.iter().all(|b| b.y == c2.y));
        // Grain shares the first: centred halfway from the wire to the right edge, the empty
        // mask input before it (no room after).
        let on3: Vec<_> = l.badges.iter().filter(|b| b.node == NodeId(3)).collect();
        assert_eq!(on3.len(), 2);
        assert_eq!(
            (on3[0].root, on3[0].shared, on3[0].x + on3[0].w / 2.0),
            (Some(root), true, second_at())
        );
        assert_eq!(on3[1].kind, BadgeKind::Add);
        assert_eq!(on3[1].x + ADD_W + BADGE_GAP, on3[0].x);
        // A long name: the badge stops growing (its name elided).
        assert_eq!(
            badge_width("Sky above the far ridge at dusk", false),
            BADGE_MAX
        );
        // More than fit: "+N" for the rest, no room to add.
        for kind in [
            NodeKind::LinearMask,
            NodeKind::LuminanceMask,
            NodeKind::ColourRangeMask,
        ] {
            add_mask(&mut d, 2, kind);
        }
        let l = layout(d.graph(), &HashMap::new(), None, None);
        let on2: Vec<_> = l.badges.iter().filter(|b| b.node == NodeId(2)).collect();
        let more = on2.last().unwrap();
        let BadgeKind::More(n) = more.kind else {
            panic!("{more:?}");
        };
        assert_eq!(on2.len() - 1 + n, 5);
        assert_eq!(more.text, format!("+{n}"));
        assert!(on2.iter().all(|b| b.kind != BadgeKind::Add));
        assert!(on2.iter().all(|b| b.x + b.w <= badge_end()));
    }

    #[test]
    fn an_open_mask_sits_beside_and_fans_out_to_its_users() {
        let mut d = doc();
        let radial = add_mask(&mut d, 2, NodeKind::RadialMask);
        let filter = d
            .apply(Command::AddMaskOp {
                above: radial,
                kind: NodeKind::MaskFilter,
            })
            .unwrap()
            .unwrap();
        d.apply(Command::ShareMask {
            id: NodeId(3),
            mask: filter,
        })
        .unwrap();
        let closed = layout(d.graph(), &HashMap::new(), None, None);
        let l = layout(d.graph(), &HashMap::new(), None, Some(filter));
        let (c1, c2, c3) = (
            card(&l, NodeId(1)),
            card(&l, NodeId(2)),
            card(&l, NodeId(3)),
        );
        let (r, f) = (card(&l, radial), card(&l, filter));
        // Half-width cards right of the column, stacked, the bottom just above Contrast.
        assert_eq!(
            (r.x, r.w, f.x, f.w),
            (NODE_W + GAP, MASK_W, NODE_W + GAP, MASK_W)
        );
        assert!(r.mask && f.mask);
        assert_eq!(f.y, r.y + r.h + CHAIN_SPACING);
        assert_eq!(f.y + f.h, c2.y - MASK_DROP);
        // It starts beside Exposure, so Contrast (and all below) dropped to fit it.
        assert_eq!(r.y, c1.y);
        assert_eq!(c2.y, c1.y + 2.0 * HEADER + CHAIN_SPACING + MASK_DROP);
        assert!(c2.y > card(&closed, NodeId(2)).y);
        // The open mask's wire turns into Grain across the gap above it: the wider one.
        assert_eq!(c3.y, c2.y + c2.h + WIDE_SPACING);
        // The spine stays straight; the canvas is wider by the chain.
        assert_eq!((c2.x, c3.x), (0.0, 0.0));
        assert_eq!(l.width, NODE_W + GAP + MASK_W);
        let chain = l.chain.as_ref().unwrap();
        assert_eq!(
            (chain.root, chain.x0, chain.x1, chain.y0, chain.y1),
            (filter, r.x, r.x + MASK_W, r.y, f.y + f.h)
        );
        // Both users show it open where its wire comes in.
        let open: Vec<_> = l
            .badges
            .iter()
            .filter(|b| b.kind == BadgeKind::Open)
            .map(|b| b.node)
            .collect();
        assert_eq!(open, [NodeId(2), NodeId(3)]);
        // Dashed wires: radial → filter, then out of the filter's bottom to each user's
        // badge; only the first carries the ⊕ (a mask operation below the chain).
        let masks: Vec<_> = l.wires.iter().filter(|w| w.mask).collect();
        assert_eq!(masks.len(), 3);
        assert!(masks.iter().all(|w| w.drawn));
        assert_eq!(masks[0].target, Target::Mask(radial));
        assert_eq!(masks[1].target, Target::Mask(filter));
        assert_eq!(masks[2].target, Target::None);
        assert!(masks[1..].iter().all(|w| w.from == Some(filter)));
        // Inside the canvas, never off its left edge.
        assert!(
            l.wires
                .iter()
                .all(|w| w.bounds[0] >= -2.0 && w.bounds[0] + w.bounds[2] <= l.width + 2.0)
        );
        // The chain's inputs are connected: no sockets.
        assert!(l.sockets.is_empty());
        // The image nodes come first, the chain after (opening only adds cards at the end).
        let ids: Vec<_> = l.cards.iter().map(|c| c.id).collect();
        assert_eq!(&ids[..4], &[1, 2, 3, 4].map(NodeId));
        // Its only mask: the wire comes in at the mask input.
        let strip = |l: &Layout, node: u32| {
            l.badges
                .iter()
                .find(|b| b.node == NodeId(node) && b.kind == BadgeKind::Open)
                .cloned()
                .unwrap()
        };
        let s2 = strip(&l, 2);
        assert_eq!(s2.x + s2.w / 2.0, second_at());
        // Grain has more masks than fit: the open one is never folded into "+N"; it comes
        // last, at the right (nearest the chain), and its wire ends there.
        for kind in [
            NodeKind::LinearMask,
            NodeKind::LuminanceMask,
            NodeKind::ColourRangeMask,
            NodeKind::PaintMask,
        ] {
            add_mask(&mut d, 3, kind);
        }
        d.apply(Command::ShareMask {
            id: NodeId(3),
            mask: filter,
        })
        .ok();
        let l = layout(d.graph(), &HashMap::new(), None, Some(filter));
        let on3: Vec<_> = l.badges.iter().filter(|b| b.node == NodeId(3)).collect();
        let s3 = strip(&l, 3);
        assert!(on3.iter().any(|b| matches!(b.kind, BadgeKind::More(_))));
        assert!(on3.iter().all(|b| b.x <= s3.x), "{on3:?}");
        assert!(s3.x + s3.w <= badge_end() && s3.x > image_at());
        let more = on3
            .iter()
            .find(|b| matches!(b.kind, BadgeKind::More(_)))
            .unwrap();
        assert!(!more.hidden.contains(&filter) && more.root == more.hidden.first().copied());
        let to3 = l
            .wires
            .iter()
            .filter(|w| w.mask && w.from == Some(filter))
            .find(|w| {
                let [x, y, w_, h] = w.bounds;
                let end = [s3.x + s3.w / 2.0, s3.y];
                end[0] >= x && end[0] <= x + w_ && (y + h - 2.0 - end[1]).abs() < 0.5
            });
        assert!(to3.is_some(), "a wire into Grain's strip");
        // Collapsed again: Grain's masks in order, the rest as "+N" with what it hides.
        let l = layout(d.graph(), &HashMap::new(), None, None);
        assert!(l.badges.iter().all(|b| b.kind != BadgeKind::Open));
    }

    #[test]
    fn branches_sit_right_and_merge_below_both() {
        let mut d = doc();
        let top = d
            .apply(Command::CopyBranch { from: NodeId(2) })
            .unwrap()
            .unwrap();
        let end = d.graph().column_end(top);
        let mut heights = HashMap::new();
        heights.insert(top, 300.0);
        let l = layout(d.graph(), &heights, None, None);
        let (c2, c3, b) = (card(&l, NodeId(2)), card(&l, NodeId(3)), card(&l, top));
        // Beside the node after the fork, a column to the right.
        assert_eq!(b.x, NODE_W + GAP);
        assert_eq!(b.y, c3.y);
        assert_eq!(l.width, 2.0 * NODE_W + GAP);
        // The fork's wire turns 20 below Contrast.
        let fork = l
            .wires
            .iter()
            .find(|w| w.target == Target::Above(top))
            .unwrap();
        assert_eq!(fork.from, Some(NodeId(2)));
        assert!(fork.drawn, "a fork's wire shows");
        // The main column's straight run past the fork doesn't.
        let past = l
            .wires
            .iter()
            .find(|w| w.target == Target::Above(NodeId(3)));
        assert!(past.is_some_and(|w| !w.drawn));
        assert!(
            fork.path
                .contains(&format!("{:.2}", c2.y + c2.h + FORK_DROP))
        );
        // Both ends continue: two plugs, the branch's marked.
        assert_eq!(l.plugs.len(), 2);
        assert!(l.plugs.iter().any(|p| p.after == Some(end) && p.branch));
        // Two columns (for the tabs to one out of view): the main one, then the branch, each
        // from its first card.
        let first = card(&l, NodeId(1));
        let main: Vec<NodeId> = d.graph().chain_order().iter().map(|n| n.id).collect();
        let branch: Vec<NodeId> = std::iter::once(top)
            .chain(d.graph().column_below(Some(top)).iter().map(|n| n.id))
            .collect();
        assert_eq!(
            l.columns,
            [
                ColumnPlace {
                    x0: 0.0,
                    x1: NODE_W,
                    y0: first.y,
                    h0: first.h,
                    first: Some(NodeId(1)),
                    fork: None,
                    nodes: main,
                },
                ColumnPlace {
                    x0: NODE_W + GAP,
                    x1: 2.0 * NODE_W + GAP,
                    y0: b.y,
                    h0: 300.0,
                    first: Some(top),
                    fork: Some(NodeId(2)),
                    nodes: branch,
                },
            ]
        );
        // The branch's tab, seen from the main column: its first card's header. The way back,
        // seen from the branch: the same place (not the main column's top); from the main
        // column itself (or nothing), the main column's first card.
        let header = |y: f32, h: f32| (y, h.min(HEADER));
        assert_eq!(l.tab_row(1, Some(NodeId(1))), header(b.y, 300.0));
        assert_eq!(l.tab_row(0, Some(end)), header(b.y, 300.0));
        assert_eq!(l.tab_row(0, Some(top)), header(b.y, 300.0));
        assert_eq!(l.tab_row(0, Some(NodeId(3))), header(first.y, first.h));
        assert_eq!(l.tab_row(0, None), header(first.y, first.h));
        // Merged: the Blend sits below both columns, its second input wired from the branch.
        let blend = d
            .apply(Command::AddBlend {
                after: NodeId(4),
                second: end,
            })
            .unwrap()
            .unwrap();
        let l = layout(d.graph(), &heights, None, None);
        let (bl, e) = (card(&l, blend), card(&l, end));
        assert_eq!(bl.x, 0.0);
        assert_eq!(
            bl.y,
            e.y + e.h + WIDE_SPACING,
            "the tall branch pushes it down"
        );
        let second = l
            .wires
            .iter()
            .find(|w| w.target == Target::Second(blend))
            .unwrap();
        assert_eq!(second.from, Some(end));
        assert!(second.drawn, "a merge's wire shows");
        let first = l
            .wires
            .iter()
            .find(|w| w.target == Target::Above(blend))
            .unwrap();
        assert!(first.drawn && !first.path.contains('Q'), "and its column's");
        // A socket at the end of each.
        let sockets: Vec<_> = l.sockets.iter().map(|s| (s.x, s.y, s.kind)).collect();
        let from = first.from;
        assert_eq!(
            sockets,
            [
                (image_at(), bl.y, SocketKind::First { join: blend, from }),
                (second_at(), bl.y, SocketKind::Second { join: blend }),
            ]
        );
        let others = l.wires.iter().filter(|w| w.drawn).count();
        assert_eq!(others, 3, "besides the fork's: {:?}", l.wires);
        assert_eq!(l.plugs.len(), 1, "only after the Blend");
        assert_eq!(l.plugs[0].after, Some(blend));
        // An empty branch merged: a lane right of the column, its wire out and back.
        let mut d2 = doc();
        let blend2 = d2
            .apply(Command::AddBlend {
                after: NodeId(4),
                second: NodeId(2),
            })
            .unwrap()
            .unwrap();
        let l2 = layout(d2.graph(), &HashMap::new(), None, None);
        let w = l2
            .wires
            .iter()
            .find(|w| w.target == Target::Second(blend2))
            .unwrap();
        assert!(w.bounds[0] + w.bounds[2] > NODE_W + GAP);
        assert_eq!(l2.width, NODE_W + GAP + EMPTY_W);
        // An empty branch being started: a column with only its ⊕.
        let l3 = layout(d.graph(), &HashMap::new(), Some(Some(NodeId(1))), None);
        let ghost = l3.plugs.iter().find(|p| p.ghost).unwrap();
        assert_eq!(ghost.after, Some(NodeId(1)));
        assert!(ghost.x > NODE_W);
        // A column too, its ⊕ the place to go to.
        let col = l3.columns.iter().find(|c| c.first.is_none()).unwrap();
        assert!(col.x0 < ghost.x && ghost.x < col.x1);
        assert_eq!(col.y0 + col.h0 / 2.0, ghost.y);
    }

    #[test]
    fn cards_follow_the_node_area() {
        let d = doc();
        assert!(set_node_w(500.4));
        assert!(!set_node_w(500.0), "the same");
        let l = layout(d.graph(), &HashMap::new(), None, None);
        assert!(l.cards.iter().all(|c| c.w == 500.0));
        assert_eq!(l.width, 500.0);
        assert_eq!(l.wires[0].mid[0], 500.0 / 2.0 - 35.0);
        let add = &l.badges[0];
        assert_eq!(add.x + add.w / 2.0, (215.0 + 500.0) / 2.0);
        // Never narrower than a 300 px node area makes them.
        set_node_w(100.0);
        assert_eq!(node_w(), MIN_NODE_W);
        set_node_w(NODE_W);
    }
}
