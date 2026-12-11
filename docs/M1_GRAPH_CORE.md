# M1: Graph core, notes

What Milestone 1 built, the decisions it made (some need a product call, marked **Review**), and
what was measured. Measured on the same machine as M0: Windows 11, RTX 3080, 60 Hz, Vulkan.

## Summary
- `graft-core` holds the graph model, node catalog, commands, undo/redo and the JSON edit file.
  It has no GPU or UI code.
- `graft-render` runs Exposure, Contrast, Grain and Border as WGSL kernels on a pull-based
  renderer with a per-node cache. While dragging, it renders a proxy at viewer resolution.
  Each kernel has a CPU reference implementation, and golden images cover every node.
- `graft-app` renders on its own thread. The node cards are built from the catalog, with eye,
  disable, select-to-expand and undo/redo.
- Drag latency with four nodes matches M0's single node: **22.2 ms median / 31.6 ms p95**
  continuous, **4.1 / 9.0 ms** for a single step (M0: 21.1 / 31.2 and 2.3 / 7.6). It is still
  dominated by Slint's presentation, not by rendering (see `docs/M0_SPIKE.md`).

## Graph model (`graft-core`)
- **Node:** `{ id, type, version, enabled, input, params }`. `input: None` is the photo itself.
- **Graph:** a DAG where each node has one input. M1 graphs are one chain; a node with two
  children is a fork, ready for M5. `chain_order()`, `path_to(view)` and `output_size(view)`
  are pure functions.
- **Catalog:** `NodeKind::spec()` lists sections and settings: key, label, range, step,
  default, dropdown options. The UI builds its rows from it, loading validates against it, and
  the renderer reads values through it.
  - Keys are part of the file format. They are spelled out (`contrast`, `shadows`, `roughness`)
    rather than the mockup's `ct`/`sh`/`rough`.
  - Dropdowns store stable ids (`film`) and show labels (`Film`).
- **Document:** the graph, the viewed node, and history.
  - Every change produces a new immutable `Arc<Graph>` snapshot, which is what the render
    thread receives.
  - Undo and redo swap snapshots.
  - A gesture (one slider drag) is one undo step.
  - Same-value edits don't create steps.
- **The eye is not part of the history.** Undo never moves the viewer, except off a node that
  no longer exists (it goes to the end of the chain). Inserting after the viewed node moves the
  eye to the new node (PRODUCT.md). Removing the viewed node moves it upstream.
- **File format** (`Document::to_json`), format 1:
  ```json
  { "format": 1,
    "nodes": [ { "id": 1, "type": "exposure", "version": 1, "enabled": true, "input": null,
                 "params": { "blacks": 0.0, "ev": 0.0, "whites": 0.0 } }, … ],
    "view": 4 }
  ```
  Loading fills missing settings with defaults and clamps out-of-range values. It rejects
  unknown keys, wrong types, unknown node types, cycles, missing inputs, and node versions
  newer than the build.

## Node maths, version 1 (`shaders/nodes/*.wgsl`, mirrored in `src/maths.rs`)
Everything runs on scene-linear data, and values are never clamped between nodes. The settings
are photographer units mapped onto linear maths (ARCHITECTURE.md, "Scene-linear…"). "Stops" are
log2 of luminance relative to middle grey (0.18). All neutral settings are exact identities, and
a test checks that bit for bit.

| Node | Setting → maths |
|---|---|
| Exposure | **Exposure:** × 2^ev. **Whites ±100:** ±1 stop of gain, weighted smoothly from 0 at middle grey to 1 at linear 1.0. **Blacks ±100:** black point moves by ∓0.02 linear (about sRGB 39/255), 1.0 stays fixed. |
| Contrast | Works on luminance, then scales RGB by the ratio, so colour ratios are kept. **Contrast ±100:** slope at grey 2^±0.7 (0.62–1.62). **Response:** *Linear* = power curve around grey at every tone; *Film* = the change fades out past ±2.5 stops (tanh S-curve, extremes compress instead of clipping); *Soft* = fades out past ±1.25 stops (midtones only). **Shadows / Highlights ±100:** ±1 stop, weighted from 0 at grey to 1 at 5 stops below / 2.5 above. Monotonic over the full range (tested). |
| Grain | Monochrome value noise, applied in stops (multiplicative in linear, like film density). It is strongest at middle grey and fades towards black and white. **Amount 100:** 0.5 stops standard deviation at grey (measured 0.499). **Size 0–100:** cell = 1/3000 to 1/1000 of the short edge (1.4 to 4.3 px at 24 MP). **Roughness:** mixes in a 2× coarser octave (up to 60%). Seeded by node id, deterministic. |
| Border | **Extends the canvas.** The photo is copied 1:1, never resampled. **Width %:** of the short edge on every side when *Even on all sides*; otherwise of each dimension (keeps the aspect ratio). **Colour:** linear 0 / 1. |

**Review.** These are first versions chosen to be sensible and safe; they need your eye on
real photos:
- **Ranges:**
  - Whites ±1 stop.
  - Blacks ±0.02 linear.
  - Contrast slope 0.62–1.62.
  - Shadows / Highlights ±1 stop.
  - Grain 0.5 stops at 100.
- **What "Film" vs "Soft" means.** The mockup only made Soft a weaker contrast. I made
  Response decide where the contrast acts. Both are defensible.
- **Border base edge.** Width is a percentage of the short edge. The mockup's CSS padding used
  the width, which for its 4:5 photos is the short edge.
- **Border grows the image.** The mockup kept the frame size and shrank the photo; a canvas that
  grows keeps every pixel.
- **Slider centre snap.** Sliders snap to the middle of their range, as PRODUCT.md says. For
  0–100 settings (Grain) that means 50, which may not be wanted.
- **Global, not local.** Shadows / Highlights are a global tone curve. Lightroom's are local
  (edge-aware). A local version needs a blur pyramid; it is a separate node version later.
- **Colour photos.** All test photos are monochrome. Contrast and Grain keep colour ratios, which
  is right for colour too, but it is untested on colour images.

Changing any formula later means **bumping that node's version** and keeping the old kernel,
so saved edits keep rendering the same (ARCHITECTURE.md).

## Renderer (`graft-render`)
- **Pull-based.** `Renderer::render(graph, view, quality)` runs only the enabled nodes on the
  path from the photo to the viewed node, then the display pass. `view: None` shows the photo.
- **Per-node cache.** Each output is keyed by a hash of the node and its settings, the upstream
  key, and the resolution, so:
  - Changing a node re-runs it and everything below it.
  - Moving the eye upstream, or re-enabling a node, runs nothing (tested).
  - Each node keeps **two versions per resolution**. On the next change the older version's
    texture goes straight to the new result, so a drag allocates nothing. Without this, a
    full-resolution drag spent 18 ms per step creating and zero-filling 200 MB textures; with
    it, 2.6 ms.
  - An LRU byte budget (default 1.5 GiB, `GRAFT_CACHE_MB`) evicts entries that aren't on the
    current path.
- **Proxy.** The source keeps a full 2× pyramid. A proxy render runs the same graph on the
  smallest pyramid level that is still at least the viewer size: 1140×1434 for a 24 MP photo
  in the 1440×900 window.
  - **Grain** is defined as a fraction of the image, so the proxy and full resolution sample
    the same field.
  - **Border widths** are computed per resolution.
  - **Result:** after the display transform, the proxy differs from full resolution by
    **0.17 levels on average**, 9 at worst on sharp edges (tested).
- **Progressive full quality.** A settled edit (slider release, typed value, toggle, eye,
  undo) renders the proxy first, then full resolution, unless a newer edit arrives first.

### GPU cost per update (24 MP, viewer 645×820, `kernel_bench`)
| Case | Nodes run | Nodes pass | Submit → GPU done, median / p95 |
|---|---|---|---|
| Exposure alone, full | 1 | 0.34 ms | 0.91 / 1.03 ms |
| Standard chain, drag Exposure, full | 4 | 1.73 ms | 2.56 / 8.45 ms |
| Standard chain, drag Exposure, **proxy** | 4 | 0.12 ms | **0.46 / 0.58 ms** |
| Standard chain, drag Grain, full | 2 (2 cached) | 1.04 ms | 1.67 / 1.73 ms |

## Render thread and frame timing (`graft-app`)
- **The render thread owns the `Renderer`.** The UI sends a request: the graph snapshot, the
  view, the quality, the viewer size and the input timestamps. Requests that arrive while a
  render is running are coalesced into the newest one. Each render job runs inside
  `catch_unwind`, which is phase 1 of the stability plan.
- **Problem: an extra frame.** The first version delivered results to the UI through the event
  loop, and that added a frame of latency:
  - continuous drag: 33 ms median;
  - single step: 19 ms.

  The slider's own property change makes Slint draw a frame at once, before the render thread
  has submitted. That frame uses up Slint's one immediate redraw, so the result waits for the
  next throttle tick.
- **Fix: claim at frame start.** The engine and Slint share one queue, so whatever the render
  thread has *submitted* before Slint submits a frame is in that frame. The render thread
  records submissions in a `SubmitLog`. At `BeforeRendering` the UI thread waits at most 3 ms
  for its newest request to be submitted, then draws. It waits for the CPU-side submit only,
  never for GPU execution; encoding a proxy takes well under 1 ms. The event loop is still used
  to import a new display texture (size changes) and to place the photo.

### Latency (`graft --bench`, 24 MP, Standard chain, dragging Exposure, input → GPU done)
| | median | p95 | p99 |
|---|---|---|---|
| Continuous drag (250 Hz) | **22.2 ms** | **31.6 ms** | 32.9 ms |
| Single steps | **4.1 ms** | **9.0 ms** | 10.1 ms |

Input → engine submitted is 1.0 ms median for single steps. The rest of the drag latency is
Slint's FIFO swapchain and frame throttle, unchanged since M0 (M0_SPIKE.md, recommendation 1).

## Tests
`cargo test --workspace`: 38 tests. GPU tests are skipped without a GPU, unless
`GRAFT_REQUIRE_GPU=1` is set.
- **core (14):**
  - catalog defaults and validation;
  - chain paths, insert/remove rewiring and sizes;
  - commands, undo/redo, gestures and the eye rules;
  - JSON round trip and rejection of bad files.
- **render maths (7):**
  - neutral settings are identity;
  - Contrast, Shadows/Highlights and Whites/Blacks stay monotonic;
  - grain noise statistics.
- **render GPU (15):**
  - every node against its CPU reference, on a test card and a real photo, including values
    above 1.0 and below 0;
  - the whole chain within 1% of the CPU in f32;
  - neutral chain is bit-exact identity;
  - display averaging in linear light;
  - cache re-run counts and eviction;
  - disabled node = node removed;
  - Border geometry;
  - grain strength and seeding;
  - proxy vs full.
  - **Golden images:**
    - Exposure: unchanged since M0, byte-identical;
    - Contrast;
    - Grain at 1:1;
    - Border, on a photo with its baked white frame trimmed off (`SourceImage::trim_frame`);
    - the Standard chain.
- **app (2):** value formatting and UI→setting conversion.

## Known gaps and follow-ups
- **GPU head-of-line blocking.** There is one GPU queue. A full-resolution render still running
  on the GPU delays the next proxy. Grabbing a slider right after releasing one, with the GPU
  at idle clocks, can show this. Fix later: split full renders into per-node or tiled
  submissions and stop between them when a new edit arrives.
- **Disabled-node border.** It should be dashed, but Slint has no dashed borders. M1 uses a grey
  border; M4 needs a custom outline.
- **Not in M1** (M4 per MILESTONES.md, after the milestones were reordered):
  - adding, removing and reordering nodes in the UI (the commands exist and are tested; only
    the ⊕ UI and the menu are missing);
  - presets;
  - the value ladder;
  - histogram;
  - before/after.
- **Edits are not saved yet.** JSON works; `.graft` sidecars arrive in M2.
- **Tone / Look** is not implemented; it is identity, which is right for the JPEG test photos
  (ARCHITECTURE.md).
- **Burn sky** waits for masks (M5). The Standard preset without it is the startup graph.

## Reproduce
```
cargo test --workspace
cargo run --release -p graft-render --example kernel_bench        # GPU cost per update
cargo run --release -p graft-app -- --bench                       # latency (keep the mouse away)
GRAFT_BLESS=1 cargo test -p graft-render --test render golden     # regenerate golden images
```
