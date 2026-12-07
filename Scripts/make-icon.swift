// Draws the QSOLink app icon and writes a 1024px PNG.  swift Scripts/make-icon.swift out.png
import AppKit

let size: CGFloat = 1024
let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(size), pixelsHigh: Int(size), bitsPerSample: 8,
                           samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                           bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
let ctx = NSGraphicsContext.current!.cgContext

// Rounded tile on the standard macOS icon grid, with a soft drop shadow.
let tile = CGRect(x: 100, y: 100, width: 824, height: 824)
let shape = CGPath(roundedRect: tile, cornerWidth: 186, cornerHeight: 186, transform: nil)
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -12), blur: 28, color: NSColor.black.withAlphaComponent(0.35).cgColor)
ctx.addPath(shape)
ctx.setFillColor(NSColor(red: 0.07, green: 0.30, blue: 0.55, alpha: 1).cgColor)
ctx.fillPath()
ctx.restoreGState()

ctx.saveGState()
ctx.addPath(shape)
ctx.clip()
let colors = [NSColor(red: 0.16, green: 0.62, blue: 0.78, alpha: 1).cgColor,
              NSColor(red: 0.05, green: 0.22, blue: 0.48, alpha: 1).cgColor] as CFArray
let gradient = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colors, locations: [0, 1])!
ctx.drawLinearGradient(gradient, start: CGPoint(x: 512, y: 924), end: CGPoint(x: 512, y: 100), options: [])
ctx.restoreGState()

// Antenna mast with radio waves leaving both sides.
let white = NSColor.white.cgColor
ctx.setStrokeColor(white)
ctx.setFillColor(white)
ctx.setLineCap(.round)
ctx.setLineJoin(.round)
let apex = CGPoint(x: 512, y: 610)

ctx.setLineWidth(34)
ctx.move(to: CGPoint(x: 412, y: 262))
ctx.addLine(to: apex)
ctx.addLine(to: CGPoint(x: 612, y: 262))
ctx.strokePath()
ctx.setLineWidth(24)
ctx.move(to: CGPoint(x: 447, y: 384))
ctx.addLine(to: CGPoint(x: 577, y: 384))
ctx.strokePath()
ctx.fillEllipse(in: CGRect(x: apex.x - 44, y: apex.y - 44, width: 88, height: 88))

for (i, radius) in [130.0, 205.0, 280.0].enumerated() {
    ctx.setLineWidth(34)
    ctx.setAlpha(1 - CGFloat(i) * 0.22)
    let spread = CGFloat.pi * 0.24
    ctx.addArc(center: apex, radius: radius, startAngle: -spread, endAngle: spread, clockwise: false)
    ctx.strokePath()
    ctx.addArc(center: apex, radius: radius, startAngle: .pi - spread, endAngle: .pi + spread, clockwise: false)
    ctx.strokePath()
}

let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "icon.png"
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: out))
