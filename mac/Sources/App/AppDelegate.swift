import AppKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private let controller = MainController()
    private var window: NSWindow!

    func applicationWillFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = makeMenu()
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 820, height: 520),
            styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false
        )
        window.title = "Imagecom"
        window.contentViewController = controller
        window.setContentSize(NSSize(width: 820, height: 520))
        window.contentMinSize = NSSize(width: 720, height: 360)
        window.center()
        window.setFrameAutosaveName("main")
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        if CommandLine.arguments.contains(Updater.backgroundFlag) { return window.orderBack(nil) }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    /// Images dropped on the Dock icon or opened with the app.
    func application(_ application: NSApplication, open urls: [URL]) { controller.add(urls) }

    func applicationWillTerminate(_ notification: Notification) { controller.updater.finish() }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard controller.isBusy else { return .terminateNow }
        let alert = NSAlert()
        alert.messageText = "Images are still being compressed"
        alert.informativeText = "If you quit now, unfinished images will be skipped."
        alert.addButton(withTitle: "Keep Compressing")
        alert.addButton(withTitle: "Quit")
        return alert.runModal() == .alertFirstButtonReturn ? .terminateCancel : .terminateNow
    }

    /// Without the build number, which macOS adds in parentheses. The copyright moves to the credits,
    /// the only text that can hold a link: its second line is the website.
    @objc private func showAbout() {
        let notice = Bundle.main.object(forInfoDictionaryKey: "NSHumanReadableCopyright") as? String ?? ""
        let style = NSMutableParagraphStyle()
        style.alignment = .center
        let credits = NSMutableAttributedString(string: notice, attributes: [
            .font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize), .foregroundColor: NSColor.labelColor, .paragraphStyle: style,
        ])
        if let line = notice.firstIndex(of: "\n") {
            let site = notice[notice.index(after: line)...]
            credits.addAttribute(.link, value: "https://\(site)", range: NSRange(site.startIndex..., in: notice))
        }
        NSApp.orderFrontStandardAboutPanel(options: [.version: "", .credits: credits, .init(rawValue: "Copyright"): ""])
    }

    /// macOS always shows a menu with the app's name. The buttons have their own shortcuts.
    private func makeMenu() -> NSMenu {
        let item = NSMenuItem()
        item.submenu = NSMenu()
        for entry in [
            NSMenuItem(title: "About Imagecom", action: #selector(showAbout), keyEquivalent: ""),
            .separator(),
            NSMenuItem(title: "Hide Imagecom", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h"),
            NSMenuItem(title: "Quit Imagecom", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"),
        ] { item.submenu!.addItem(entry) }
        let menu = NSMenu()
        menu.addItem(item)
        return menu
    }
}
