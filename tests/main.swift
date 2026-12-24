import Foundation
import ImageIO

// Files go to a temporary folder, and "Trash" is a folder inside it.
let fm = FileManager.default
let root = fm.temporaryDirectory.appendingPathComponent("imagecom-tests-\(UUID().uuidString)")
let bin = root.appendingPathComponent("trash")
try fm.createDirectory(at: bin, withIntermediateDirectories: true)
Compressor.trash = { url in
    let to = bin.appendingPathComponent(UUID().uuidString)
    try fm.moveItem(at: url, to: to)
    return to
}

var failures = 0
func check(_ ok: Bool, _ name: String) {
    print(ok ? "  ok   \(name)" : "  FAIL \(name)")
    if !ok { failures += 1 }
}

func dir(_ name: String) -> URL {
    let d = root.appendingPathComponent(name)
    try! fm.createDirectory(at: d, withIntermediateDirectories: true)
    return d
}

/// Smooth photo-like content, with noise so formats behave realistically.
func sample(_ w: Int, _ h: Int, alpha: Bool = false) -> Pixels {
    var rng: UInt32 = 1
    var data = [UInt8]()
    data.reserveCapacity(w * h * 4)
    for y in 0..<h {
        for x in 0..<w {
            rng = rng &* 1664525 &+ 1013904223
            let n = Int(rng >> 29)
            data.append(UInt8(x * 240 / w + n))
            data.append(UInt8(y * 240 / h + n))
            data.append(UInt8((x + y) * 240 / (w + h) + n))
            data.append(alpha ? (x < w / 4 ? 0 : x < w / 2 ? 128 : 255) : 255)
        }
    }
    return Pixels(width: w, height: h, data: data, icc: Data())
}

func write(_ p: Pixels, _ url: URL, type: String, space: CFString = CGColorSpace.sRGB, props: [CFString: Any] = [:]) {
    let provider = CGDataProvider(data: Data(p.data) as CFData)!
    let info = CGBitmapInfo(rawValue: (p.hasAlpha ? CGImageAlphaInfo.last : .noneSkipLast).rawValue)
    let image = CGImage(width: p.width, height: p.height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: p.width * 4, space: CGColorSpace(name: space)!, bitmapInfo: info, provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)!
    let d = CGImageDestinationCreateWithURL(url as CFURL, type as CFString, 1, nil)!
    CGImageDestinationAddImage(d, image, props as CFDictionary)
    precondition(CGImageDestinationFinalize(d))
}

func props(_ url: URL) -> [CFString: Any] {
    CGImageSourceCopyPropertiesAtIndex(CGImageSourceCreateWithURL(url as CFURL, nil)!, 0, nil) as! [CFString: Any]
}

func read(_ url: URL) -> Pixels {
    let data = try! Data(contentsOf: url)
    let s = CGImageSourceCreateWithData(data as CFData, nil)!
    return Pixels.decode(s, file: data, format: Format(typeID: CGImageSourceGetType(s)! as String), orientation: props(url)[kCGImagePropertyOrientation] as? Int ?? 1)!
}

func names(_ d: URL) -> [String] { try! fm.contentsOfDirectory(atPath: d.path).sorted() }
func bytes(_ u: URL) -> Data { try! Data(contentsOf: u) }

/// ImageIO rounds baseline and progressive JPGs differently, so exact checks need libjpeg's djpeg.
func djpeg(_ u: URL) -> Data? {
    let p = Process(), out = Pipe()
    p.executableURL = URL(fileURLWithPath: "/opt/homebrew/bin/djpeg")
    p.arguments = ["-ppm", u.path]
    p.standardOutput = out
    guard (try? p.run()) != nil else { return nil }
    return out.fileHandleForReading.readDataToEndOfFile()
}

let gps: [CFString: Any] = [kCGImagePropertyGPSDictionary: [kCGImagePropertyGPSLatitude: 21.0, kCGImagePropertyGPSLatitudeRef: "N"]]
let photo = sample(1500, 1000)
let clear = sample(400, 300, alpha: true)

print("PNG")
do {
    let d = dir("png"), f = d.appendingPathComponent("a.png")
    write(clear, f, type: "public.png", space: CGColorSpace.displayP3, props: gps)
    let original = bytes(f), before = read(f)
    check(before.data == clear.data, "đọc PNG trong suốt đúng từng pixel")
    let r = try Compressor.process(f, Settings())
    let l = r.lossless!, y = r.lossy!
    check(l.bytes < original.count && y.bytes < l.bytes, "lossless và lossy đều nhỏ hơn gốc")
    check(read(l.url).data == before.data && read(l.url).icc == before.icc && !before.icc.isEmpty, "lossless đúng từng pixel, giữ màu P3 (\(l.url.lastPathComponent))")
    check(read(y.url).hasAlpha && read(y.url).icc == before.icc && y.url.pathExtension != "jpg", "lossy còn trong suốt, giữ màu, không ra JPG")
    if !l.replacedOriginal { check(bytes(f) == original, "đổi định dạng: file gốc nguyên vẹn") }
    check(names(d).allSatisfy { $0.hasPrefix("a") }, "không sót file tạm: \(names(d))")

    // The PNG path itself, whichever format wins above.
    let same = d.appendingPathComponent("same.png")
    try Compressor.optimize(original, .png, 1)!.write(to: same)
    check(read(same).data == before.data && read(same).icc == before.icc && props(same)[kCGImagePropertyGPSDictionary] == nil, "PNG → PNG đúng từng pixel, giữ màu, xóa GPS")
    try fm.removeItem(at: same)
    for q in [nil, 80] as [Int?] {
        let out = d.appendingPathComponent("enc.png")
        try before.encode(.png, quality: q)!.write(to: out)
        check(q == nil ? read(out).data == before.data : read(out).hasAlpha, "ghi PNG \(q == nil ? "lossless" : "lossy")")
        try fm.removeItem(at: out)
    }

    let count = names(d).count
    let again = try Compressor.process(f, Settings(quality: 40), previous: r)
    check(names(d).count == count && again.lossy!.bytes < y.bytes, "nén lại: thay file cũ, không tạo thêm bản")
    check(names(bin).contains { bytes(bin.appendingPathComponent($0)).count == y.bytes }, "nén lại: file cũ vào Thùng rác")
    _ = try Compressor.process(f, Settings(mode: .lossy, quality: 40))
    check(names(d).contains { $0.hasPrefix("a-min-2.") }, "trùng tên thì thêm số")
    check(Compressor.collect([d]).map(\.lastPathComponent) == ["a.png"], "thả thư mục: bỏ qua file app đã tạo")
}

print("JPG có EXIF xoay")
do {
    let d = dir("jpg"), f = d.appendingPathComponent("b.jpg")
    write(photo, f, type: "public.jpeg", space: CGColorSpace.displayP3, props: gps.merging([kCGImagePropertyOrientation: 6, kCGImageDestinationLossyCompressionQuality: 0.95]) { $1 })
    try fm.setAttributes([.posixPermissions: 0o640], ofItemAtPath: f.path)
    let original = bytes(f), before = read(f), exact = djpeg(f)
    let r = try Compressor.process(f, Settings())
    let after = read(f)
    check(r.lossless?.replacedOriginal == true && bytes(f).count < original.count, "JPG lossless ghi đè, nhỏ hơn")
    check(try fm.attributesOfItem(atPath: f.path)[.posixPermissions] as? Int == 0o640, "giữ quyền file")
    check(names(bin).contains { bytes(bin.appendingPathComponent($0)) == original }, "bản gốc nằm trong Thùng rác")
    if let exact { check(!exact.isEmpty && djpeg(f) == exact, "pixel không đổi") } else { print("  bỏ qua so pixel: chưa cài djpeg") }
    check(after.icc == before.icc && !after.icc.isEmpty, "giữ hồ sơ màu")
    let redo = try Compressor.process(f, Settings(), previous: r)
    check(redo.lossless?.replacedOriginal == true && redo.originalBytes == original.count, "nén lại: vẫn tính theo dung lượng gốc ban đầu")
    check(props(f)[kCGImagePropertyOrientation] as? Int == 6 && props(f)[kCGImagePropertyGPSDictionary] == nil, "giữ hướng xoay, xóa GPS")
    let l = props(redo.lossy!.url)
    check(l[kCGImagePropertyPixelWidth] as? Int == 1000 && l[kCGImagePropertyPixelHeight] as? Int == 1500, "lossy đã xoay đúng")
    check(read(redo.lossy!.url).icc == before.icc, "lossy giữ hồ sơ màu")

    let kept = bytes(f)
    let s = try Compressor.process(f, Settings(size: 800))
    check(bytes(f) == kept && s.lossless?.replacedOriginal != true, "resize không đụng file gốc")
    let p = props(s.lossy!.url)
    check(p[kCGImagePropertyPixelWidth] as? Int == 533 && p[kCGImagePropertyPixelHeight] as? Int == 800, "resize cạnh dài 800, giữ tỉ lệ")
    let big = try Compressor.process(f, Settings(mode: .lossy, size: 1920))
    check(big.lossy.map { props($0.url)[kCGImagePropertyPixelHeight] as? Int == 1500 } ?? true, "không phóng to")
}

print("Hướng xoay 1...8 (PNG, JPG, TIFF)")
do {
    let d = dir("orient")
    var wrong: [String] = []
    for o in 1...8 {
        for (ext, type) in [("png", "public.png"), ("jpg", "public.jpeg"), ("tif", "public.tiff")] {
            let f = d.appendingPathComponent("o\(o).\(ext)")
            write(sample(90, 60), f, type: type, props: [kCGImagePropertyOrientation: o])
            let options = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true, kCGImageSourceThumbnailMaxPixelSize: 90] as CFDictionary
            func upright(_ u: URL) -> CGImage { CGImageSourceCreateThumbnailAtIndex(CGImageSourceCreateWithURL(u as CFURL, nil)!, 0, options)! }
            func corners(_ p: Pixels) -> [Int] {
                [(5, 5), (p.width - 6, 5), (5, p.height - 6)].flatMap { x, y in (0..<3).map { Int(p.data[(y * p.width + x) * 4 + $0]) } }
            }
            // Apple's own rotation is the reference.
            let ref = d.appendingPathComponent("ref.png")
            let w = CGImageDestinationCreateWithURL(ref as CFURL, "public.png" as CFString, 1, nil)!
            CGImageDestinationAddImage(w, upright(f), nil)
            CGImageDestinationFinalize(w)
            let expected = read(ref)
            var outputs = [try Compressor.process(f, Settings(mode: .lossy)).lossy!.url]
            if ext != "tif" {
                let same = d.appendingPathComponent("same\(o).\(ext)")
                try Compressor.optimize(bytes(f), Format(typeID: type)!, o)!.write(to: same)
                outputs.append(same)
            }
            for out in outputs {
                let got = read(out)
                let near = got.width == expected.width && zip(corners(got), corners(expected)).allSatisfy { abs($0 - $1) < 25 }
                if !near { wrong.append(out.lastPathComponent) }
            }
        }
    }
    check(wrong.isEmpty, "khớp cách xoay của macOS \(wrong)")
}

print("WebP và JPG")
do {
    let d = dir("webp")
    let out = d.appendingPathComponent("w.webp")
    try clear.encode(.webp, quality: nil)!.write(to: out)
    check(read(out).data == clear.data, "WebP lossless đúng từng pixel")
    let jpg = d.appendingPathComponent("w.jpg")
    try clear.encode(.jpg, quality: 80)!.write(to: jpg)
    let corner = read(jpg)
    check(corner.data[0] > 245 && corner.data[1] > 245, "JPG: nền trong suốt thành trắng")

    // WebP with a stale EXIF block: lossless pass must only remove metadata.
    let lossy = d.appendingPathComponent("e.webp")
    var raw = clear.encode(.webp, quality: 80)!
    raw.append(contentsOf: Array("XMP ".utf8) + [4, 0, 0, 0] + Array("abcd".utf8))
    withUnsafeBytes(of: UInt32(raw.count - 8).littleEndian) { raw.replaceSubrange(4..<8, with: $0) }
    try raw.write(to: lossy)
    let before = read(lossy)
    let e = try Compressor.process(lossy, Settings(mode: .lossless))
    check(e.lossless?.replacedOriginal == true && read(lossy).data == before.data && bytes(lossy).range(of: Data("XMP ".utf8)) == nil, "WebP lossy: chỉ bỏ metadata")
}

print("Trường hợp lỗi")
do {
    let d = dir("bad")
    func message(_ u: URL, _ s: Settings = Settings()) -> String {
        do { _ = try Compressor.process(u, s); return "" } catch { return (error as! Failure).message }
    }
    let junk = d.appendingPathComponent("x.png")
    try Data("not an image".utf8).write(to: junk)
    check(!message(junk).isEmpty, "file rác: \(message(junk))")
    let cut = d.appendingPathComponent("cut.jpg")
    write(photo, cut, type: "public.jpeg")
    let half = bytes(cut).prefix(bytes(cut).count / 2)
    try half.write(to: cut)
    check(!message(cut, Settings(mode: .lossless)).isEmpty && bytes(cut) == half, "JPG bị cắt cụt: báo lỗi, không ghi đè")
    let heic = d.appendingPathComponent("h.heic")
    write(photo, heic, type: "public.heic")
    let tiff = d.appendingPathComponent("t.tiff")
    write(photo, tiff, type: "public.tiff")
    let quick = try Compressor.process(heic, Settings(mode: .lossless))
    check(quick.outputs.isEmpty && !quick.note.isEmpty, "HEIC lossless không resize: bỏ qua (\(quick.note))")
    for f in [heic, tiff] {
        let same = bytes(f)
        let r = try Compressor.process(f, Settings())
        let outputs = r.outputs
        check(!outputs.isEmpty && outputs.allSatisfy { $0.bytes < same.count && !$0.replacedOriginal } && bytes(f) == same, "\(f.pathExtension) tự nén, file gốc nguyên vẹn: \(outputs.map(\.url.lastPathComponent))")
    }

    let locked = dir("locked"), f = locked.appendingPathComponent("l.jpg")
    write(photo, f, type: "public.jpeg")
    let same = bytes(f)
    Compressor.trash = { _ in throw Failure(message: "no trash") }
    check(!message(f, Settings(mode: .lossless)).isEmpty && bytes(f) == same && names(locked) == ["l.jpg"], "không vào được Thùng rác: file gốc nguyên vẹn")
}

check(Updater.isNewer("1.0.10", than: "1.0.9") && !Updater.isNewer("1.0.1", than: "1.0.1") && !Updater.isNewer("1.0.1", than: "1.1.0"), "so sánh version")

try? fm.removeItem(at: root)
print(failures == 0 ? "Tất cả đạt" : "\(failures) lỗi")
exit(failures == 0 ? 0 : 1)
