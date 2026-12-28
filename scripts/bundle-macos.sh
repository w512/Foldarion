#!/bin/sh
# Builds target/dist/Foldarion.app.
#   scripts/bundle-macos.sh              for this Mac's processor
#   scripts/bundle-macos.sh --universal  for Apple Silicon and Intel
# The app is signed ad hoc: it runs on the Mac that built it, but a copy
# downloaded on another Mac has to be allowed in System Settings first.
set -eu
cd "$(dirname "$0")/.."

# What the Metal shaders of GPUI need.
export MACOSX_DEPLOYMENT_TARGET=12.0
target_dir=${CARGO_TARGET_DIR:-target}
app="$target_dir/dist/Foldarion.app"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)

case "${1:-}" in
"")
    cargo build --release --locked
    set -- "$target_dir/release/foldarion"
    ;;
--universal)
    # Both need: rustup target add aarch64-apple-darwin x86_64-apple-darwin
    cargo build --release --locked \
        --target aarch64-apple-darwin --target x86_64-apple-darwin
    set -- "$target_dir/aarch64-apple-darwin/release/foldarion" \
        "$target_dir/x86_64-apple-darwin/release/foldarion"
    ;;
*)
    echo "usage: $0 [--universal]" >&2
    exit 2
    ;;
esac

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create "$@" -output "$app/Contents/MacOS/foldarion"
cp assets/icon/icon.icns "$app/Contents/Resources/"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Foldarion</string>
    <key>CFBundleDisplayName</key><string>Foldarion</string>
    <key>CFBundleIdentifier</key><string>app.foldarion</string>
    <key>CFBundleExecutable</key><string>foldarion</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSAppleEventsUsageDescription</key>
    <string>Foldarion asks Finder to move the items you delete to the Trash.</string>
    <key>NSDesktopFolderUsageDescription</key>
    <string>Foldarion measures the size of the files in this folder.</string>
    <key>NSDocumentsFolderUsageDescription</key>
    <string>Foldarion measures the size of the files in this folder.</string>
    <key>NSDownloadsFolderUsageDescription</key>
    <string>Foldarion measures the size of the files in this folder.</string>
    <key>NSRemovableVolumesUsageDescription</key>
    <string>Foldarion measures the size of the files on this disk.</string>
    <key>NSNetworkVolumesUsageDescription</key>
    <string>Foldarion measures the size of the files on this disk.</string>
</dict>
</plist>
PLIST
plutil -lint -s "$app/Contents/Info.plist"
codesign --force --sign - "$app"
echo "Built $app"
