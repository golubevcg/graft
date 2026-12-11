//! Graft's graph model: node types and their settings schema, the per-photo graph, commands,
//! undo/redo and the saved file format. No GPU or UI code lives here.

mod crop_view;
mod curve;
mod document;
pub mod film;
mod graph;
mod node;
pub mod presets;

pub use curve::curve_at;
pub use document::{
    CanvasLayout, Command, CommandError, Document, HistoryEntry, Layout, LoadError, ViewLayout,
    stamp,
};
pub use graph::{
    BezierPoint, Graph, GraphError, Node, NodeId, PhotoFacts, PresetLink, Shape, Stroke,
};
pub use node::{
    Affine, BANDS, CURVE_POINTS, Choice, CropGeometry, FORMATS, FormatSize, NodeKind, NodeSpec,
    ParamKind, ParamSpec, Params, ReformatGeometry, Section, Value, aspect_ratio, border_widths,
    border_widths_of, crop_geometry, crop_most, crop_ratio, crop_settings, invert3,
    reformat_geometry, transform_matrix,
};
