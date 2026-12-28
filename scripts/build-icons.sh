#!/bin/sh
# Rebuilds assets/icon/icon.png, icon.icns and icon.ico from icon.svg. Needs macOS with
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
for size in 16 24 32 48 64 256; do
    set -- "$@" "$size" "$tmp/ico_$size.png"
done
swift "$tmp/render.swift" assets/icon/icon.svg "$@"
iconutil -c icns "$tmp/icon.iconset" -o assets/icon/icon.icns

# An .ico is a small table followed by the pictures, which may be PNG files.
python3 - "$tmp" assets/icon/icon.ico <<'PYTHON'
import struct, sys
folder, out = sys.argv[1:]
sizes = [16, 24, 32, 48, 64, 256]
pictures = [open(f"{folder}/ico_{n}.png", "rb").read() for n in sizes]
table = struct.pack("<HHH", 0, 1, len(sizes))
offset = 6 + 16 * len(sizes)
for n, picture in zip(sizes, pictures):
    # A side of 256 is written as 0.
    table += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(picture), offset)
    offset += len(picture)
open(out, "wb").write(table + b"".join(pictures))
PYTHON
