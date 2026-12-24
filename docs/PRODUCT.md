# Product and interaction spec

## Idea
Lightroom-level editing without the clutter, with Nuke's node graph underneath: somewhere
between the two. Each operation (exposure, contrast, grain…) is a **node**. Nodes chain top to
bottom; a chain can **branch** to try alternatives side by side. Most users never think about
"graphs": a **preset** gives each photo a ready-made chain. Any photo: colour or black and
white, from any camera or lens.

## Core concepts
- **Photo:** a file anywhere on disk, added to Graft by dropping it on the window. Each photo
  owns its own graph (edits are per photo). Graft never writes to the photo file. Each has a
  rating (0–5 stars) and a flag (picked or rejected).
- **Folder:** a folder on disk that Graft references (not copied): the photos imported from
  it. Folders are listed under the year most of their photos were taken.
- **Group:** a user-made set of photos (like an album). A photo can be in several groups.
  Groups don't move or copy files.
- **Node:** one operation with settings. Can be disabled (bypassed) without deleting.
- **Graph:** an ordered chain of nodes, optionally forking into two (or more) branches.
- **Preset:** a saved graph (node list plus settings) in a file. Choosing one replaces the
  photo's graph, or adds it as one **Preset node**. After any change the preset shows as
  *modified*. The **Preset card** at the top of the graph, outlined in teal, is where the graph
  starts: the first node follows it.
- **Viewer:** shows the image as it is at one chosen node (the "eye": each node's viewer
  button, a radio). One at a time.

## Screen (see UI_SPEC.md for sizes)
- **Title bar** (one thin row, the window's title and the menus together): the icon and
  "Graft", then the menus File, Edit, View, Export, Help (Image, Node, Recipes and Window come
  with their commands), and on Windows the minimise, maximise and close buttons at the right.
  Dragging the empty bar moves the window, a double-click maximises it, the edges resize it,
  and hovering maximise shows Windows 11's snap layouts. View › Use system title bar puts the
  native one back after a restart (macOS and Linux keep their native title bars for now).
  - **File:** Add photos… (Ctrl+O), Add folder… (as dropping them would), Photos (Tab, the
    drawer), Preferences… (where copied photos go), Exit.
  - **Edit:** Undo, Redo, Select all nodes (Ctrl+A), and copy, paste and sync settings. Undo
    takes back the newest step:
    the open photo's own edits, or photos taken out of the library or out of a group (Delete,
    "Remove from group"), which come back where they were (rating, flag, groups, edits) and
    open again; Redo takes them out again (only while nothing has changed since).
  - **View:** Loupe, Histogram (H), Before / After, split, Compare side by side (C), Full Screen
    (F), Fit Photo and Frame Nodes (both Shift+F); the viewer's background (Default, White,
    Light grey, Mid grey, Dark grey, Black; also a right-click on the viewer; it fills the
    viewer only, and is remembered); Paper texture (a very faint, still grain in the
    workspace's grey, round the photo and behind the graph; on by default, remembered; off
    with any background but the default); interface size.
  - **Export:** Export… (Ctrl+E) the photo on screen; Export selected… (Ctrl+Shift+E) the
    photos picked in the strip; Export all in folder… every photo the strip shows (the current
    folder or group, as filtered); Export again (Ctrl+Alt+E) the picked photos (or this one)
    with the last export's settings, to its folder, without asking. A photo's right-click menu
    offers Export… too.
  - **Help:** About Graft…: a small box with the version, the licence, what Graft is built on,
    and links to the documentation, the source code and all licences. Esc or a click outside
    closes it.
- **Filmstrip** (left, slim): photos only. At its top the current folder's or group's name
  with its icon (a click opens the drawer), "24 photos" ("12 of 24" while filtered) and the
  grid button (opens the drawer); then its photos, as the drawer filters and sorts them. The
  open photo has a teal ring; hovering a thumbnail shows its stars and, if it is edited, a
  teal dot. Clicking a thumbnail switches photo (and its graph); **Ctrl**-click picks (or
  drops) more photos, **Shift**-click the run from the current one: a paste, a sync or a
  preset then goes to all of them. With exactly two picked they can be compared (see
  Comparing two photos). A "›" tab on the strip's right edge opens the drawer too.
- **Viewer:** the photo fills everything between the filmstrip and the node column.
- **Node area:** an **infinite canvas** (like Nuke) behind everything. The node graph starts in
  the right-hand column, as wide as the user makes it: the **divider** between the photo and
  the nodes is invisible, but the pointer turns into a resize cursor over it, and dragging it
  moves it (remembered; a double-click puts it back to the default), between 312 and 572 px;
  the photo refits. By default it is 392 px. The cards in the main column fill it (less a
  small margin), so a wider area gives the sliders longer tracks. Only that drag changes it:
  neither branches nor masks widen it (they are panned to), so the photo never moves because
  of the graph. The
  graph is a layer **behind the photo**, not cut off at the divider: moved to the left (mask
  focus, a branch to the side), its nodes pass under the photo, hidden only where the image
  is and seen over the empty background around it. A zoomed-in photo is cut at the divider
  (the nodes beside it stay whole); there is never a line there.
- **Histogram:** the node area's top band, always as wide as the nodes under it (see Histogram). The
  nodes start under it.
- **Bottom strip** of the node area: the status line (the photo's name · what the viewer
  shows · the zoom on screen). Nodes are never drawn under either. While the graph is taller than the area, soft fades at its top and bottom edges show there is more, and a
  thin scroll thumb shows where you are.
- **Photo toolbar:** bottom centre of the photo area, 16 px from the bottom: grid guides (O),
  the clipping warning (J), the histogram on/off (H), the loupe (Z), before/after (`\`), a
  divider, then the zoom ("Fit · 41%"; a click offers Fit, 100% and 200%). With two photos
  picked in the strip it starts with **A**, **B** and side by side (see Comparing two photos). A
  fitted photo leaves room for it, so it sits in the margin; over a zoomed photo it fades to
  40% unless the pointer is near. Each item's tooltip gives its name, shortcut and one
  sentence. The split compare is not on it (Y and the View menu).

## Organising photos (the drawer)
One window, no modes: the drawer slides over the photo area (200 ms) and the node panel stays
usable beside it. **Tab**, the grid button, a click on the source's name or the strip's "›"
tab open it; **Tab**, **Esc**, its "‹" (the same tab, now on the drawer's right edge, halfway
down) or a click outside it (on the photo or the node panel) close it. The photo behind it
dims.
- **Sidebar:** FOLDERS by year (a year folds), with counts; GROUPS with counts; RECENT:
  "Imported today" (the photos added today, or else the last import). Each section's "+"
  shows while the pointer is over the sidebar: FOLDERS' adds a folder (referenced, not
  copied); GROUPS' makes a new group ("New group from 2 photos" with photos selected) and
  opens the rename box. Right-click a group to rename or delete it (its photos stay); a
  folder to show it in the file manager or remove it from Graft (files untouched).
- **Top bar:** search (by file name; it folds into its icon in a narrow drawer), the chips
  Any ★ / ★ 3+ / Picked / Edited, Sort (Date, Name, Rating) and the thumbnail size slider.
  The filter and sort apply to the strip too, and are remembered.
- **Grid:** each photo with its file name (IBM Plex Mono) and stars; a teal dot when edited;
  rejected ones at 40% with a red ✕; a white flag on picked ones; the open photo labelled
  "open"; selected ones with a teal ring.
- **Footer:** "24 photos · 15 shown (★ 3+) · 2 selected", "Add to group ▾" while photos are
  selected, and the hint "Tab to close · drop folders or photos anywhere to import"
  (shortened when there's no room).
- **Keys:** arrows move (Shift extends), Shift-click selects a run, Ctrl-click adds or drops
  one, Ctrl+A selects all; 1–5 rate, 0 clears, P picks, X rejects, U clears the flag (on the
  selection; while editing, on the open photo); Space shows a quick look (Space or Esc
  closes it); Enter or a double-click opens the photo and closes the drawer.
- **Right-click menu** (grid or strip; on the selection if the photo is in it): Add to group ▸
  (the groups, New group…), Remove from group (in a group), Rate ▸, Flag ▸, Show in folder,
  Export….
- Delete while editing removes the open photo from the current group, or from Graft when a
  folder is shown. The file and its edits on disk are never deleted.

## Importing
- Drop files or folders anywhere on the window (or File › Add photos… / Add folder…): the
  drawer opens with a dashed teal drop target, "Drop to add 36 photos", "From
  D:/Card/DCIM/100RICOH".
- **Keep files where they are** (the default): Graft references them. **Copy into
  Pictures/Graft/<year>/…**: copied first, into <destination>/<year taken>/<folder name>/
  (subfolders kept, edit files too, nothing overwritten); the destination is set in
  File › Preferences….
- **Into group:** none or one of the groups. **Apply preset:** "Default (Develop)", the preset
  new photos start from (see Presets), or another for these photos only.
- A photo inside a folder Graft already has joins that folder; otherwise the dropped folder
  (or the dropped files' folder) becomes a new one.
- Afterwards RECENT shows the new photos, selected, with no filter hiding them. Photos Graft
  already has (the same path, or the same name, size and time taken) are skipped, and a note
  says how many.

## Viewer zoom
- The photo starts fitted to the viewer. Over the photo the cursor is a **magnifying glass**.
- **Click** zooms to 100% with the clicked point staying under the cursor; while zoomed the
  cursor is a hand, **drag** pans and **click** returns to fit.
- **Scroll** zooms in and out around the cursor, from a tenth of fitted (to make room for the
  nodes) to 1600%; arriving back at the fitted size snaps to fit.
- **Middle-drag** moves the photo at any zoom, anywhere, as long as a strip of it stays on
  screen. A click returns to fit.
- **Shift+F** with the pointer over the photo (or Fit in the toolbar's zoom menu) returns it to
  fitted; the zoom menu's 100% and 200% zoom about the middle. Over the nodes, Shift+F frames
  the nodes instead.

## Full screen
**F** (View › Full Screen) shows the photo alone on the whole screen, as Lightroom does: held, it
lasts until F is let go; a quick tap (under 300 ms) keeps it on, and F or Esc leaves it. The
background is black, unless another was chosen for the viewer. Click, wheel and drag zoom and
move the photo as ever; the arrows go to the previous and the next photo; stars, flags, `\`, Y
and the loupe work. Delete does nothing there. Tab leaves it for the drawer.

## Comparing two photos
Pick exactly two photos in the strip (Ctrl-click any other, or Shift-click the next one: Shift
picks the whole run between). They get the letters
**A** and **B** (in the strip's order) on their thumbnails, and the photo toolbar starts with
**A | B | side by side**. A third photo picked, or a plain click on another one, ends it.
- **A and B** (the letters, or **←** and **→**) swap one for the other in the same place, at
  once: both stay loaded. The zoom and the part of the photo in view stay the same, and the
  same node stays open if the other photo has it too.
- **Side by side** (**C**, the toolbar's last compare button, View › Compare side by side)
  shows A left and B right. The wheel and a drag on either half, and a click on the open one,
  zoom and move both together: each shows the same part of its photo, also when their sizes differ; at 100% and 200% both are at that
  zoom. C or Esc goes back to one.
- **One of the two is always the open one** (its letter lit): the nodes, the histogram, the
  loupe and the guides are its. A click on the other half opens that photo. A pill in each
  bottom corner names the photo, with its stars and flag.
- **Stars, flags, pastes and presets go only to the open photo** while two are compared (from
  the first look at the other one on), so they can be told apart. Sync to picked photos still
  gives the other one this edit.
- With fewer than two picked, C says how to pick a second.

## Node canvas
- **The wheel scrolls the graph**, like Lightroom's right panel: up and down only, anywhere
  over it, settings included. **Ctrl** and the wheel zoom it. **Middle-drag** (or **Space**
  and drag) scrolls it up and down too, cards included. Nothing pans it sideways by hand (no
  sideways scrolling, no Shift and the wheel): it moves sideways only by itself, to open or
  close a mask's chain (mask focus) and to bring a node on a branch off to the side into view.
  **Shift+F** brings the nodes back into the right-hand column (smaller, down to half size, if the
  graph is wider than it).
- **Columns out of view** (a branch past the window's right edge, or the main column hidden
  behind the photo once the view has gone to a branch) get a small **tab** at the edge: an arrow
  pointing to it, its first node's name on hover. A click glides there. It sits level with where
  the selected node's branch leaves that column (the fork), so the way back is beside the
  branch; with nothing selected on a branch of it, level with the column's first node. Seen
  from a column a tab went to (until the selection changes), the tab back sits level with that
  column's first node: where the tab there was, so the two tabs answer each other in one place.
- **The top stays put:** the Preset card is pinned to the top of the node area, under the
  histogram. Panning never moves the canvas below it; it pans up only as far as a graph taller
  than the window needs to show its end (just above the status line).
- **New things come into view:** a node added below the window, or a branch added to the right
  of the column, scrolls the canvas just enough to show it (sideways, the main column slides
  under the photo); the zoom and the column's width stay as they are.
- **Selecting:** click a node's header to select it and open its settings (click again to
  close them); **Shift** or **Ctrl**-click adds it to or removes it from the selection; drag
  on the empty canvas to select every card the rectangle touches (with Shift or Ctrl, adding
  them). **Ctrl+A** (Edit › Select all nodes) selects every node (the Preset card is not a
  node: it can't be selected or deleted). A click on the empty canvas clears the selection.
  **Delete** removes the selected
  nodes (one undo step), or the empty branch being started; with nothing selected it removes
  the photo from the library (the file stays; a message says so, and **Ctrl+Z** puts it back).
- **Users connect nodes; Graft places them.** There are no free positions:
  - The **main column** runs perfectly straight down.
  - **Masks stay out of the way:** a node's masks are badges on its top border (see Masks);
    only the **open** mask's chain is shown, to the right of the spine, ending just above the
    nodes it feeds.
  - Every node sits below its image input(s) and below the open mask's chain if it uses that
    mask, so an open chain (or an open node) pushes the column down.
  - **Branches** are columns to the right of the column they start from (see Branches).
- **Dragging a node** (by its header) only reorders or rewires: drop it between two rows or on a
  wire (the ⊕ lights up) or on a column's end ⊕ and it moves there, keeping its settings and masks; dropped
  anywhere else it goes back. Mask cards don't drag.
- **Each photo keeps its view:** the photo's zoom and position, the canvas's pan and zoom come
  back when the photo is selected again. They are saved with its edits (but don't by
  themselves create an edit file, and aren't undo steps).

## Saving
- Edits save automatically, a moment after each change, to a small **`.graft` file next to the
  photo** (`R0000462.jpg` → `R0000462.jpg.graft`, JSON). Nothing is written until the photo is
  first edited. Moving a photo together with its `.graft` file keeps its edits.
- The library itself (which photos, which groups) lives in Graft's own app-data folder.

## Starting, and when it can't
- On Windows no console window opens with Graft. Started from a terminal, it still prints there.
- If it can't start (no graphics card with Vulkan, DirectX 12 or Metal, for one), a message box
  says why, in plain words.
- A crash is written to `crash.log` in the app-data folder, with the time and the version, to
  send with a bug report.

## Nodes
At rest a node shows its **type icon + name**, and on a second line a **summary of what it
changes**: the settings that differ from their defaults, the biggest change first, e.g.
`Exp +0.35 · Whites -12` (IBM Plex Mono), quieter than the name (it comes up to full
brightness while the node is hovered). The line is one line high at most (the spine keeps
its rhythm): only whole values, then `+N` for the rest. Hovering it shows every change in a
tooltip; double-clicking a value puts that setting back to its default. An open node's summary
is one line too, so its header never grows while its settings change (the setting being
worked on stays under the pointer).

**Rows, not boxes:** nodes are flat rows with a soft fill, square corners and no border, a
small chevron at the far left (› closed, ⌄ open). An open node has a teal header over its
settings and a thin teal bar down its left edge instead of an outline.

**Untouched nodes recede:** a closed node whose settings change nothing (a Develop preset's
tools at rest, a Border with no width, a Label with no text) is shorter, its fill fainter, its icon and name dimmer, with no summary and no
chevron; nodes that change the image are full brightness with their summary. The graph reads
as a map of the edit.

**Naming a node:** double-click its name to give it one ("Sky darken"); it then shows that
name, followed by its type, smaller and dim ("Sky darken  Clarity"). The status line, undo
history and tooltips call it by that name too. An empty name (or its type's) puts it back to
its type alone. Double-clicking a mask node's name renames its mask.

**Mix:** every node that keeps the image's size (all but Crop, Border, Reformat; Blend has its
own) ends with a Mix slider (0…100 %, 100): its result over its input, in linear light. At 0
the node is skipped (the input, exactly); at 100 it is exactly the node's result. The summary
shows it only when it isn't 100 ("Mix 60").

**Copy, paste, sync** (the Edit menu): **Ctrl+C** copies the selected nodes (as a chain of
their own, with their masks; branches and merges aren't kept; with every node selected, as
after Ctrl+A, the whole graph, branches and all) or, with none selected, the whole edit;
**Ctrl+V** pastes onto the current photo, or every picked one: an edit replaces each one's
graph; nodes go after the viewed node (the eye; on a mask, after the node it masks), in
between it and the rest of its column, or at the top (right under the Preset card) when the
viewer shows the photo itself (as with no nodes yet). On the current photo the pasted nodes are then selected and the eye moves to
the end of what was pasted. On other picked photos nodes go at the end of their main column. **Ctrl+Shift+S** (Sync to picked photos)
gives the other picked photos this photo's edit. Each photo gets one undo step; photos that
aren't on screen are saved at once.

On hover, or when selected, two buttons appear at its right edge (no dividers):
- **Disable** (circle-slash): bypasses the node. Disabled nodes get an amber flag, are dimmed,
  their name and summary struck through. The flag stays visible while
  active.
- **Viewer** (a radio): sends this node to the viewer (Houdini-style display flag). The viewed
  node shows a filled dot in a mint ring, always; the others an empty ring (hovered, or the
  selected node). One node is viewed at a time. (The eye icon is only the photo toolbar's
  before/after.)

Clicking a node selects it and **expands its settings inside the node**. Nodes below move down.
There is no separate properties panel.

Connections: **a straight chain has no wires**: the rows' order is the chain, 6 px apart.
Wires show only where the graph isn't a straight line: a fork into a branch, both
inputs of a Blend or Switch (its column's and the branch's), and the open mask's wires (mask focus). They are thin 1 px lines in the gaps
(wider there), never over a node; grey, mask wires dashed, muted orange.
Sockets show only where there is something to do: a connected input shows nothing, except the two of a Blend or a Switch, which always show, side by
side. An output shows its strip only while nothing is connected (a column's end), and
on hover it turns into the ⊕. A node's inputs sit on its top edge: the image input left of
the centre (the main wire runs straight through it on every node) and, halfway from there to
the right edge, its masks: orange badges, or, with none, an orange strip (the mask socket)
that shows while the node is hovered or selected. Where a wire has to step sideways it runs down, across and down again, its
corners rounded by about 14 px (less where the step is short), like Houdini's; straight when
the ends line up. The second input of a Blend or a Switch can be dragged to
another node (see Connecting a second input). A fork leaves its node 20 below it and turns into the branch's column with
slightly rounded corners (not bezier).

## Adding nodes
- Hover a wire, or the gap between any two rows (not only at a column's end): a small ⊕
  appears; click it to add a node there. The rows below slide down (200 ms) to make room for
  the new one, which fades in where it goes.
- A column's end (and a branch's) shows its output strip; hovering turns it into the ⊕; click
  to append.
- Both open one menu: a search field and the node list (icon + name), then **Branch from
  here** and **Branch (empty)** (from the node above the ⊕), at a branch's end **Merge
  with main column** and **Switch with main column**, and at any column's end **Switch with
  ‹name› branch** for each other branch that ends open (named by its first node). The node
  list scrolls when the window is too short for the whole menu. Picking a node inserts it
  with defaults, selects and expands it. If the
  viewer was on the node before it, the eye moves to the new node. Typing filters the list;
  Enter takes the first.
- A ⊕ on a **mask wire** offers only mask operations: **Invert**, **Feather**, **Expand** (a
  Mask Filter already set that way) and **Merge**.
- Right-click a node's header: **Move up**, **Move down**, **Branch from here**, **Mask…** (the
  mask menu, see Masks), **Delete node** (on a mask: **Remove mask**; with several selected,
  **Delete N nodes**). The nodes below it read from the node above.
- **Reordering:** **Move up** and **Move down** (also **Alt+Up** / **Alt+Down** on the selected
  node) swap the node with its neighbour in its column, keeping its settings and masks; or drag
  it onto another wire (see Node canvas). One undo step each.

## Connecting a second input
A Blend's or a Switch's second input can read any image node that doesn't come after it.
- **Drag it:** hold the button on the second input (on the node's top edge, right), or on the ⊕
  of the wire that comes into it, and pull. The graph glides out to show every branch, over the
  photo's place too (the photo fades away meanwhile); a wire follows the pointer. The nodes it
  can go to stand out; the others are dimmed. Near one, the wire snaps to it, the node gets a
  teal outline, and a pill at the bottom says what letting go does ("Film → Switch").
- **Let go** on a node to connect it (one undo step), anywhere else to change nothing; Esc gives
  up. The view then glides back to where it was.
- **A click** (no drag) opens the list to add a node there, as before. So does a click on the first
  input, which can't be dragged: it is the column's own.
- What the input read before keeps its nodes: a column left without a reader is a branch that
  ends open.

## Branches
- **Hovering a node** shows a small fork button beside its bottom socket: click for a branch
  with a copy of everything below that node (settings and masks), **Alt-click** for an empty
  one. The ⊕ menus offer the same (**Branch from here**, **Branch (empty)**).
- A branch is a new column to the right of the node it starts from, its first node level with
  the node after the fork. Clicking a node that is partly out of view (on another branch, or
  low in a long column, its settings opening past the bottom) glides the canvas sideways and
  up or down to show it: whole if it fits, else from its top. A column's branches go from its lowest
  fork outwards, so no fork wire crosses another branch.
- An **empty branch** shows only its ⊕, wired from the fork, and a small × beside it: pick a
  node to start it, or merge it straight back (a Blend with the image before the rest of the
  column). Just made, it is what is selected (its ⊕ lit). **Delete**, the ×, **Remove branch**
  in its ⊕ menu, Escape, or a click on the empty canvas drops it, and the view glides back to
  the node it started from.
- **Merge with main column** (the ⊕ at a branch's end) adds a **Blend** after the end of the
  column the branch started from, below both columns: its input is that column, its second
  input (on the right of its top edge) the branch. **Mix** 0 shows the column only, 100 the
  branch only (50 by default). The chain then continues as one, from the Blend. A branch of
  another size (one that cropped) is stretched over the image.
- **Switch with main column** (the same ⊕) adds a **Switch** there instead: wired the same way,
  but it shows one side whole: **Show** This column (the default: it changes nothing) or
  Branch. So two takes of an edit can be kept and flipped between, the rest of the chain
  following whichever is shown; nothing has to be wired across the canvas, as the Switch
  starts from the branch it switches to.
- **Switch with ‹name› branch** (the ⊕ at any column's end) compares two branches, or the
  main column with a branch: the Switch goes below the column whose ⊕ was clicked, its second
  input the other branch's end. Again nothing is wired by hand; to have it read another node
  later, drag its second input there (see Connecting a second input).
- The eye works anywhere; **Export** renders where the viewed node's image ends up: down its
  column, through the Blend that merges it, to the end.

## Settings (inside an expanded node)
- Grouped in small sections: a muted title with a hairline running to the right (no filled bars).
  A node with a single section (Vibrance, Exposure) shows no title at all: just its rows. A
  section with a checkbox keeps its title (the checkbox sits on it), and Lens keeps its
  profile line.
- **Folding:** clicking a section's title (or its hairline) folds the section to its title
  (a chevron after the title points right; down while open) and clicking again opens it. A
  section's checkbox still works while folded. Folds are remembered for the node's type, on
  every photo (fold Film's Grain once and it stays folded on every Film node), and across
  restarts.
- Rows: right-aligned or left label · slider · number field you can type into (click it to
  type; Enter applies, Escape cancels).
- **Click a setting's label to reset it to its default** (one undo step).
- Slider: 2 px track; teal fill runs from zero (or the start) to the value; the handle is a
  **thin vertical line** (not a knob). No tick marks. The slider snaps to its centre value when
  dragged within about 2% of it. Factors (Grade's Gain, Colour Correct's Gamma…) fill from
  and snap to their neutral value (1) instead, which sits in the middle of the track like
  every other neutral value: above it the track is logarithmic (2 is as far right as 0.5 is
  left); below it too when the range stops above 0 (Gamma, 0.2–5), else it runs straight down
  to 0 (so 0 stays in reach: Saturation).
- **Gradient tracks (like Lightroom):** where a setting has an obvious look, its track is a
  muted gradient instead (and no teal fill): Exposure, Whites, Blacks, Shadows, Highlights dark
  to light; Contrast soft grey to black-and-white; Temperature blue to yellow; Tint green to
  magenta; Saturation and Vibrance grey to colour.
- **The wheel (like Lightroom):** over a setting row (a left-right arrow cursor) the wheel
  changes the value one step per notch (**Shift** ×0.1, **Ctrl** ×10; dropdowns step through
  their choices), once the pointer has stopped on the row (about 150 ms) and the wheel isn't
  still scrolling the graph (no notch scrolled it in the last 400 ms): scrolling the graph
  past settings keeps scrolling. **Alt** and the wheel always change the value (Alt+Shift
  fine, Alt+Ctrl coarse), and so does the plain wheel while typing in a number field. One undo
  step until the wheel rests.
- **Numbers line up:** every row's value sits in one fixed-width column, centred.
- Dropdowns and checkboxes sit in the same row grid. Settings that don't apply are hidden
  (Reformat's custom size while a preset is chosen, its pad colour unless padding).
- Nodes that change the image's size (Crop, Reformat) end with a **Size** row: the output's
  pixels.
- **Curves** (the Tone Curve): the label, then a square editor the node's width, with a
  quarter grid, the straight line and the curve through its points. **Click** to add a point
  there and drag it; **drag** a point to move it (the end points only up and down, the others
  between their neighbours); **right-click** a point, or drag it off the square, to remove it.
  Up to 16 points; the curve never overshoots between them. Each press and drag is one undo
  step; clicking the label straightens the curve. Behind it, faint, the **histogram** of the
  node's input on the same axis (counted once the edit settles).
- **Value ladder (Houdini):** middle-click a setting row to open a vertical ladder of step sizes
  (for example ±10, ±1, ±0.1, ±0.01, ±0.001; ranges adapt to the setting). Hold middle-button,
  move vertically to choose a step, drag horizontally (10 px = 1 step). Release to close.
  A middle-click without dragging pins the ladder open with − / + buttons per row; click outside
  to close. Thin dividers separate the step rows.

## Loupe
A rounded square over the photo that shows it magnified: plainly in the middle, bending a
little towards its edge like a loupe's glass. Turn it on with the loupe icon in the photo toolbar,
View › Loupe, or **Z** (it appears under the pointer); holding Z shows it only
while held.

- It stays where it is until you grab it: drag it to move it. While dragged it trails the
  pointer slightly (a critically damped spring, about 90 ms).
- **Size:** drag its edge (a 12 px band astride it; the cursor turns into a resize arrow) to
  make it bigger or smaller, from 120 to 640 px a side (220 by default). It stays square and
  grows about its middle. The size is remembered across photos and restarts.
- It stays fully inside the photo. Near an edge it stops, and what it shows stops at the
  photo's edge too, so the focus point moves off its centre instead of showing background.
- Zoom: 1.5×, **2×** (default), 4× and 1:1 (one pixel of the full-resolution image per screen
  pixel), stepped with the wheel over the loupe. A small label in its corner shows the zoom;
  at 4× and 1:1 a faint crosshair marks the focus point.
- It shows the viewed node (the eye), and follows edits live. It fades in and out (120 ms).
- Clicks and the wheel elsewhere on the photo still zoom and pan the viewer.

## Before / after
The eye icon in the photo toolbar (or `\`) shows the original image (all nodes off); the
label reads "Viewer: Original". Its icon is grey normally, `teal-light` while active.
While it is on, every node looks turned off (dimmed, struck names); only the
look: each node's own on/off is unchanged, so turning the eye off restores everything exactly.
Any edit (or sending a node to the viewer, undo, redo) shows the edited image again.
**Holding `\`** shows the original until it is let go; a quick tap (under 300 ms) toggles it.

**Split view** (**Y**, View › Before / After split): the photo before its edit left of a
divider, the edit right of it, labelled. Drag the divider to move it. The "before" keeps the
nodes that move pixels or change the size (Lens, Crop & Level, Transform, Border, Reformat), so
both halves line up. Off while the crop tool or the before/after eye is on.

## Crop & Level
While the Crop & Level node is open, the viewer is the crop tool: it shows the whole turned
photo, the frame over it with eight handles and its thirds, the photo outside the frame darkened.
The photo has its whole edit, the nodes after the crop and their masks included, as it will look
inside the frame; only what frames or moves it is left off (Lens, Transform, Border, Label,
Reformat and other crops below this one).
- **Drag a handle** to resize the frame (with Lock aspect, the aspect holds: a corner keeps the
  opposite one where it is, a side its middle; without, the aspect becomes Custom). **Drag
  inside** to move it. With Auto-crop it never leaves the turned photo (no empty corners);
  without, it may reach into the corners the turning leaves, which come out black.
- **Straighten:** Ctrl and drag (or the Straighten button, then drag) a line along the horizon
  or an upright; on release the photo turns to make it level (or vertical, if nearer that).
- Choosing an aspect fits the largest frame of it; choosing Custom keeps the frame's own.
- Closing the node (or opening another) shows the edit again, cropped.
- Older edits keep their crop exactly: crops from before could move only within the largest
  frame of their aspect, and keep doing so until edited here.

## Viewer tools
Viewer toggles, never part of the render or the export:
- **Composition guides** (the grid button, or **O**): cycles off → rule of thirds → grid
  (squares a sixth of the short side) → golden ratio (lines at 0.382 / 0.618) → diagonals
  (45° from each corner). Thin, low-contrast lines (light over a faint dark line, so they show
  on bright and dark areas) over the whole image, following zoom and pan. Remembered. While
  the Crop & Level node is open, the thirds show even when the guides are off.
- **Clipping warning** (the clipping button, or **J**, like Lightroom): paints clipped
  highlights red (a channel a screen shows as pure white) and crushed shadows blue (every
  channel pure black) on the photo. The histogram has a triangle button in each top corner,
  shadows left and highlights right, lit (blue, red) when the viewed image clips there.
  Resting the pointer on one paints that half of the warning; a click keeps it on (outlined)
  or turns it off. The toolbar's button and J toggle both. A Border's frame never counts.
- **Only what is clipped** (**Alt** while dragging a slider, as in Lightroom): the photo turns
  black but for its clipped highlights, or white but for its crushed shadows, each pixel in
  the colour of the channels that clip. Highlights: Exposure's Exposure and Whites, Contrast's
  Highlights, Grade's Whitepoint, Gain and Multiply. Shadows: Exposure's Blacks, Contrast's
  Shadows, Grade's Blackpoint, Lift and Offset. Alt may be pressed or let go at any time in
  the drag. It measures the image at the viewed node, so a Film node further down may still
  hold back what an earlier one pushes over.

## Interface size
The interface follows the system's scale, but on large high-resolution screens it is never
smaller than on a 1440p screen (a 4K screen at 100% shows it at 150%). Ctrl+= and Ctrl+- make
it larger or smaller in 10% steps, Ctrl+0 returns to 100%; the size is remembered.

## Histogram
The node area's top band, as wide as the nodes and in line with them (it grows with the area), with no frame but a
hairline under it: red's, green's and blue's curves over each other, as in Lightroom, muted so
they read as part of the background (square-root scaled, lightly smoothed). What all three share
is grey; where two stand above the third it is their mix (yellow, cyan, magenta), where one does,
its own colour. So a colour cast or a channel about to clip shows; a black-and-white photo is
all grey. The channels are those the clipping warning tests. It shows the image at the **viewed node** (the original,
while the before/after eye is on) and updates live while editing. A Border's frame is left out:
it counts the photo. **H** or the toolbar hides it, and the nodes move up into its place. Its two
clipping triangles: see Viewer tools.

## Node catalog (first version)
| Node | Settings |
|---|---|
| Lens | Distortion, Fringing, Vignetting (0…100 %); its title names the lens profile found |
| Crop & Level | Straighten: Angle (−45…45°, 0.1; positive turns the photo anticlockwise), the Straighten tool; Crop: Aspect (Original, Custom, 1:1, 4:5, 5:4, 2:3, 3:2, 3:4, 4:3, 9:16, 16:9, 10:16, 16:10, 1.91:1), Lock aspect, Auto-crop (no empty corners). The frame itself is edited on the photo (see Crop & Level) |
| Transform | Perspective: Vertical (positive widens the top), Horizontal (positive widens the left) (−100…100); Rotate (−10…10°, as Crop's angle), Aspect (−100…100, positive stretches across), Scale % (50…150), X / Y offset (−100…100: half the width / height). Past the photo: black |
| Exposure | Exposure (−3…3 EV, 0.05; a RAW starts at its own value, see "New photos"), Whites (−100…100), Blacks (−100…100) |
| Contrast | Contrast, Shadows, Highlights (−100…100); Curve response: Film / Linear / Soft |
| Tone Curve | Point Curve: Luma (a curve of up to 16 points) |
| Clarity | Presence: Texture, Clarity, Dehaze (−100…100) |
| White Balance | Temperature, Tint (−100…100, relative: ±100 mired along the daylight curve, and across it); **Pick neutral** (the eyedropper): click something grey on the photo and Temperature and Tint make it neutral |
| Vibrance | Vibrance, Saturation (−100…100) |
| Colour Mixer | Hue, Saturation, Luminance of Red, Orange, Yellow, Green, Aqua, Blue, Purple, Magenta (−100…100) |
| Black & White | Red … Magenta (−100…100): each colour lighter or darker in the monochrome |
| Colour Grading | Shadows, Midtones, Highlights: Hue (0…360), Saturation (0…100); Balance, Blending |
| Sharpen | Amount (0…150), Radius (0.5…3 px), Masking (0…100) |
| Noise Reduction | Luminance: Amount (0…100), Detail (0…100, 50); Colour: Amount (0…100, 25) |
| Burn sky | Amount (0…100); **Mask:** Shape (From top / From bottom / Vignette), Reach %, Feather |
| Vignette | Amount (−100…100), Midpoint, Roundness, Feather, Highlights |
| Grain | Amount, Size, Roughness (0…100) |
| Look | Curve (Sigmoid / None), Contrast (−100…100), White (EV above middle grey, 1…10) |
| Film | Film: Stock (None: no film, only the Stock row; Warm portrait 400, Neutral fine 160, Tungsten cine 500, Vivid slide 100, Mono 400; it brings its paper), Format (35mm, 120 (6×7), 4×5); Exposure: Film exposure (−3…3 stops), Push/Pull (−2…3); Halation ☑: Amount, Radius (0…100, 50 the stock's own); Grain ☑: Amount, Size, Colour (0…100, 50 the stock's own; no Colour on a mono stock); Print ☑: Paper (Glossy colour, Neutral fibre, Warm fibre), Exposure (−3…3: grey that many stops brighter), Cyan, Magenta, Yellow (−20…20 CC; a colour print) or Grade (0…5; a black-and-white one), Bloom (0…100, 0). ☑: the section's checkbox, on its title line. See `docs/FILM.md` |
| Border | Preset (Even, Gallery: 6 % with 9 % at the bottom, Polaroid-ish: 6 % with 24 % at the bottom, Custom); Top, Right, Bottom, Left (0…30 % of the photo's short side, so they hold at any size), Link all sides (on: one side moves them all), Colour (White / Warm white / Black) |
| Label | Text (one line; `{filename}` and `{date}` are the photo's name and the day it was taken, 2026-03-14), Font (IBM Plex Sans / Mono built in, and the system's fonts), Size % (of the short side), Colour (White, Light grey, Grey, Dark grey, Black), Opacity; Anchor (the corners, the edges' middles, the centre), Margin %, In the border (after a Border: in the middle of its band at the anchor's side, aligned with the photo's edges). Drawn at the image's own resolution, so an export's text is sharp |
| Grade | Range: Blackpoint (−1…1), Whitepoint (0…4); Grade: Lift (−1…1), Gain, Multiply (0…4), Offset (−1…1), Gamma (0.2…5), Black clamp (on), White clamp |
| Colour Correct | Master, Shadows, Midtones, Highlights: each Saturation, Contrast, Gamma, Gain (0…4, 1), Offset (−1…1) |
| Reformat | Format: Preset (Custom, Instagram 4:5 / 1:1 / 1.91:1, Story 9:16, Facebook, X 16:9, Pinterest 2:3, 4K UHD, Full HD, A4 and 8 × 10 in at 300 dpi); custom: Aspect, Long edge (px). Fit: Crop to fill / Pad, pad Colour, Horizontal, Vertical |
| Blend | Mix (0…100, 50): the column (0) to the branch merged back in (100). Made by **Merge with main column**, not from the menu |
| Switch | Show: This column (default) / Branch: one input whole, the other not at all. Made by **Switch with main column** or **Switch with ‹name› branch**, not from the node list; no Mix, no masks |
| Preset | Preset (a box: the picker), Mix (0…100, 100; off for a preset that frames the photo). A preset as one step, run as a black box; made from Add node › Preset…, linked to its preset until **Detach** (see Presets) |

**Look** is the tone curve from the camera's scene light to the screen (Lightroom's hidden base
curve, made visible). A RAW photo needs one, or a Film, before its Border: every preset gives it
one; JPEGs don't need it. In Develop the Film row does that job, set to None (below).

**Film** develops and prints a film stock instead (Phase 8, `docs/FILM.md`): the scene exposes
the stock's negative, which is printed on paper and scanned. Like Look it ends at the display
range, so it goes where Look goes. Film exposure moves the scene along the film's curve (the
print is balanced back to grey: thin negatives print grey blacks, dense ones pack the
highlights), Push/Pull adds contrast, Print exposure and C/M/Y (or Grade, in black and white)
are the darkroom's; with Print off it shows the negative itself, scanned. Highlights roll off
towards white and never clip. Halation glows red-orange around bright light; grain is the
stock's, sized on the film (so the fitted view shows the full-size grain averaged, and a bigger
format finer grain); Bloom softens the print as a diffusing enlarger lens does. Halation,
Grain and Print each switch off with the checkbox on their section's title line (their rows
dim). Adding Film to a column with a Look replaces the Look, as one undo step; on a JPEG it
first takes the camera's curve back out, so the film's curve isn't stacked on it. Its summary
says which film, then what changed: "Warm 400 · 35mm · Push +1 · Grain 40".

**Film set to None** is the place for a film with none loaded. On a RAW it is the standard curve
(exactly a Look at its defaults), and its summary says "Standard curve"; on a JPEG, or after a
Look or another Film, it does nothing and recedes. It shows the Stock row alone: choosing a stock
brings the rest, starting from that stock's own settings.

**Lens** applies the lens's profile (lensfun database): it straightens distortion, removes
colour fringes and evens out vignetting. Every RAW photo starts with one, first; cameras correct
their own JPEGs.

Output and export settings live in the **Export** menu's dialog, not as a node: format (JPEG with quality,
PNG, 16-bit TIFF) and colour space (sRGB, Display P3, Adobe RGB), remembered between exports.
Exports carry the original's camera, lens, exposure, date and GPS information. **Export renders
the whole chain** at full resolution, to where the viewed node's image ends up (its column's
end, through any Blend that merges it), whichever node (or mask) the eye is on; its size is the
chain's output size, so a Reformat at the end sets it. Exporting several photos (Export selected…,
Export all in folder…) asks for a folder once and writes each photo's own edit there as
`<name>_graft.<ext>`, one after another in the background, the photo on screen staying
responsive; a file that would be the original is skipped, never overwritten.

The colour and detail nodes follow Lightroom's panels (Crop & Straighten, Basic › White
Balance and Presence, Tone Curve › Point Curve, Color Mixer, B&W, Color Grading, Detail ›
Sharpening and Noise Reduction, Effects › Vignette), as separate nodes.

**Crop & Level** turns the photo by Angle (positive: anticlockwise) and cuts the largest rectangle of the
chosen aspect that fits inside the turned photo, so there are never empty corners; Zoom makes
it smaller and Horizontal / Vertical move it within the room that leaves. It changes the
image's size, so it takes no mask. Masks drawn on nodes before it follow the turn.

**Clarity** works on local contrast at three sizes: Texture on fine detail (about 0.15 % of
the short side), Clarity on mid-size detail (about 1 %, mostly in the midtones), Dehaze on
large areas (about 4 %): it takes off the veil of haze, keeping local brightness; negative
values add one.

**Noise Reduction** smooths luminance noise while keeping edges (Detail keeps more of them),
and pulls colour blotches towards the surrounding colour without bleeding across edges.

**Tone Curve** maps brightness through the drawn curve and keeps each pixel's hue (like
Capture One's Luma curve): the S-curve adds contrast without the colour shifts of an RGB
curve.

**Grade** and **Colour Correct** are Nuke's, for compositors, on the scene-linear values (so a
Gain of 2 is one stop). Grade maps the black point to Lift and the white point to Gain, then
Multiply, Offset (Nuke's add) and Gamma (on positive values), and clamps below black unless
Black clamp is off (and above white with White clamp on). Colour Correct applies saturation
(around luminance), contrast (a power around middle grey), gamma, gain and offset, in that
order: the Master to everything, then Shadows, Midtones and Highlights by the input's
luminance (Nuke's default ranges: shadows fade out by 0.09, highlights fade in from 0.5 to 1).
Both are single values for all channels for now; per-channel (RGB) values are a later step.

**Reformat** resizes the image to a format, Nuke's Reformat with Lightroom's export sizes: a
preset (exact sizes for Instagram, Story, X, Pinterest, 4K, Full HD and print; Facebook as a
2048 px long edge), or Custom: an aspect (Original keeps the photo's) and a long edge in
pixels. **Crop to fill** scales the photo to cover the format and cuts the rest; **Pad** fits it
inside and fills around it with white or black (Instagram's "no crop" look). Horizontal and
Vertical place the photo (−100: left or top, 100: right or bottom). It resamples with a
Catmull-Rom filter widened by the reduction, so downsizing stays sharp without aliasing. Put
it last: it sets the export's size, and the nodes after it work at that size.

**New photos** start from the **Develop** preset, or from another: right-click it in the picker ›
**Use for new photos** (any preset, the user's own too; photos already in Graft stay as they are,
and deleting that preset goes back to Develop). RAW photos get, in every preset, a Lens node
first, a starting exposure on the first Exposure (an Exposure node is added if the preset has
none) and a Look node before each column's Border (or at its end; none when a Film does its job,
one set to None too).

**A RAW's starting exposure** makes it as bright as the camera's own picture of it (the JPEG
inside the file), measured when the photo is first read, −2…2 EV in steps of 0.05: cameras place
middle grey differently, by model and by mode, so no one value suits them. It is in the Exposure
slider (Exp +1.55), to see and to change. A file with no picture inside starts at +0.7. The value
is set once, without an undo step; edits from before this keep the +0.7 they were made with.

## Presets
A **preset** is a saved node graph in a file of its own: its name, its group, whether it is
starred, a version (it goes up each time the preset is updated) and the graph. **Built-in**
presets ship inside the app and are read-only ("Duplicate to edit" makes a copy of one);
**Mine** are the user's, editable, one file each in the `presets` folder of Graft's app data
(`%APPDATA%\Graft\presets` on Windows), with the groups, their order, the folded groups, the
built-ins' stars and the preset new photos start from in that folder's `state.json`.

**Groups:** Natural, Cinematic, Film, B&W, Frames and Mine to start with. Right-click a group's
header to add a group (it goes just above Mine), rename one or move it up or down.

**The picker** is one list used in two places (the Preset card and a Preset node). It opens in
the node column under whatever opened it and never covers the photo. A title and a search
field (it searches every group) head a grouped list: no grid, no tabs.
- **★ Favourites** first (the starred presets, also listed in their own groups), then each
  group: its name in capitals and its count. Click a header to fold the group; all are open at
  first and folded groups are remembered.
- **A row:** a thumbnail of the photo with that preset (56 × 34), the name and a star on the
  right (click it to star). The photo's preset is highlighted; the one new photos start from
  says "new photos", dim, before its star.
- **Hovering a row previews it** on the photo at once, "Preview · Warm — move away to cancel"
  over the photo; moving off the list puts the photo back exactly as it was. A click applies.
- **Right-click a row:** Apply, Add as Preset node, Star / Unstar, Use for new photos ("Used for
  new photos" on the one that is), Move to group ▸, Rename…,
  Duplicate (built-ins: Duplicate to edit), Delete (Mine only, at once) and Show file.

**The Preset card (top bar)** names the photo's preset, with *modified* under it once the graph
differs from it (any change: a setting, a node added, moved or removed; undoing back to it
clears it). Click it for the picker, "Presets — whole edit":
- While a row is hovered, the graph dims and a line above the list reads "Previewing · Warm ·
  whole edit".
- **Clicking a preset** with no edits replaces the graph (one undo step: undo brings the old
  graph and preset back). With edits, it asks: **Replace edit**, **Add as Preset node** (a
  Preset node of it after the node in view, the edit kept) or Cancel.
- **+ Save as preset…** in the footer: a name, a group (or "New group…") and the graph's nodes
  to keep, each ticked but the per-photo ones (Crop & Level, Lens, White Balance, Exposure). Ticking
  them all saves the whole graph, the photo then showing the new preset.
- Once the photo's preset is modified, the footer also offers **Update "name"** (Mine: saves
  the edit into the preset; Preset nodes linked to it follow) or, for a built-in, **Save as
  new…**.
- A preset chosen with several photos picked goes to all of them.

**The Preset node** (Add node › Preset…) is a preset as one step of a chain. Adding one opens
the picker at once, "Add a Preset node", and the node is made only when a preset is chosen, so
it is never empty.
- **Settings:** Preset (a box showing the preset's name: click it for the picker, "Choose
  preset", hovering previewing that preset in its place at the node's Mix) and Mix (0–100: how
  much of it shows over its input). While a row is previewed the node has a dashed teal
  outline and "previewing" in its summary. This picker has no Save: its footer reads "Edit
  "name" in the top bar ↗", which applies the preset to the photo (the whole edit) to change it
  there.
- It runs as a black box (its preset's nodes inside it, none of them shown) and is cached as
  one step.
- **Linked** by default: updating the preset updates every Preset node using it, in every
  photo. Right-click the node › **Detach** keeps its nodes as they are ("detached" in its
  summary).
- A Preset node can't hold another (no nesting: presets containing one aren't offered).
- A preset that frames the photo (Crop & Level, Border, Label or Reformat in it, changing
  something: at rest they don't count) goes at the end of its column wherever it is asked for,
  and its Mix is off: "off: it frames the photo".

**Thumbnails** are real renders of the current photo (about 160 px wide, from a reduced copy of
it), made in the background for the rows in view only (none for folded groups; a grey
placeholder until each is ready), cancelled when the list scrolls or closes, and kept per
photo, preset and version. A hovered preview renders at the viewer's size after about 80 ms.

**Built-in presets** (values are starting points, tuned on a contact sheet:
`cargo run --release -p graft-render --example preset_sheet -- OUT_DIR day=FILE night=FILE …`).
Colour Correct has no hue, so tints are Colour Grading; halation is the Film node's.

| Preset | Nodes |
|---|---|
| *Natural* | |
| Develop | What new photos start from: an edit laid out in order, every node at rest. Lens (RAW), Crop & Level, Noise Reduction (RAW: colour 25), Exposure, White Balance, Colour Correct, Grade, Clarity, Vignette, Sharpen (RAW: 40), Film (None), Border (0 %), Label (no text). The three marked RAW are for RAW photos only: a camera has done that to its own JPEGs. A node at rest changes nothing and costs nothing (the engine skips it), and shows no summary |
| Clean | Contrast 8 (Highlights −10, Shadows +8), saturation 1.05 |
| Bright & Airy | Exposure +0.3 (Blacks +6), Highlights −25, Shadows +20, saturation 0.92, lift 0.01 |
| Warm | Temperature +8 (about +350 K), saturation 1.04 |
| Cool | Temperature −9 (about −350 K), tint +3, saturation 0.96 |
| *Cinematic* | |
| Teal & Orange | Colour Grading: shadows teal (190°, 60), highlights orange (35°, 45); Contrast 10 |
| Warm Night | Temperature +11 (about +500 K); Grade: gamma 0.94, lift 0.005; Film: Tungsten cine 500, grain 25; Vignette −15 |
| Neon Night | Colour Mixer: blue, purple, magenta saturation +15; Highlights −20; Film: Tungsten cine 500, no grain, halation 25; Grade: blackpoint 0.012 |
| Moody | Exposure −0.3, Contrast 15, saturation 0.85, Vignette −25 |
| *Film* | |
| Warm Portrait 400 | Film: Warm portrait 400, grain 25 |
| Fine Grain 100 | Film: Neutral fine 160, grain 10 |
| Cine 500T | Film: Tungsten cine 500, grain 35, halation 40 |
| Faded Expired | Film: Warm portrait 400, grain 45; Grade: lift 0.04; saturation 0.85 |
| *B&W* | |
| Classic B&W | Saturation 0, Contrast 10 |
| High Contrast B&W | Saturation 0, Blacks −10, Contrast 35, Vignette −15 |
| Soft Matte B&W | Saturation 0, Contrast −10, Grade: lift 0.05 |
| Gritty 400 B&W | Film: Mono 400, Push +1, grain 55 |
| Street mono | Black & White, Exposure −0.1, Contrast 18 (Shadows −10), Burn sky 35, Grain 22, Border |
| *Frames* | |
| Gallery White | Border: even, 5%, white |
| Instant | Border: 4%, 14% at the bottom, warm white |
| Thin Black Line | Border 0.4% black, then Border 4% white |
| Caption | Border: 10% white at the bottom; Label `{filename} · {date}` centred in it, IBM Plex Mono 2.4% |
| Standard | Exposure, Contrast 15, Grain 15, Border |
| Soft print | Exposure +0.3, Contrast −20 (Soft), Border 4% |
| Hard light | Contrast 45, Burn sky 60, Grain 35, Border |
| Two ways | Exposure +0.15, Contrast 10, then two columns: Contrast −15 (Soft), Grain 10, Border; and a branch with Burn sky 55, Contrast 40, Grain 30, Border (viewed) |

**RAW and JPEG:** a preset works on both. A RAW gets the camera's part with it (Lens, its
starting exposure, and a Look before the closing borders and labels, unless a Film does its job);
a Film reads scene light on a RAW and takes the camera's curve back first on a JPEG, or after a
Look. A preset saved from a RAW photo is saved without that photo's starting exposure (only what
was changed from it), so another RAW gets its own and a JPEG none (nor the Look), and its Noise
Reduction and Sharpen, if left at their RAW defaults, stay for RAW photos only. One saved from a
JPEG works on a RAW too, but has no Noise Reduction or Sharpen for it: a default of one's own is
best saved from a RAW. A Preset node with a Film in it, added above a RAW's Look (or its Film set
to None), goes after it.

## Masks
Masks are produced by **Mask nodes** (like Roto in Nuke) and plugged into a node's mask input,
its second input, right of the main input on its top edge (Nuke's). The node then applies only
where the mask is white, fading where it is grey. A node can take **several masks**: it then
applies where any of them is (their union, the brightest of them). Every node that keeps the
image's size can take masks (not Border, Crop, Reformat, Transform, Label, Blend or Switch).

- **Masks are named** ("Paint 1", "Grad 2", "Luma 1", "Colour 1": the kind, short, and the
  first free number) and can be renamed: double-click its badge or its mask node's name, or
  right-click either.
- **Collapsed** (always, but for the open one): the graph shows the main chain only. A node's
  masks are small orange badges sitting on its top border where the mask input is, "◆ Sky",
  side by side left to right in the order added, "+N" for those that don't fit. No mask wires
  are drawn.
- **One mask, several nodes (shared):** a mask can feed any number of nodes; each shows its
  badge, with ⧉ after the name. Resting on a badge shows "Sky · used by Clarity, Colour
  Grading" and outlines every node using it in soft orange, so the whole family shows before
  going in.
- **Mask focus:** clicking a badge **opens** the mask: the canvas glides right (200 ms) to its
  chain of mask nodes, laid out right of the spine, about half as wide as a node, its output
  wire fanning out to every node using it (into a short strip at the end of each one's
  badges, so a shared mask shows a wire to every user even when its badges are crowded);
  those nodes drop below the chain while it is open and close up again when it closes. A breadcrumb at the top of the node area, "← Clarity ·
  Sky mask", goes back (as does **Esc**, or selecting any image node): the chain collapses and
  the canvas glides back. With the default node area the spine's left part passes behind the
  photo (still seen where the photo isn't); drag the divider to see more.
- **Adding:** the empty mask input (hover or select the node: an orange strip where the next
  badge would go), or right-click a node → **Mask…**, opens the mask menu:
  - **New mask ▸** Paint, Gradient, Radial gradient, Luminance range, Colour range, Shape
    (Bezier): made, given to the node after its other masks, and opened with its settings.
  - **Use existing ▸** every other mask, with the nodes using it ("◆ Sky — Clarity, Colour
    Grading"): the node shares it. There is no dragging wires to connect masks.
- **Right-click a badge:** **Rename…**; **Make a separate copy for this node** (a shared mask:
  the node gets a copy of its own, "Sky copy", the others keep the original); **Remove from
  this node** (the mask stays while other nodes use it; if none does, Graft asks before
  deleting it). A shared mask's card offers the same copy, and shows "⧉ 2 nodes" on its
  summary.
- A mask's card works like a node: expand it for its settings, the circle-slash turns it off
  (the node applies everywhere), the eye shows the mask itself in grey. Mask cards look like
  other nodes, but for the orange line between their icon and name; selected, they turn
  orange (not teal). Their summary is short, the most telling value first ("From top · 40%").
- **Mask operations (Nuke's):** a node's mask is a small column of mask nodes, read top to
  bottom: the mask that makes it, then any number of these, added from a mask card's
  right-click menu (**Add Mask Filter**, **Add Merge**), each below the card it was added on,
  or from the ⊕ on a mask wire (**Invert**, **Feather**, **Expand**, **Merge**):
  - **Mask Filter:** Dilate px (negative erodes; by an octagon, close to round), Blur px (a
    soft Gaussian; the sizes are pixels of the full-resolution image), Invert, in that order.
  - **Merge:** combines the mask above it with a second mask from its side input, a socket on
    its top edge fed by its own column to the right (a mask that makes one, then filters; no
    merge in it). Operation: Union (max), Add, Subtract (the side mask cut out), Intersect
    (min), Multiply, Difference; Mix (0…100). Click the side socket to choose its mask.
  - Turning a filter or merge off passes the mask above it through; turning off the mask at
    the top of a column turns that column off (the node's mask, or the merge's side). The eye
    on any card shows the mask as it is there. Removing a filter or merge closes the column
    over it (a merge takes its side column); removing the mask at the top removes the column.
  - An open chain pushes the nodes it feeds down to make room.
- **Where the mask is:** while a mask's card is open, or it is the one thing selected, the
  photo is tinted orange where the mask is (half strength where it is white, fading with it),
  so drawing or placing it shows what it covers while the photo stays in view. The viewer (and
  the loupe) only: never in the histogram, renders or exports; not with the eye on a mask
  (that shows it in grey already), Before, or the crop tool.
- **Drawing:** while a Bezier or Paint mask is selected, the left button draws on the photo
  (middle-drag still moves the photo, the wheel still zooms):
  - **Bezier:** each click adds a point to a closed shape; dragging while adding pulls out
    smooth handles. Drag a point or a handle to move it; right-click a point to remove it.
  - **Paint:** drag to paint with the brush (its size shows as a circle under the pointer);
    hold Alt, or tick Erase, to erase. Strokes keep the brush they were painted with.
  - Each press is one undo step; drawn shapes are saved with the edit and fit any resolution.

| Mask | Settings |
|---|---|
| Linear Gradient | Angle (−180…180, 0 = from the top), Position % (where the middle of the fade is), Feather, Invert |
| Radial Gradient | Centre X %, Centre Y %, Width %, Height %, Feather, Invert (inside by default) |
| Luminance Range | Low, High (0…100, perceptual brightness of the node's input), Smoothness, Invert |
| Colour Range | Hue (0…360, default 210), Range ± (1…180°), Min saturation (0…100), Smoothness, Invert: the colours of the node's input around Hue (hue measured in a perceptual chroma plane), fading out over Smoothness and below Min saturation |
| Bezier Mask | Feather (0…100: up to a fifth of the short side), Invert; the shape is drawn |
| Paint Mask | Brush: Size (100 = a quarter of the short side), Hardness, Opacity, Erase; Invert |

Later: merges inside side columns (nested trees), AI sky and subject, and dragging gradients
on the photo itself.

## Brand
- Name: **Graft**
- Accent: teal (see UI_SPEC.md)
- App icon (`assets/icon`): two offset rounded frames, each holding the same small landscape
  (a pale sun over a dark green hill) in the accent's greens: one photo, grafted. The `.ico`
  carries hand-tuned 16, 20 and 24 px images; `graft-icon-small.svg` is drawn for 16–24 px,
  `graft-icon.svg` above that. With the name: `graft-lockup-dark-bg.svg` on dark backgrounds,
  `graft-lockup-light-bg.svg` on light ones.
