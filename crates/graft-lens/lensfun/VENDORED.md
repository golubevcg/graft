# Vendored lensfun database

- Source: the `data/db/` directory of https://github.com/lensfun/lensfun, branch `master`,
  commit `37238fcef563196fb798f6151cb9023968b26c40` (database timestamp 1577948414, format
  version 2), downloaded 2026-11-30 as
  https://github.com/lensfun/lensfun/archive/refs/heads/master.tar.gz
  (SHA-256 of that archive: `362e216222b968ed8c1170f34a29f8099e60449e534dbfd342795a24831fba3e`).
- Copied unchanged: every `*.xml` file and `lensfun-database.dtd`.
- 1,059 cameras and 1,580 lenses.

**Licence.** The lensfun *database* is licensed under the Creative Commons
Attribution-ShareAlike 3.0 licence (`LICENSE-CC-BY-SA-3.0.txt`, from lensfun's `docs/`).
Graft distributes it unchanged, embedded in the application, and credits the lensfun project
and its contributors. Changes to these files must be shared under the same licence.

Graft does **not** use lensfun's library code (LGPL). The correction models (ptlens, poly3,
poly5, linear and poly3 colour fringes, PA vignetting) and their coordinate conventions are
implemented from lensfun's documentation in `../src/`.

To update: replace the XML files and the DTD with a newer copy of `data/db/`, update this file
and run `cargo test -p graft-lens`.
