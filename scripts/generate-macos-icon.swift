#!/usr/bin/env swift
import AppKit
import Foundation

// icon.svg is the unmodified default SVG from ../voboost-logo.
// Match Voyemu's prepared static macOS icon: one padded, rounded light tile.
// Do not apply another mask to this finished raster in AppKit or packaging.
let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
let icons = root.appendingPathComponent("src-tauri/icons")
let source = icons.appendingPathComponent("icon.svg")
// Replace only the SVG preview backdrop with the native tile; preserve all logo paths.
let svg = try String(contentsOf: source, encoding: .utf8).replacingOccurrences(
    of: "<path fill-opacity=\".1\" d=\"M0 0h10000v10000H0z\"/>", with: "")
guard let logo = NSImage(data: Data(svg.utf8)), logo.isValid else {
    fatalError("Official Voboost SVG cannot be decoded")
}
func render(_ size: Int) throws -> Data {
    let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    let context = NSGraphicsContext(bitmapImageRep: bitmap)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = context
    context.imageInterpolation = .high
    context.cgContext.scaleBy(x: CGFloat(size) / 1024, y: CGFloat(size) / 1024)
    let tile = NSRect(x: 96, y: 96, width: 832, height: 832)
    let shape = NSBezierPath(roundedRect: tile, xRadius: 185, yRadius: 185)
    let shadow = NSShadow()
    shadow.shadowColor = NSColor.black.withAlphaComponent(0.24)
    shadow.shadowBlurRadius = 16
    shadow.shadowOffset = NSSize(width: 0, height: -8)
    shadow.set()
    NSColor.white.setFill()
    shape.fill()
    NSShadow().set()
    shape.addClip()
    NSGradient(starting: .white, ending: NSColor(white: 0.96, alpha: 1))!.draw(in: tile, angle: -90)
    logo.draw(in: tile, from: .zero, operation: .sourceOver, fraction: 1)
    NSGraphicsContext.restoreGraphicsState()
    return bitmap.representation(using: .png, properties: [:])!
}
let png = try render(1024)
try png.write(to: icons.appendingPathComponent("macos-icon.png"))
// AppKit scales the single 1024-pixel representation for smaller icon sizes.
func length(_ value: Int) -> Data {
    var value = UInt32(value).bigEndian
    return Data(bytes: &value, count: 4)
}
var icns = Data("icns".utf8)
icns.append(length(png.count + 16))
icns.append(Data("ic10".utf8))
icns.append(length(png.count + 8))
icns.append(png)
try icns.write(to: icons.appendingPathComponent("icon.icns"))
