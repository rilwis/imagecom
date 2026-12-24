import AppKit
import Security

/// Asks GitHub once a day for a new version, downloads it in the background and installs it when the app quits.
@MainActor
final class Updater {
    struct Release: Decodable {
        struct Asset: Decodable { let name: String, browser_download_url: URL }
        let tag_name: String
        let assets: [Asset]
    }

    static let page = URL(string: "https://github.com/rilwis/imagecom/releases/latest")!
    private static let feed = URL(string: "https://api.github.com/repos/rilwis/imagecom/releases/latest")!
    private static let current = version(of: Bundle.main.bundleURL)

    private let network = URLSession(configuration: .ephemeral)
    private var lastCheck = Date.distantPast
    private(set) var available: Release? { didSet { onChange() } }
    var onChange: () -> Void = {}
    /// Verified and waiting to replace the running app.
    private var ready: URL?
    private var download: Task<URL, Error>?
    private var reopens = false

    nonisolated init() {}

    /// Retries hourly until GitHub answers, then rests for a day. A 24-hour timer would drift, as it stops while the Mac sleeps.
    func start() {
        let timer = Timer(timeInterval: 3600, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.checkIfDue() }
        }
        timer.tolerance = 600
        RunLoop.main.add(timer, forMode: .common)
        checkIfDue()
    }

    private func checkIfDue() {
        guard Date().timeIntervalSince(lastCheck) > 86_400 else { return }
        Task {
            guard let (data, _) = try? await network.data(from: Self.feed),
                  let release = try? JSONDecoder().decode(Release.self, from: data) else { return }
            lastCheck = Date()
            guard Self.isNewer(release.tag_name, than: Self.current), release.tag_name != available?.tag_name else { return }
            ready = nil
            download = nil
            available = release
            try? await prepare() // on failure the button in the window tries again and shows the error
        }
    }

    nonisolated static func isNewer(_ a: String, than b: String) -> Bool {
        a.compare(b, options: .numeric) == .orderedDescending
    }

    private nonisolated static func version(of app: URL) -> String {
        NSDictionary(contentsOf: app.appendingPathComponent("Contents/Info.plist"))?["CFBundleShortVersionString"] as? String ?? ""
    }

    /// Installs now instead of waiting for the user to quit.
    func relaunch() async throws {
        try await prepare()
        reopens = true
        NSApp.terminate(nil)
    }

    /// Call when the app is about to exit.
    func installIfReady() {
        guard let ready else { return }
        let app = Bundle.main.bundleURL
        _ = try? FileManager.default.replaceItemAt(app, withItemAt: ready)
        try? FileManager.default.removeItem(at: ready.deletingLastPathComponent())
        guard reopens else { return }
        // Waits for this process to exit, then opens the new version.
        let script = "while kill -0 $0 2>/dev/null; do sleep 0.1; done; exec open \"$1\""
        _ = try? Process.run(URL(fileURLWithPath: "/bin/sh"), arguments: ["-c", script, "\(getpid())", app.path])
    }

    /// Downloads and verifies the new version. Joins a download that is already running.
    private func prepare() async throws {
        guard ready == nil, let release = available else { return }
        let task = download ?? Task { try await Self.fetch(release, network) }
        download = task
        do {
            let new = try await task.value
            if available?.tag_name == release.tag_name { ready = new }
        } catch {
            download = nil
            throw error
        }
    }

    private nonisolated static func fetch(_ release: Release, _ network: URLSession) async throws -> URL {
        guard let asset = release.assets.first(where: { $0.name == "Imagecom.zip" }) else { throw CocoaError(.fileNoSuchFile) }
        let files = FileManager.default, app = Bundle.main.bundleURL
        guard files.isWritableFile(atPath: app.deletingLastPathComponent().path) else { throw CocoaError(.fileWriteNoPermission) }
        let (zip, _) = try await network.download(from: asset.browser_download_url)
        defer { try? files.removeItem(at: zip) }
        let temp = try files.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: app, create: true)
        do {
            try run("/usr/bin/ditto", "-x", "-k", zip.path, temp.path)
            let new = temp.appendingPathComponent("Imagecom.app")
            try verify(new)
            // A signature doesn't say which version is newer: refuse a genuine but older build.
            guard version(of: new) == release.tag_name else { throw CocoaError(.fileReadCorruptFile) }
            return new
        } catch {
            try? files.removeItem(at: temp)
            throw error
        }
    }

    /// The new version must be signed with the same certificate as the running app.
    private nonisolated static func verify(_ app: URL) throws {
        func check(_ status: OSStatus) throws {
            if status != errSecSuccess { throw NSError(domain: NSOSStatusErrorDomain, code: Int(status)) }
        }
        var me: SecCode?, mine: SecStaticCode?, new: SecStaticCode?, requirement: SecRequirement?
        try check(SecCodeCopySelf([], &me))
        try check(SecCodeCopyStaticCode(me!, [], &mine))
        try check(SecCodeCopyDesignatedRequirement(mine!, [], &requirement))
        try check(SecStaticCodeCreateWithPath(app as CFURL, [], &new))
        let flags = SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckAllArchitectures | kSecCSCheckNestedCode)
        try check(SecStaticCodeCheckValidity(new!, flags, requirement))
    }

    private nonisolated static func run(_ tool: String, _ arguments: String...) throws {
        let process = try Process.run(URL(fileURLWithPath: tool), arguments: arguments)
        process.waitUntilExit()
        if process.terminationStatus != 0 { throw CocoaError(.fileReadCorruptFile) }
    }
}
