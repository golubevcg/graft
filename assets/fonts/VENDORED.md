# Vendored fonts

IBM Plex, © 2017 IBM Corp., SIL Open Font License 1.1 (`OFL.txt`). From IBM's repository,
`packages/plex-sans/fonts/complete/ttf/` and `packages/plex-mono/fonts/complete/ttf/` (fetched
2026-12-03). The app's interface uses them (registered with Slint in `crates/graft-app/ui/app.slint`:
Plex Sans for its text, Plex Mono for values and summaries); the renderer's Label node uses the
Regular ones (`crates/graft-render/src/text.rs`).

| File | SHA-256 |
|---|---|
| `IBMPlexSans-Regular.ttf` | `b47ebd72b5ce53b60f909033ff84d6fc12358cc147e2981f8c321ad3f36246b6` |
| `IBMPlexSans-Medium.ttf` | `a494d5a69fa094f7071a9ffbc98e86c85337d1a29f3fc1ff7c2e1c46161ddf27` |
| `IBMPlexSans-SemiBold.ttf` | `c51119b25f4a296da2b66edf3201b9aa1735091ed7efc1fca0313346f3851a4d` |
| `IBMPlexMono-Regular.ttf` | `7c6fbddca4b700be918f5f6183d9bd4464fa427fe435f0b480d77fe2bb8c5a43` |
| `IBMPlexMono-Medium.ttf` | `98fbd727aae340b236955879dabed4d991aac9e8e90b3b2a67ce4a59221cc97c` |
