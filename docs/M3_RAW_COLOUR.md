# M3: RAW and colour, notes

Graft now opens camera RAW files from any camera LibRaw knows, works in a wide-gamut linear
space, honours embedded colour profiles, and shows photos colour-managed on the screen.
Lens corrections were split off into M3b (see MILESTONES.md).

## RAW decoding (`graft-raw`)
- **LibRaw 0.22.3, vendored** in `crates/graft-raw/libraw/` (`VENDORED.md` has the source URL
  and SHA-256). It is used under the **LGPL 2.1** (since Graft itself is GPL 3.0); no LibRaw file
  is modified.
  - `build.rs` compiles it with the C++ compiler (MSVC here, clang on macOS) as a static
    library. That takes about 30 s on a clean build.
  - There are no optional dependencies, so floating-point, lossy and JPEG-XL DNGs aren't
    decoded yet (M3b).
- **A small C shim** (`shim/graft_raw.cpp`) copies what Graft needs into flat structs. Rust
  never mirrors LibRaw's large internal types. It provides:
  - the visible sensor area;
  - the 6 × 6 colour pattern, which covers both Bayer and X-Trans;
  - the black level per pattern position, and the white level;
  - the as-shot white balance;
  - the camera's XYZ → camera matrix, and LibRaw's camera → sRGB as a fallback;
  - orientation, DNG BaselineExposure, and camera/lens metadata;
  - the largest embedded preview, for thumbnails (1–7 ms per file).
- **Bugs found and fixed:**
  - LibRaw marks "no BaselineExposure" with −999, which made every non-DNG file develop black;
    the shim now reports 0.
  - Building with `LIBRAW_NOTHREADS` makes LibRaw's bit-reader state global, so parallel
    decodes (thumbnails plus the open photo) corrupted each other. It is now built with
    per-instance state, and a test decodes on several threads and compares with sequential
    results.
- **Decode time** (CPU, single thread): 0.2–0.6 s for most 20–26 MP files, 1.4 s for Fuji's
  compressed X-Trans. The thumbnail shows meanwhile.

## Development on the GPU (`graft-render/shaders/raw/`)
1. **Green:** black subtraction, scaling to the white level, as-shot white balance, and clipping
   at 1, so a highlight where one channel saturates stays neutral instead of turning magenta.
   Then green is estimated at every red and blue pixel:
   - **Bayer:** Hamilton-Adams, a directional estimate with a second-order correction that
     follows edges.
   - **X-Trans:** the average of the green neighbours (simple; Markesteijn is M3b).
2. **Colour:** red and blue everywhere, as green plus the distance-weighted colour difference
   of nearby same-colour pixels.
3. **Develop:** the camera matrix to Rec.2020, the DNG baseline exposure, and orientation by
   dcraw's flip code. The result is written straight into the working image.

Upload and develop take 40–80 ms for a 24–26 MP file.

**Camera colour:** dcraw's method, with Rec.2020 as the target. The camera's XYZ → camera
matrix is multiplied by Rec.2020 → XYZ, each row is normalised so white maps to (1, 1, 1),
and the result is inverted. White-balanced neutrals stay neutral (tested).

**Checked:** each of 8 CC0 samples next to the camera's own JPEG. The samples are Canon CR3,
Nikon NEF, Sony ARW, Fuji X-Trans RAF, Olympus ORF, Panasonic RW2, Ricoh DNG and an iPhone
linear DNG.
- Colours and orientation match the camera JPEGs.
- Bayer detail at 1:1 is clean, with no zipper or maze artefacts.
- Every sample develops to finite values with a sensible exposure (tested).
- A golden image covers the Ricoh DNG through the RAW chain.

The samples are not in git; `python tools/fetch-raw-samples.py` downloads them (about 200 MB,
checksums verified) into `reference/raw/`, and the tests skip any that are missing.

## Working space: linear Rec.2020
- **Every source converts into it:**
  - sRGB 8-bit: the GPU decodes sRGB and applies a matrix;
  - profiled and 16-bit images: moxcms on the CPU, uploaded as half floats;
  - RAW: the camera matrix.
- **Node luminance** uses Rec.2020 weights. Black-and-white photos render exactly as before:
  every M1/M2 golden image still matches.
- **Precision:** half floats in a wide space put up to 3 levels of rounding into the
  near-black channel of a saturated colour at +2 EV. That's invisible, and f32 working textures
  would double memory.
- **sRGB profiles:** images that embed the standard sRGB profile (most exported JPEGs) are
  recognised by converting test colours, and take the fast GPU path.

## Look node (the Tone / Look stage)
- **Curve:** a log-logistic sigmoid, `y = M · x^c / (x^c + K)`. It is fitted on the CPU so
  that:
  - middle grey stays middle grey;
  - the white point (EV above grey) reaches display white;
  - the slope at grey is the Contrast setting (1.4 at 0, ×2^±0.6 at ±100).
- **Per channel, hue kept:** it applies to each channel, then the middle channel is restored
  to its relative position. Hues hold while bright saturated colours roll off to white
  (tested on the CPU and against the GPU).
- **Defaults:** Sigmoid, Contrast 0, White 3.2 EV. With the RAW chain's +0.7 EV, that puts
  sensor saturation at display white, as Lightroom does.
- **Placement:** RAW photos get it before Border, so Border's white is display white (the
  ARCHITECTURE.md question, decided). JPEGs don't get one.

**For you to review:**
- the +0.7 EV default (since replaced: each photo starts as bright as the camera's own picture
  of it, `docs/PRODUCT.md`, "New photos");
- the slope of 1.4;
- the 3.2 EV white point;
- hue preservation always fully on (no slider for it).

The default RAW rendering is close to each camera's JPEG, sometimes a little more saturated
in greens.

## Colour-managed viewer and export
- **Display transform:** linear Rec.2020 → the screen's primaries (a moxcms matrix through the
  D50 connection space), then the screen's tone curve. The curve is a 4096-entry table per
  channel, built by inverting the profile's curve.
  - Matrix/shaper profiles only; anything else falls back to sRGB.
  - The moxcms float transforms clamp out-of-range values, so Graft doesn't use them for the
    matrix.
- **Windows:** `GetICMProfileW` on the window's device context. It is read at startup, again
  0.4 s later (the window may not be on its monitor yet), and whenever the window moves or
  changes scale.
  - On this machine it found the **DELL S2721QS** profile (`S2721QS.icm`).
  - `GRAFT_DISPLAY_PROFILE=<file.icc>` overrides it.
  - Checked with Adobe RGB forced: colours shift as expected.
- **macOS / Linux:** sRGB for now.
- **Export:** always sRGB, with the sRGB ICC profile embedded in the JPEG.

## Latency (`graft --bench`, 24 MP)
Unchanged: continuous drag **20.8 / 30.9 ms**, single step **2.6 / 5.4 ms** (median / p95).

## Not yet
All of these were done in M3b (`docs/M3B_RAW_QUALITY.md`) except JPEG XL and lossy DNGs:
- Lens corrections, X-Trans quality, highlight reconstruction, and float / lossy / JPEG-XL
  DNGs.
- EXIF in exports.
- Display profiles on macOS and Linux.
- Wide-gamut export (Display P3, Adobe RGB) and 16-bit TIFF export.
