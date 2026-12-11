# M0 spike: Slint + wgpu, findings

> Historical record of Milestone 0. The code has moved on: `Engine` became `Renderer`
> (`crates/graft-render/src/renderer.rs`), rendering moved to a render thread, and
> `--display-full` was removed. See `docs/M1_GRAPH_CORE.md`.

Question: does Slint + wgpu show a GPU-rendered photo fast enough?

**Answer: yes for rendering, not yet for presentation.** One 24 MP Exposure update costs
**0.8 ms of GPU time**, and the result reaches Slint with no copies and no CPU round trip. A
single slider step is on screen-ready pixels in **~2–3 ms** (median). During a continuous drag,
though, latency is **~21 ms median / ~31 ms p95**. That's above the 16 ms target, and almost all
of it is Slint's swapchain and redraw pacing, not our work. A one-line change in Slint's surface
setup (Mailbox present mode) halves it (see [Experiments](#present-mode-experiment)).

Measured on Windows 11 (10.0.26300), RTX 3080 (driver 610.88), 3840×2160 at 60 Hz, scale 1.0;
Rust 1.100.1, Slint 1.19.1 (FemtoVG wgpu renderer), wgpu 30.0.2.

## How the texture gets from wgpu into Slint

```
graft-render                                         Slint (FemtoVG on wgpu)
────────────                                         ───────────────────────
Gpu::new()  ── instance/adapter/device/queue ──►  BackendSelector::require_wgpu_30(
                                                     WGPUConfiguration::Manual { .. })
Engine::set_display_size(w, h)
  └─ wgpu::Texture (Rgba8Unorm,       ── clone ─►  slint::Image::try_from(texture)
     STORAGE | TEXTURE_BINDING |                     └─ femtovg create_image_from_native_texture
     RENDER_ATTACHMENT)                                 (wraps the same GPU texture: no copy)
                                                     Image { source: photo } in app.slint
per frame, in the rendering notifier:
  BeforeRendering ─► Engine::render()  ── queue.submit ──►  then Slint draws items and submits
                     writes the texture                     on the same queue
```

1. **One device.** `graft-render` creates the wgpu instance, adapter, device and queue and hands
   them to Slint with `WGPUConfiguration::Manual`. Don't use `Automatic`: it requests
   `Limits::downlevel_webgl2_defaults()`, which allows **zero storage textures in compute**, so
   no node kernel could run on Slint's device.
2. **Display texture.** The engine owns an `Rgba8Unorm` texture the size of the photo *on screen,
   in physical pixels*. `slint::Image::try_from(wgpu::Texture)` accepts only `Rgba8Unorm` /
   `Rgba8UnormSrgb` with `TEXTURE_BINDING | RENDER_ATTACHMENT` usage. The import is zero-copy:
   FemtoVG wraps the native texture. It's handed over once per viewer size; every later render
   writes into that same texture.
3. **sRGB.** Storage textures can't be `*Srgb`, and FemtoVG composites in display-encoded values.
   So the display kernel does the sRGB encode itself and writes to the non-sRGB `Rgba8Unorm`.
4. **Ordering.** The FemtoVG-wgpu frame runs clear + submit → **BeforeRendering** → draw items →
   submit → **AfterRendering** → present. The engine renders in `BeforeRendering`, so its
   submission precedes the frame's draw on the same queue. wgpu inserts the barriers, and every
   frame shows a complete result (no tearing, no fences). Slider changes between frames coalesce
   into at most one engine render per frame.
5. **1:1 drawing.** The `Image` element is sized to exactly the texture's physical size and placed
   at whole-pixel offsets, so FemtoVG doesn't resample. It has no mipmaps: handing it the 24 MP
   texture to scale down aliases badly (`--display-full` shows this for comparison).

## Render path (`graft-render`)

| Pass | Work | GPU time, 24 MP, warm |
|---|---|---|
| ingest (once) | JPEG RGBA8 sRGB → linear `Rgba16Float` working image (bilinear, so the 3–4 MP test photos are upscaled to 24 MP) | — |
| exposure | `rgb × 2^ev` over the full working image | 0.32 ms |
| pyramid | 2× box reductions of the node output down to the level nearest the viewer (2 levels for 645×820) | 0.24 ms |
| display | area resample from that level (≤ 3×3 taps) + sRGB encode → display texture | 0.03 ms |
| **submit → GPU done** | | **0.78–0.82 ms** |

`cargo run --release -p graft-render --example kernel_bench`. A first version filtered the 24 MP
image straight to the viewer with an exact area filter. It cost **3.1 ms** because its ~7×7
strided reads per thread don't coalesce, so it was replaced by the pyramid. Trade-off: the pyramid
plus area filter has a wider footprint (about 12 source texels instead of 8 at 8:1). It's
slightly softer on thin, high-contrast lines (up to 42 levels on single-pixel lines in the golden
image; mean difference 0.7). Revisit the viewer resampler in M2.

Tests (`cargo test -p graft-render`): exposure against a CPU reference at 7 EVs (±1 level),
0 EV identity on a real photo, linear-light averaging (checkerboard → sRGB 188, not 128), flat
regions through non-integer down/upscales, and a golden image
(`tests/golden/exposure_+0.7ev_stairwell.png`; regenerate with `GRAFT_BLESS=1`).

## Latency

### Method (`graft --bench`)
- A background thread timestamps each input, then posts it to the event loop, where it's
  dispatched as a real Slint pointer event. It goes through the slider's `TouchArea` and `edited`
  callback like a mouse drag would. Because the timestamp is taken *before* queueing, time the UI
  thread spends blocked (vsync, swapchain acquire) counts.
- End time: in `AfterRendering`, once Slint has submitted the frame, an empty marker is submitted
  and a probe thread blocks on its submission index. When it completes, the GPU has finished
  the frame that shows the value. Not included: present → scan-out (compositor + vsync).
- Phases: 1 s warm-up drag (discarded), **6 s continuous drag at 250 Hz** (1,500 events), then
  **60 isolated steps** ~100 ms apart.
- Real mouse movement over the window corrupts a run (the synthetic drag shares Slint's pointer
  state), so the bench window opens at the top-left and the report flags such runs as invalid.

### Results (24 MP, 60 Hz, stock Slint 1.19.1, input → GPU done)

| | median | p95 | p99 |
|---|---|---|---|
| **Continuous drag**, Vulkan | **21.1 ms** | **31.2 ms** | 33.1 ms |
| Continuous drag, DX12 | 22.2 ms | 31.3 ms | 32.8 ms |
| **Isolated step**, Vulkan | **2.3 ms** | 7.6 ms | 10.6 ms |
| Isolated step, DX12 | 3.1 ms | 14.1 ms | 15.2 ms |

Drag breakdown (Vulkan): input → engine submitted **17.7 ms**, engine → frame submitted 0.5 ms,
frame submitted → GPU done 2.8 ms. Inputs spend most of their life waiting for a frame to start.
Image size doesn't matter: the same drag at the native 3.3 MP gives 21.4 / 31.8 ms.

Isolated-step latency varies between runs (2.3–21 ms median) with the GPU's clock state;
see platform issue 3.

### Present-mode experiment
I patched Slint's `i-slint-renderer-femtovg` (`wgpu.rs`, in `configure_surface_from_init_result`
and `resize`) to override `present_mode` and `desired_maximum_frame_latency` from environment
variables, then removed the patch again. Continuous drag, input → GPU done:

| Surface config | Vulkan median / p95 | DX12 median / p95 | input → engine submitted |
|---|---|---|---|
| FIFO (AutoVsync), latency 2 (Slint default) | 22.6 / 32.1 ms | 23.7 / 31.8 ms | ~19–20 ms |
| FIFO, latency 1 | 23.9 / 32.2 ms | — | 20.8 ms |
| **Mailbox**, latency 2 | **10.5 / 17.6 ms** | **10.5 / 18.0 ms** | 8.3 ms |
| Mailbox, latency 1 | 10.3 / 17.5 ms | — | 8.3 ms |

FIFO's blocking acquire costs about a frame; frame latency 1 doesn't help. With Mailbox, what's
left is the frame throttle (issue 2): inputs wait 0–16.7 ms, uniformly, for the next redraw tick.

## Platform issues
1. **Present mode isn't configurable in Slint.** The FemtoVG wgpu surface uses
   `get_default_config` (frame latency 2) and forces `PresentMode::AutoVsync` (FIFO) on every
   resize. Nothing in `WGPUSettings` or the environment changes it. During continuous redraws, the
   UI thread blocks in acquire and inputs queue behind it.
2. **Slint's Windows frame throttle isn't vblank-aligned.** `TimerBasedFrameThrottle`
   (i-slint-backend-winit) allows one redraw, then further redraws only on a free-running timer at
   the monitor's refresh interval. That adds 0–1 frame during drags. The first change after idle
   draws immediately, which is why isolated steps are fast.
3. **GPU idle clocks.** After ~100 ms without work, the RTX 3080 drops its clocks. The next
   24 MP update then takes **~29 ms** of GPU time instead of 0.8 ms (`kernel_bench --idle-ms 100`).
   A viewport-sized proxy (0.53 MP) costs 1.4 ms median / 6.5 ms p95 even from idle.
4. **Automatic WGPU config limits** (see "One device" above): use `Manual`.
5. **DX12 presentation.** Slint's own default is a DirectComposition swapchain (`DxgiFromVisual`,
   for transparent windows). Graft's window is opaque, so `Gpu::new` keeps wgpu's flip-model HWND
   swapchain (`DxgiFromHwnd`; override with `WGPU_DX12_PRESENTATION_SYSTEM`). Latency is the same
   on Vulkan and DX12. Default adapter selection picks Vulkan; `--backend dx12` switches.
6. **Test photos are 3.3–4.2 MP.** The 24 MP numbers use a GPU upscale at ingest (`--mp 24`,
   the default; `--mp native` to skip).

## Recommendations
1. **Get control of the swapchain.** Ask Slint upstream to expose `present_mode` and
   `desired_maximum_frame_latency` in `WGPUSettings` (and to skip the throttle with Mailbox).
   Until then, carry a small patch or a custom platform using `FemtoVGWGPURenderer`. Prefer
   Mailbox where available. That gets continuous drag to ~10 ms median.
2. **Render a viewport proxy while dragging and full resolution on release**, as
   ARCHITECTURE.md already plans. It makes latency independent of image size and GPU clock state.
3. **Keep the engine owning the device** (`Manual`) and the zero-copy texture hand-off. Both
   held up without problems.
4. With several nodes, move engine submission to the render thread and show the latest finished
   frame (ARCHITECTURE.md). Rendering in `BeforeRendering` is fine for one node, but it puts
   engine time on the UI thread's frame.
5. Revisit viewer resampling quality in M2 (the pyramid is slightly soft); add a dither to the
   8-bit display output against banding in smooth gradients.

## Reproduce
```
cargo test --workspace                                         # kernels + golden image (needs a GPU)
cargo run --release -p graft-render --example kernel_bench     # headless GPU cost per update
cargo run --release -p graft-app -- --bench                    # latency bench (don't touch the mouse)
cargo run --release -p graft-app                               # drag by hand; logs latency once a second
cargo run --release -p graft-app -- --backend dx12 --mp native --snapshot out.png
```
