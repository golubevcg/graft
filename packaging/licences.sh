#!/usr/bin/env bash
# Gathers every licence Graft has to come with into a folder:
#
#   packaging/licences.sh CARGO_ABOUT OUT_FOLDER
set -euo pipefail
about=$1 out=$2
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$out"
cp "$root/LICENSE" "$out/Graft-GPL-3.0.txt"
cp "$root/crates/graft-raw/libraw/LICENSE.LGPL" "$out/LibRaw-LGPL-2.1.txt"
cp "$root/crates/graft-raw/libraw/COPYRIGHT" "$out/LibRaw-COPYRIGHT.txt"
cp "$root/crates/graft-lens/lensfun/LICENSE-CC-BY-SA-3.0.txt" "$out/lensfun-database-CC-BY-SA-3.0.txt"
cp "$root/assets/fonts/OFL.txt" "$out/IBM-Plex-OFL-1.1.txt"
"$about" generate --locked -c "$root/packaging/about.toml" -m "$root/crates/graft-app/Cargo.toml" \
  -o "$out/third-party-licences.html" "$root/packaging/licences.hbs"
