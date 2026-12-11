# Vendored LibRaw

- Version: **0.22.3** (tag `0.22.3`, released 2026-10-26)
- Source: https://github.com/LibRaw/LibRaw/archive/refs/tags/0.22.3.tar.gz
- SHA-256 of that archive: `7edf96c5b70cff88980a02ab0fc8af125cb6a4a377985573c654439d9d02355c`
- Copied unchanged: `src/` (minus its Makefile), `libraw/`, `internal/`, `COPYRIGHT`,
  `LICENSE.CDDL`, `LICENSE.LGPL`.

LibRaw is dual-licensed, LGPL 2.1 or CDDL 1.0; Graft uses it under the **LGPL 2.1**, which can
be combined with Graft's own GPL 3.0 (the CDDL can't). No LibRaw file is changed (Graft's code is
in `../shim/` and `../src/`); changes to them would be published under the LGPL.

Built by `../build.rs` as a static library without optional dependencies (no zlib, libjpeg,
JPEG XL, RawSpeed or DNG SDK). So deflate-compressed (floating-point) DNGs, lossy DNGs and
JPEG-XL DNGs are not decoded yet.

To update: replace these directories with a newer release, update this file, and re-run
`cargo test -p graft-raw`.
