# M3b: lens corrections, highlights, X-Trans, export, notes

This round finishes RAW quality (lens corrections, highlight reconstruction, X-Trans,
floating-point DNGs), adds export options, reads display profiles on macOS and Linux, and adds
the loupe.

## Lens corrections (`graft-lens`, the Lens node)
- **Data:** the lensfun database, vendored in `crates/graft-lens/lensfun/` (1,059 cameras,
  1,580 lenses; CC BY-SA 3.0, see its `VENDORED.md`). It is embedded in the app and parsed on
  first use (about 0.1 s). lensfun's own library (LGPL) is not used: the models are implemented
  from its documentation.
- **Matching:**
  - The camera by make and model, against every name variant lensfun lists ("Ricoh Imaging
    Company, Ltd." and "Ricoh").
  - The lens by the words and numbers of its name, ignoring maker names, among lenses that fit
    the camera's mount. Focal lengths, apertures and version marks (II, Mk III…) must agree, so
    "FE 24-70mm F2.8 GM II" never gets the first version's profile.
  - Fixed-lens cameras get their own lens.
  - Of the 8 sample RAWs, 6 find their lens; Panasonic and iPhone files name none.
- **Models:**
  - Distortion: ptlens, poly3, poly5.
  - Colour fringes (lateral chromatic aberration): linear, poly3.
  - Vignetting: PA.
  - Lensfun's coordinate conventions are kept (half the short side, or half the diagonal, of
    the calibration sensor). Coefficients are tied to the photo through millimetres on the
    sensor, so a full-frame calibration also fits a crop sensor.
  - Coefficients are interpolated between measured focal lengths (vignetting also between
    apertures, in stops, at the farthest focus distance measured). A shot more than 10%
    outside the measured range isn't corrected.
- **The Lens node:**
  - First in every new RAW photo's chain, with three amounts: Distortion, Fringing, Vignetting
    (100% by default).
  - Its section title shows the lens it found ("Sony FE 16-35mm f/2.8 GM"), or "No profile
    for this lens".
  - The kernel reads each output pixel at its distorted position (red and blue slightly
    further in or out), bicubic, limited to the nearest texels so edges don't ring. The image
    is scaled so the corrected frame has no empty corners.
  - With only vignetting to correct, pixels aren't resampled at all.
  - JPEGs don't get the node: cameras correct their own JPEGs.
- **Checked:** the GR III's corrected RAW now matches the camera's JPEG in corner brightness
  and framing (it vignettes about 1.3 stops at f/2.8).
  - GPU against the CPU reference: an exaggerated synthetic profile on a test card and a photo.
  - Matching: real EXIF names from Sony, Nikon, Fujifilm, Canon and Olympus.
  - Auto-scaling: every edge reads inside the photo, and 1% more would not.

## Highlight reconstruction
- **Method:** "inpaint opposed", darktable's default. A photosite at saturation is rebuilt
  from the other two colours around it (3 × 3, averaged as cube roots), plus the colour
  difference measured just outside the clipped areas. It is never darker than recorded.
- **Where it runs:** that difference ("chroma") is measured once per photo on the CPU at decode
  (20–140 ms). The rebuild is a new first GPU pass (`shaders/raw/highlights.wgsl`; the same
  for linear DNGs in `rgb.wgsl`).
- **Red and blue above green's saturation are kept** (they were clipped to it before).
- **Result:** blown skies keep a hint of their colour instead of going flat white. A test
  checks that a clipped orange stays orange; plain clipping turns it yellow.

## X-Trans: Markesteijn demosaicing
- **Method:** Fuji files are demosaiced with Markesteijn's 1-pass method, LibRaw's own
  implementation (as in dcraw, RawTherapee and darktable). The shim runs it on Graft's mosaic
  (normalised, white-balanced, highlights rebuilt), in parallel blocks aligned to the 6 × 6
  pattern. The GPU then only applies the camera matrix and orientation.
- **Result:** at 200% the GPU method's sawtooth edges are gone.
- **Cost:** about 1.8 s for 26 MP on a 6-core CPU. So loading is **progressive**:
  - the photo appears with the GPU's fast demosaic as before (1.6 s);
  - the Markesteijn result replaces it about 2 s later (`Message::Refine`, render thread);
  - choosing another photo meanwhile isn't held up.
- `SourceImage::load` still gives the full-quality result directly (tests, tools).

## Floating-point DNGs
- **Support:** LibRaw is built with `USE_ZLIB`. Its one zlib call (`uncompress`) comes from
  Rust (miniz_oxide, `graft-raw/src/zlib.rs`) under a private symbol name, through a
  stand-in `zlib.h`. So deflate-compressed floating-point DNGs (HDR merges from Lightroom and
  others) open, with values above white kept.
- **Test:** a test writes such a DNG (32-bit float, floating-point predictor) and decodes it.
- **Still not decoded** (need decoders LibRaw only gets from Adobe's DNG SDK or libjpeg):
  - JPEG XL DNGs (iPhone 16 Pro and later "JPEG-XL" ProRAW, DNG 1.7). No public sample exists
    to test against.
  - Lossy DNGs (Lightroom smart previews).

## Export (`graft-export`)
- **Settings:** a small popover under Export… (and Ctrl+E) holds them, remembered in
  `export.json` in the app-data folder:
  - format: JPEG (quality 50–100), PNG (8-bit) or TIFF (16-bit);
  - colour space: sRGB, Display P3 or Adobe RGB (1998).
- **Colour:** the full-resolution render is read back in linear light and encoded on the CPU
  with each space's exact transfer curve (no lookup table). That space's ICC profile is
  embedded.
- **Metadata:** kept from the original:
  - camera, lens, exposure, capture time, GPS, author, copyright and description;
  - read from the file's own EXIF (JPEG, PNG, TIFF, WebP, HEIF, TIFF-based RAW), or from
    LibRaw for CR3, RAF, ORF, RW2.

  Not kept: orientation (exports are upright), thumbnails, maker notes, the camera's own
  processing settings, and serial numbers. EXIF ColorSpace is sRGB or "uncalibrated" with the
  profile.
- **TIFF:** written with kamadak-exif's writer (strips plus EXIF and GPS directories).
- **Tests:**
  - each format reads back with the right depth, profile and EXIF;
  - sRGB matches the CPU reference;
  - a saturated P3 red survives in P3 and clips in sRGB.

## Display profiles on macOS and Linux (`graft-display`)
- **Windows:** unchanged (`GetICMProfileW`).
- **macOS:** the display's colour space (`CGDisplayCopyColorSpace`) as ICC data.
- **Linux:** colord over D-Bus (GNOME, KDE; X11 and Wayland): the default profile of the
  display device for the window's output.
- **When it's read:** only when the window moves to another screen, not on every move event.
- **Tested:** macOS and Linux code compiles for those targets (checked from Windows), but has
  not run on a Mac or a Linux desktop yet.

## Loupe
It replaced the first magnifying glass (a hand lens with a bulging glass) after review.
Behaviour: `docs/PRODUCT.md`; look: `docs/UI_SPEC.md`.
- **Drawing:** `graft-render` draws it into a small texture of its own (square plus shadow,
  `shaders/loupe.wgsl`), sampled from the viewed node's cached output, at the pyramid level
  the zoom needs: full resolution at 1:1, with the square's pixels on the image's pixels.
  The UI places the texture and draws the zoom label.
- **Placement** (`graft-render/src/loupe.rs`): the square stays inside the visible photo,
  and what it shows inside the image. Its outer 26 px bend (pixels there look up to 30%
  further out), so the crosshair is placed by inverting the bend.
- **Moving it renders nothing:** each step of its easing is one small pass from the last
  render (`Renderer::render_loupe`, `Message::Loupe`). Every render draws it too, so it
  follows edits. While a slider is held the output is a proxy, so 1:1 sharpens when the
  full-resolution render follows.
- **Moving:** it stays put until grabbed; while dragged, a critically damped spring
  (`graft-app/src/loupe.rs`), stepped every 8 ms while it catches up.
- **Cost** (`examples/loupe_bench.rs`: 24 MP, 3415 × 2160 viewer, interface scale 1.5,
  updates 16 ms apart; median / p95):

  | | Glass (before) | Loupe |
  |---|---|---|
  | Moving it, per step | 1.08 / 2.53 ms | 0.44–0.49 / 0.85–0.99 ms |
  | A slider step, off | 4.74 / 9.71 ms | 4.07–4.58 / 7.7–13.7 ms |
  | A slider step, on | 4.91 / 9.40 ms | 4.44–4.67 / 7.9–13.9 ms |

  The slider rows vary between runs (the GPU's clocks); within a run the loupe adds about
  0.1–0.4 ms. The glass rendered the viewer again with every move and cleared a window-sized
  overlay; the loupe draws only its own 426 × 426 texture.

## After review
- The magnifying glass became the loupe (above); then the loupe got a slight bend at its
  edge, moves only when dragged, and zooms only with the wheel.
- The loupe and a before/after eye moved to the bottom of the library strip; a menu bar
  (File, Edit, View) arrived for View › Loupe.
- Interface scale for large screens, and Ctrl+= / Ctrl+- / Ctrl+0 (see `docs/PRODUCT.md`).

## Numbers
- **Latency** (`graft --bench`, 24 MP): drag **22.1 / 31.4 ms**, single step **2.7 / 5.3 ms**
  (median / p95). Unchanged within noise (M3: 20.8 / 30.9 and 2.6 / 5.4).
- **Tests:** 95, all passing (M3: 68). Clippy is clean.

## For review
- The Lens node's defaults (all corrections at 100%) and its place first in the RAW chain.
- The loupe: its 2× default, the strength of the edge bend (30% over 26 px), and the spring
  while dragging it.
- Export defaults: JPEG 92, sRGB. Serial numbers are dropped from exports.
- Fuji photos visibly sharpen about 2 s after opening (the refined demosaic arriving).

## Not yet
- JPEG XL and lossy DNGs (see above).
- Lens corrections from the files' own correction data (Sony, Fuji, Olympus and Panasonic
  embed it; DNG opcodes); fisheye profiles; picking a lens by hand when none is found.
- Display profiles: not yet seen working on a real Mac or Linux desktop.
- Already-saved edits (`.graft` files from before) keep their chain, without the Lens node.
