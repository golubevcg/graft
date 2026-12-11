# Photos: filmstrip, drawer, import and toolbar (notes)

What the photos pass built and the decisions it made. The behaviour is in `docs/PRODUCT.md`
(Filmstrip, Photo toolbar, Organising photos, Importing), the sizes and colours in
`docs/UI_SPEC.md`, the storage in `docs/ARCHITECTURE.md` (Storage).

## Built
- **`graft-library`:**
  - `catalog.rs`: the SQLite catalog (replaces `library.json`). In memory as well, written
    through. Sources: a folder, a group, or RECENT; `View` filters (stars, picked, edited,
    search by name) and sorts (date taken, name, rating).
  - `import.rs`: listing dropped paths, reading sizes and dates, copying.
  - `thumbs.rs`: 320 px JPEG thumbnails (old PNGs are deleted); `preview` for quick look.
  - `examples/demo_catalog.rs`: a catalog for screenshots (three folders of copies of the
    reference photos, two years, stars, flags, edits, three groups).
- **`graft-app`:**
  - `ui/photos.slint`: the filmstrip, the drawer tab, the photo toolbar and the drawer
    (sidebar, top bar, grid, footer, quick look, import). `ui/common.slint`: the theme and
    menu pieces both files use.
  - `src/photos.rs`: the drawer's state (source, view, selection, focus), its callbacks, the
    keys, importing (worker threads posting events back to the UI thread), and the snapshot
    script (`GRAFT_SNAPSHOT_PHOTOS`).
  - `viewport.rs`: `room`, the space under a fitted photo kept free for the toolbar.
  - `loader.rs`: the quick-look preview thread and the thumbnails-ahead thread.

## Decisions
- **No "All photos".** Every photo is in a folder; RECENT covers "what did I just add".
  Dragging thumbnails into groups is gone: the right-click menu and the footer's "Add to
  group ▾" do it.
- **Folders, not dropped-folder groups.** A dropped folder is a referenced folder; a photo
  inside a folder Graft already has joins it. Old `library.json` groups named after a folder
  became folders; the others stayed groups.
- **RECENT:** "Imported today" holds the photos added today (local time); with none, it is
  "Last import" (the newest batch).
- **After an import** the drawer shows RECENT with the new photos selected and scrolled to,
  and clears the filters (not the sort) so none of them is hidden.
- **Ratings and flags** work in the drawer (on the selection) and while editing (on the open
  photo, or the photos picked in the strip): 1–5, 0, P, X, U.
- **The toolbar's zoom** replaced the old Fit button. Split compare left the tools (Y and the
  View menu keep it). The histogram toggle (H) hides the panel's histogram and its clipping
  triangles.
- **Preferences** is one popup (File › Preferences…): where copies go, by default
  `Pictures/Graft`.
- **Thumbnails** are 320 px (not the 512 px first planned): sharp in the drawer's largest
  cells at 1.5× scale and a third of the size on disk.
- **One import at a time.** Once Keep or Copy is chosen it runs to its end: Esc (or Tab)
  then only closes the drawer, and a drop meanwhile is turned away with a note, so a copy is
  never left half done with files the catalog doesn't know.
- **Format change:** `catalog.sqlite` replaces `library.json`. The first start brings the old
  file in once and leaves it as it was; older builds won't read the catalog.

## Checked
- Unit tests: the catalog (import, duplicates, folders by year, groups, ratings, filter and
  sort, RECENT, reopening, bringing in `library.json`), importing (listing, dates, copying),
  the drawer's selection runs, the viewport's toolbar room.
- Snapshots of each state with the demo catalog: editing with the strip and the toolbar; the
  drawer with ★ 3+ and two photos selected; Add to group; the photo menu; the drop target;
  a 1000 × 700 window; the toolbar over a 200% photo, faded and with the pointer near; quick
  look; an import of 36 photos kept in place, the same card again (all skipped), and a copy
  into a scratch destination (36 files under `<dest>/2026/100RICOH/`, the catalog pointing at
  the copies).

## Gaps
- **Hover-only states** (the strip's stars and edited dot, the toolbar tooltips, the
  sidebar's "+") are built but were not captured in snapshots, which have no real pointer.
- **XMP sidecars** for ratings and flags (so other apps see them): later.
- **Copy progress** is a count in the title; a copy can't be stopped once started.
- **Search** matches file names only, within the current folder or group.
- **Removing a folder** asks first and keeps the files; a folder that moved on disk is not
  found again yet (its photos fail to open).
