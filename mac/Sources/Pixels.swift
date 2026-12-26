import Accelerate
import Foundation
import ImageIO

/// Straight-alpha RGBA8 pixels, tightly packed, already upright.
struct Pixels {
    var width: Int
    var height: Int
    var data: [UInt8]
    /// Empty means sRGB.
    var icc: Data

    var hasAlpha: Bool {
        data.withUnsafeBytes { raw in
            raw.bindMemory(to: UInt32.self).contains { $0 >> 24 != 255 }
        }
    }

    static func decode(_ source: CGImageSource, file: Data, format: Format?, orientation: Int) -> Pixels? {
        guard let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { return nil }
        var space = image.colorSpace ?? CGColorSpace(name: CGColorSpace.sRGB)!
        // CMYK, gray, indexed, HDR... become sRGB. Plain RGB spaces (P3, Adobe RGB) are kept as is.
        if space.model != .rgb || CGColorSpaceUsesExtendedRange(space) || CGColorSpaceUsesITUR_2100TF(space) || space.copyICCData() == nil {
            space = CGColorSpace(name: CGColorSpace.sRGB)!
        }
        let icc = space.name == CGColorSpace.sRGB ? Data() : space.copyICCData()! as Data

        var pixels: Pixels
        if format == .webp {
            // ImageIO premultiplies WebP, which loses color under transparency.
            var w: UInt32 = 0, h: UInt32 = 0
            guard let raw = take(file.withCore { ic_decode_webp($0, $1, &w, &h) }) else { return nil }
            pixels = Pixels(width: Int(w), height: Int(h), data: [UInt8](raw), icc: icc)
        } else {
            guard var target = vImage_CGImageFormat(
                bitsPerComponent: 8, bitsPerPixel: 32, colorSpace: space,
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue)
            ) else { return nil }
            let w = image.width, h = image.height
            pixels = Pixels(width: w, height: h, data: [UInt8](repeating: 0, count: w * h * 4), icc: icc)
            let error = pixels.withBuffer { vImageBuffer_InitWithCGImage(&$0, &target, nil, image, vImage_Flags(kvImageNoAllocate)) }
            guard error == kvImageNoError else { return nil }
        }
        return pixels.upright(from: orientation)
    }

    /// Applies an EXIF orientation (1...8): mirrored first, then turned clockwise.
    private func upright(from orientation: Int) -> Pixels {
        let steps: [Int: (mirror: Mirror, turns: Int)] = [
            2: (.horizontal, 0), 3: (.none, 2), 4: (.vertical, 0), 5: (.vertical, 1), 6: (.none, 1), 7: (.horizontal, 1), 8: (.none, 3),
        ]
        guard let (mirror, turns) = steps[orientation] else { return self }
        var out = self
        if mirror != .none {
            out.withBuffer { _ = (mirror == .horizontal ? vImageHorizontalReflect_ARGB8888 : vImageVerticalReflect_ARGB8888)(&$0, &$0, 0) }
        }
        guard turns > 0 else { return out }
        let swaps = turns != 2
        var turned = Pixels(width: swaps ? height : width, height: swaps ? width : height, data: [UInt8](repeating: 0, count: data.count), icc: icc)
        out.withBuffer { src in
            // vImage counts quarter turns counterclockwise.
            turned.withBuffer { _ = vImageRotate90_ARGB8888(&src, &$0, UInt8(4 - turns), [0, 0, 0, 0], 0) }
        }
        return turned
    }

    private enum Mirror { case none, horizontal, vertical }

    private mutating func withBuffer<T>(_ body: (inout vImage_Buffer) -> T) -> T {
        let (w, h) = (width, height)
        return data.withUnsafeMutableBytes {
            var buffer = vImage_Buffer(data: $0.baseAddress, height: UInt(h), width: UInt(w), rowBytes: w * 4)
            return body(&buffer)
        }
    }

    /// Scales so the long edge is `edge`.
    func resized(longEdge edge: Int) -> Pixels? {
        let scale = Double(edge) / Double(max(width, height))
        let w = max(1, Int((Double(width) * scale).rounded())), h = max(1, Int((Double(height) * scale).rounded()))
        let alpha = hasAlpha
        var input = self
        var out = Pixels(width: w, height: h, data: [UInt8](repeating: 0, count: w * h * 4), icc: icc)
        let error = input.withBuffer { src in
            out.withBuffer { dst in
                // Premultiplied while scaling, so transparent pixels don't bleed into edges.
                if alpha { vImagePremultiplyData_RGBA8888(&src, &src, 0) }
                let e = vImageScale_ARGB8888(&src, &dst, nil, vImage_Flags(kvImageHighQualityResampling))
                if alpha { vImageUnpremultiplyData_RGBA8888(&dst, &dst, 0) }
                return e
            }
        }
        return error == kvImageNoError ? out : nil
    }

    /// Blends transparency onto white, for JPG.
    func onWhite() -> Pixels {
        var out = self
        out.withBuffer { _ = vImageFlatten_RGBA8888(&$0, &$0, [255, 255, 255, 255], false, 0) }
        return out
    }

    /// `quality` nil = lossless (PNG and WebP only).
    func encode(_ format: Format, quality: Int?) -> Data? {
        let q = Int32(quality ?? -1)
        let image = format == .jpg && hasAlpha ? onWhite() : self
        return image.data.withUnsafeBufferPointer { px in
            image.icc.withCore { profile, n in
                let w = UInt32(image.width), h = UInt32(image.height)
                switch format {
                case .png: return take(ic_encode_png(px.baseAddress, w, h, q, profile, n))
                case .jpg: return quality == nil ? nil : take(ic_encode_jpg(px.baseAddress, w, h, q, profile, n))
                case .webp: return take(ic_encode_webp(px.baseAddress, w, h, q, profile, n))
                }
            }
        }
    }
}

/// Copies a core buffer into Data and releases it.
func take(_ buffer: ICBuf) -> Data? {
    guard let ptr = buffer.ptr else { return nil }
    defer { ic_free(buffer) }
    return Data(bytes: ptr, count: buffer.len)
}

extension Data {
    func withCore<T>(_ body: (UnsafePointer<UInt8>?, Int) -> T) -> T {
        withUnsafeBytes { body($0.bindMemory(to: UInt8.self).baseAddress, $0.count) }
    }
}
