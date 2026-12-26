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

    private func makeMenu() -> NSMenu {
        func submenu(_ title: String, _ items: [NSMenuItem]) -> NSMenuItem {
            let item = NSMenuItem()
            item.submenu = NSMenu(title: title)
            items.forEach(item.submenu!.addItem)
            return item
        }
        let open = NSMenuItem(title: "Choose Images…", action: #selector(MainController.chooseFiles), keyEquivalent: "o")
        open.target = controller
        let clear = NSMenuItem(title: "Clear List", action: #selector(MainController.clearList), keyEquivalent: "k")
        clear.target = controller
        let again = NSMenuItem(title: "Compress Again", action: #selector(MainController.compressAgain), keyEquivalent: "r")
        again.target = controller
        let menu = NSMenu()
        menu.addItem(submenu("Imagecom", [
            NSMenuItem(title: "About Imagecom", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: ""),
            .separator(),
            NSMenuItem(title: "Hide Imagecom", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h"),
            NSMenuItem(title: "Quit Imagecom", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"),
        ]))
        menu.addItem(submenu("File", [
            open, again, clear, .separator(),
            NSMenuItem(title: "Close Window", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w"),
        ]))
        return menu
    }
}
