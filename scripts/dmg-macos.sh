#!/bin/sh
# Packs target/dist/Foldarion.app, built and possibly notarized before, into a
# disk image next to it. Signs the image if $FOLDARION_SIGN_IDENTITY is set.
set -eu
cd "$(dirname "$0")/.."
dist="${CARGO_TARGET_DIR:-target}/dist"
app="$dist/Foldarion.app"
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
archs=$(lipo -archs "$app/Contents/MacOS/foldarion")
case "$archs" in *" "*) archs=universal ;; esac
output="$dist/Foldarion-$version-$archs.dmg"

stage=$(mktemp -d "$dist/.dmg.XXXXXX")
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/image"
ditto "$app" "$stage/image/Foldarion.app"
ln -s /Applications "$stage/image/Applications"
hdiutil create -quiet -volname Foldarion -fs HFS+ -format UDZO \
    -srcfolder "$stage/image" "$stage/Foldarion.dmg"
if [ -n "${FOLDARION_SIGN_IDENTITY:-}" ]; then
    codesign --timestamp --sign "$FOLDARION_SIGN_IDENTITY" "$stage/Foldarion.dmg"
    codesign --verify "$stage/Foldarion.dmg"
fi
hdiutil verify -quiet "$stage/Foldarion.dmg"
mv -f "$stage/Foldarion.dmg" "$output"
(cd "$dist" && shasum -a 256 "$(basename "$output")" > "$(basename "$output").sha256")
echo "Built $output"
