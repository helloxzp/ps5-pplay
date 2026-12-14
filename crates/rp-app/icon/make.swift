// Draws PPLAY's app icon and writes it as an .icns: a dark tile, a blue glow rising from
// below, and two play marks, one behind the other (the two P's).
//
//   swift crates/rp-app/icon/make.swift <out.icns>
import AppKit

func draw(_ px: Int) -> NSBitmapImageRep {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8,
                               samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                               colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let cg = NSGraphicsContext.current!.cgContext
    let s = CGFloat(px) / 1024
    cg.scaleBy(x: s, y: s)

    // macOS's grid: an 824-point tile on a 1024 canvas, a soft shadow under it.
    let tile = CGRect(x: 100, y: 100, width: 824, height: 824)
    let shape = CGPath(roundedRect: tile, cornerWidth: 185, cornerHeight: 185, transform: nil)
    cg.saveGState()
    cg.setShadow(offset: CGSize(width: 0, height: -6), blur: 16, color: NSColor.black.withAlphaComponent(0.25).cgColor)
    cg.addPath(shape)
    cg.setFillColor(NSColor(srgbRed: 0.012, green: 0.020, blue: 0.035, alpha: 1).cgColor)
    cg.fillPath()
    cg.restoreGState()

    cg.saveGState()
    cg.addPath(shape)
    cg.clip()
    let rgb = CGColorSpace(name: CGColorSpace.sRGB)!
    // The glow: blue from the bottom, as the library's backdrop.
    let glow = CGGradient(colorsSpace: rgb, colors: [
        NSColor(srgbRed: 0.05, green: 0.32, blue: 1.0, alpha: 0.95).cgColor,
        NSColor(srgbRed: 0.02, green: 0.12, blue: 0.45, alpha: 0.5).cgColor,
        NSColor(srgbRed: 0.01, green: 0.02, blue: 0.05, alpha: 0).cgColor,
    ] as CFArray, locations: [0, 0.45, 1])!
    cg.drawRadialGradient(glow, startCenter: CGPoint(x: 512, y: 40), startRadius: 0,
                          endCenter: CGPoint(x: 512, y: 40), endRadius: 760, options: [])
    // A faint sheen along the top edge.
    let sheen = CGGradient(colorsSpace: rgb, colors: [
        NSColor.white.withAlphaComponent(0.10).cgColor, NSColor.white.withAlphaComponent(0).cgColor,
    ] as CFArray, locations: [0, 1])!
    cg.drawLinearGradient(sheen, start: CGPoint(x: 512, y: 924), end: CGPoint(x: 512, y: 700), options: [])
    cg.restoreGState()

    // A play mark: a triangle with round corners, its centroid at `c`.
    func play(_ c: CGPoint, _ h: CGFloat) -> CGPath {
        let w = h * 0.92
        let a = CGPoint(x: c.x - w / 3, y: c.y + h / 2)
        let b = CGPoint(x: c.x - w / 3, y: c.y - h / 2)
        let d = CGPoint(x: c.x + w * 2 / 3, y: c.y)
        let p = CGMutablePath()
        let r = h * 0.11
        p.move(to: CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2))
        p.addArc(tangent1End: b, tangent2End: d, radius: r)
        p.addArc(tangent1End: d, tangent2End: a, radius: r)
        p.addArc(tangent1End: a, tangent2End: b, radius: r)
        p.closeSubpath()
        return p
    }
    // Behind: the blue one, a step to the left.
    cg.saveGState()
    cg.addPath(play(CGPoint(x: 400, y: 512), 340))
    cg.setFillColor(NSColor(srgbRed: 0.16, green: 0.45, blue: 1.0, alpha: 0.9).cgColor)
    cg.fillPath()
    cg.restoreGState()
    // In front: white, with a shadow onto the blue.
    cg.saveGState()
    cg.setShadow(offset: CGSize(width: -3, height: -4), blur: 16, color: NSColor.black.withAlphaComponent(0.28).cgColor)
    cg.addPath(play(CGPoint(x: 574, y: 512), 380))
    let white = CGGradient(colorsSpace: rgb, colors: [NSColor.white.cgColor, NSColor(white: 0.86, alpha: 1).cgColor] as CFArray, locations: [0, 1])!
    cg.clip()
    cg.drawLinearGradient(white, start: CGPoint(x: 512, y: 702), end: CGPoint(x: 512, y: 322), options: [])
    cg.restoreGState()

    NSGraphicsContext.restoreGraphicsState()
    return rep
}

let out = URL(fileURLWithPath: CommandLine.arguments[1])
let set = out.deletingPathExtension().appendingPathExtension("iconset")
try? FileManager.default.removeItem(at: set)
try FileManager.default.createDirectory(at: set, withIntermediateDirectories: true)
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let name = scale == 1 ? "icon_\(size)x\(size).png" : "icon_\(size)x\(size)@2x.png"
        try draw(size * scale).representation(using: .png, properties: [:])!.write(to: set.appendingPathComponent(name))
    }
}
let p = Process()
p.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
p.arguments = ["-c", "icns", set.path, "-o", out.path]
try p.run()
p.waitUntilExit()
exit(p.terminationStatus)
