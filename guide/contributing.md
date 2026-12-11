# Build and contribute

The source is at [github.com/golubevcg/graft](https://github.com/golubevcg/graft).

## Build it

You need:

- [Rust](https://rustup.rs) 1.95 or newer.
- A C++ compiler, for LibRaw. On Windows that's
  [Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/) with "Desktop development
  with C++". On macOS, Xcode's command-line tools (`xcode-select --install`).
- On Linux, fontconfig too. On Ubuntu and Debian:
  `sudo apt install build-essential pkg-config libfontconfig1-dev`.

```
git clone https://github.com/golubevcg/graft
cd graft
cargo run --release -p graft-app
```

The first build takes a few minutes. Add paths to photos or folders after `--` to open them, and see
`-- --help` for the rest.

## Test it

```
cargo fmt --check
cargo clippy --workspace --all-targets
cargo test --workspace
```

Many tests render on the graphics card and compare the result with a stored picture. They skip
themselves on a PC without one. The RAW tests need about 200 MB of sample files, which
`python tools/fetch-raw-samples.py` downloads.

## How it's put together

| Crate | Holds |
|---|---|
| `graft-core` | nodes and their settings, the graph, undo, presets |
| `graft-render` | the GPU code for every node, and the renderer |
| `graft-raw` | RAW files, through LibRaw |
| `graft-lens` | lens corrections |
| `graft-library` | the library, importing, thumbnails, `.graft` files |
| `graft-export` | writing JPEG, PNG and TIFF |
| `graft-display` | the screen's colour profile |
| `graft-app` | the window |

The design is written down in the repository. Start with these:

- [PRODUCT.md](https://github.com/golubevcg/graft/blob/main/docs/PRODUCT.md): how everything behaves.
- [ARCHITECTURE.md](https://github.com/golubevcg/graft/blob/main/docs/ARCHITECTURE.md): how it works inside.
- [UI_SPEC.md](https://github.com/golubevcg/graft/blob/main/docs/UI_SPEC.md): sizes and colours.
- [FILM.md](https://github.com/golubevcg/graft/blob/main/docs/FILM.md): the film model.

## This guide

The guide and the website are in `guide/`, made with [VitePress](https://vitepress.dev). You need
[Node.js](https://nodejs.org). In `guide/`, run `npm install` once, then `npm run dev` to read it as you
write. Every page has an **Edit this page on GitHub** link at the bottom.

## Contributing

Bug reports are very welcome. For a problem with one photo, the file itself helps most, if you can
share it.

For code, please open an issue before anything large. Keep to three rules: an original photo is never
written to, every node has a golden-image test, and the window stays quiet. Contributions are under the
GPL 3.0, like the rest.
