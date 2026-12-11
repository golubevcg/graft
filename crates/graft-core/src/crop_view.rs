//! The edit as the crop tool shows it (docs/PRODUCT.md, "Crop & Level"): the whole turned photo
//! instead of the crop, with everything else the edit does to it.

use crate::node::{NodeKind, Params, Value};
use crate::{Affine, Graph, Node, NodeId, Shape};

impl Graph {
    /// The graph and the node to show while Crop `id` is edited on the photo: the crop with
    /// `whole` settings (the turned photo, nothing cut), and the edit's look as it is: what
    /// comes after the crop runs too, its masks where they are on the photo (they are placed on
    /// the cropped image). What would move or resize the picture under the crop's frame is
    /// left out: borders, labels, other crops. To the viewed node `view`, or (the crop isn't on
    /// the way there) the end of the crop's column. `source` is the photo's size.
    pub fn crop_view(
        &self,
        id: NodeId,
        view: Option<NodeId>,
        whole: Params,
        source: (u32, u32),
    ) -> (Graph, NodeId) {
        let on_the_way = |v: &NodeId| {
            !self.is_mask_node(*v) && self.path_to(Some(*v)).iter().any(|n| n.id == id)
        };
        let view = view.filter(on_the_way).unwrap_or(self.column_end(id));

        let mut out = self.with_params(id, whole);
        let below = self.below(id);
        for n in out.nodes_mut().filter(|n| below.contains(&n.id)) {
            hold_still(n);
        }
        for &at in &below {
            let Some(input) = self.node(at).map(|n| n.input) else {
                continue;
            };
            // From where the node has its image's pixels to where the whole photo has them.
            let (cut, full) = (
                self.output_size(input, source),
                out.output_size(input, source),
            );
            let moved = (self.geometry_to(input, source).invert())
                .map(|back| back.then(&out.geometry_to(input, source)))
                .and_then(|m| Placed::new(&m, cut, full));
            for root in self.node(at).map(|n| n.masks.clone()).unwrap_or_default() {
                let Some(placed) = moved else {
                    // Turned as well (another crop's angle): better without than askew.
                    out.nodes_mut()
                        .filter(|n| n.id == at)
                        .for_each(|n| n.enabled = false);
                    continue;
                };
                // Its own copy, if a node elsewhere uses the mask too.
                let root = out.separate_mask(at, root).unwrap_or(root);
                let tree = out.mask_subtree(root);
                for m in out.nodes_mut().filter(|n| tree.contains(&n.id)) {
                    placed.place(m);
                }
            }
        }
        (out, view)
    }

    fn is_mask_node(&self, id: NodeId) -> bool {
        self.node(id).is_none_or(|n| n.kind.is_mask())
    }

    /// The image nodes that read node `id`'s output, directly or through others.
    fn below(&self, id: NodeId) -> Vec<NodeId> {
        let mut found = vec![id];
        let mut i = 0;
        while i < found.len() {
            let reads = |n: &&Node| n.input == Some(found[i]) || n.second == Some(found[i]);
            let next: Vec<NodeId> = (self.nodes().iter().filter(|n| !n.kind.is_mask()))
                .filter(reads)
                .map(|n| n.id)
                .filter(|n| !found.contains(n))
                .collect();
            found.extend(next);
            i += 1;
        }
        found.split_off(1)
    }
}

/// Switches off what moves pixels, changes the size or draws on the frame: `n` itself, or such
/// nodes inside a Preset node.
fn hold_still(n: &mut Node) {
    if matches!(
        n.kind,
        NodeKind::Lens
            | NodeKind::Crop
            | NodeKind::Transform
            | NodeKind::Border
            | NodeKind::Label
            | NodeKind::Reformat
    ) {
        n.enabled = false;
    }
    if let Some(link) = &mut n.preset {
        link.graph.nodes_mut().for_each(hold_still);
    }
}

/// How a mask placed on one image (`from` pixels) goes onto another (`to`): scaled by `k`, then
/// moved by `by` pixels.
#[derive(Clone, Copy)]
struct Placed {
    k: f64,
    by: (f64, f64),
    from: (f64, f64),
    to: (f64, f64),
}

impl Placed {
    /// `None`: the images are turned against each other, or stretched unevenly.
    fn new(map: &Affine, from: (u32, u32), to: (u32, u32)) -> Option<Placed> {
        let [[kx, sx, x], [sy, ky, y]] = map.m;
        let straight = sx.abs() < 1e-6 && sy.abs() < 1e-6 && kx > 1e-9;
        (straight && (kx / ky - 1.0).abs() < 1e-3).then_some(Placed {
            k: (kx + ky) / 2.0,
            by: (x, y),
            from: (from.0 as f64, from.1 as f64),
            to: (to.0 as f64, to.1 as f64),
        })
    }

    /// A point, in fractions of the image.
    fn point(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (
            (x * self.from.0 * self.k + self.by.0) / self.to.0,
            (y * self.from.1 * self.k + self.by.1) / self.to.1,
        )
    }

    /// A length across and one down, in fractions of the image's sides.
    fn size(&self, (w, h): (f64, f64)) -> (f64, f64) {
        (
            w * self.from.0 * self.k / self.to.0,
            h * self.from.1 * self.k / self.to.1,
        )
    }

    /// Moves mask node `m` (one that is placed on the image; the others have no place).
    fn place(&self, m: &mut Node) {
        let k = m.kind;
        let percent = |key: &str| m.params.float(k, key) / 100.0;
        let set: Vec<(&'static str, f64)> = match k {
            NodeKind::LinearMask => {
                // The line's distance from the middle along the gradient, pixels (as the
                // kernels place it: `coverage` in common.wgsl).
                let (sin, cos) = m.params.float(k, "angle").to_radians().sin_cos();
                let n = (sin, -cos);
                let half = |(w, h): (f64, f64)| (n.0.abs() * w + n.1.abs() * h) / 2.0;
                let (from, to) = (half(self.from), half(self.to));
                let shift = (
                    self.from.0 / 2.0 * self.k + self.by.0 - self.to.0 / 2.0,
                    self.from.1 / 2.0 * self.k + self.by.1 - self.to.1 / 2.0,
                );
                let line = from * (1.0 - 2.0 * percent("position")) * self.k
                    + shift.0 * n.0
                    + shift.1 * n.1;
                vec![
                    ("position", (1.0 - line / to) / 2.0),
                    ("feather", percent("feather") * from * self.k / to),
                ]
            }
            NodeKind::RadialMask => {
                let (x, y) = self.point((percent("x"), percent("y")));
                let (w, h) = self.size((percent("width"), percent("height")));
                vec![("x", x), ("y", y), ("width", w), ("height", h)]
            }
            _ => Vec::new(),
        };
        for (key, v) in set {
            m.params.insert(key.into(), Value::Float(v * 100.0));
        }
        let at = |p: [f32; 2]| {
            let (x, y) = self.point((p[0] as f64, p[1] as f64));
            [x as f32, y as f32]
        };
        let by = |p: [f32; 2]| {
            let (x, y) = self.size((p[0] as f64, p[1] as f64));
            [x as f32, y as f32]
        };
        match &mut m.shape {
            Some(Shape::Bezier(points)) => {
                for p in points {
                    (p.at, p.before, p.after) = (at(p.at), by(p.before), by(p.after));
                }
            }
            Some(Shape::Paint(strokes)) => {
                // A brush is a fraction of the short side.
                let short = |(w, h): (f64, f64)| w.min(h);
                let k = (short(self.from) * self.k / short(self.to)) as f32;
                for s in strokes {
                    s.points.iter_mut().for_each(|p| *p = at(*p));
                    s.radius *= k;
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets;

    /// The settings that show the whole of a `w` × `h` image (not turned).
    fn whole((w, h): (u32, u32)) -> Params {
        Params::with(&[
            ("aspect", "custom".into()),
            ("ratio", (w as f64 / h as f64).into()),
            ("constrain", false.into()),
        ])
        .complete(NodeKind::Crop)
        .unwrap()
    }

    fn find(g: &Graph, kind: NodeKind) -> &Node {
        g.nodes().iter().find(|n| n.kind == kind).unwrap()
    }

    #[test]
    fn shows_the_whole_edit_but_its_frame() {
        let (g, _) = presets::build("develop", Some(presets::Start::Measured(1.2)), 1).unwrap();
        let crop = find(&g, NodeKind::Crop).id;
        let (out, view) = g.crop_view(crop, g.last(), whole((600, 400)), (600, 400));
        assert_eq!(Some(view), g.last());
        assert_eq!(out.output_size(Some(view), (600, 400)), (600, 400));
        for n in g.nodes() {
            let shown = out.node(n.id).unwrap();
            let framing = matches!(n.kind, NodeKind::Border | NodeKind::Label);
            assert_eq!(shown.enabled, !framing, "{:?}", n.kind);
            if n.kind != NodeKind::Crop {
                assert_eq!(shown.params, n.params, "{:?}", n.kind);
            }
        }
        // The lens comes before the crop: it stays.
        assert!(find(&out, NodeKind::Lens).enabled);
    }

    #[test]
    fn views_what_is_viewed_if_the_crop_shows_there() {
        let g = Graph::chain(&[
            (NodeKind::Exposure, Params::default()),
            (NodeKind::Crop, Params::default()),
            (NodeKind::Contrast, Params::default()),
            (NodeKind::Border, Params::default()),
        ])
        .unwrap();
        let [exposure, crop, contrast, border] = [1, 2, 3, 4].map(NodeId);
        let view = |v| g.crop_view(crop, v, whole((300, 200)), (300, 200)).1;
        assert_eq!(view(Some(contrast)), contrast);
        assert_eq!(view(Some(crop)), crop);
        // Above the crop, or the photo: the end of the crop's column.
        assert_eq!(view(Some(exposure)), border);
        assert_eq!(view(None), border);
    }
}
