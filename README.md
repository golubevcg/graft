<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/icon/graft-lockup-dark-bg.svg">
  <img alt="Graft" src="assets/icon/graft-lockup-light-bg.svg" height="72">
</picture>

A photo editor where every edit is a node in a short list that runs from top to bottom. The
photo fills the window, and the nodes sit quietly beside it.

**[Guide](https://golubevcg.github.io/graft/)** · **[Download](https://github.com/golubevcg/graft/releases)** · **[Report a problem](https://github.com/golubevcg/graft/issues)**

![Graft with a photo of dunes open and its nodes on the right](guide/src/images/hero.webp)

## What it does

- **Every step stays open.** Change the first node after the tenth, switch one off, or look at the
  photo halfway through.
- **Your photos are never changed.** Each edit is saved in a small file next to its photo.
- **RAW and JPEG.** RAW files from most cameras (through LibRaw), with lens corrections and
  highlight recovery. Also JPEG, PNG, TIFF and WebP.
- **Film.** One node that exposes, develops and prints a film stock, with grain and halation.
- **Presets** you can preview by pointing at them, then open and change.
- **Masks** you paint, draw or pick by brightness or colour, and share between nodes.
- **Branches** to keep two versions of an edit, blend them or switch between them.
- **Folders, groups, stars and flags** to sort your photos.
- **Export** to JPEG, PNG or 16-bit TIFF, one photo or a whole folder.

Everything runs on the graphics card, so the photo follows the sliders.

## Get it

Download the zip for Windows 10 or 11 from the
[releases page](https://github.com/golubevcg/graft/releases), unpack it and run `graft.exe`. It
needs a graphics card with Vulkan or DirectX 12. Windows may warn you about an unknown program:
[what to do](https://golubevcg.github.io/graft/install.html).

There is no download for macOS or Linux. Graft is written to build on both, but hasn't been tried on
either.

Then drop some photos on the window and follow
[Your first edit](https://golubevcg.github.io/graft/first-edit.html).

## Build it

You need [Rust](https://rustup.rs) 1.95 or newer and a C++ compiler (on Windows, Visual Studio Build
Tools with "Desktop development with C++").

```
cargo run --release -p graft-app                 # run it
cargo run --release -p graft-app -- PATHS…       # open these photos or folders
cargo run --release -p graft-app -- --help       # the other options
cargo test --workspace                           # tests; the ones that render need a graphics card
```

The RAW tests use about 200 MB of public-domain files: `python tools/fetch-raw-samples.py` downloads
them into `reference/raw/`. Tests that miss their files are skipped.

## Find your way in the code

Rust, with [wgpu](https://wgpu.rs) for the image work and [Slint](https://slint.dev) for the window.

| Crate | Holds |
|---|---|
| `crates/graft-core` | nodes and their settings, the graph, undo, presets |
| `crates/graft-render` | the GPU code for every node (`shaders/`), the renderer and its cache |
| `crates/graft-raw` | RAW files, through LibRaw |
| `crates/graft-lens` | lens corrections, from the lensfun database |
| `crates/graft-library` | the library, importing, thumbnails, `.graft` files |
| `crates/graft-export` | writing JPEG, PNG and TIFF |
| `crates/graft-display` | the screen's colour profile |
| `crates/graft-app` | the window; makes the `graft` program |

[docs/PRODUCT.md](docs/PRODUCT.md) says how everything behaves,
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) how it works inside, and
[docs/FILM.md](docs/FILM.md) explains the film model. The user guide is in [guide/](guide/src).

To release a version, set it in `Cargo.toml` and push a tag such as `v0.1.0`. GitHub builds the zip
and leaves a draft release to check and publish.

## Licence

© 2026 Andrei Golubev. Graft is free software under the [GNU General Public License 3.0](LICENSE).

It includes [LibRaw](https://www.libraw.org) (LGPL 2.1), the
[lensfun](https://lensfun.github.io) database (CC BY-SA 3.0) and
[IBM Plex](https://github.com/IBM/plex) (OFL 1.1).
[All licences](https://golubevcg.github.io/graft/licences.html).

The photos in [reference/photos](reference/photos/README.md), and images made from them, are not
covered by the GPL. All rights reserved.
