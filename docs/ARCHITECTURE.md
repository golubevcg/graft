# Architecture

Goals, in order: **speed** (sliders feel instant on 24–60 MP files) and **stability** (a crash
never loses work).

## Layers
```
Interface (Slint)        viewer · filmstrip · drawer · photo toolbar · node area · settings · overlays
   │ commands ▲ state / frames
Graph model              node graph per photo · commands (undo/redo, history) · presets
   │ graph snapshots
Render engine (wgpu)     pull from viewed node · per-node cache · linear float pipeline
   ▲ files / previews
Library (disk)           SQLite catalog · edit graphs (JSON + sidecar) · preview cache · originals (read-only)
```
Threads: UI thread · render thread (owns the GPU queue) · decode and IO workers · export queue.

## Suggested crates (workspace)
- `graft-core`: graph data model, node types, settings schema, commands, presets, serialisation.
- `graft-render`: wgpu device, node kernels (WGSL), cache, colour pipeline, histogram.
- `graft-raw`: RAW decoding with LibRaw (vendored, LGPL 2.1) behind a small C shim; demosaicing
  and camera colour run on the GPU in `graft-render` (X-Trans: LibRaw's Markesteijn on the
  CPU, refined after the photo first shows).
- `graft-lens`: the lensfun database (vendored, CC BY-SA), lens matching, correction models.
- `graft-export`: rendered photo → JPEG / PNG / 16-bit TIFF in sRGB, Display P3 or Adobe RGB,
  with the original's EXIF.
- `graft-display`: the screen's ICC profile from the OS (Windows, macOS, Linux via colord).
- `graft-library`: the catalog (SQLite: photos, folders, groups, ratings, flags), importing
  (listing, reading dates, copying), `.graft` sidecars, thumbnail cache.
- `graft-app`: Slint UI, wiring, input handling. Its `build.rs` embeds the app icon
  (`assets/icon/graft.ico`, hand-tuned small sizes included) in the Windows executable; the
  window and taskbar icons are loaded from it at the screen's scale, once the native window
  exists (Slint creates it when the event loop starts). `assets/icon/graft.icns` is the
  macOS app bundle's (`packaging/macos`). `title_bar.rs`: on Windows the window has no native frame; the
  bar is drawn in Slint (moving with winit's `drag_window`, resizing with Slint's resize
  border), and a window subclass (`windows-sys`) answers the system's hit test with
  HTMAXBUTTON over the drawn maximise button, so Windows 11 shows its snap layouts there; the
  maximised state is read from the window (`IsZoomed`), as winit's flag lags. With "Use system
  title bar" (and on macOS and Linux for now) the native frame stays, dark. Where everything on the node canvas goes is
  worked out in Rust (`layout.rs`, pure and unit-tested; `paths.rs` makes the wire paths,
  dashes included), and so is each node's summary line (`summary.rs`); `ui/app.slint`
  only draws what the models say, in base units times the canvas zoom. The workspace's paper
  grain is one 256 × 256 tile made once at start (`paper.rs`: fixed-seed noise, fine plus a
  wrapped blur, exact zero mean; unit-tested), handed to Slint as an image and tiled there one
  texel to a device pixel (a tiled image's texel is a logical px, so it is drawn
  scale-factor times larger and scaled back by `transform-scale`), anchored to the window's
  corner so the pieces that carry it (the layer under the graph, the scroll fades, the
  breadcrumb band) line up. Nothing is generated per frame.
- Later, `graft-engine-host`: runs `graft-render` in a child process (see Stability).

## Graph model
- Directed acyclic graph. Node = `{ id, type, version, params, enabled, input, masks[],
  second?, branch, name? }`. `name`: on a mask tree's top node, the mask's name; on an image
  node, the name the user gave it (`RenameNode`; `None`: its type alone).
- **Columns and branches (since M5):** every image node sits in a column. The main column
  starts at the photo; each node (and the photo) has at most one next node in its column (the
  reader with `branch: false`); its other readers start **branches** (`branch: true`), columns
  of their own. A **Blend** merges a branch back: its `input` is its own column, its `second`
  input the branch's end (or, for an empty branch, the node the branch would start from). A
  **Switch** is wired the same way (`NodeKind::joins`: the kinds with a second input) and
  shows one of them whole.
  `Graph::continuation`, `branches`, `column`, `column_end`, `output_end` (where a node's
  image ends up, through merges: what export renders), `topo_order`. Structural commands
  (InsertNode after a node, InsertAbove on the wire into one, StartBranch, CopyBranch,
  AddBlend, AddSwitch, Connect, InsertOnSecond, MoveNode, MoveAbove) are checked after applying: one
  next node per column, second inputs only on Blends and Switches, no cycle through either
  input. The file keeps
  column order (each column, then its branches). `Connect` points a second input at another
  node; `Graph::can_connect` says which (image nodes that don't depend on it), so the app
  dims the others while the wire is dragged.
- All changes are **commands** (SetParam, InsertNode, RemoveNode, MoveNode, ToggleEnabled…).
  That gives undo, redo and per-photo history for free. Choosing a preset
  (`Document::apply_preset`) replaces the graph as one history step that also carries the
  preset's id, so undo restores both. The built-in presets are files embedded in the app
  (`graft-core/presets/*.json`, read by `graft_core::presets::builtins`); the edit file saves
  the preset's id (an older edit's name still finds it), and the app builds the preset again
  and compares it (`Graph::same_as`, ids aside) to show *modified*. Every history step carries a **stamp**
  (`graft_core::stamp`, one process-wide counter), so steps kept apart can be undone newest
  first: the app keeps its own steps beside the photos' histories (photos taken out of the
  library or out of a group: `Catalog::remove_photos` / `remove_from_group` return a
  `Removed`, which `Catalog::restore` puts back as it was, ids, places in groups and all), and
  Ctrl+Z undoes whichever of the open photo's last step and the app's last one is newer.
- The UI never mutates the graph directly: it sends commands and renders published state.
- Each node type is **versioned**, so old edits render identically after engine changes. A
  node saved by an older version is upgraded on load (`NodeKind::upgrade`), exactly and without
  the photo's size: Border 1 (one width, even or per dimension) becomes Border 2's sides with
  a `measure`; Crop 1 keeps its settings with Room "max" (it moved within the largest frame).
  The file is written in the current version the next time it is saved.
- Some settings bring others along (`NodeKind::follow_ups`, applied inside the same
  SetParam, one undo step): a Border preset sets its sides, a linked side moves the others.
- Text settings (`Value::Text`) are saved as plain strings; a string reads back as a choice's
  id and checking turns it into text.

## Render engine
- **Pull-based:** render only what the viewed node needs: its input, and a Blend's second
  input, recursively (`Renderer::encode_image`), each output once per render. Disabled nodes,
  an unconnected Blend or Switch and nodes whose settings change nothing (`NodeKind::is_neutral`:
  a Develop preset's untouched tools, a Switch showing its own column) pass their input on: they
  cost nothing and keep no texture.
- **Per-node cache:** each node's output is keyed by a hash of (its params + every upstream
  param + source id), a Blend's by both inputs' keys. Rendering goes top-down: a node whose
  output is cached stops the walk there, and every upstream key is kept from eviction.
  Changing a node re-runs it and downstream only (in a branch: that branch, the Blend and what
  follows), which is what makes the eye and disable toggles instant.
- **Viewer overlays read the cache:** the loupe is drawn from the viewed node's cached output
  into a small texture of its own, so moving it costs one small pass and never a render.
  Its side (`Loupe::size`, logical px, 120–640) comes with each request; the texture is made
  again only when the side changes (a resize drag), and the app keeps the size in
  `settings.json` (`loupe_size`).
- **Colour pipeline** (since M3): source → **linear Rec.2020** working space (RGBA16F) → all
  nodes → display transform last. Sources: RAW (LibRaw decode; black level, white balance,
  demosaic, camera matrix and orientation on the GPU), images with an ICC profile or 16 bits
  (converted with moxcms), untagged or sRGB 8-bit images (decoded on the GPU). The display
  transform is a matrix to the screen's primaries plus its tone curve as a lookup table, read
  from the monitor's ICC profile (`graft-display`). Export encodes on the CPU into the chosen
  space with its exact curve and embeds its profile. Clipped RAW highlights are rebuilt before
  demosaicing; lens corrections are the first node of a RAW chain. Details:
  `docs/M3_RAW_COLOUR.md`, `docs/M3B_RAW_QUALITY.md`.
- **Scene-linear like Nuke / darktable, friendly like Lightroom:**
  - All node maths runs on linear data; nothing perceptual is baked in until the end.
  - Sliders use photographer units: exposure in stops (linear gain of 2^ev); contrast pivots
    around middle grey (0.18); shadows, highlights, whites and blacks are defined on a perceptual
    scale even though the maths is linear.
  - An explicit **Tone / Look** stage maps scene range to display. It is the **Look node**
    (sigmoid), added near the end of every RAW photo's chain, visible and swappable, or a Film
    (in Develop, one set to None: the same curve). It plays the role of Lightroom's hidden
    default tone curve.
  - The histogram and readouts are shown after the display transform (perceptual), like
    Lightroom.
  - Values are never clamped between nodes: above 1.0 and below 0 survive in RGBA16F. Only the
    display transform clips.
  - **Display-referred sources** (JPEG, PNG, TIFFs from other apps) already carry a camera or
    editor tone curve. They're decoded to linear, but Tone / Look defaults to *none* for them;
    filmic / sigmoid is the default for RAW only (darktable does the same). Otherwise every JPEG
    would look flat on open.
  - **Display-defined colours** (Border's white, warm white or black, a Label's greys) must land on
    display white / black. **Decided in M3:** such nodes go after the Look node, whose output is
    display-referred 0..1, so linear 1.0 is display white. Without a Look node (JPEGs), the same
    holds since nothing maps the range.
- **Two quality levels:** viewport-resolution proxy while dragging; full resolution on release.
  Export renders in tiles.
- **Histogram:** computed on the GPU from the viewed output.
- **Masks:** their own data type (single channel; can be shape-based and re-rasterised at any
  resolution). Mask nodes output masks; any node can take one as input. Masks get their own
  cache entries and compose with add / subtract / intersect / invert / feather.
  **Since M4/M5 (first version):** a node's `mask` field named a mask node (outside the chain:
  no input, no children, one per node); now `masks` names any number (see Shared masks below).
  Shape masks are defined in fractions of the image, so
  every pyramid level gets the same mask. Each node kernel applies its own mask as it writes
  (`finish` in `shaders/nodes/common.wgsl` mixes the node's input and result by the coverage):
  no extra pass or texture. The mask's settings are part of the node's cache key. Viewing a
  mask node renders the mask in grey on the image its node reads (`mask_view.wgsl`).
  **Drawn masks** (Bezier, Paint) keep their geometry on the mask node (`Node::shape`, in
  fractions of the image). Before their node runs, they are rasterised at its resolution into a
  buffer of one u32 per pixel (`shaders/mask_raster.wgsl`): the Bézier path flattened to a
  polygon (inside by even-odd, feathered by distance); paint strokes cut into short pieces,
  each over its own box, combined with atomic max (paint) and min (erase) so pieces overlap
  without counting twice. Node kernels read the buffer (`coverage`, kind 4). The shape is part
  of the cache key.
  **Mask trees (Nuke-style mask operations):** mask nodes form a tree: a column read through
  `input` (a source at the top, then Mask Filters and Merges), each Merge's `masks[0]` a side
  column (`Graph::mask_column`, `mask_subtree`, `mask_root`, `mask_reader`; validation keeps
  every mask node read by exactly one mask node, or else the tree's root, and side columns
  merge-free).
  **Shared masks, several per node (since the masks pass):** a tree's root (its main
  column's bottom) is used by one or more image nodes, each listing it in `masks` (in the
  order added; `Graph::mask_users`, `mask_roots`). A tree's name lives on its main column's
  top node (`name`; `mask_name` falls back to the kind's label); new masks get the kind's
  label and the first free number (`fresh_mask_name`), and old files are named on load.
  Commands: `AddMask`, `ShareMask`, `RemoveMask` (deletes the tree with its last user),
  `SeparateMask` (copies the tree for one node, named "… copy"), `RenameMask`. A shared tree
  is drawn on and viewed through its first user (`mask_target`). Several masks on a node are
  combined by union (`MaskPlan::Union`: max per pixel; on the GPU the Merge kernel with op 0,
  mix 1), so a node with two masks always takes the buffer path.
  **Colour range** (`ColourRangeMask`, mask kind 5): hue measured as the angle in the plane
  orthogonal to `LUMA` (`e1` from red, `e2 = LUMA × e1`, the same frame as Colour Mixer's), a
  window of ±range with a smooth edge, times a ramp on chroma relative to luminance (above
  Min saturation), so neutral pixels never match.
  **File format:** `masks` is written as a list (omitted when empty); `mask` (a single id)
  is still read, so older files load. Older builds can't read files with several masks.
  `maths::MaskPlan` turns the tree into a plan, with turned-off nodes passed through. A plan
  of one source runs as before, inside the node's kernel. Anything more is evaluated into
  buffers of one u32 per pixel (0..65535) before the node runs (`shaders/mask_ops.wgsl`,
  `nodes/mask_generate.wgsl`, a small pool of buffers): sources rasterised or generated;
  dilate/erode as four 1-D max/min passes (x, y and both diagonals: an octagon); blur as a
  Gaussian on a 2 × 2 box pyramid level where sigma is at most 4 px, then bilinear back up;
  merges per pixel. The node then reads the result as a drawn mask (kind 4). The CPU reference
  mirrors each pass exactly; the whole tree (settings, shapes, on/off) is in the cache key.
  Sizes are full-resolution pixels, scaled by the level's detail at proxy levels. A heavy
  tree (dilate 100 px, blur 150 px, a merge) adds about 16 ms to a 24 MP full render.
- **Geometry nodes:** Border and Crop change the image's size. `NodeKind::geometry` gives each
  one's map from input to output pixels as an `Affine`, and `Graph::geometry_to` chains them
  up to any node; the app maps drawn masks to the viewer through them, so a mask on a node
  before a Crop is drawn on the turned photo. Crop renders each output pixel from the input at
  the inverse map, bicubic (`shaders/nodes/crop.wgsl`; `resample.wgsl` is shared with Lens);
  `graft_core::crop_geometry` finds the largest rectangle of the aspect inside the turned
  photo.
- **Node pyramid:** Clarity and Noise Reduction look at their input at several sizes. Before
  either runs, the renderer builds a box pyramid of its input (exact 2 × 2 averages in
  RGBA16F, `shaders/node_pyramid.wgsl`) that the kernel reads at binding 5 (`pyramid.wgsl`:
  `coarse()` is a bilinear read of a level plus a 3 × 3 tent). The sizes are fractions of the
  short side, so the proxy and full renders agree.
- **Reformat** is a geometry node too (scale and offset), so masks and drawing follow it. Its
  output size is absolute, the same at every pyramid level; nodes after it get their detail
  (pixels per full-resolution pixel) from the size the same image has at full resolution,
  not from the source level. It resamples with a Catmull-Rom filter widened by the reduction
  (every input pixel under an output pixel counts), clamped to the nearest input pixels'
  range; padding anti-aliases the photo's edge by coverage.
- **Export** renders at level 0 (`Renderer::render_linear`) where the viewed node's image ends
  up (`Graph::output_end`: down its column, through the Blend merging it, and on): the whole
  chain at full resolution, its size the chain's output size (Crop, Border, Reformat).
  **Batch export** (`Message::ExportBatch`) takes one photo per turn of the render thread's
  queue and puts the rest back at its end, so the photo on screen keeps rendering in between:
  the photo on screen through its own renderer, any other through a temporary one (its source
  loaded at full quality, dropped once its pixels are read). Encoding runs off the render
  thread; each file reports `Event::Exported`.
- **Film** (Phase 8, `docs/FILM.md`): passes inside one node (`Renderer::encode_film`;
  entries of `nodes/film.wgsl` and `film_blur.wgsl`; CPU reference `film::FilmNode::render`,
  intermediates rounded to half floats): the halation's source at half size and its spread
  (three Gaussians, each on the pyramid level where it is a few texels), the negative
  (exposure through the stock's sensitivities plus halation, each layer's curve, interlayer
  effects: density), the edge effects' local mean, bloom's glow (the print at half size,
  spread), then the node's kernel: edge effects, grain in density at film positions, the
  printer's light onto the paper's curves, dyes, the scan, bloom, mask and Mix. Each
  intermediate is cached under a key of only the settings it depends on (`FilmKeys`, kept
  with the node's output), at its own slot (the node, level | stage << 8), so changing the
  grain re-runs only the last pass; textures between passes come from a small pool; unused
  bindings get a 1 × 1 placeholder. The constants (the printer's grey balance by bisection on
  the paper's curve) are worked out per render on the CPU, in f64, for the input's size
  (sizes on the film are millimetres and micrometres of the format). Stocks and papers are
  data files in `graft-core/film/`, compiled in; the node's Stock and Paper menus are built
  from them (`NodeKind::Film`'s spec is a `LazyLock`). Kernel constants are 128 floats (32
  vec4s; Film uses all of them).
- **Blend** mixes its input with its second input by Mix; a branch of another size (one that
  cropped) is stretched over the image, read bilinearly (`nodes/blend.wgsl`; its second
  input at binding 5). Its output has its input's size and geometry. A **Switch** showing
  the branch is the same kernel at Mix 100 (`maths::Blend::switch`); showing its column it
  passes it through, so the branch isn't rendered at all.
- **The Tone Curve's histogram** (`Renderer::input_histogram`, `shaders/histogram.wgsl`):
  64 bins of luminance^(1/2.2) over at most ~768 × 768 samples of the node's cached input
  (full resolution if cached, else the proxy), counted per workgroup then globally, read back
  after full renders while a Tone Curve is selected, and only when its input changed.
- **The viewed image's histogram** (the node area's top): the same kernel on the viewed output (it
  counts red, green and blue too, 64 bins each on the same axis; `ui_model::view_histogram`
  cuts them into the coloured pieces), at
  most ~512 samples across, encoded into every render's submission and copied to a readback
  buffer mapped asynchronously (`Renderer::take_view_histogram`): while dragging it is
  picked up whenever it is ready (never waited for), after the edit settles it is waited
  for. A copy not yet read skips the next count. After the bins the kernel counts clipped
  samples (a channel ≥ 0.991, every channel ≤ 0.00015: what an 8-bit screen shows as 255 / 0),
  which light the histogram's triangles (`ViewCounts`). It counts the photo only, less a
  Border's frame (`Graph::inside_frame`: a rectangle in fractions of the output).
- **The clipping warning** is a flag of the display pass (`Renderer::set_clip_warning`,
  `shaders/display.wgsl`), with the same thresholds and the same rectangle: it paints the
  viewer texture only, so renders, the cache, the loupe and exports never see it. Alt while
  dragging a slider sets its other form, only the clipped pixels on black or white
  (`ui_model::clipped_by`: which settings, which end).
- **The viewer texture's alpha is straight**, not premultiplied: that is how Slint's renderer
  reads an imported texture. The photo's edge pixels keep their full colour and carry their
  coverage in alpha, so no dark or light line shows on any background.
- **The mask overlay** (`Renderer::set_mask_overlay`, the selected mask; the app sets it with
  each request): after the view's histogram is encoded, the viewed output is tinted where
  the mask is (`shaders/mask_overlay.wgsl`) and that replaces what the display pass (and the
  loupe) read. The mask is the one its node sees, on that node's input, which may be another
  size or place (a Crop, Border or Reformat between): each output pixel is mapped back to it
  through the geometry (`Graph::geometry_to`). Cached like a node, keyed by the image's and
  the mask's keys, so dragging another node's slider re-tints only. Never in renders, exports
  or the histogram.
- **Mix:** every mixable node's (`NodeKind::mixable`) last setting, appended to its spec's
  settings (`NodeSpec::params`), so files, defaults and checking see it like any other. It
  travels in the `Mask` uniform's last slot to `finish` (`common.wgsl`), which blends the
  result over the input by it (times the mask's coverage): exactly the result at 100, and at 0
  the node is neutral, so skipped. The CPU reference mixes the same way (`maths::mix_over`).
- **The crop tool's picture** (`Graph::crop_view`, `graft-core/src/crop_view.rs`): the edit on the
  whole turned photo, made as a graph of its own that the renderer runs like any other. The crop
  gets the whole frame as its settings; the masks of the nodes below it, kept in fractions of the
  cropped image, are mapped to the whole one (linear, radial, Bezier, paint: exactly); the nodes
  below it that would move or frame the picture are switched off, inside Preset nodes too.
- **Split compare:** the render thread renders, beside the edit, its `geometry_only` graph (the
  nodes that move pixels or change the size, the rest off: mostly cached) to the same node
  (`Renderer::set_compare`); the display pass reads it as a second source left of the divider.
- **Presets** (`graft_core::presets::Preset`): one JSON file each, `{format: 2, id, name,
  group, version, favourite, nodes, view?, camera?, raw_only?}`, the nodes as in edit files
  (format 1, the first user presets, still reads: it gets an id). `raw_only` lists the nodes only
  a RAW photo gets (Develop's Noise Reduction and Sharpen). `version` goes up with each update.
  The library (`graft-app/src/user_presets.rs`) holds the built-ins and the user's files in
  the app data's `presets` folder (ids `mine:<file name>`), and `state.json` there: the groups
  (ids, names, order), the folded ones, the starred built-ins and `new_photos` (the preset new
  photos start from, if not Develop). `graft-app/src/picker.rs`
  builds the picker's rows (Favourites, groups, search) and the preview graphs without Slint;
  `presets_ui.rs` wires it to the window.
- **Preset nodes** (`NodeKind::Preset`) carry a `PresetLink` (`Node::preset`): the preset's
  id, name and version, whether it is linked, and a copy of its graph (no Preset nodes in
  it). `Command::SetPreset` gives a node its preset (another, a newer version, or detached).
  The renderer runs `Graph::expanded()`: each Preset node becomes its preset's nodes (ids
  derived from the node's, the same every time, so they stay cached) reading the node's input,
  then a Blend with the node's id, Mix and masks; a framing preset (Crop, Border, Label,
  Reformat, not at rest) has no Mix and its last node takes the node's id. Linked nodes follow their
  preset: when an edit loads or a preset is updated or renamed, `Document::follow` swaps in the
  newer copy without a history step.
- **What a graph takes from its photo** (`Graph::for_photo(&PhotoFacts)`: the file's name, the
  day, RAW or not): the app resolves it on the way to the render thread (viewer, thumbnails,
  export, sampling), so edits and presets keep `{filename}` and `{date}` as written. It also
  tells the Films inside Preset nodes what they read: a preset doesn't know its photo
  (`Graph::display_before`: the photo, and any Look or Film upstream). `Preset::build` does the
  same for a whole edit, and adds the camera's part on a RAW (`Preset::camera`);
  `presets::from_edit` takes that part out again when an edit is saved as a preset (`Saved`: the
  graph, its view, whether a RAW still gets the camera's part, and the `raw_only` nodes).
- **A RAW's starting exposure** (`presets::Start`): the first Exposure keeps it next to its
  value, in hidden settings (`camera`, the stops; `camera_guess`, not measured yet), so undo,
  pasting and saving as a preset all know which part of `ev` is the camera's. A new RAW gets
  +0.7 as a guess; reading the file measures it (`graft_render`'s `start.rs`, beside the decode:
  the camera's JPEG and the sensor's light through the default Look, the middle half of the
  brightness of patches over the middle 70 %; `SourceImage::start`), and `Document::measured`
  moves the exposure by the difference, in its history too, with no undo step. A batch export
  measures photos never opened. Edits from before have neither setting: their +0.7 counts as
  measured and stays.
- **A Film set to None** (`Node::no_film`) reading scene light runs as a Look at its defaults
  (`Graph::expanded` turns it into one: same id, Mix and masks); reading a picture, it is
  neutral. `Graph::for_photo` tells every Film which it reads.
- **Previews** (hovering a picker row): after an 80 ms single-shot timer, the render request
  takes the preview's graph and view instead of the document's (`PresetsUi::shown`): a whole
  edit's nodes numbered above the document's, so the edit's cached outputs survive; a node's,
  the document with that node's link swapped. Moving off restores the request as it was.
- **Thumbnails:** `Message::Thumbs { photo, jobs }` replaces the render thread's idle list
  (rendered one at a time, only while nothing else waits; an empty list cancels); each job is
  `Renderer::render_small` (a reduced source level, 160 px wide) and comes back as
  `Event::Thumb`, kept per (photo, preset id, version), up to 600.
- **Choosing, pasting and syncing** replace a graph through `Document::replace` (one undo step,
  optionally naming its preset); nodes are added with `Graph::with_chain` (a chain from
  `Graph::extract`, new ids: at the end of the main column) or, pasting on the open photo,
  `Graph::pasted` (after a given
  node, or at the top: the chain's first node, and any branch of the copy that started from
  the photo, read from it, and the node that read from it reads from the chain's end). With
  every node selected the copy is the graph itself (not an `extract`), so its branches and
  merges come along.
- **Curves:** a curve setting is a list of points (`Value::Points`, x and y in 0..1, 2 to 16
  points, kept sorted with the ends at x 0 and 1). `graft_core::curve_at` is the monotone
  cubic through them (Fritsch–Carlson, no overshoot); the Tone Curve sends it to its kernel as
  33 knots on luminance^(1/2.2) and scales each pixel by the change in luminance, keeping hue. The curve
  editor draws the same function.
- **Layout per photo:** the document carries a `Layout` (viewer zoom and pan, the canvas's pan
  and zoom) saved in the `.graft` file next to the graph but outside the history. Nodes have no
  position of their own: the canvas layout follows from the graph (older files' node offsets
  are read and ignored).
- **Canvas layout** (`graft-app/src/layout.rs`): columns from the graph (the main one, each
  node's branches to its right, from its lowest fork outwards so a fork's wire never crosses
  another branch; an empty merged branch as a narrow lane; an empty branch being started as a
  ghost column with only its ⊕). Masks are collapsed into badges on their nodes' top borders
  (`BadgePlace`: each mask by name, "+N", the empty mask input). Image cards are as wide as
  the node area makes them: the window works out `card-width` (the area at rest, less its
  margins) and the layout reads it (`layout::set_node_w`, a UI-thread value; the image and
  second inputs and the badges' bounds follow from it), laying the cards out again as the
  area is dragged. Every connection has its `WirePlace` (its path, its ⊕ zone, a drop target
  for a dragged node), but only those off a straight line are `drawn`: a fork, a branch
  merging into a Blend's second input, the open mask's wires; a straight run down a column is not (the rows' order is the
  chain), though its ⊕ still works. Only the **open** mask
  (`layout(…, open)`, the root of the mask in focus) is laid out: its chain right of the column
  of its first user, its bottom just above that node, its wire fanning out to every user, and
  every user placed below it. In topological order each node goes below its input, below a
  merged branch's end, and (if it uses the open mask) below its chain. The image nodes' cards
  come first in `Layout::cards`, the open chain's after them, so opening a chain only adds rows
  at the end of the Slint model and the image cards can slide to their new places. Cards keep
  their model entry by node id (`ui_model::sync_cards`: a new card takes one left free, or
  one at the end), so a node put in above others leaves their entries as they were and they
  slide down to make room (`glide_cards`). Card
  heights come from their rows and summary lines (`ui_model.rs`), the same sizes Slint draws.
  **Mask focus** (`ui_model::MaskFocus`: the open mask by its main column's top node, which
  survives operations added below it, and the node it was opened from) lives in the canvas
  state, not the document; the canvas glides to the chain and back in Slint
  (`glide-to-chain`, `glide-back`, 200 ms ease-in-out on a timer). The canvas state also keeps
  the column a column tab glided to (`CanvasState::shown`: that column's first node and the
  selected node at the time); while the selection is unchanged it stands in for the selection
  when placing the tabs (`Layout::tab_row`), so the tab back appears where the tab clicked was.

## UI ↔ engine
- Slint renders through wgpu; the viewer displays the engine's output texture directly (no CPU
  round trip). **Verified in Milestone 0:** the engine creates the device and gives it to Slint
  (`WGPUConfiguration::Manual`), and the viewer imports a viewer-sized `Rgba8Unorm` texture with
  no copies. Open issue: Slint's FIFO swapchain and frame throttle dominate drag latency. See
  `docs/M0_SPIKE.md`.
- The UI shows the latest finished frame and never blocks on rendering. **Since Milestone 1:**
  a render thread owns the renderer. Because both threads share one GPU queue, each UI frame
  briefly waits (at most 3 ms, CPU submit only) for the newest edit to be submitted, and that
  frame then shows it. See `docs/M1_GRAPH_CORE.md`.
- **Two photos at once** (`compare.rs`): the render thread holds the photos the app names
  (`Message::Keep`: the open one, and the one it is compared with), each with a renderer and a
  cache of its own, so going from one to the other decodes and uploads nothing. Requests are
  coalesced per photo. The photo not being edited is asked for at full resolution only
  (`Request::settle`) and gives way to anything else waiting, so a drag on the open one stays
  as fast as alone. With the second photo let go, its GPU memory is freed. The loader takes
  the same set (`Loader::want`) and drops decodes nobody wants any more.
  One is always the open photo (`State::photo`), so nodes, tools and shortcuts know of only
  one; `Viewport::linked` turns its zoom and centre into the other's.
- **The submit gate.** wgpu's `Surface::configure` (the window resizing, or being made) waits
  for the GPU to go idle and fails, fatally by default, if another thread submits meanwhile.
  So the engine submits through `graft_render::gpu::submit` (a shared lock on `SUBMIT_GATE`),
  and the UI thread holds the lock exclusively from a resize event until the next frame is
  drawn (at most 250 ms without one), and from before the window exists until its first frame.
  A configure that still meets a submission (one Slint makes on its own) is logged and done
  again behind the gate (`graft-app/src/gpu_gate.rs`); any other wgpu error stays fatal.

## Stability
- Phase 1: engine on its own thread with panic catching around each render job.
- Phase 2: engine in a **separate process**. GPU textures are shared via platform handles
  (IOSurface / DXGI / Vulkan external memory). If the engine crashes, the app restarts it and
  re-renders from the last graph snapshot; edits are never lost.
- Render from **immutable graph snapshots**, so there are no locks between UI and engine.
- Golden-image tests per node; a CPU reference path for determinism checks.
- **Starting** (`graft-app/src/startup.rs`): a release build is a windowed program on Windows; it
  prints to the terminal it was started from, if any, and says why it can't start in a message
  box if there is none. Panics on any thread are appended to `crash.log` in the app data. The C++
  runtime is linked in (`.cargo/config.toml`), so the exe needs nothing installed.
- **Shaders run on three back ends.** Windows uses Vulkan where the driver has it, else DirectX
  12, whose older compiler (FXC) refuses some WGSL the others take, above all writing to a vector
  component picked by a variable (`v[i] = x`: use a `switch`, or build the vector whole). A test
  compiles every shader with it (`every_shader_compiles_on_directx`).
- **Continuous integration** (`.github/workflows/ci.yml`: Windows, Linux, macOS) has no graphics
  card on Windows and Linux: the GPU tests skip software renderers (`Gpu::is_software`) unless
  `GRAFT_REQUIRE_GPU` is set, and say so. So run `cargo test --workspace` on a machine with a GPU
  before merging render changes.
- **Releases** (`.github/workflows/release.yml`, `packaging/`): a tag builds the Windows installer
  (Inno Setup, for the current user) and zip, a macOS disk image (a universal app, signed ad hoc
  only) and a Linux AppImage (built on the oldest Ubuntu there is, for its glibc), and drafts the
  release. File names carry no version, so `releases/latest/download/…` links always work. Each
  build runs once there and takes a picture of itself: the app refuses a software renderer unless
  `SLINT_WGPU_CPU` is set.

## Storage
- **Originals are never written.** Photos stay where they are; Graft stores paths.
- **Edit per photo:** a `.graft` sidecar next to the photo (`R0000462.jpg.graft`): versioned
  JSON with the graph, the viewed node, and the photo's file name and size. Written atomically
  (temp file + rename), only after the first edit. An unreadable sidecar is kept as `.graft.bak`
  before being replaced.
- **Catalog:** `catalog.sqlite` in the app-data folder (`%APPDATA%\Graft`,
  `~/Library/Application Support/Graft`, `~/.local/share/Graft`; `GRAFT_HOME` overrides),
  rusqlite with SQLite bundled, WAL, `PRAGMA user_version` for the schema's version (1).
  Tables: `folders` (path, name), `photos` (path, folder, when added, import batch, when
  taken, size, rating 0–5, flag −1/0/1, edited, import preset), `groups` (name, position),
  `group_photos` (group, photo, position) and `settings` (key → value: the drawer's source,
  filter, sort and cell size, the open photo, the copy destination, the folded sections of
  node settings). Paths are matched by a
  key (lowercased on Windows). The whole catalog is mirrored in memory (thousands of rows)
  and every change is written through at once, one transaction per command, so a crash loses
  nothing. The first start with an old `library.json` brings it in (folder-named groups
  become folders) and leaves the file as it was. Ratings and flags live only in the catalog
  for now; XMP sidecars (for other apps) can follow.
- **Taken:** EXIF DateTimeOriginal read from the first 1 MB of the file (kamadak-exif),
  otherwise the file's modification time; wall-clock seconds without a time zone. A folder
  is filed under the year most of its photos were taken (ties: the later year).
- **Importing** (`import.rs`): `list` walks dropped paths (subfolders, hidden ones skipped;
  no file opened), `examine` reads sizes and dates on a worker thread, `copy_into` copies to
  <destination>/<year>/<folder>/… through a `.part` file (an identical file is reused, a
  different one with the same name gets "-2"). Duplicates: the same path, or the same name,
  size and time taken. One import is one batch (RECENT's fallback: the last batch).
- **Thumbnail cache:** 320 px JPEGs (quality 88) in app data, keyed by path, size and
  modification time; made on demand for what's on screen (three workers) and, behind them,
  for every photo in the catalog (one worker), so the drawer opens on cached thumbnails.
  Quick look decodes a 2048 px preview (RAW: the embedded preview) on its own thread, the
  newest request winning.
- Later: embedded RAW previews for instant browsing, cached renders.

## Worth studying
- **vkdt:** open-source GPU node-graph RAW processor (check its licence before reusing code).
- **Halide:** for generating heavy kernels later.
