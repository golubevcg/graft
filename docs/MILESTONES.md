# Milestones

## M0: Spike (prove the stack)
**Done:** results and platform issues are in `docs/M0_SPIKE.md`.

Goal: answer "does Slint + wgpu show a GPU-rendered photo fast enough?"
- Slint window, 1440 × 900, dark background.
- Load one test JPEG from `reference/photos/`, upload it to a wgpu texture.
- One compute shader: exposure (multiply in linear space).
- One Slint slider drives it; the viewer shows the result **without a CPU round trip**.
- Measure and log slider-to-pixels latency at 24 MP. Target: under 16 ms per update.
- Write down how the texture gets from wgpu into Slint, and any platform issues.

## M1: Graph core
**Done:** decisions, measurements and gaps are in `docs/M1_GRAPH_CORE.md`.

- `graft-core` graph model, commands, undo/redo, JSON (de)serialisation.
- Nodes: Exposure, Contrast, Grain, Border (GPU kernels).
- Pull-based renderer with the per-node cache; eye (view at node) and enable/disable.
- Unit tests plus golden images per node.

## M2: Library, viewer and canvas
**Done:** notes and gaps are in `docs/M2_LIBRARY_VIEWER.md`.

- Drag-and-drop photos and folders; library strip with "All photos", user groups and
  thumbnails (cached); drag thumbnails into groups. (Since replaced by the filmstrip, the
  organising drawer and the SQLite catalog: `docs/PHOTOS.md`.)
- Switching photos: per-photo graphs, new photos start from the Develop preset (or the one
  chosen for them).
- Edits saved automatically to `<photo>.graft` sidecars; library saved in app data.
- Viewer fills the area left of the node column; magnifier zoom (click, scroll), pan.
- Node area as an infinite canvas (pan, zoom, frame) under the photo layer.
- File > Export… (Ctrl+E): full-resolution JPEG of the viewed node.
- JPEG, PNG, TIFF and WebP sources.

## M3: RAW and colour
**Done** (except lens corrections, now M3b): notes in `docs/M3_RAW_COLOUR.md`.

- RAW decoding (LibRaw, vendored), demosaicing, camera matrices.
- Embedded ICC profiles (Display P3, Adobe RGB) and 16-bit sources.
- Linear wide-gamut working space, Tone / Look stage, colour-managed viewer and export.

## M3b: Lens corrections and demosaicing quality
**Done** (except JPEG XL and lossy DNGs): notes in `docs/M3B_RAW_QUALITY.md`. The same round
added export options, display profiles on macOS and Linux, and the loupe.

- Lens corrections from the lensfun database: distortion, colour fringes, vignetting (the Lens
  node).
- X-Trans: Markesteijn demosaicing (LibRaw's), loaded progressively.
- Highlight reconstruction (inpaint opposed).
- Floating-point DNGs. Still open: JPEG XL DNGs (no sample to test with yet) and lossy DNGs.
- Export: JPEG, PNG, 16-bit TIFF; sRGB, Display P3, Adobe RGB; the original's EXIF.
- Later: corrections from the files' own data (Sony, Fuji, Olympus, Panasonic, DNG opcodes);
  RCD or AMaZE for Bayer if detail needs it.

## M4: Approved UI, the rest
- Menu bar from `docs/UI_SPEC.md` (File, Edit, View and Export exist; the rest as their
  commands arrive).
- UI polish (done): the new icon everywhere (embedded .ico, SVG in the app, lockups in the
  README); IBM Plex Sans and Mono bundled; the app's own title bar on Windows (menus in it,
  snap layouts, a setting for the system's); the Export menu with batch export (selected,
  the whole folder, again); the flat palette and viewer backgrounds; the node area's bottom
  strip, fades and scroll thumb; a split button among the tools. Later: the custom title bar
  on macOS (traffic lights) and Linux.
- Add-node ⊕ (between nodes and at the end) with the search menu; delete / reorder nodes.
  (Done: ⊕ and the menu, delete by right-click, reordering with Move up / Move down, Alt+Up /
  Alt+Down, and by dropping a node onto a wire. The layout is structured: nodes sit where
  their connections put them, with no free positions.)
- Selection (done): Shift / Ctrl-click, a rectangle on the empty canvas, Delete; middle-drag
  and Space-drag pan the canvas.
- Node summaries (done): the changed settings under each node's name, whole values only, a
  tooltip with all of them, double-click to reset one.
- Preset box with presets from the mockup; "modified" marker. (Done: the Preset card at the
  top of the graph, where it starts; the mockup's presets plus Develop, a whole edit laid out at
  rest, the default for new photos; neutral nodes skipped by the engine; saving your own.)
- Node area (done): its width set by dragging the invisible divider (remembered), not by the
  graph; the canvas pinned at its top; new nodes and branches scrolled into view.
- Histogram plus status line in the node area's bottom strip (done: live, the viewed image). The before/after eye
  is done: a toggle in the photo toolbar, `\`; while on, every node looks off.
- Middle-click value ladder (done, with dividers); the wheel over a setting row (done);
  gradient slider tracks (done); dashed outline for disabled nodes (done).
- Viewer tools (done): composition guides (O) and the clipping warning (J, the histogram's
  triangles), now in the photo toolbar (bottom centre) with the histogram toggle (H), the
  loupe, before/after and the zoom.
- Geometry and direct tools (done): Crop & Rotate on the photo (handles, lock, auto-crop, the
  Straighten tool), Transform (perspective, rotate, aspect, scale, offset), the White Balance
  eyedropper, Border per side with presets, the Label node (text at the image's resolution,
  in a border's band). Nodes upgrade from older versions on load. Later: lensfun-based
  Upright on Transform.
- Reusing and comparing edits (done): Mix on every node, the user's presets (the whole graph
  or selected nodes), copy / paste / sync across picked photos, presets on several photos,
  hold `\` for the original, the split before / after view. Later: two branches side by
  side.
- Photos (done, `docs/PHOTOS.md`): the SQLite catalog (folders by year, groups, ratings,
  flags, search, sort), the slim filmstrip, the organising drawer, importing (keep or copy,
  duplicates skipped), the photo toolbar. Later: XMP sidecars for ratings and flags, a
  catalog-wide search, stacking.

## M5: Masks and branches
- Mask data type, mask nodes (gradient, radial, brush, later AI sky or subject). (Done:
  linear and radial gradients, a luminance range, a colour range, Bezier and Paint masks drawn
  on the photo, each node's second input; Mask Filter (dilate / erode, blur, invert) and Merge
  (union, add, subtract, intersect, multiply, difference) as mask trees; named masks, several
  per node (their union), shared between nodes or copied apart; collapsed into badges on the
  nodes, opened beside the spine (mask focus); see `docs/ARCHITECTURE.md`. Still open: nested
  merges, on-photo handles for the gradients, AI.)
- Branches: fork, two columns, viewer per branch end. (Done: branches as columns of their
  own (a copy of what is below the fork, or empty), merged back by a Blend (Mix); the eye
  anywhere; export follows the viewed node through merges. Still open: blend modes beyond
  Mix, merging a branch into a column other than the one it starts from.)

## Phase 8: Film
- One Film node: stock, format, film exposure, push/pull, halation, grain, print (paper, print
  exposure, C/M/Y or grade, bloom), scan; it takes Look's place. Stocks and papers are data
  files. See `docs/FILM.md`. (Done: five stocks and three papers; halation, the negative,
  edge effects, grain, the print with bloom, the scan, their intermediates cached apart;
  section checkboxes on the title line, the summary, Film replacing Look, JPEGs' curve taken
  back.)

## M6: Stability hardening
- Engine in a separate process with shared GPU textures; crash recovery.
- History panel, copy edits across photos.

## Open questions
- Hold-to-compare in addition to the before/after toggle?
- Mac-first or all three platforms from day one?
