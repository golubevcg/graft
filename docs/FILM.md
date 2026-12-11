# Film (Phase 8)

One node, **Film**, that develops and prints a film stock: a physically inspired look, not a
LUT. It takes scene-linear light and, like Look, gives display-referred 0…1, so it takes Look's
place at the end of a chain (nodes after it, Border and Label, still land on display white).

## The node
```
Film                         Warm 400 · 35mm · Push +1 · Grain 40
  Film       Stock  Warm portrait 400 ▾    Format  35mm ▾
  Exposure   Film exposure · Push/Pull
  Halation ─────────────────── ☑   Amount · Radius
  Grain ────────────────────── ☑   Amount · Size · Colour
  Print ────────────────────── ☑   Paper ▾ · Exposure · Cyan/Magenta/Yellow (B&W: Grade) · Bloom
  Mix        100
```
- **Stock:** None, Warm portrait 400, Neutral fine 160, Tungsten cine 500, Vivid slide 100, Mono
  400. Choosing one also sets its paper (one undo step). A Film added by hand starts with the
  first real stock.
- **Stock None** (the Develop preset's Film): no film. On scene light it is the standard curve (a
  Look at its defaults, run as one: `Graph::expanded`; summary "Standard curve"); on a picture it
  changes nothing and is skipped. The other settings are hidden until a stock is chosen.
- **Format:** 35mm, 120 (6×7), 4×5: the photo's long side is the frame's (36, 70, 127 mm).
  Halation, grain, edge effects and bloom are sized on the film, so a bigger format shows finer
  grain and tighter glows.
- **Film exposure** (−3…3 stops) moves the scene along the film's curve; the print is balanced
  back to grey, so it changes the look, not the brightness: under, the shadows go thin and the
  blacks print grey; over, the shadows fill and the highlights pack together. More exposure
  also puts more of the scene above the halation threshold.
- **Push/Pull** (−2…3 stops): rated faster (less exposure), developed longer: more contrast,
  more fog, more grain.
- **Halation** (Amount 0…100, 50 the stock's own, to twice it; Radius 0…100, half to twice the
  stock's): red-orange glow spreading from bright light into what is around it.
- **Grain** (Amount 0…100, 50 the stock's own, to twice it; Size half to twice; Colour 0
  monochrome grain, 50 the stock's, 100 independent layers; hidden for a mono stock).
- **Print:** **Paper**; **Exposure** (−3…3): grey printed that many stops brighter (darker below
  0), the paper's curve shaping the rest (under the Print title it reads "Exposure": "Print
  exposure" is longer than the label column); **Cyan, Magenta, Yellow** (−20…20 CC) push the
  print towards that colour (darkroom filtration, read as the colour it gives). A
  black-and-white print (a mono stock, or a colour stock on B&W paper) has **Grade** (0…5, 2
  normal) instead. **Bloom** (0…100, 0): the print through a diffusing enlarger lens, light
  spilling softly into the dark.
- **Halation, Grain, Print** each have a checkbox on their section's title line (a section
  whose first setting is a checkbox named as the section: `Section::switch`); off, the
  section's rows are dimmed but stay editable. Print off: the negative itself, scanned
  (inverted, base removed, grey at 0.18).
- **Summary:** which film, always, then what is changed in the order of the sections:
  "Warm 400 · 35mm · Push +1 · Grain 40", "Mono 400 · 120 · Pull 1 · Grade 3", "No halation",
  "Negative" (print off), the paper when it isn't the stock's own.
- **Adding Film** to a column that has a Look, or a Film set to None, removes that one, in the
  same undo step (Film does its job). On a JPEG, Film starts with its hidden **input** set to display: the camera's
  curve already in the JPEG is taken back (through a Look curve of slope 1.4 whose white point
  is 4.5 stops over grey, display white clipped there) before the film sees it, so the JPEG's
  whites stay near white and its contrast isn't doubled.

## The model
In passes (`graft_render::film::FilmNode`, `shaders/nodes/film.wgsl`, `shaders/film_blur.wgsl`;
the renderer's `encode_film`):
1. **Halation** (`bright`, then the spread). The red (bottom) layer's exposure above a soft
   threshold (the stock's, in stops over grey, ±1 stop smoothstep, lowered by Film exposure)
   at half size, spread by three Gaussians (0.3, 1 and 2.5 × the radius, weights 0.5, 0.33,
   0.17), each blurred on the pyramid level where it is 2–4 texels wide. It is added to every
   layer's exposure by the stock's tint (mostly red), but only where it spreads **past** the
   light's own area (`max(halo − own, 0)`): a stock's curves are measured on even patches, so
   an even area's own halation is in them already, and a bright sky doesn't turn pink.
   Halation is zero below the threshold.
2. **Negative** (`negative`). Each layer's exposure is the scene light through the stock's
   sensitivities (3 × 3, rows summing to 1). Its characteristic curve, in log10 exposure:
   `u = s·softplus((x − x_toe)/s)`, `v = γ·u`, `D = base + v / (1 + (v/range)^n)^(1/n)`: a toe
   `toe` stops below grey of softness `s`, a straight section of slope γ, a shoulder levelling
   off at `range` above base with hardness `n`, so highlights never clip. Interlayer effects
   mix the densities above base (rows sum to 1: greys stay grey; negative off-diagonals
   saturate). Push/pull: exposure × 2^(−push), speed regained by development (`speed` stops per
   stop), γ × (1 + `gamma`·push) (pull: `pull_gamma`), base + `fog`·push.
3. **Edge effects** (in `main` and `scan`). Density pushed away from its local mean (a
   Gaussian of the stock's radius in mm, on the density's pyramid): `D + k·(D − mean)`, the
   stock's strength, no control. Faded out below 1.5 px, where they are finer than the render
   shows.
4. **Grain** (in `main`). Value noise in density at film positions (µm on the frame): clumps
   at ½, 1 and 2 × the clump size (weights 0.35, 0.85, 0.4), each as averaged over a pixel
   (its amplitude × min(1, clump / pixel)). A field shared by the layers plus one per layer
   (weights √(1 − c²) and c, c the Colour), each layer's clump size its own. Strength:
   the stock's RMS granularity (σ through a 48 µm aperture at density 1) is clumps of its
   size averaged over the aperture, so a clump on its own varies by aperture / size times
   that; × √(D + 0.04) (more where the density is) × the push's gamma × Amount. Size scales
   the clumps, not their variance, so bigger grain is also stronger. The same film position
   is the same grain at every size: the fitted view is the full render's grain averaged.
5. **Print** (`main`). The printer's light per channel through the negative exposes the
   paper's layers: `x = log L − D` (a B&W paper: one exposure, the light mixed by its
   sensitivity). The paper's curve has the same form (its toe at exposure 1), then its dyes'
   crosstalk (a B&W paper: its image tone). The printer is balanced so scene grey prints at
   the Exposure's grey, plus the stock's own tint (`print_bias`) and the C/M/Y filtration.
   **Bloom**: the print without grain at half size (`scan`), spread by three Gaussians (0.12,
   0.4, 1.2 mm), mixed in linear light (up to half at 100), so bright areas spill into dark
   ones more than the reverse.
6. **Scan.** Reflectance `10^−P`; paper white is display 1, and the paper black the film base
   prints at **normal** settings is display 0 (a thin negative's blacks print grey).

With Print off: the density above base, over the density of a +6 stop grey, to a power that
puts grey at 0.18, with a soft shoulder towards 1.

**Caching.** The node's own output is cached like every node's. Inside it, the halation
(half size), the developed density (full size), the edge effects' mean and the glow are each
cached under a key of only the settings they depend on (`FilmKeys`), at their own slots: Grain
re-runs only the last pass; the print's settings re-run the glow (if Bloom is on) and the last
pass; Film exposure or the stock re-run everything. Intermediate textures between passes come
from a small pool. `RenderInfo::stages_run` counts the cached stages that ran.

Tuning: on the default stock, a grey ramp keeps the Look node's midtone contrast (log-log
slope ≈ 1.4 at grey) but rolls highlights off far longer (+3 stops ≈ 0.90, +4 ≈ 0.97, never
1), where Look reaches white at +3.2. Bright sky desaturates towards white with a slight shift
to cyan; skin follows Look's hue path closely. Colour grain reads mostly as brightness with
mild colour mottling (stock Colour 0.2–0.3). Halation is faint on the stocks with an
anti-halation backing (strength ≈ 1–1.5 %) and strong on the cine stock (12 %, a wider
radius, a lower threshold).

## Stocks and papers are data
`crates/graft-core/film/stocks/*.json` and `film/papers/*.json`, compiled in
(`graft_core::film`): curves per layer, base densities, sensitivities, interlayer matrix,
print tint, push behaviour, halation (tint, strength, radius in mm, threshold), grain (size in
µm, RMS granularity, colour, per-layer size) and edge effect (strength, radius in mm). The code
has no per-stock numbers; the Stock and Paper menus are built from the files (the node's spec
is built once, on first use). A test checks every file (ids unique, rows summing to 1, a paper
for every stock). Names are descriptive, never brands.

The numbers are tuned by eye and by the tests, in the shape of published characteristic curves
(colour negative γ ≈ 0.55–0.65 with an orange mask of ≈ 0.2 / 0.6 / 0.9; colour paper
γ ≈ 2.8; slide ≈ 0.8 with a short latitude) and granularities (RMS 3–8). agx-emulsion and
darktable's spektrafilm were read for ideas only (both GPL; no code taken).

## Tests
- Grey ramp, every stock on every paper: monotonic, never past white, a smooth shoulder
  (steps shrink above +2 stops), +4 stops short of white, grey near 0.18.
- Greys keep the stock's tint and no more (±12 % from deep shadow to highlight); a mono stock
  on neutral paper is exactly neutral.
- Print exposure is stops at grey; Film exposure keeps grey's brightness, underexposed blacks
  print grey, push raises contrast; C/M/Y push towards their colour; Print off scans grey at
  0.18; a display input keeps white near white and grey near grey.
- Halation is exactly zero below its threshold (the density is identical with and without
  it), and glows red more than green more than blue beside a light.
- Grain: the same at the same film position; a quarter-size render's spread matches the full
  render averaged over 4 × 4 (CPU, and on the GPU: proxy against full); Colour 0 and mono
  stocks give one field for every channel, Colour 100 independent ones; push grows it.
- Blur plans: the level where the Gaussian is a few texels, never past an 8-texel level.
- GPU against the CPU reference (every pass, intermediates rounded to half floats as stored):
  every stock and paper kind, pushed and pulled, filtered, mixed, print off.
- Caching: Grain changes run no stage; a print change only the glow; halation or Film
  exposure all four; going back finds everything cached.
- Mix 0 returns the input exactly (the node is skipped).
- App: the section checkboxes sit on the title line and dim their rows; the summary.
- Goldens: `film_warm_portrait_card.png`, `film_mono_warm_fibre_stairwell.png` (a JPEG, display
  input), `film_grain_warm_400_100.png` and `film_grain_mono_400_100.png` (100 % crops of a
  6 MP ramp).
