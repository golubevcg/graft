# M2: Library, viewer and canvas, notes

What Milestone 2 built and the decisions it made. The direction (drag-and-drop library with
groups, zoomable viewer filling the window, infinite node canvas under the photo, `.graft` files
next to photos) is in `docs/PRODUCT.md`.

## Built
- **`graft-library`** (new crate):
  - **The library:** photos and groups as `library.json` in app data. Paths are deduplicated
    case-insensitively on Windows. A dropped folder becomes a group (subfolders included,
    hidden files skipped); dropping the same folder again reuses its group.
  - **`.graft` files:** written atomically (temp file + rename) and checked on load.
  - **Thumbnails:** a disk cache with stable keys (FNV-1a of path, size and modification time).
  - **Formats:** JPEG, PNG, TIFF and WebP open today; RAW files are recognised and reported.
- **Viewer** (`graft-render` and `viewport.rs` in the app):
  - **One display texture** the size of the viewer area. A `ViewTransform` places the photo in
    it, and the display pass leaves everything outside the photo transparent, so the node
    canvas shows through.
  - **Fit** keeps a 16 px margin. **Clicking** zooms to 100% with the clicked point kept under
    the cursor. **Scrolling** zooms around the cursor, in 1.25× steps per notch, from fit to
    1600%. **Dragging** pans, clamped to the photo's edges.
  - **Integer zooms** land on whole pixels, so 100% is exact (tested).
  - **The proxy level follows the zoom:** at 100% or more it is full resolution.
- **Node canvas:** the node chain sits on a canvas behind the photo.
  - Drag empty canvas to pan.
  - Scroll to zoom it (0.3 to 1.5, around the cursor).
  - F brings the nodes back to the right-hand column.
  - Nodes panned left slide under the photo layer.
- **Photos and edits:**
  - Each photo has its own document and undo history for the session. New photos start from
    the Standard preset.
  - Edits save 0.6 s after the last change, on photo switch and on quit, and only once
    something has changed.
  - The decode thread drops photos the user has already moved past. Until the first frame of a
    new photo arrives, the viewer shows its thumbnail.
- **Export** (Ctrl+E or Export… at top-right): a save dialog; it never overwrites the
  original.
  - The render thread renders the viewed node at full resolution.
  - A separate thread encodes the JPEG (quality 92) and writes it through a `.part` file.
- **Library strip:**
  - "All photos", the user's groups, ⊕ New (creates "Group N" and opens the rename box), and
    thumbnails in the current group.
  - Drag a thumbnail onto a group: the group gets a teal ring, and the thumbnail follows
    beside the pointer.
  - Right-click a group to rename or delete it. Delete removes the selected photo from the
    group, or from Graft when "All photos" is selected.
- **OS file drops:** these come through Slint's winit hook (`unstable-winit-030`); a drop of
  several files is added as one batch. The magnifier cursor uses Slint's experimental
  `MouseCursor.custom`, enabled in `build.rs`.

## Checked
- **Tests:** 53 pass, including:
  - library add / dedupe / groups / save and reopen;
  - sidecar round trip (and the photo is untouched);
  - thumbnail cache;
  - viewport maths: fit, click under the cursor, clamped pan, scroll back to fit;
  - display transform: 1:1 placement, transparent margins, proxy level by zoom;
  - export against the CPU reference;
  - every M1 golden image unchanged.
- **Manual runs, with a temporary app-data folder and copied photos:**
  - A folder drop made a group, reported the RAW file as skipped, and wrote `library.json`
    and the thumbnails.
  - An edit wrote `photo.jpg.graft`, and the photo's checksum stayed identical.
  - The next launch reopened the library.
  - Export wrote a 2150 × 2150 JPEG with the edit applied.
  - Scripted pointer events created a group, renamed it, and dragged a thumbnail into it.
- **Latency (`--bench`, 24 MP):** unchanged from M1.

  | | median | p95 |
  |---|---|---|
  | Continuous drag | 21.5 ms | 31.5 ms |
  | Single step | 5.5 ms | 10.4 ms |

  One single step took 160 ms, after the drag phase (M1's bench had a similar one at 139 ms).
  Frame submission was quick (8.7 ms worst), so the time went to GPU work; the cause hasn't
  been found yet.

## Not yet / known gaps
- **No RAW yet.** RAW files are skipped with a note; colour photos with a non-sRGB embedded
  profile (Display P3, Adobe RGB) show slightly off. Both are M3. 16-bit PNG/TIFF are read as
  8-bit.
- **Export** writes no EXIF or ICC metadata yet. The full-resolution render is one texture (no
  tiles), which is fine up to ~100 MP on a desktop GPU.
- **Zoomed renders** run every node over the whole image. At 100% only the visible part
  matters; rendering only the visible region is future work.
- **Dropping onto a group:** OS drops don't report where on the window they landed, so dropped
  files go into the current group rather than the one under the pointer.
- **Session state:** the current group and photo aren't remembered between launches (it opens
  the first photo), and undo history is per session.
- **Tested by script, not by hand:** the magnifier cursor's look and the feel of canvas
  pan/zoom by mouse need a real mouse.
