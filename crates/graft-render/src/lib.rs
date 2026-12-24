//! Graft render engine.
//!
//! ```text
//! JPEG (CPU decode, once)
//!   └─ upload ─► Rgba8UnormSrgb ─[ingest]─► Rgba16Float linear working image + 2× pyramid
//!                                              └─[node]─►[node]─► … Rgba16Float, cached per node
//!                                                                    └─[pyramid]─[display]─► Rgba8Unorm, viewer-sized
//!                                                                                            └─ sampled by Slint
//! ```
//!
//! After the one-time upload, everything stays on the GPU. Rendering pulls only the path from
//! the photo to the viewed node, reusing cached node outputs. While dragging, the same path runs
//! on a source pyramid level near the viewer size ([`Quality::Proxy`]). The display texture is
//! handed to the UI as a `wgpu::Texture` and drawn by Slint's wgpu renderer straight from VRAM.

pub mod colour;
mod display;
pub mod film;
mod gpu;
pub mod highlights;
mod ingest;
mod kernel;
mod loupe;
pub mod maths;
mod renderer;
mod source;
mod start;
pub mod text;
mod xtrans;

pub use display::DisplayTransform;
pub use gpu::{Gpu, GpuError, GpuOptions, SUBMIT_GATE};
pub use kernel::{DISPLAY_FORMAT, WORKING_FORMAT};
pub use loupe::{Loupe, LoupePlacement, LoupeZoom};
pub use renderer::{
    Clipped, GpuTimings, HISTOGRAM_BINS, Quality, RenderInfo, Renderer, ViewCounts, ViewTransform,
};
pub use source::{
    Pixels, RAW_EXTENSIONS, RawSource, SourceError, SourceImage, is_raw, size_for_megapixels,
};

/// The wgpu version this crate is built against; the UI must share the same one.
pub use wgpu;
