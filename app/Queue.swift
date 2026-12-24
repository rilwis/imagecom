import Foundation
import ImageIO

/// Runs one job per CPU core, but holds back when the images in flight are very large.
final class CompressionQueue: @unchecked Sendable {
    private let operations = OperationQueue()
    private let condition = NSCondition()
    /// Pixels in flight. A job peaks near 25 bytes per pixel, so this caps use at about 1/5 of RAM.
    private let budget = Int(ProcessInfo.processInfo.physicalMemory / 128)
    private var pixelsInFlight = 0

    init() {
        operations.maxConcurrentOperationCount = ProcessInfo.processInfo.activeProcessorCount
        operations.qualityOfService = .userInitiated
    }

    /// `started` and `finished` run on the main thread.
    func add(_ url: URL, _ settings: Settings, previous: Report?, started: @escaping @MainActor () -> Void, finished: @escaping @MainActor (Result<Report, Failure>) -> Void) {
        operations.addOperation { [self] in
            let cost = min(Self.pixelCount(url), budget)
            condition.withLock {
                while pixelsInFlight > 0, pixelsInFlight + cost > budget { condition.wait() }
                pixelsInFlight += cost
            }
            DispatchQueue.main.async { started() }
            let result = autoreleasepool {
                Result { try Compressor.process(url, settings, previous: previous) }.mapError { $0 as? Failure ?? Failure(message: $0.localizedDescription) }
            }
            condition.withLock {
                pixelsInFlight -= cost
                condition.broadcast()
            }
            DispatchQueue.main.async { finished(result) }
        }
    }

    private static func pixelCount(_ url: URL) -> Int {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any] else { return 0 }
        return (props[kCGImagePropertyPixelWidth] as? Int ?? 0) * (props[kCGImagePropertyPixelHeight] as? Int ?? 0)
    }
}
