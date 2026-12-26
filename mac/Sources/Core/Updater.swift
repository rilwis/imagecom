import AppKit
import Security

/// Keeps the app up to date without the user doing anything: asks GitHub once a day, downloads and
/// verifies in the background, then installs when the app quits or has been left unused for a while.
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
    private var available: Release?
    /// Version that couldn't be installed automatically, so the window offers a button.
    private(set) var failed: String? { didSet { onChange() } }
    var onChange: () -> Void = {}
    var isBusy: () -> Bool = { false }
    /// Verified and waiting to replace the running app.
    private var ready: URL?
    private var download: Task<URL, Error>?

    private enum Reopen { case no, front, background }
    private var reopen = Reopen.no
    /// Tells the new version to start behind other windows.
    nonisolated static let backgroundFlag = "--background"
    private static let unusedTime: TimeInterval = 30 * 60
    private var lastUsed = Date()

    nonisolated init() {}

    /// Retries hourly until it succeeds, then rests for a day. A 24-hour timer would drift, as it stops while the Mac sleeps.
    func start() {
        every(3600) { $0.checkIfDue() }
        every(60) { $0.installIfUnused() }
        checkIfDue()
    }

    private func every(_ seconds: TimeInterval, _ action: @escaping @MainActor (Updater) -> Void) {
        let timer = Timer(timeInterval: seconds, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { if let self { action(self) } }
        }
        timer.tolerance = seconds / 6
        RunLoop.main.add(timer, forMode: .common)
    }

    private func checkIfDue() {
        guard Date().timeIntervalSince(lastCheck) > 86_400 else { return }
        Task {
            guard let (data, _) = try? await network.data(from: Self.feed),
                  let release = try? JSONDecoder().decode(Release.self, from: data) else { return }
            if Self.isNewer(release.tag_name, than: Self.current) {
                if release.tag_name != available?.tag_name {
                    ready = nil
                    download = nil
                    available = release
                }
                do { try await prepare() } catch {
                    failed = release.tag_name
                    return
                }
            }
            lastCheck = Date()
        }
    }

    private func installIfUnused() {
        if NSApp.isActive || isBusy() { lastUsed = Date() }
        guard ready != nil, Date().timeIntervalSince(lastUsed) > Self.unusedTime else { return }
        // Replaced before quitting: if that fails, keep running instead of restarting over and over.
        do { try replaceApp() } catch {
            failed = available?.tag_name
            return
        }
        reopen = .background
        NSApp.terminate(nil)
    }

    nonisolated static func isNewer(_ a: String, than b: String) -> Bool {
        a.compare(b, options: .numeric) == .orderedDescending
    }

    private nonisolated static func version(of app: URL) -> String {
        NSDictionary(contentsOf: app.appendingPathComponent("Contents/Info.plist"))?["CFBundleShortVersionString"] as? String ?? ""
    }

    /// Tries again after a failure and installs right away.
    func relaunch() async throws {
        try await prepare()
        try replaceApp()
        reopen = .front
        NSApp.terminate(nil)
    }

    private func replaceApp() throws {
        guard let new = ready else { return }
        ready = nil
        download = nil
        defer { try? FileManager.default.removeItem(at: new.deletingLastPathComponent()) }
        _ = try FileManager.default.replaceItemAt(Bundle.main.bundleURL, withItemAt: new)
    }

    /// Call when the app is about to exit.
    func finish() {
        try? replaceApp()
        let app = Bundle.main.bundleURL
        guard reopen != .no else { return }
        // Waits for this process to exit, then opens the new version.
        let script = "while kill -0 $0 2>/dev/null; do sleep 0.1; done; exec open \"$@\""
        _ = try? Process.run(URL(fileURLWithPath: "/bin/sh"), arguments: ["-c", script, "\(getpid())"] + (reopen == .front ? [app.path] : ["-g", app.path, "--args", Self.backgroundFlag]))
    }

    /// Downloads and verifies the new version. Joins a download that is already running.
    private func prepare() async throws {
        guard ready == nil, let release = available else { return }
        let task = download ?? Task { try await Self.fetch(release, network) }
        download = task
        do {
            let new = try await task.value
            if available?.tag_name == release.tag_name { ready = new }
            failed = nil
        } catch {
            download = nil
            throw error
        }
    }

    private nonisolated static func fetch(_ release: Release, _ network: URLSession) async throws -> URL {
        guard let asset = release.assets.first(where: { $0.name == "Imagecom.dmg" }) else { throw CocoaError(.fileNoSuchFile) }
        let files = FileManager.default, app = Bundle.main.bundleURL
        guard files.isWritableFile(atPath: app.deletingLastPathComponent().path) else { throw CocoaError(.fileWriteNoPermission) }
        let (dmg, _) = try await network.download(from: asset.browser_download_url)
        defer { try? files.removeItem(at: dmg) }
        let temp = try files.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: app, create: true)
        do {
            let new = temp.appendingPathComponent("Imagecom.app")
            try copyApp(from: dmg, to: new, mount: temp.appendingPathComponent("disk").path)
            try verify(new)
            // A signature doesn't say which version is newer: refuse a genuine but older build.
            guard version(of: new) == release.tag_name else { throw CocoaError(.fileReadCorruptFile) }
            return new
        } catch {
            try? files.removeItem(at: temp)
            throw error
        }
    }

    /// Opens the disk image without showing it.
    private nonisolated static func copyApp(from dmg: URL, to new: URL, mount: String) throws {
        try run("/usr/bin/hdiutil", "attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint", mount, dmg.path)
        defer { try? run("/usr/bin/hdiutil", "detach", "-quiet", "-force", mount) }
        try run("/usr/bin/ditto", mount + "/Imagecom.app", new.path)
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
