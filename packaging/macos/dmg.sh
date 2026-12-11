#!/usr/bin/env bash
# Makes Graft.app and Graft-macOS.dmg (drag Graft onto Applications). Runs on a Mac:
#
#   packaging/macos/dmg.sh VERSION GRAFT_BINARY LICENCES_FOLDER OUT_FOLDER
#
# The app has an "ad hoc" signature: enough for Apple's processors to run it, not for macOS to
# trust it once downloaded. That takes a paid Apple developer account (codesign with its
# certificate, then notarytool).
set -euo pipefail
version=$1 binary=$2 licences=$3 out=$4
here=$(cd "$(dirname "$0")" && pwd)

stage=$(mktemp -d)
app=$stage/Graft.app/Contents
mkdir -p "$app/MacOS" "$app/Resources" "$out"
cp "$binary" "$app/MacOS/graft"
chmod +x "$app/MacOS/graft"
sed "s/@VERSION@/$version/" "$here/Info.plist" > "$app/Info.plist"
cp "$here/../../assets/icon/graft.icns" "$app/Resources/graft.icns"
cp -R "$licences" "$app/Resources/licences"
plutil -lint "$app/Info.plist"
codesign --force --sign - "$stage/Graft.app"
codesign --verify --strict "$stage/Graft.app"
ln -s /Applications "$stage/Applications"

# hdiutil now and then finds the new volume busy: try a few times.
for try in 1 2 3 4 5; do
  hdiutil create -volname Graft -srcfolder "$stage" -format UDZO -ov "$out/Graft-macOS.dmg" && break
  [ "$try" = 5 ] && exit 1
  sleep 5
done
rm -rf "$stage"
