<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/icon/graft-lockup-dark-bg.svg">
  <img alt="Graft" src="assets/icon/graft-lockup-light-bg.svg" height="72">
</picture>

**Branch the edit. Keep every idea.** Graft is a free photo editor where each step is a node in a short
list that runs from top to bottom. Start a branch partway down to try another look, without losing the
one you have. The photo fills the window, and the nodes sit quietly beside it.

**[Guide](https://golubevcg.github.io/graft/)** · **[Download](https://github.com/golubevcg/graft/releases/latest)** · **[Report a problem](https://github.com/golubevcg/graft/issues)**

![Graft with a photo of dunes open and its nodes on the right](guide/images/hero.webp)

## Try another look

Point at a node and click its fork button. The branch gets a copy of every node below it: change a few,
keep the rest. Then flip between the two with a **Switch**, or **Blend** them. Drag the second input
of either to another node to compare with that instead.

![The dunes in black and white: a branch with Black & White and Film beside the main column, joined again by a Switch](guide/images/branches.webp)

## What else it does

- **Every step stays open.** Change the first node after the tenth, switch one off, or look at the
  photo halfway through.
- **Your photos are never changed.** Each edit is saved in a small file next to its photo.
- **RAW and JPEG.** RAW files from most cameras (through LibRaw), with lens corrections and
  highlight recovery. Also JPEG, PNG, TIFF and WebP.
- **Film.** One node that exposes, develops and prints a film stock, with grain and halation.
- **Presets** you can preview by pointing at them, then open and change.
- **Masks** you paint, draw or pick by brightness or colour, and share between nodes.
- **Two photos compared**, one after the other or side by side, zoomed and moved together.
- **A histogram in colour**, with the clipped highlights and shadows marked on the photo.
- **A loupe** to drag over the photo, and before and after side by side. <kbd>F</kbd> fills the screen
  with the photo.
- **Folders, groups, stars and flags** to sort your photos.
- **Export** to JPEG, PNG or 16-bit TIFF, one photo or a whole folder.

Everything runs on the graphics card, so the photo follows the sliders.

## Get it

| | Download |
|---|---|
| **Windows** 10 or 11 | [Installer](https://github.com/golubevcg/graft/releases/latest/download/Graft-Windows-setup.exe) · [zip](https://github.com/golubevcg/graft/releases/latest/download/Graft-Windows.zip) |
| **macOS** 11 or newer, *experimental* | [Disk image](https://github.com/golubevcg/graft/releases/latest/download/Graft-macOS.dmg) |
| **Linux** (x86_64), *experimental* | [AppImage](https://github.com/golubevcg/graft/releases/latest/download/Graft-Linux-x86_64.AppImage) |

You need a graphics card with Vulkan, DirectX 12 or Metal. The first time, your system may warn that it
doesn't know the program: [what to do](https://golubevcg.github.io/graft/install.html).

Graft is made and used on Windows. The macOS and Linux versions are new and nobody has used them for
real yet, so please [say how it went](https://github.com/golubevcg/graft/issues).

Then drop some photos on the window and follow
[Your first edit](https://golubevcg.github.io/graft/first-edit.html).

## Build it

You need [Rust](https://rustup.rs) 1.95 or newer and a C++ compiler: on Windows, Visual Studio Build
Tools with "Desktop development with C++"; on macOS, Xcode's command-line tools; on Linux,
`build-essential pkg-config libfontconfig1-dev`.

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
[docs/FILM.md](docs/FILM.md) explains the film model. The guide and website are in [guide/](guide)
([VitePress](https://vitepress.dev): `npm install`, then `npm run dev` there).

To release a version, set it in `Cargo.toml`, build once (that updates `Cargo.lock`), say what's new in
[packaging/release-notes.md](packaging/release-notes.md), and push a tag such as `v0.2.0`. GitHub
builds all the downloads (`packaging/`) and leaves a draft release to try and publish.

## Licence

© 2026 Andrei Golubev. Graft is free software under the [GNU General Public License 3.0](LICENSE).

It includes [LibRaw](https://www.libraw.org) (LGPL 2.1), the
[lensfun](https://lensfun.github.io) database (CC BY-SA 3.0) and
[IBM Plex](https://github.com/IBM/plex) (OFL 1.1).
[All licences](https://golubevcg.github.io/graft/licences.html).

The photos in [reference/photos](reference/photos/README.md), and images made from them, are not
covered by the GPL. All rights reserved.
