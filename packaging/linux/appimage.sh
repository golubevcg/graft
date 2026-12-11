#!/usr/bin/env bash
# Makes Graft-Linux-x86_64.AppImage: one file with Graft in it. Runs on Linux:
#
#   packaging/linux/appimage.sh VERSION GRAFT_BINARY LICENCES_FOLDER OUT_FOLDER
#
# Graft's own needs (a Vulkan driver, fontconfig, X11 or Wayland) come from the system, as they
# do on any Linux desktop. Build the binary on the oldest Ubuntu around: it runs on systems as
# new as that one or newer.
set -euo pipefail
version=$1 binary=$2 licences=$3 out=$4
here=$(cd "$(dirname "$0")" && pwd)
icons=$here/../../assets/icon

work=$(mktemp -d)
fetch() { # name, SHA-256, URL
  curl -sSfL -o "$work/$1" "$3"
  echo "$2  $work/$1" | sha256sum -c -
}
fetch appimagetool ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 \
  https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage
fetch runtime 2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d \
  https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
chmod +x "$work/appimagetool"

dir=$work/Graft.AppDir
install -Dm755 "$binary" "$dir/usr/bin/graft"
install -Dm644 "$here/graft.desktop" "$dir/usr/share/applications/graft.desktop"
install -Dm644 "$icons/graft-icon.svg" "$dir/usr/share/icons/hicolor/scalable/apps/graft.svg"
install -Dm644 "$icons/png/graft-256.png" "$dir/usr/share/icons/hicolor/256x256/apps/graft.png"
mkdir -p "$dir/usr/share/doc" "$out"
cp -R "$licences" "$dir/usr/share/doc/graft"
ln -s usr/share/applications/graft.desktop "$dir/graft.desktop"
ln -s usr/share/icons/hicolor/256x256/apps/graft.png "$dir/graft.png"
ln -s graft.png "$dir/.DirIcon"
ln -s usr/bin/graft "$dir/AppRun"

# --appimage-extract-and-run: build machines have no FUSE to mount the tool with.
ARCH=x86_64 VERSION=$version "$work/appimagetool" --appimage-extract-and-run --no-appstream \
  --runtime-file "$work/runtime" "$dir" "$out/Graft-Linux-x86_64.AppImage"
rm -rf "$work"
