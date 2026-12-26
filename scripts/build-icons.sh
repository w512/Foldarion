#!/bin/sh
# Rebuilds assets/icon/icon.png and icon.icns from icon.svg. Needs macOS with
# the Xcode command line tools; run it only after changing the drawing.
set -eu
cd "$(dirname "$0")/.."

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/icon.iconset"

cat > "$tmp/render.swift" <<'SWIFT'
// Usage: render <svg> (<size> <png>)...
import AppKit
let args = CommandLine.arguments
let image = NSImage(contentsOfFile: args[1])!
for i in stride(from: 2, to: args.count, by: 2) {
    let n = Int(args[i])!
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: n, pixelsHigh: n, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSGraphicsContext.current!.imageInterpolation = .high
    image.draw(in: NSRect(x: 0, y: 0, width: n, height: n))
    NSGraphicsContext.current!.flushGraphics()
    let png = rep.representation(using: .png, properties: [:])!
    try! png.write(to: URL(fileURLWithPath: args[i + 1]))
}
SWIFT

set -- 256 assets/icon/icon.png
for size in 16 32 128 256 512; do
    set -- "$@" "$size" "$tmp/icon.iconset/icon_${size}x${size}.png" \
        "$((size * 2))" "$tmp/icon.iconset/icon_${size}x${size}@2x.png"
done
swift "$tmp/render.swift" assets/icon/icon.svg "$@"
iconutil -c icns "$tmp/icon.iconset" -o assets/icon/icon.icns
