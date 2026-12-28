#!/bin/sh
# Builds target/dist/Foldarion.app.
#   scripts/package-macos.sh              for this Mac's processor
#   scripts/package-macos.sh --universal  for Apple Silicon and Intel
# $FOLDARION_SIGN_IDENTITY is the fingerprint of a "Developer ID Application"
# certificate to sign with. Without it the app is signed ad hoc: it runs on the
# Mac that built it, but a copy downloaded on another Mac has to be allowed in
# System Settings first. For a build to give away see RELEASING.md.
set -eu
cd "$(dirname "$0")/.."

# What the Metal shaders of GPUI need.
export MACOSX_DEPLOYMENT_TARGET=12.0
target_dir=${CARGO_TARGET_DIR:-target}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
build=$(cat build-number)
test -n "$version" && test "$build" -gt 0 || exit 1

case "${1:-}" in
"")
    cargo build --release --locked
    set -- "$target_dir/release/foldarion"
    ;;
--universal)
    # Both need: rustup target add aarch64-apple-darwin x86_64-apple-darwin
    # Panics name source files. The folders of whoever builds the app stay out.
    cargo_home=${CARGO_HOME:-$HOME/.cargo}
    export RUSTFLAGS="--remap-path-prefix=$HOME=/home --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$PWD=/foldarion"
    export CFLAGS="-ffile-prefix-map=$HOME=/home"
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

# Assembled from scratch, so nothing of an earlier signature or ticket stays.
mkdir -p "$target_dir/dist"
stage=$(mktemp -d "$target_dir/dist/.package.XXXXXX")
trap 'rm -rf "$stage"' EXIT
bundle="$stage/Foldarion.app"
framework="$bundle/Contents/Frameworks/Sparkle.framework"
sparkle=$(./scripts/sparkle-macos.sh)
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources" "$bundle/Contents/Frameworks"
ditto "$sparkle/Sparkle.framework" "$framework"
lipo -create "$@" -output "$bundle/Contents/MacOS/foldarion"
cp assets/icon/icon.icns LICENSE THIRD-PARTY-LICENSES.txt "$bundle/Contents/Resources/"

cat > "$bundle/Contents/Info.plist" <<PLIST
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
    <key>CFBundleVersion</key><string>$build</string>
    <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSHumanReadableCopyright</key><string>Copyright © 2026 Nick Blokhin</string>
    <key>SUFeedURL</key>
    <string>https://github.com/w512/Foldarion/releases/latest/download/appcast.xml</string>
    <key>SUPublicEDKey</key><string>4GvAQWouNdaXj3MOnFI6bp3K9JFlm4ddByMsrT3lS8A=</string>
    <key>SUVerifyUpdateBeforeExtraction</key><true/>
    <key>SURequireSignedFeed</key><true/>
    <key>SURequireFeedBundleIdentifier</key><true/>
    <key>SUAllowsAutomaticUpdates</key><false/>
    <key>SUEnableAutomaticChecks</key><false/>
    <key>SUScheduledCheckInterval</key><integer>86400</integer>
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
plutil -lint -s "$bundle/Contents/Info.plist"
if [ -n "${FOLDARION_SIGN_IDENTITY:-}" ]; then
    # Sparkle comes with an ad hoc signature. Its helpers have to be of the same
    # team as the app, signed from the inside out.
    for item in "$framework"/Versions/B/XPCServices/*.xpc "$framework/Versions/B/Autoupdate" \
        "$framework/Versions/B/Updater.app" "$framework"; do
        codesign --force --options runtime --timestamp --preserve-metadata=entitlements \
            --sign "$FOLDARION_SIGN_IDENTITY" "$item"
    done
    # Apple only notarizes apps with the hardened runtime and a timestamp.
    codesign --force --options runtime --timestamp \
        --entitlements scripts/entitlements.plist \
        --sign "$FOLDARION_SIGN_IDENTITY" "$bundle"
else
    codesign --force --sign - "$bundle"
fi
codesign --verify --deep --strict "$bundle"
app="$target_dir/dist/Foldarion.app"
rm -rf "$app"
mv "$bundle" "$app"
echo "Built $app"
