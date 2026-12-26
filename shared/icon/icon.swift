// Draws mac/Resources/AppIcon.icns: flat shapes, palette PNGs from the app's own encoder.
// build.sh runs it when the icon is missing.
import AppKit

@main
enum Icon {
    static func main() throws {
        // Type code and pixel size: 16, 32, 128, 256 and 512 pt, at 1x where macOS uses it and at 2x for Retina.
        let entries: [(String, Int)] = [
            ("ic11", 32), ("ic12", 64), ("ic07", 128), ("ic13", 256), ("ic08", 256), ("ic14", 512), ("ic09", 512), ("ic10", 1024),
        ]
        var body = Data()
        for (type, px) in entries {
            let png = draw(px).encode(.png, quality: 90)!
            body += Data(type.utf8) + bigEndian(png.count + 8) + png
        }
        try (Data("icns".utf8) + bigEndian(body.count + 8) + body).write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
    }

    static func bigEndian(_ n: Int) -> Data { withUnsafeBytes(of: UInt32(n).bigEndian) { Data($0) } }

    static func draw(_ px: Int) -> Pixels {
        let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: px * 4, bitsPerPixel: 32)!
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
        let scale = NSAffineTransform()
        scale.scale(by: CGFloat(px) / 256)
        scale.concat()
        let tile = NSBezierPath(roundedRect: NSRect(x: 25, y: 25, width: 206, height: 206), xRadius: 46, yRadius: 46)
        NSColor(deviceRed: 0.07, green: 0.50, blue: 0.48, alpha: 1).setFill()
        tile.fill()
        NSColor.white.setFill()
        NSBezierPath(ovalIn: NSRect(x: 150, y: 146, width: 36, height: 36)).fill()
        let hill = NSBezierPath()
        hill.move(to: NSPoint(x: 62, y: 74))
        hill.line(to: NSPoint(x: 112, y: 154))
        hill.line(to: NSPoint(x: 141, y: 108))
        hill.line(to: NSPoint(x: 155, y: 128))
        hill.line(to: NSPoint(x: 194, y: 74))
        hill.close()
        hill.fill()

        // The bitmap is premultiplied; the encoder wants straight alpha.
        var data = [UInt8](UnsafeBufferPointer(start: rep.bitmapData!, count: px * px * 4))
        for i in stride(from: 0, to: data.count, by: 4) where data[i + 3] != 0 {
            let a = Int(data[i + 3])
            for c in i..<i + 3 { data[c] = UInt8(min(255, Int(data[c]) * 255 / a)) }
        }
        return Pixels(width: px, height: px, data: data, icc: Data())
    }
}
