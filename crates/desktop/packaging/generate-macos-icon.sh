#!/bin/sh
set -eu

crate_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
source_image="$crate_dir/assets/superior-teams-v2-1024.png"
work_dir=$(mktemp -d "${TMPDIR:-/tmp}/superior-teams-appicon.XXXXXX")
trap 'rm -rf "$work_dir"' EXIT HUP INT TERM

master="$work_dir/master.png"
iconset="$work_dir/icon.iconset"
roundtrip="$work_dir/roundtrip.iconset"
mkdir -p "$iconset"

# Keep the artwork's original 1024 px geometry and give it a full-bleed,
# opaque background. macOS Tahoe otherwise auto-segments this transparent
# foreground-only bitmap and scales the mark down inside a generated tile.
swift - "$source_image" "$master" <<'SWIFT'
import AppKit
import Foundation
import ImageIO

let sourcePath = URL(fileURLWithPath: CommandLine.arguments[1])
let outputPath = URL(fileURLWithPath: CommandLine.arguments[2])
guard let sourceData = CGImageSourceCreateWithURL(sourcePath as CFURL, nil),
      let sourcePixels = CGImageSourceCreateImageAtIndex(sourceData, 0, nil),
      sourcePixels.width == 1024, sourcePixels.height == 1024 else {
    fatalError("Expected a 1024x1024 source image")
}
let source = NSImage(cgImage: sourcePixels, size: NSSize(width: 1024, height: 1024))
guard let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 1024, pixelsHigh: 1024,
                                    bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                                    isPlanar: false, colorSpaceName: .deviceRGB,
                                    bytesPerRow: 0, bitsPerPixel: 0),
      let context = NSGraphicsContext(bitmapImageRep: bitmap) else {
    fatalError("Could not create an AppKit bitmap context")
}

NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = context
context.imageInterpolation = .high
NSColor(srgbRed: 0.90, green: 0.90, blue: 0.90, alpha: 1).setFill()
NSRect(x: 0, y: 0, width: 1024, height: 1024).fill()
source.draw(in: NSRect(x: 0, y: 0, width: 1024, height: 1024), from: .zero,
            operation: .sourceOver, fraction: 1)
context.flushGraphics()
NSGraphicsContext.restoreGraphicsState()

for point in [(0, 0), (1023, 0), (0, 1023), (1023, 1023)] {
    guard let color = bitmap.colorAt(x: point.0, y: point.1)?.usingColorSpace(.deviceRGB),
          color.alphaComponent > 0.999 else {
        fatalError("The macOS icon master must be fully opaque")
    }
}
guard let png = bitmap.representation(using: .png, properties: [:]) else {
    fatalError("Could not encode the macOS icon master")
}
try png.write(to: outputPath)
SWIFT

while IFS=' ' read -r name size; do
    sips -z "$size" "$size" "$master" --out "$iconset/$name.png" >/dev/null
done <<'SIZES'
icon_16x16 16
icon_16x16@2x 32
icon_32x32 32
icon_32x32@2x 64
icon_128x128 128
icon_128x128@2x 256
icon_256x256 256
icon_256x256@2x 512
icon_512x512 512
icon_512x512@2x 1024
SIZES

iconutil -c icns "$iconset" -o "$work_dir/icon.icns"
iconutil -c iconset "$work_dir/icon.icns" -o "$roundtrip"

python3 - "$master" "$iconset" "$roundtrip" "$work_dir/icon.icns" <<'PY'
import struct
import sys
from pathlib import Path

master, generated, roundtrip, icns = map(Path, sys.argv[1:])
expected = {
    "icon_16x16.png": 16,
    "icon_16x16@2x.png": 32,
    "icon_32x32.png": 32,
    "icon_32x32@2x.png": 64,
    "icon_128x128.png": 128,
    "icon_128x128@2x.png": 256,
    "icon_256x256.png": 256,
    "icon_256x256@2x.png": 512,
    "icon_512x512.png": 512,
    "icon_512x512@2x.png": 1024,
}

def png_size(path):
    data = path.read_bytes()[:24]
    if data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise SystemExit(f"invalid PNG header: {path}")
    return struct.unpack(">II", data[16:24])

if png_size(master) != (1024, 1024):
    raise SystemExit(f"expected 1024x1024 flattened master: {master}")

for directory in (generated, roundtrip):
    found = {path.name for path in directory.glob("*.png")}
    if found != set(expected):
        raise SystemExit(f"unexpected iconset contents in {directory}: {sorted(found)}")
    for name, size in expected.items():
        if png_size(directory / name) != (size, size):
            raise SystemExit(f"wrong dimensions for {directory / name}")

header = icns.read_bytes()[:8]
if header[:4] != b"icns" or struct.unpack(">I", header[4:8])[0] != icns.stat().st_size:
    raise SystemExit(f"invalid ICNS container: {icns}")

print("Validated opaque ICNS with 10 representations from 16px through 1024px")
PY

cp "$work_dir/icon.icns" "$crate_dir/assets/icon.icns"
sips -z 256 256 "$source_image" --out "$crate_dir/assets/icon-256.png" >/dev/null
