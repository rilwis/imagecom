import Foundation
import ImageIO

enum Format: String {
    case png, jpg, webp

    init?(typeID: String) {
        switch typeID {
        case "public.png": self = .png
        case "public.jpeg": self = .jpg
        case "org.webmproject.webp": self = .webp
        default: return nil
        }
    }
}

enum Mode: Int { case lossless, lossy, both }

struct Settings: Equatable {
    /// Offered long edges. Folder drops recognize this app's outputs by them, so keep retired sizes in mind.
    static let sizes = [1920, 1600, 1280, 1024, 800]

    var mode = Mode.both
    /// Long edge in pixels, nil = original size.
    var size: Int?
    var quality = 80
}

struct Output {
    var url: URL
    var bytes: Int
    var replacedOriginal: Bool
}

struct Report {
    var originalBytes = 0
    var lossless: Output?
    var lossy: Output?
    var note = ""

    var outputs: [Output] { [lossless, lossy].compactMap { $0 } }
}

struct Failure: Error { var message: String }

enum Compressor {
    static let extensions: Set<String> = ["png", "jpg", "jpeg", "webp", "heic", "heif", "avif", "tif", "tiff", "bmp", "gif"]

    /// Moves a file to the Trash and returns where it went. Replaced in tests.
    nonisolated(unsafe) static var trash: (URL) throws -> URL? = { url in
        var result: NSURL?
        try FileManager.default.trashItem(at: url, resultingItemURL: &result)
        return result as URL?
    }

    /// Writes the smallest result per mode. `previous` is an earlier run on the same image: the files
    /// it created go to the Trash once the new results are ready.
    static func process(_ input: URL, _ settings: Settings, previous: Report? = nil) throws -> Report {
        let url = input.resolvingSymlinksInPath()
        guard let file = try? Data(contentsOf: url) else { throw Failure(message: "Can't read the file") }
        guard let source = CGImageSourceCreateWithData(file as CFData, nil),
              let type = CGImageSourceGetType(source) as String?,
              let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = props[kCGImagePropertyPixelWidth] as? Int,
              let height = props[kCGImagePropertyPixelHeight] as? Int
        else { throw Failure(message: "Not a supported image") }

        let format = Format(typeID: type)
        if CGImageSourceGetCount(source) > 1 {
            if type == "public.tiff" { throw Failure(message: "Multi-page TIFF isn't supported") }
            if format != nil || type == "com.compuserve.gif" { throw Failure(message: "Animated images aren't supported") }
        }
        let orientation = props[kCGImagePropertyOrientation] as? Int ?? 1
        let depth = props[kCGImagePropertyDepth] as? Int ?? 8
        let size = settings.size.flatMap { max(width, height) > $0 ? $0 : nil }
        // Only decoded when some output needs pixels.
        lazy var pixels: Pixels? = {
            let full = Pixels.decode(source, file: file, format: format, orientation: orientation)
            return size.map { full?.resized(longEdge: $0) } ?? full
        }()

        var report = Report(originalBytes: file.count)
        var notes: [String] = []

        var lossless: (format: Format, data: Data)?
        /// A lossless result in the source's own format and size replaces the original.
        var inPlace: Bool { size == nil && lossless?.format == format }
        if settings.mode != .lossy {
            var candidates: [(format: Format, data: Data)] = []
            if let format, size == nil {
                if format == .jpg, CGImageSourceCopyAuxiliaryDataInfoAtIndex(source, 0, kCGImageAuxiliaryDataTypeHDRGainMap) != nil {
                    notes.append("Lossless skipped to keep HDR data")
                } else if let data = optimize(file, format, orientation) {
                    candidates.append((format, data))
                } else {
                    throw Failure(message: "Damaged image, can't compress")
                }
            }
            // Unresized pixels from a lossy format are practically always larger when stored losslessly.
            let lossySource = ["public.jpeg", "public.heic", "public.heif", "public.avif"].contains(type)
            if lossySource, size == nil {
                if format == nil { notes.append("Lossless skipped: source is already lossy") }
            } else {
                if depth > 8 {
                    if candidates.isEmpty { notes.append("Lossless skipped: \(depth)-bit image would lose color depth") }
                } else {
                    for f in [Format.png, .webp] where size != nil || f != format {
                        guard let data = pixels?.encode(f, quality: nil) else { throw Failure(message: "Can't compress the image") }
                        candidates.append((f, data))
                    }
                }
            }
            lossless = candidates.min { $0.data.count < $1.data.count }
            if let l = lossless, l.data.count >= file.count {
                notes.append(inPlace ? "Lossless: already optimized" : "Lossless: not smaller")
                lossless = nil
            }
        }

        var lossy: (format: Format, data: Data)?
        if settings.mode != .lossless {
            guard let px = pixels else { throw Failure(message: "Can't decode the image") }
            let wanted: [Format] = px.hasAlpha ? [.webp, .png] : [.webp, .jpg, .png]
            lossy = wanted
                .compactMap { f in px.encode(f, quality: settings.quality).map { (f, $0) } }
                .min { $0.1.count < $1.1.count }
            guard let l = lossy else { throw Failure(message: "Can't compress the image") }
            if l.data.count >= min(file.count, lossless?.data.count ?? .max) {
                lossy = nil
                notes.append("Lossy: not smaller")
            }
        }

        let stem = url.deletingPathExtension().lastPathComponent + "-" + (size.map(String.init) ?? "min")
        let folder = url.deletingLastPathComponent()
        for old in previous?.outputs ?? [] where !old.replacedOriginal && FileManager.default.fileExists(atPath: old.url.path) {
            _ = try? trash(old.url)
        }
        if let l = lossless {
            if inPlace {
                try replace(url, with: l.data)
                report.lossless = Output(url: url, bytes: l.data.count, replacedOriginal: true)
            } else {
                let name = lossy?.format == l.format ? stem + "-lossless" : stem
                report.lossless = Output(url: try writeNew(l.data, folder, name, l.format), bytes: l.data.count, replacedOriginal: false)
            }
        }
        if let l = lossy {
            report.lossy = Output(url: try writeNew(l.data, folder, stem, l.format), bytes: l.data.count, replacedOriginal: false)
        }
        // The file on disk is already the lossless version from the earlier run.
        if let previous, let kept = previous.lossless, kept.replacedOriginal {
            report.originalBytes = previous.originalBytes
            report.lossless = report.lossless ?? kept
        }
        report.note = notes.joined(separator: " · ")
        return report
    }

    static func optimize(_ file: Data, _ format: Format, _ orientation: Int) -> Data? {
        let o = UInt8(clamping: orientation)
        return file.withCore { p, n in
            switch format {
            case .png: return take(ic_optimize_png(p, n, o))
            case .jpg: return take(ic_optimize_jpg(p, n, o))
            case .webp: return take(ic_optimize_webp(p, n, o))
            }
        }
    }

    /// The original goes to the Trash first; if that isn't possible nothing is overwritten.
    private static func replace(_ url: URL, with data: Data) throws {
        let fm = FileManager.default
        let kept = (try? fm.attributesOfItem(atPath: url.path))?.filter { [.posixPermissions, .creationDate].contains($0.key) } ?? [:]
        let temp = url.deletingLastPathComponent().appendingPathComponent(".\(UUID().uuidString).tmp")
        defer { try? fm.removeItem(at: temp) }
        do { try data.write(to: temp) } catch { throw Failure(message: "Can't write to this folder") }
        try? fm.setAttributes(kept, ofItemAtPath: temp.path)
        let trashed: URL?
        do { trashed = try trash(url) } catch {
            throw Failure(message: "Not replaced: can't move the original to the Trash")
        }
        do { try fm.moveItem(at: temp, to: url) } catch {
            if let trashed { try? fm.moveItem(at: trashed, to: url) }
            throw Failure(message: "Can't replace the original")
        }
    }

    /// Never overwrites: adds -2, -3... until the name is free.
    private static func writeNew(_ data: Data, _ folder: URL, _ stem: String, _ format: Format) throws -> URL {
        for i in 1... {
            let url = folder.appendingPathComponent(i == 1 ? stem : "\(stem)-\(i)").appendingPathExtension(format.rawValue)
            do {
                try data.write(to: url, options: .withoutOverwriting)
                return url
            } catch CocoaError.fileWriteFileExists {
                continue
            } catch {
                throw Failure(message: "Can't write to this folder")
            }
        }
        fatalError()
    }

    /// Expands folders. Inside folders, skips this app's own outputs so a second drop doesn't re-compress them.
    static func collect(_ urls: [URL]) -> [URL] {
        var seen = Set<URL>()
        let suffixes = (["min"] + Settings.sizes.map(String.init)).joined(separator: "|")
        return urls.flatMap { url -> [URL] in
            guard (try? url.resourceValues(forKeys: [.isDirectoryKey]))?.isDirectory == true else { return [url] }
            let files = FileManager.default.enumerator(at: url, includingPropertiesForKeys: nil, options: [.skipsHiddenFiles, .skipsPackageDescendants])?
                .compactMap { $0 as? URL }
                .filter { extensions.contains($0.pathExtension.lowercased()) } ?? []
            let stems = Set(files.map { $0.deletingPathExtension().path })
            return files.filter { file in
                let path = file.deletingPathExtension().path
                guard let suffix = path.range(of: #"-(\#(suffixes))(-lossless)?(-\d+)?$"#, options: .regularExpression) else { return true }
                return !stems.contains(String(path[..<suffix.lowerBound]))
            }.sorted { $0.path < $1.path }
        }.filter { seen.insert($0.resolvingSymlinksInPath()).inserted }
    }
}
