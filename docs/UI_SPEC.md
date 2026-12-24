# UI spec: approved "Current" design

Sizes are for a 1440 × 900 window (the window's first size; on Windows, one that doesn't fit
the screen's usable area opens maximised, and one that runs past its edge is moved inside).
Node area sizes are **base sizes × 0.9** (the node area is rendered at 90% scale,
`Theme.rest`: names and summaries readable, settings easy to work on).

All sizes are logical pixels. The interface scale is the system's, but at least the screen's
short side ÷ 1440 (a 4K screen at 100% gets 1.5, as large as on a 1440p screen), times the
user's interface size: Ctrl+= / Ctrl+- in 10% steps (60–200%), Ctrl+0 back to 100%,
remembered.

## Colours
Flat: no gradients in the interface (the slider tracks that show what a value means, such as
temperature, tint or hue, keep theirs; the node area's scroll fades are the one other). The
workspace's grey carries a faint, still paper grain (below).
| Token | Value | Use |
|---|---|---|
| bg | `#1D2021` | workspace, viewer (by default), node area background |
| surface | `#282C2D` | title bar, filmstrip, drawer, menus |
| node-fill / node-fill-quiet | `#282C2D` at 60% / at 25% | node rows / an untouched (quiet) row |
| node-fill-solid | `#242728` | behind a mask card's buttons (over its summary); node rows on the paper |
| node-fill-quiet-solid | `#202324` | a quiet row on the paper (`node-fill-quiet` over `bg`, opaque) |
| params-fill | `#24282A` | an open node's settings, under its header |
| line | `#353A3C` | dividers, strip edge, menu hover |
| hairline | `#30363A` | a settings section title's line |
| node-border | `#4A5153` | outlines of menus, tooltips, a hovered number field |
| slider-track / neutral-tick | `#3F4546` / `#6C7779` | a slider's track, the tick at its neutral value |
| input-border | `#3F4546` | dropdowns, text fields, checkboxes, tool buttons, segments |
| field-border | `#383E3F` | number fields beside the sliders (`node-border` on hover) |
| text / text-field | `#DDE2E3` | primary text |
| text-2 / text-3 | `#9AA1A4` | secondary: labels, menu titles, section titles, summaries |
| text-4 | `#7D8588` | dim: inactive icons, shortcuts, the status line |
| wire | `#6C7779` | image wires where the graph isn't straight (1 px, in the gaps) |
| mask-wire | `#B07D50` | mask wires (dashed), a badge's ring; a selected mask node's slider fills |
| socket-image / socket-mask | `#D5DADB` / `#EBA45C` | socket strips; a mask badge's text, ◆ and ⧉ |
| mask-fill / mask-border | `#3A2F27` / `#D9914A` | a selected mask node's header and left bar (in place of the teal); a hovered badge's ring |
| mask-icon | `#F6DEC4` | the icon on a selected mask node |
| badge-fill | `#2E2823` | a mask badge |
| mask-glow | `#D9914A` at 45% | the soft outline round every node using a hovered badge's mask |
| socket | `#8C9396` | ⊕ and fork button rings |
| summary / summary-off | `#9AA1A4` / `#6B7376` | a node's summary line, turned off |
| source-fill | `#232627` | the Preset card |
| disabled | `#E3AE4F` on `#4A3B1F` | disable flag when active |
| overlay / overlay-edge | `#FFFFFF` at 80% / `#000000` at 63% | lines and handles over the photo (neutral, never the accent) |

**Accent**
| Token | Value | Use |
|---|---|---|
| teal | `#3FA892` | slider fill, selected thumbnail ring, ticks, active tools |
| teal-strong | `#1F6E5F` | filled buttons, a checked checkbox |
| teal-light | `#8FDCCB` | accent text, the viewer's ring and dot on the viewed node |
| teal-head | `#2A5249` | selected node header (flat, opaque), active ladder row, chosen segment |
| teal-border | `#5CC5AE` | the selected node's 2 px left bar, a field being typed in |
| teal-icon | `#E8FFF8` | icon on the selected node |
| teal-wash | `#3FA892` at 8% | the selecting rectangle, the drop target |

**Viewer background** (View menu, or a right-click on the viewer; remembered): Default (`bg`),
White `#FFFFFF`, Light grey `#C2C2C2`, Mid grey `#777777`, Dark grey `#3A3A3A`, Black `#000000`;
in the menus under a "Background" title (22 px, 11 px `text-4`), each with a 22 × 12 swatch at its
right. It fills the viewer only, never the strip or the node area.

**Paper** (View › Paper texture, on by default; remembered): a very faint, still grain in the
workspace's `bg`, right of the strip and under the title bar: round the photo, behind the
graph, behind the histogram and the status line. Never on the photo, the nodes, the strip, the
title bar, the photo toolbar, the drawer, menus, dialogs or tooltips (what is translucent there
goes opaque in the same shade: node rows `node-fill-solid` / `node-fill-quiet-solid`, the
toolbar `#262A2B` off the photo). Off (and the menu item greyed) with any other viewer
background.
- One 256 × 256 tile (`paper.rs`, made once at start from a fixed seed), repeated seamlessly,
  one texel to a device pixel at any interface size, photo zoom or canvas zoom, anchored to the
  window's top-left corner; it never moves, animates or changes on redraw, scroll, zoom or
  resize.
- Monochrome (R, G and B move by the same whole step) and neutral (the steps sum to 0: the
  average is exactly `bg`). About ±2 levels (8-bit): a standard deviation of 1.0, over 95%
  within ±2, never past ±3. 65% of its strength fine grain (per pixel), 35% a softer, slightly
  larger grain (blurred noise, σ 0.9 px).

## Type
- UI: **IBM Plex Sans** 400/500/600; menu 11.5 px, labels 12 px, body 13 px.
- Numbers and file names: **IBM Plex Mono** 11–12 px.
- Logo and wordmark: **Inter 700**.
- No bold node names.

## Layout (1440 × 900)
- **Title bar** (Windows; the app's own, the title and the menus in one row): 32 px tall,
  `surface`, 1 px `line` bottom. From the left, 10 px in: the icon (`graft-icon-small.svg`,
  16 px), 7 px, "Graft" (Plex Sans SemiBold 11.5 px, `text`), a 1 × 14 px `line` divider
  (12 px before, 8 px after), then the menus File · Edit · View · Export · Help: items 20 px tall,
  7 px side padding, 11.5 px `text-2`, `line` on hover. At the right, the window buttons, 46 px
  wide each, the bar's full height: minimise, maximise (restore while maximised), close; 10 px
  1 px-stroke glyphs in `text`; hover `line`, close's hover `#C42B1C` with a white glyph.
  Dragging the empty bar moves the window; a double-click maximises or restores; the window
  resizes from every edge (6 px, none while maximised); rounded corners (Windows 11). With the
  system title bar (View menu, after a restart; and on macOS and Linux for now) the native
  frame stays, dark, and the row holds the menus alone.
- **Menus:** `surface`, 1 px `node-border`, radius 6, 4 px padding, 24 px rows (12 px
  `text-field`, shortcut right-aligned 11 px `text-4`, a teal tick for toggles), `line`
  separators. File: Add photos… (Ctrl+O), Add folder…, Photos (Tab), Preferences…, Exit. Export: Export… (Ctrl+E), Export
  selected… (Ctrl+Shift+E; two or more picked), Export all in folder…, Export again
  (Ctrl+Alt+E). Help: About Graft…. A photo's right-click menu (strip or grid): Add to group ▸ (the groups, a
  separator, New group…), Remove from group (in a group), Rate ▸ (★★★★★ … No rating, with
  their keys), Flag ▸ (Pick P, Reject X, Clear U), a separator, Show in folder, Export….
  The viewer's right-click menu: its six backgrounds.
- **About box** (Help › About Graft…): 420 wide, centred, 80 under the menu bar, a menu's
  panel (`surface`, 1 px `node-border`, radius 6), 16 px padding, 12 px between its parts: the
  icon (40 px) beside "Graft" (14 px SemiBold) over the version (Plex Mono 11 px `text-2`); the
  licence and the credits (11.5 px `text-2`); the links in a row (11.5 px `teal-light`, `text`
  on hover).
- **Filmstrip:** 108 px wide, full height under the menu, `surface` with a 1 px `line` right
  edge. Header 64 px, a 1 px `line` under it: the source's icon (13 px, 1.3 px stroke,
  `text-2`) and name (12.5 px `text`, elided), both `teal-light` on hover (a click opens the
  drawer); under them "24 photos" (IBM Plex Mono 10.5 px `text-4`) and the grid button (22 px
  square, radius 4, 1 px `input-border`, a 12 px icon of four filled 3 px squares 2 px apart, on
  whole pixels at 100%). Thumbnails: an 84 × 62 box
  each (aspect kept, centred), 76 px apart, 8 px from the top. The open photo: a 2 px teal
  ring 2 px off the photo (radius 3); picked ones (with others) a 2 px `teal-head` ring. Two
  picked: their letters, A and B, in the corner of the thumbnail.
  On hover, under the thumbnail: stars (7 px, `amber` lit, `node-border` dim) and, if
  edited, a 6 px teal dot at the right. Only the thumbnails in view exist.
- **Drawer tab:** 12 × 40 px on the strip's right edge, vertically centred, `surface`, 1 px
  `line`, radius 3; an 8 px "›" in `text-2`. While the drawer is open the same tab sits on the
  drawer's right edge instead (overlapping it by 1 px), centred in the height under the menu,
  with a "‹": open and close in the same place.
- **Photo toolbar:** centred under the photo area, 16 px from the bottom; 32 px tall, padding
  2 px (4 px at the sides), `#282C2D` at 85% (`#262A2B`, the same shade opaque, off the photo
  while the paper shows), 1 px `line`, radius 7. Items 30 × 28 px,
  2 px apart, radius 5, `#FFFFFF` at 6% on hover: 16 px icons with a 1.4 px stroke,
  `text-2` (`#9AA1A4`) at rest, `text` on hover, `teal-light` (`#8FDCCB`) while active:
  guides (a thirds grid in a frame), clipping (a right triangle), histogram (a peak line),
  loupe (a magnifier), before/after (an eye). Then a 1 × 16 px `node-border` divider in a
  9 px slot and the zoom: IBM Plex Mono 11 px `text-2`, 8 px either side ("Fit · 41%",
  "200%"); a click opens a 100 px menu above it (Fit, 100%, 200%). With two photos picked it
  starts with A and B (26 × 28 px, 12 px SemiBold; `teal-light` on `#FFFFFF` at 8% for the open
  one), side by side (two frames) and a divider. A fitted photo keeps
  56 px free under it for the toolbar. Over a zoomed photo it fades to 40% (180 ms) unless
  the pointer is near (48 px to its sides and above, 24 px below). Tooltips after 550 ms, 8 px above the item: `surface`,
  1 px `node-border`, radius 5, a small shadow, padding 7 × 10, at most 240 px wide; the
  name and shortcut (11.5 px Medium `text`), then one sentence (11 px `text-2`).
- **Drawer:** slides in from the filmstrip's left edge over the photo area (x animated,
  200 ms ease-out); `min(930 px, 65% of the window, up to the node area)` wide, full height
  under the menu, `surface`, a shadow on its right edge (4 px offset, 18 px blur, black 50%).
  The photo area behind it dims (black 50%); the node area stays usable. A click on the dimmed
  photo or on the node area closes it (the click does nothing else).
  - **Sidebar:** 200 px, a 1 px `line` right edge, scrolling. Section titles (FOLDERS,
    GROUPS, RECENT) 30 px rows, 10 px `text-4`, 1 px letter spacing, 18 px in; their "+"
    (22 px, radius 4) only while the pointer is over the sidebar, its label ("Add folder…",
    "New group", "New group from 2 photos") beside it on hover in `teal-light` on `bg`.
    Year rows 24 px: an 8 px ▾/▸ and the year (11.5 px `text-4`). Rows 28 px, 8 px inset,
    radius 4: a 13 px icon (folder, group, clock) and the name (12.5 px `text`), the count
    right-aligned (IBM Plex Mono 10.5 px `text-4`); folders are indented 10 px under their
    year. Hover `#FFFFFF` at 4%; the current source `teal-head`, its icon and name
    `teal-icon`, its count `teal-light`.
  - **Top bar:** 48 px, a 1 px `line` under it, 16 px in. Search: 26 px tall, 110–220 px
    wide, `bg`, 1 px `input-border` (`teal` while typing), radius 4, an 11 px magnifier, 12 px
    text; in a drawer under 600 px it folds into a 26 px square (the magnifier) that opens on
    a click. Chips: 24 px tall, radius 12, 10 px padding, 1 px `input-border`, 11.5 px
    `text-2`; on: `teal-head` with a `teal` border and `teal-icon` text. At the right, 14 px
    apart: "Sort: Date ▾" (12 px `text-2`; a menu of Date, Name, Rating), the size slider
    (96 px, a 2 px `track`, a 3 × 14 px handle; cells 96–240 px; above 700 px only), 12 px
    from the edge. (No close button here: the drawer tab closes it.)
  - **Grid:** 16 px padding, 14 px gaps; as many columns of at least the cell size as fit,
    stretched to the width. Each cell: a 4:3 box with the thumbnail fitted in it, then its
    file name (IBM Plex Mono 10.5 px, `text-2`, `text` when selected, elided) at the left and
    its stars (8 px) at the right. Edited: a 7 px teal dot 6 px inside the photo's top-right
    corner. Rejected: the cell at 40%, a red (`#E5483B`) 8 px ✕ at the top-left. Picked: a
    9 px `teal-icon` flag at the top-left. The open photo: "open" (10 px `teal-light` on `bg`
    at 80%, radius 3) at its bottom-left. Selected: the 2 px teal ring. A 3 px scroll bar
    (`#FFFFFF` at 15%) while it scrolls. Only the rows in view exist.
  - **Footer:** 32 px, a 1 px `line` above, 16 px in: the counts (IBM Plex Mono 11 px
    `text-4`), "· Add to group ▾" in `teal` while photos are selected, and the hint at the
    right in `text-4` ("Tab to close · drop folders or photos anywhere to import", "Tab to
    close", or nothing, as room allows).
  - **Quick look:** over the grid, `#121415` at 95%: the photo (2048 px preview) fitted 20 px
    in, its name and "Space to close" under it (IBM Plex Mono 11 px `text-2`).
  - **Import:** over the drawer's right part (top bar, grid and footer), `bg` at 78%; a
    dashed 2 px `teal` outline 10 px in (8 px dashes, 6 px gaps). Centred, 10 px apart:
    "Drop to add 36 photos" (19 px SemiBold `text`), "From" (12.5 px `text-2`) and the folder
    (IBM Plex Mono 12.5 px `text`, elided), a note line when there is one (12 px `text-2`),
    two 34 px buttons 12 px apart (radius 5, 12.5 px): "Keep files where they are"
    (`teal-strong`, a `teal` border) and "Copy into Pictures/Graft/2026/…" (outline); then
    "Into group: none ▾ · Apply preset: Default (Develop) ▾" (12 px `text-2`, values `text`) and, once dropped,
    the hint "Enter keeps them where they are · Esc cancels" (11 px `text-4`). While copying,
    the title counts the copies and the buttons go.
- **Node area:** right-aligned column, as wide as the user drags its left edge (remembered in
  `settings.json`); by default 392 px. 312 to 572 px, and never leaving the photo less than
  240 px (unless that would make it narrower than 312). The photo refits as it changes. The
  image cards follow it: as wide as the area at rest less 14 × 0.9 on the left (the photo's own
  margin is beside it) and 24 px on the right, so nothing touches the monitor's edge (395 base
  units at 392 px), the extra width going to the slider tracks (labels and value columns stay as
  they are). Nothing else changes it (not branches, not masks): what doesn't fit is panned
  to, and the photo never moves because of the graph.
- **Node area's top band and bottom strip:** the histogram (below) under the menu bar, and the
  status line in the last 36 px, both on the area's own `bg` (no box). The graph is clipped
  between them, not at the divider: it is a layer under the photo (below).
- **Scrolling the node area:** while the graph is taller than the area, fades of `bg` over it:
  28 px under the histogram once scrolled down (90% for its first quarter, then to 0: a card
  cut there fades out), 24 px above the strip while more is below; and a 3 px thumb,
  `node-border`, radius 1.5, 2 px from the window's right edge, 4 px inside the area's top and
  bottom, at least 24 px long. None of these while it fits. With the paper, the fades are of the
  paper itself (2-device-pixel slices, each as opaque as the gradient there), so the grain
  runs through them unbroken.
- **Divider** (the node area's left edge): invisible, no line; an 8 px hit area centred on the
  boundary, full height under the menu bar, `col-resize` cursor. Drag: the node area follows
  the pointer; double-click: back to the default.
- **Viewer:** from the strip's right edge to the node column (node area width) before the right
  edge, full height. Fitted photos keep a 16 px margin (56 px at the bottom, for the photo
  toolbar); zoomed photos use the whole area, cut at the divider.
  Layers, bottom up: the paper (when shown) or the viewer background (when not `bg`), the node
  canvas, the photo. The
  photo's texture covers the viewer and is transparent outside the image, so nodes moved
  left pass under the photo, hidden only where the image is; the divider cuts only the photo,
  never the graph, and draws no line.
- **Node canvas:** the full window width under the histogram's band (under the menu bar while
  it is hidden), down to the bottom strip; the chain starts in the node column, the Preset
  card's top 20 × 0.9 below that, 14 × 0.9 in from the area's left. Canvas zoom scales the node area (0.9 at rest, 0.3 to 1.5; Ctrl and
  the wheel, about the pointer). The wheel scrolls up and down only, 60 px a notch; middle-drag
  (or Space and drag) also only up and down; a sideways wheel or Shift and the wheel do
  nothing. Vertical pan stays between that top and the graph's end 12 px above the bottom
  strip. Sideways the canvas moves only by itself: mask focus opening and closing, a node off
  to the side brought into view (both glide, 200 ms), Shift+F framing the nodes, connecting a
  second input (the whole graph, and back) and the zoom keeping the point under the pointer.
- **Histogram:** the node area's top band, as wide as the nodes and in line with them, 76/256 of
  that tall (106 px at 392), a 1 px `line` under it; it slides up behind the title bar when hidden
  (160 ms). Fills, side by side: what red, green and blue share `#DFE1E5` at 15%; above it one
  alone, red `#E04848` at 40%, green `#45B85C` at 35%, blue `#4A7DF0` at 50%; two together, yellow
  `#D6BE4A`, cyan `#45BFC4`, magenta `#CC5BC2`, each at 30%; along the top a 1 px `#DFE1E5` line
  at 40%. Square-root scaled, lightly smoothed, the tallest bin of the three 68 of the 76. Clipping buttons 8 px in from its top corners, 22 × 20, radius
  4: a triangle 11 × 9, `#7D8588` at 50% (`text-3` on hover), lit `#4C88F5` (shadows, left) /
  `#EE5145` (highlights, right), on `#1D2021` at 60%; `surface` and a 1 px `node-border` on
  hover, a 1 px `text` outline while that half of the warning is on.
- **Guides:** over the whole image, clipped to its visible part: a 1 px line `#FFFFFF` at 36%
  over a 2 px line `#000000` at 22%.
- **Clipping warning:** clipped pixels drawn solid (0.93, 0.16, 0.13) red, crushed ones
  (0.16, 0.38, 0.95) blue (display values).
- **Only what is clipped** (Alt while dragging): black, or white for shadows, but for the
  clipped pixels, in the clipped channels' colours.
- **Side by side:** two halves with 2 px between them, each photo fitted as the viewer's is. A
  name pill in each bottom corner of the photo area, level with the toolbar, 14 px in: 24 px
  tall, radius 5, `#1D2021` at 80%; the letter (11.5 px SemiBold, `teal-light` for the open one),
  the name (Plex Mono 11 px), stars, "Picked" / "Rejected" (10.5 px `text-3`).
- **Full screen:** the photo alone, 16 px margins, on black (or the chosen background).
- **Mask overlay:** while a mask's card is open or it is the only selection, the photo is
  mixed towards `socket-mask` (`#EBA45C`, in linear light) by half the mask's coverage (seen
  with a 1/2.2 lift, so a soft edge reads): 50% where it is white, none where it is black. On
  the viewer and the loupe only; not with the eye on a mask, Before, or the Crop tool.
- **Status line:** in the bottom strip, right-aligned with the nodes, 12 px from the bottom,
  IBM Plex Mono 11 px `text-4`, elided to the node area's width: the photo's name, what the
  viewer shows, the zoom on screen: `R0000462 · Viewer: Border · 41%`.
- **Loupe:** a 220 × 220 rounded square (by default; 120–640 a side, as dragged and
  remembered as `loupe_size`), radius 20, no handle. Its edge resizes it: a 12 px band astride
  the outline (6 px either side), the cursor `nwse-resize`/`nesw-resize` at the corners and
  `ew-resize`/`ns-resize` along the sides; dragging sets the side to twice the pointer's
  distance from the centre (in steps of 4 px), the centre staying put. The picture is plain in the
  middle and bends within 26 px of the edge (up to 30% more picture at the edge). The grab
  cursor over it, grabbing while dragged. Inside its edge a double outline:
  1.5 px `#E6E8EB` at 88%, then 1 px black at 55%. A soft inner shadow at the rim (14 px blur,
  black 28%) and one small outer shadow (0 6 16 px, black 30%). Zoom label 10 px inside the
  top-left corner: `bg` at 78%, IBM Plex Mono 11 px `text`, padding 1 × 6, radius 4. At 4×
  and 1:1, a crosshair on the focus point: 1 px lines, 12 px long, `#E6E8EB` at 35%. Fades in
  and out over 120 ms.
- **Export popover:** under the Export menu's title, 248 wide, `surface`, 1 px `node-border`,
  radius 6, 10 px padding. Rows: Format (JPEG / PNG / TIFF 16-bit), Quality slider (JPEG only),
  Colour (sRGB / Display P3 / Adobe RGB) as segmented fields (`teal-head` for the chosen one),
  and a `teal-strong` button: "Save…" for this photo, "Export N photos…" for the picked ones or
  the folder's.

## Node area (base units, then × 0.9)
Positions come from the layout (`graft-app/src/layout.rs`), not from the user.
- **Preset card** (the graph's source): at (0, 0), as wide as a node, 44 tall, the canvas's
  top: a flat row like the nodes, solid `source-fill` (`#232627`; `surface` on hover),
  square, outlined 1 px `teal-cell` (`#3E7A6C`) so the start is seen at a glance (`teal-border`
  while its picker is open). Its icon (a photo, `text-2`) centred 38 in, in line with the nodes' icons,
  no divider; the preset's name at 56 (13 px `text`,
  y 7) and under it the file's name, "· modified" after it once the graph differs
  from the preset (IBM Plex Mono 11.5 px `summary`, y 23) | a chevron 10 px `text-3` (`text` on
  hover) centred in the last 28. The first node follows it with no wire (a fork to a branch
  from the photo is wired); with no nodes, its output strip and ⊕. A click opens the presets'
  picker (see Presets picker) under it; while it is open the card is `surface` with a 1 px
  `teal-border` and its chevron points up.
- **Split view:** a 1 px `#FFFFFF` line at 80% across the viewer at the divider, an 18 × 32 handle
  (`surface`, radius 9, 1 px white ring at 80%, ‹› 10 px `text`) in its middle, a 12 px drag
  area (`col-resize`); "Before" and "After" 11 px `text-2` on `#000000` at 63% pills (radius 4,
  20 tall) 10 px either side of it, 10 px from the top.
- **Nodes** are flat rows: first node at y 51 (lower while an open mask's chain needs the room
  above it); 7 between nodes in a column (about 6 px at rest), 32 where a wire runs across the
  gap (under a node a branch starts from, above a Blend taking a branch, above a node the open
  mask's wire turns into); as wide as the node area makes them (above; mask nodes 160).
  - Body: `node-fill` (`#282C2D` at 60%), no border, square corners, no shadow, no dividers.
    Header 44 tall: on an image node a chevron centred 14 in (10 px, 1.5 px stroke, `text-4`;
    `teal-light` at 70% on the selected node), › closed, ⌄ open, none on a quiet row; the icon
    centred 38 in (13 px), the name at 56 (on a mask node, no chevron: the icon 17 in, the name
    at 36); the buttons at the right.
  - Name 13 px `text` on the first line (centred when there is no summary). A node the user
    named (a double-click on its name: a 26 px box over it, `bg`, 1 px `teal-border`, radius 4,
    the name 13 px selected; Enter applies, Escape or clicking away cancels; empty, or its
    type's name, is its type alone again; so a double-click doesn't close an open node, a click
    on an open node's name closes it 300 ms later, unless a second click follows) shows that
    name, then its type 5 after it, 11 px
    `text-4` ("Sky darken  Clarity"; `teal-light` at 60% on a selected node). The **summary**
    on the second: IBM Plex Mono 11.5 px `summary` at 60% (70% on the selected node, 100%
    while the card is hovered), lines 14 apart from y 23, each character 6.9 wide (0.6 em),
    values separated by " · ", only whole values then "+N", as many characters as fit left of
    the buttons. A **mask node's** summary is one line of whole
    values, the most telling first ("From top · 40%", "Hue 210±30", "Lum 20–80"), cut with no
    "+N" (16 characters; 8 while open, beside its flags). The root of a shared mask adds a line
    of its own, never cut: a ⧉ (two 1 px squares, the front one whole) and "2 nodes".
  - **Quiet** (closed, settings that change nothing): 33 tall (about 30 px at rest),
    `node-fill-quiet` (`#282C2D` at 25%), name centred in `text-4`, icon `text-4`, no summary,
    no chevron.
    Selected, the teal header and a `text` name. An expanded node's summary is one line as
    well (its header stays 44 while its settings change). Tooltip after resting 500 ms over it: every change, one per
    line, IBM Plex Mono 11 px `text-2` on `surface`, 1 px `node-border`, radius 4.
  - Buttons at the right, 29 wide each, full header height, no dividers, icons 14 px: disable
    (a circle-slash, `text-4`, `text-2` on hover; while the node is off, `amber` on a 20 px
    `amber-bg` block, radius 4), then the **viewer**, a radio: a 12 px ring; on the node the
    viewer shows, the ring and a 6 px dot inside in `teal-light` (`#8FDCCB`), always shown; on
    the others an empty `text-4` ring (`text-2` on hover) while the node is hovered or
    selected, a click views it. One node is viewed at a time; no block behind it. (The eye is
    only the photo toolbar's before/after.) Hidden until hover or selected.
  - Selected: header `teal-head` (`#2A5249`), flat and opaque, full width, the header only;
    no outline but a 2 px `teal-border` (`#5CC5AE`) bar down the whole left edge (header and
    settings); icon `teal-icon`. A mask node: header `mask-fill`, bar `mask-border`, slider
    fills `mask-wire`, icon `mask-icon`.
  - Expanded: the settings under the header on `params-fill` (`#24282A`), full width, a 1 px
    `line` between them unless the header is lit.
  - Hovering a mask badge: every node using that mask gets a 2 px `mask-glow` outline 3 px
    outside it, square.
  - Turned off (or while the before/after eye is on): content at 55% opacity, name and summary
    struck through, summary `summary-off`.
  - **Sockets:** flat contact strips 16 wide, 2 tall, round caps, only where they do
    something: a connected input shows none. An image node's inputs sit on its top edge: the
    image input 35 left of the centre (where a fork's wire comes in), the second input halfway from there to the right edge (a
    Blend's branch, a strip while nothing comes in; on other nodes, their masks: badges,
    below). A Blend's or Switch's two inputs always show, each a strip; the second can be dragged (Connecting,
    below). A Merge's side input (at 80% of a mask card's top edge) shows only with a mask
    connected, or while its node is hovered or selected. An output with nothing connected (a
    column's end) is a strip that turns into the ⊕ on hover. Hit area 16 × 12. No glow.
  - **Mask badges** (a node that takes masks): its masks sit **on** its top border, half above
    it, instead of a mask socket, centred on the second input (halfway from the column's wire
    to the right edge, so never over the wire): pills 17 tall (`badge-fill`, 1 px `mask-wire`
    ring, `mask-border` on hover, radius 8.5), 7 padding, a 6.5 px ◆ and the name in 11.5 px
    `socket-mask`, then a ⧉ when other nodes use the mask too; as wide as the name, at most
    132 (about 120 px at rest; longer names elided, in full in the tooltip). Several: 4 apart,
    the row centred the same way; it ends at the latest 4 short of the buttons (58 from the
    right edge); a row too long starts further left (no closer than 14 to the image input);
    the first's name is elided rather than hidden (at least 40 wide); the masks that still
    don't fit are "+N". Their click area is at least 16 px tall. A click opens the mask (a
    moment later: 250 ms), a double-click renames it (the mask rename box under it). No mask
    wires while collapsed.
  - **Empty mask input:** a 24 × 2 `socket-mask` strip, the mask socket: centred on the second
    input when there are no masks, else after them, or before them if there is no room after;
    shown while the node is hovered or selected (or the pointer is on it). Click: the mask
    menu.
  - **Fork button** (image nodes, on hover): a 15 circle (`bg`, 1 px `socket` ring, teal on
    hover) with a fork icon, on the bottom edge 12 right of the image input.
- **Wires** only where the graph isn't a straight line: a fork into a branch, both into a
  Blend or Switch (its column's straight down, the branch's into the second input), and the open
  mask's wires (mask focus). A straight chain, the Preset
  card's to the first node included, has none: the rows' order is the chain (its ⊕ still shows
  on hover in the gap). 1 px, only in the gaps: from one card's bottom edge to the next one's
  top edge, never over a card. Image wires `wire` (`#6C7779`); masks `mask-wire`, dashed 4 on,
  3.5 off. A wire whose ends don't line up runs down, across at the middle of its height, and down
  again; each corner a quarter-round of radius 14 (× the canvas zoom), smaller when the step
  across or the drop is shorter. Into a Blend's second input it turns 16 above the Blend.
- **Columns:** the main column straight down. **Branches** 28 apart, to the right of the
  column they start from (after the open mask's chain, if it is beside that column), the
  lowest fork's nearest. A fork turns 20 below its
  node, corners radius 8. A branch's first node is level with the node after the fork. An empty
  merged branch is a 24 wide lane: its wire goes out 20 below the fork, down, and back in 20
  above the Blend. An empty branch being started shows only its ⊕ (lit, `teal`, while no card is
  selected: it is the selection, and Delete drops it) and, 5 right of it, a 15 circle (`bg`,
  1 px `socket` ring, `text-2` on hover) holding a 7 px × (`text-3`, `text` on hover) that
  drops it; its ⊕ menu ends with Remove branch. Dropped, the view glides back to the fork's
  node.
- **Column tabs:** a column out of view to the side (its left edge within 40 px of the
  window's right edge; or its right edge within 40 px of the photo's right edge, the divider
  while the photo fills the viewer) gets a tab flush with that edge: 12 × 28 px, `surface` at
  92%, 1 px `line`, its outer corners square and inner ones radius 5, a 9 px chevron pointing
  to the column (1.6 px stroke, `text-2`), centred on the header row of the node where the
  selected node's branch leaves that column (the fork; for a mask, its node's branch), else on
  the column's first node (kept 6 px inside the area's top and the bottom strip). After a tab
  was clicked, and while the selection stays as it was, the column it went to counts as the
  selected node's: the tab back sits on that column's first node, level with the tab clicked. Hovered: `surface`, `node-border`, the chevron
  `text`, and it widens to show the first node's name (11.5 px `text`; an empty branch: "Empty
  branch"). A click glides (200 ms) sideways just enough to show the column, and up or down
  only if its first node is out of view.
- **Mask chains** are hidden (collapsed) except the **open** one (mask focus): its cards
  stacked 18 apart, 28 right of the column of the first node using it (a Merge's side column
  160 + 28 further right, ending 32 above the Merge), its bottom 32 above that node, its top
  no higher than the first node's place. Every node using it sits at least 32 below the
  chain's bottom: while it is open they drop below it, and close up again when it closes
  (both slide, 200 ms; the wires and badges hide while the cards move and fade back in over
  150 ms). Its name above its main column (10.5 px `socket-mask`, 16 tall). Dashed wires
  between its cards, and out of its bottom card's centre fanning out to every node using it:
  down, across 16 above the node, into that node's badge, whose pill is then a `socket-mask`
  contact strip (24 wide, rounded, radius 8). The strip is never folded into "+N": it comes
  after the node's other badges (at the right end, nearest the chain), or centred on the
  second input when it is the node's only mask, so every user's wire is seen arriving. Only
  the first of those wires has a ⊕.
- **Mask focus:** clicking a badge (or "+N": its first hidden mask) opens that mask: its
  root is selected and the view glides (200 ms, eased) right and down just enough to show
  the chain whole (with the default panel width, the spine's left part passes under the
  photo, seen only where the image isn't; a wider panel shows more). A **breadcrumb** across the top of the node area (a 30 px band,
  `bg`, with the paper when it shows; the graph moves down to make room, 200 ms): a 24 tall box 8 in from the sides (1 px
  `line`, radius 4; `surface` and `node-border` on hover) holding ← (`text-2`), the node's
  name (11.5 px `text`), " · ", the mask's name and "mask" (`socket-mask`), and "Esc" (`text-4`)
  at the right. Clicking it or Esc glides back to where the view was,
  closes the chain and selects the node it was opened from; so does selecting any image
  node. Clicking a node off to the side (on another branch, or the spine's part under the
  photo) glides sideways to show it.
- **Insert ⊕:** 17 px circle (`bg`, 1 px `socket` ring, `teal` lit; on mask wires a
  `socket-mask` ring), halfway down the wire's drop into its node (on its longest straight part
  if that drop is short; in a straight chain, centred in the gap between two rows), on hover
  only (zone 40 × 26). In a straight chain every gap has one, not only the column's end: its
  zone is the gap plus 4 px into each row, the card's width, over the cards. Inserting there
  slides the rows below down (200 ms, ease-in-out) while the new card fades in (150 ms).
- **Connecting a second input** (dragging it, or its wire's ⊕, 5 px or more): the open node
  closes and the canvas glides (200 ms) to show the whole graph, zoomed out to 0.3 at the
  least, over the photo's place as well (the photo and a chosen background fade out, 180 ms).
  Nodes it can read show in full, the others at 35%. The wire is a curve from the input to the
  pointer, or to the bottom of a node within 12 of it, which gets a teal outline. A pill 16 px
  from the bottom of the photo area, 26 px tall, `#1D2021` at 90%: "Drop on the node Switch
  should read · Esc cancels" (`text-2`, `line` edge), or "Film → Switch" (`teal-light`,
  `teal-strong` edge).
- **Selecting rectangle:** 1 px `teal`, `teal` at 8% inside.
- **Add-node menu:** 220 wide, `surface`, 1 px `node-border`, radius 6, search field plus 28 px
  items; under a separator (24 px items), Branch from here, Branch (empty) (Alt+click), Merge
  with main column and Switch with main column at a branch's end, then at any column's end
  "Switch with {name} branch" for each other open branch end (in graph order). The node list
  scrolls (its height capped) so the whole menu fits under the menu bar, 8 px to spare. On a mask wire: Invert, Feather, Expand, Merge (170 wide).
- **Mask card menu** (right-click): Add Mask Filter, Add Merge (not in a side column),
  Rename mask…, Make a separate copy for {node} (a shared mask), a separator, Remove mask
  (the top card) or Delete node.
- **Mask menu** (the empty mask input, a node's menu → Mask…, a Merge's side input): New
  mask ▸ (Paint, Gradient, Radial gradient, Luminance range, Colour range, Shape (Bezier)):
  made, given to the node after its other masks, and opened (with its settings). Use
  existing ▸ every mask the node doesn't use, "◆ Sky — Clarity, Colour Grading" (the
  name in `socket-mask`, the nodes using it in `text-3`): the node shares it (its badge then
  shows ⧉). A Merge's side input: New mask only, and Remove side mask.
- **Badge menu** (right-click a badge): Rename…, Make a separate copy for this node (only a
  shared mask; the copy gets the name and " copy", and opens if the mask was open), a
  separator, Remove from this node: the mask stays while another node uses it; otherwise a
  box asks "Delete the mask “Sky”?" / "No other node uses it." (Cancel, Delete).
- **Badge tooltip** after resting 400 ms on a badge: "Sky · used by Clarity, Colour Grading"
  (the mask's full name; nodes by the names the user gave them; "+N": the masks it stands
  for).
- **Dragging a node over a wire:** the card follows the pointer (above the others); the ⊕ shows
  lit (`teal`) where it would drop; a column end's too. The zone is 120 wide and 44 tall (×
  the canvas zoom). Dropped elsewhere it goes back.
- **Node menu** (right-click a header): 170 wide; Move up (`Alt+Up`), Move down (`Alt+Down`),
  each greyed at the end of the column, Branch from here, Mask… (a node that takes masks), a
  separator, Delete node (Delete N nodes when it is one of several selected).
- **Drawing a mask:** Bezier: the outline and handle lines 1 px `teal-light`, points 8 px
  `teal-light` squares with a dark edge, handle ends 7 px rings; crosshair cursor. Paint: the
  brush as a 1 px white ring (with a dark inner ring), no cursor.

## Presets picker (window pixels)
- **Where:** in the node column, the node area's left margin to its right margin, never over the
  photo. Under the Preset card (the top bar's) or under the Preset node's card (a node's, its
  Mix in view); it ends 8 above the panel's bottom strip (the status line stays)
  and starts higher if that would leave it under 260 tall. A press anywhere outside closes it
  (the photo put back); the scroll wheel outside does nothing while it is open.
- **Panel:** `#232829`, 1 px `line`, radius 6, a shadow (0, 4, blur 14, `#000000` at 50%).
- **Header:** 46 tall: the title 13 px semibold `text` at 14 ("Presets — whole edit", "Choose
  preset", "Add a Preset node"); the search field on the right, 12 in, min(190, half the
  panel) wide, 26 tall (`bg`, 1 px `input-border`, `teal-border` while typing, radius 4, an
  11 px magnifier at 8, 12 px text, "Search" placeholder `text-4`), focused on opening; typing
  filters every group, Escape closes the picker.
- **Group header:** 26 tall: a 9 px chevron at 12 (down open, right folded), then the name at
  27 (Favourites: a 10 px gold star first), 11 px capitals, letter-spacing 0.9, `#B4BCBE`; the
  count after it 11 px `text-4`. Click folds; right-click: New group…, and for a group Rename
  group…, Move up, Move down.
- **Preset row:** 40 tall, a hover/selected background `#2E3436` from 6 in to 6 from the right
  (radius 4), no accent bar; the thumbnail 56 × 34 at 22 (radius 2, cover; `#2B3133` until it
  is ready); the name at 88, 13 px `#C6CCCE` (`text` hovered or the current one); the star
  at the right end, 12 px, 1.2 px stroke `text-4` (`text-2` hovered), filled `#E3B341` when
  starred; on the row new photos start from, "new photos" left of the star (IBM Plex Mono 11 px
  `text-4`). Right-click: a menu (Apply, Add as Preset node, Star / Unstar, Use for new photos,
  Move to group ▸, Rename…, Duplicate / Duplicate to edit, Delete, Show file).
- **Footer:** 34 tall under a 1 px `line`: 12 px links 14 apart, at 14: "Update "name"" in
  `teal-light` (a Mine preset modified), "+ Save as preset…" (or "+ Save as new…") `text-2`;
  a node's: "Edit "name" in the top bar ↗". On the right "hover · click to apply" (IBM Plex
  Mono 11 px `text-4`).
- **Preview pill:** over the viewer, centred, 14 below its top: 26 tall, radius 13, `#1D2021`
  at 90%, 1 px `teal-strong`; "Preview · Warm — move away to cancel" IBM Plex Mono 12 px
  `teal-light`, 14 either side.
- **Whole-edit preview:** the node column under the picker's top dims (`#1D2021` at 70%); a
  28-tall line over the picker's top (`#213833`, radius 4): "Previewing · Warm" mono 12 px
  `teal-light` at 12 and "whole edit" mono 11 px `text-4` on the right; the picker starts 34
  lower.
- **A Preset node previewing:** a dashed 1 px `teal-border` outline round the card (dashes 5, gaps 3), "· previewing" in its summary, its
  Preset box showing the previewed name.
- **Replace or add box** (a top-bar preset chosen over an edit): the picker's width, 112 tall,
  the panel's look: "Apply "name"" 13 px semibold `text`, a 12 px `text-3` line, then the
  buttons Replace edit (teal), Add as Preset node (outlined), Cancel (text), 26 tall, 8 apart.
- **Save box:** the picker's width: the title 13 px; Name (a field); Group (a 26-tall
  dropdown, its list with "New group…" last, which shows a field for the name); "Nodes in the
  preset": a checklist of the graph's nodes (24-tall rows: a 13 px checkbox, the node's icon
  and name), scrolling past 240; Save (teal) and Cancel.

## Settings inside a node (base units)
- Section title: 11 px `text-4` (dim), hairline `hairline` (`#30363A`) to the right; 26 tall
  including top spacing. A node with one section showing has no title row (the rows start
  under the header), unless the section has its own checkbox; Lens keeps its profile line.
  After the title (6 px gap) an 11 px chevron, 1.5 px stroke `text-4`: down while open, right
  while folded. Hovering the title line: title and chevron `text`, a pointer cursor; a click
  folds or opens it. Folded, the section is its title line alone (22 tall).
- A section with its own switch (its first setting a checkbox named as the section: Film's
  Halation, Grain, Print): the checkbox (12 px) at the right end of the title's hairline, not a
  row of its own; off, the section's rows are drawn at 40 % opacity and stay editable.
- Row: 28 tall; grid 76 | 1fr | 50; gap 8. On a mask node (160 wide) a slider row puts the
  label and the field on the row and the slider under them, the card's width, 16 tall.
- Slider: 2 px track `slider-track` (`#3F4546`); fill `teal` from the neutral point to the
  value; where the neutral point is inside the track (a bipolar setting's 0, a factor's 1),
  a 1 × 8 tick there (`neutral-tick`, `#6C7779`). Handle a 2.5 × 14 px `#C9CED0` line with a
  faint dark outline; 3 px and `#FFFFFF` while hovered or dragged. It takes the pointer at
  least 16 px tall (a mask card's 16-tall slider included). Snaps to centre within 2%. A factor
  with neutral 1 (Gain, Multiply, Gamma, Whitepoint, Saturation, Contrast) has 1 in the middle:
  log scale above it (`0.5 + 0.5·ln v / ln max`); below it log down to the minimum, or for a
  minimum of 0 linear (`0.5·v`), so 0.5 and 2 are equally far from the middle.
- Gradient track (no fill): 4 px tall, radius 2, at 75%: dark to light `#1F2023` → `#A9ADB4`;
  temperature `#4D6F9B` → `#7E8790` → `#B4A04F`; tint `#5A8F5C` → `#80848C` → `#9C5C97`;
  saturation grey `#6E7075` (to 30%) then muted hues; contrast two 2 px halves from `#5E6166`,
  the top to `#C4C7CC`, the bottom to `#1B1C1F` (at 80%).
- Cursor over a row's label, slider and dropdown: left-right arrows (the wheel changes it once
  the pointer has stopped there; Alt and the wheel always); over the number field: text.
- Number field: 22 tall, 50 wide, in the same column on every row; the value as plain text,
  mono 11 px `text-field`, right-aligned 5 in from the field's right edge; its box (`bg`,
  1 px `node-border`, radius 3) only on hover, `teal-border` while typing.
- Label: `text-2`, `text` on hover (click resets the setting).
- Row heights are fixed (section title 22, row 28, the curve's height min(card width, 320)
  − 2 × 10 − 2): the layout works out card heights from them.
- Tool button row (Straighten, Pick neutral): 22 tall across the row, `bg`, 1 px
  `field-border` (`text-4` on hover), 12 px `text-field` label centred; while the tool is in use
  `teal-head` with a `teal-border` and `teal-icon` label.
- Text row (Label's Text): the label, then a field the rest of the row, 22 tall, `bg`, 1 px
  `field-border` (`teal-border` while typing), 12 px `text-field`; Enter or leaving it applies,
  Escape restores.
- Crop tool overlay: the photo outside the frame `#000000` at 65%; the frame 1 px `#FFFFFF` at
  85%, its thirds 1 px at 28%; eight 8 px white handles with a 1 px dark edge; resize cursors
  over handles (10 px grab), a move cursor inside, a crosshair outside or while straightening;
  the line being drawn 1.5 px `teal-light`.
- Value ladder: 148 wide panel, 30 px header (label plus value), 28 px rows separated by 1 px
  `line`; active row `teal-head`.
- Curve editor (Tone Curve): the label on its own 28 px row, then the row's width, as tall
  (a square) up to min(card width, 320) − 2 × 10 − 2: `bg`, 1 px `field-border`, radius 3; behind everything the input's
  histogram, 64 bars filled `histogram` (`#FFFFFF14`), the tallest (but the top 4) at 90%
  height; the quarter grid and the diagonal 1 px `line`; the curve 1.5 px `text-2`; points
  8 px `text-2` dots with a 1 px `bg` edge, 10 px `teal-light` while the pointer is within
  10 px; crosshair cursor.
- Read-only row (Size): the label `text-3`, the value right-aligned where the number field
  sits, mono 11 px `text-2`.
- Preset box (the Preset node's Preset): the label `text-3`, then a 22-tall box the rest of
  the row (`bg`, 1 px `input-border`, `text-4` on hover, radius 3): the preset's name 12 px
  `text-field` at 6 and a 10 px chevron 16 from its right. A click opens the picker under the
  card.
- Factor sliders: the fill runs from the neutral value (the default) to the value.

## Icons (16 px grid, 1.5 px stroke, round caps)
Exposure = sun · Contrast = half-circle · Burn sky = graduated lines · Grain = dot grid ·
Border = square in square · Switch = two inputs, one led down · Eye (before/after) ·
Circle-slash (disable) · Ring and dot (viewer) · Folder · Plus.
The exact SVG paths are in `catalog()` in the mockup.
