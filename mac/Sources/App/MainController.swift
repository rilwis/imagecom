import AppKit
import UniformTypeIdentifiers

@MainActor
final class MainController: NSViewController {
    private final class Item {
        enum State { case waiting, running, done(Report), failed(String) }
        let url: URL
        var settings: Settings
        var state = State.waiting
        init(_ url: URL, _ settings: Settings) {
            self.url = url
            self.settings = settings
        }
        var isPending: Bool {
            switch state {
            case .waiting, .running: return true
            default: return false
            }
        }
    }

    private static let sizes: [Int?] = [nil] + Settings.sizes

    /// The green of the icon, lighter on dark: the system's is hard to read on white.
    private static let savings = NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            ? NSColor(srgbRed: 0.30, green: 0.79, blue: 0.75, alpha: 1)
            : NSColor(srgbRed: 0.07, green: 0.50, blue: 0.48, alpha: 1)
    }

    private let queue = CompressionQueue()
    private var items: [Item] = []

    private let modeControl = NSSegmentedControl(labels: ["Lossless", "Lossy", "Both"], trackingMode: .selectOne, target: nil, action: nil)
    private let sizeControl = NSSegmentedControl(labels: sizes.map { $0.map(String.init) ?? "Original" }, trackingMode: .selectOne, target: nil, action: nil)
    private let slider = NSSlider(value: 80, minValue: 30, maxValue: 100, target: nil, action: nil)
    private let qualityLabel = NSTextField(labelWithString: "")
    private let table = NSTableView()
    private let hintStack = NSStackView()
    private let summary = NSTextField(labelWithString: "")
    private let clearButton = NSButton(title: "Clear List", target: nil, action: nil)
    private let againButton = NSButton(title: "Compress Again", target: nil, action: nil)

    private let updateButton = NSButton(title: "", target: nil, action: nil)
    let updater = Updater()
    private var isUpdating = false

    var isBusy: Bool { items.contains { $0.isPending } }

    private var settings: Settings {
        Settings(
            mode: Mode(rawValue: modeControl.selectedSegment) ?? .both,
            size: Self.sizes[max(0, sizeControl.selectedSegment)],
            quality: slider.integerValue
        )
    }

    override func loadView() {
        let root = DropView()
        root.onDrop = { [weak self] in self?.add($0) }
        view = root

        restoreSettings()
        for control in [modeControl, sizeControl, slider] as [NSControl] {
            control.target = self
            control.action = #selector(settingsChanged)
        }
        modeControl.toolTip = "Lossless replaces the original, which goes to the Trash. Lossy always creates a new file."
        sizeControl.toolTip = "Longest side in pixels. Smaller images are never enlarged."
        slider.setAccessibilityLabel("Lossy quality")
        slider.widthAnchor.constraint(equalToConstant: 130).isActive = true

        let controls = NSStackView(views: [
            group(NSTextField(labelWithString: "Compression"), modeControl),
            group(NSTextField(labelWithString: "Resize longest side"), sizeControl),
            NSView(),
            group(qualityLabel, slider),
        ])
        controls.spacing = 24
        let scroll = makeTable()

        let hint = NSTextField(labelWithString: "Drop images or folders here")
        hint.font = .systemFont(ofSize: 17, weight: .medium)
        hint.textColor = .secondaryLabelColor
        let hintButton = NSButton(title: "Choose Images…", target: self, action: #selector(chooseFiles))
        hintButton.controlSize = .large
        hintStack.setViews([hint, hintButton], in: .center)
        hintStack.orientation = .vertical
        hintStack.spacing = 12

        clearButton.target = self
        clearButton.action = #selector(clearList)
        againButton.target = self
        againButton.action = #selector(compressAgain)
        againButton.toolTip = "Compress every image in the list with the current settings. Files made by the previous run go to the Trash."
        let choose = NSButton(title: "Choose Images…", target: self, action: #selector(chooseFiles))
        for (button, key) in [(choose, "o"), (againButton, "r"), (clearButton, "k")] {
            button.keyEquivalent = key
            button.keyEquivalentModifierMask = .command
        }
        summary.textColor = .secondaryLabelColor
        summary.lineBreakMode = .byTruncatingTail
        summary.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let footer = NSStackView(views: [summary, NSView(), updateButton, clearButton, againButton, choose])

        for v in [controls, scroll, footer, hintStack] {
            v.translatesAutoresizingMaskIntoConstraints = false
            root.addSubview(v)
        }
        NSLayoutConstraint.activate([
            controls.topAnchor.constraint(equalTo: root.topAnchor, constant: 12),
            controls.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 14),
            controls.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -14),
            scroll.topAnchor.constraint(equalTo: controls.bottomAnchor, constant: 12),
            scroll.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            footer.topAnchor.constraint(equalTo: scroll.bottomAnchor, constant: 10),
            footer.leadingAnchor.constraint(equalTo: root.leadingAnchor, constant: 14),
            footer.trailingAnchor.constraint(equalTo: root.trailingAnchor, constant: -14),
            footer.bottomAnchor.constraint(equalTo: root.bottomAnchor, constant: -10),
            hintStack.centerXAnchor.constraint(equalTo: scroll.centerXAnchor),
            hintStack.centerYAnchor.constraint(equalTo: scroll.centerYAnchor),
        ])
        settingsChanged()

        updateButton.target = self
        updateButton.action = #selector(update)
        updateButton.isHidden = true
        updater.onChange = { [weak self] in self?.refresh() }
        updater.isBusy = { [weak self] in self?.isBusy == true || NSApp.modalWindow != nil || self?.view.window?.attachedSheet != nil }
        updater.start()
    }

    /// A small caption above a control.
    private func group(_ caption: NSTextField, _ control: NSView) -> NSStackView {
        caption.font = .monospacedDigitSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
        caption.textColor = .secondaryLabelColor
        let stack = NSStackView(views: [caption, control])
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 5
        return stack
    }

    private func makeTable() -> NSScrollView {
        for (id, title, width) in [("name", "Image", 180.0), ("original", "Original", 70), ("lossless", "Lossless", 125), ("lossy", "Lossy", 125), ("note", "Status", 220)] {
            let column = NSTableColumn(identifier: .init(id))
            column.title = title
            column.width = width
            column.minWidth = 60
            table.addTableColumn(column)
        }
        table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        table.dataSource = self
        table.delegate = self
        table.rowHeight = 24
        table.allowsMultipleSelection = true
        table.target = self
        table.doubleAction = #selector(reveal)
        table.toolTip = "Double-click to show in Finder"
        let scroll = NSScrollView()
        scroll.documentView = table
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        return scroll
    }

    // MARK: Settings

    private func restoreSettings() {
        let d = UserDefaults.standard
        let initial = Settings()
        d.register(defaults: ["mode": initial.mode.rawValue, "quality": initial.quality])
        modeControl.selectedSegment = min(max(d.integer(forKey: "mode"), 0), 2)
        sizeControl.selectedSegment = Self.sizes.firstIndex(of: d.integer(forKey: "longEdge")) ?? 0
        slider.integerValue = d.integer(forKey: "quality")
    }

    @objc private func settingsChanged() {
        let d = UserDefaults.standard
        d.set(modeControl.selectedSegment, forKey: "mode")
        d.set(settings.size ?? 0, forKey: "longEdge")
        d.set(slider.integerValue, forKey: "quality")
        slider.isEnabled = settings.mode != .lossless
        qualityLabel.stringValue = "Quality \(slider.integerValue)"
        qualityLabel.textColor = slider.isEnabled ? .secondaryLabelColor : .disabledControlTextColor
        refresh()
    }

    // MARK: Actions

    @objc func chooseFiles() {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = true
        panel.allowedContentTypes = [.image]
        panel.beginSheetModal(for: view.window!) { [weak self] in
            if $0 == .OK { self?.add(panel.urls) }
        }
    }

    @objc func clearList() {
        items.removeAll { !$0.isPending }
        table.reloadData()
        refresh()
    }

    @objc func compressAgain() {
        let settings = settings
        for item in items where !item.isPending {
            item.settings = settings
            run(item)
        }
        table.reloadData()
        refresh()
    }

    @objc private func update() {
        isUpdating = true
        refresh()
        Task {
            do {
                try await updater.relaunch()
            } catch {
                let alert = NSAlert()
                alert.messageText = "Couldn’t update Imagecom"
                alert.informativeText = "\(error.localizedDescription)\n\nYou can download the new version and replace the app yourself."
                alert.addButton(withTitle: "Open Download Page")
                alert.addButton(withTitle: "Cancel")
                if alert.runModal() == .alertFirstButtonReturn { NSWorkspace.shared.open(Updater.page) }
            }
            isUpdating = false
            refresh()
        }
    }

    @objc private func reveal() {
        guard items.indices.contains(table.clickedRow) else { return }
        let item = items[table.clickedRow]
        var urls = [item.url]
        if case .done(let r) = item.state {
            if !r.outputs.isEmpty { urls = r.outputs.map(\.url) }
        }
        NSWorkspace.shared.activateFileViewerSelecting(urls)
    }

    func add(_ urls: [URL]) {
        _ = view // files opened at launch can arrive before the window
        let settings = settings
        DispatchQueue.global(qos: .userInitiated).async {
            let files = Compressor.collect(urls)
            DispatchQueue.main.async { self.start(files, settings) }
        }
    }

    private func start(_ files: [URL], _ settings: Settings) {
        let pending = Set(items.filter(\.isPending).map(\.url))
        for url in files where !pending.contains(url) {
            let item = Item(url, settings)
            items.append(item)
            run(item)
        }
        table.reloadData()
        refresh()
    }

    private func run(_ item: Item) {
        var previous: Report?
        if case .done(let report) = item.state { previous = report }
        item.state = .waiting
        queue.add(item.url, item.settings, previous: previous) {
            item.state = .running
            self.reload(item)
        } finished: { result in
            switch result {
            case .success(let report): item.state = .done(report)
            case .failure(let failure): item.state = .failed(failure.message)
            }
            self.reload(item)
        }
    }

    private func reload(_ item: Item) {
        if let row = items.firstIndex(where: { $0 === item }) {
            table.reloadData(forRowIndexes: [row], columnIndexes: IndexSet(0..<table.numberOfColumns))
        }
        refresh()
    }

    private func refresh() {
        hintStack.isHidden = !items.isEmpty
        table.usesAlternatingRowBackgroundColors = !items.isEmpty
        let finished = items.filter { !$0.isPending }
        clearButton.isEnabled = !finished.isEmpty
        againButton.isEnabled = !finished.isEmpty
        // Highlighted when the list no longer matches the chosen settings.
        let current = settings
        againButton.bezelColor = finished.contains { $0.settings != current } ? .controlAccentColor : nil
        let pending = items.filter(\.isPending).count
        updateButton.isHidden = updater.failed == nil
        updateButton.isEnabled = pending == 0 && !isUpdating
        updateButton.title = isUpdating ? "Updating…" : "Update to \(updater.failed ?? "")"
        var before = 0, after = 0
        for case .done(let r) in items.map(\.state) {
            guard let best = r.outputs.map(\.bytes).min() else { continue }
            before += r.originalBytes
            after += best
        }
        var parts = [items.isEmpty ? "Images are compressed as soon as you drop them" : "\(items.count) image\(items.count == 1 ? "" : "s")"]
        if pending > 0 { parts.append("compressing \(pending)") }
        if before > 0 { parts.append("smallest versions: \(size(before)) → \(size(after)) (\(change(before, after)))") }
        summary.stringValue = parts.joined(separator: " · ")
    }
}

private func size(_ bytes: Int) -> String { ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file) }

private func change(_ before: Int, _ after: Int) -> String {
    // Rounded toward zero, so a tiny file never reads as −100%.
    "−\((before - after) * 100 / max(before, 1))%"
}

extension MainController: NSTableViewDataSource, NSTableViewDelegate {
    func numberOfRows(in tableView: NSTableView) -> Int { items.count }

    func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
        guard let id = column?.identifier else { return nil }
        let cell = tableView.makeView(withIdentifier: id, owner: nil) as? NSTableCellView ?? makeCell(id)
        let item = items[row]
        let (text, color) = content(item, id.rawValue)
        cell.textField?.stringValue = text
        cell.textField?.textColor = color
        cell.textField?.toolTip = id.rawValue == "name" ? item.url.path : text
        return cell
    }

    private func makeCell(_ id: NSUserInterfaceItemIdentifier) -> NSTableCellView {
        let cell = NSTableCellView()
        let label = NSTextField(labelWithString: "")
        label.lineBreakMode = id.rawValue == "name" ? .byTruncatingMiddle : .byTruncatingTail
        label.font = .monospacedDigitSystemFont(ofSize: NSFont.systemFontSize, weight: .regular)
        label.translatesAutoresizingMaskIntoConstraints = false
        cell.identifier = id
        cell.addSubview(label)
        cell.textField = label
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: cell.leadingAnchor, constant: 2),
            label.trailingAnchor.constraint(equalTo: cell.trailingAnchor, constant: -2),
            label.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
        ])
        return cell
    }

    private func content(_ item: Item, _ column: String) -> (String, NSColor) {
        if column == "name" { return (item.url.lastPathComponent, .labelColor) }
        switch item.state {
        case .waiting: return (column == "note" ? "Waiting" : "", .secondaryLabelColor)
        case .running: return (column == "note" ? "Compressing…" : "", .secondaryLabelColor)
        case .failed(let message): return (column == "note" ? message : "", .systemRed)
        case .done(let r):
            switch column {
            case "original": return (size(r.originalBytes), .labelColor)
            case "note":
                let saved = r.outputs.map { $0.replacedOriginal ? "Replaced" : $0.url.lastPathComponent }
                return ((saved + (r.note.isEmpty ? [] : [r.note])).joined(separator: " · "), .secondaryLabelColor)
            default:
                guard let out = column == "lossless" ? r.lossless : r.lossy else { return ("–", .tertiaryLabelColor) }
                return ("\(size(out.bytes)) (\(change(r.originalBytes, out.bytes)))", Self.savings)
            }
        }
    }
}

/// Accepts files and folders dropped anywhere in the window.
private final class DropView: NSView {
    var onDrop: (([URL]) -> Void)?
    private var highlighted = false {
        didSet {
            guard highlighted != oldValue else { return }
            if highlighted {
                overlay.frame = bounds
                addSubview(overlay)
            } else {
                overlay.removeFromSuperview()
            }
        }
    }

    /// Border and tint above the table, shown while files hover over the window.
    private let overlay: NSBox = {
        let box = NSBox()
        box.boxType = .custom
        box.borderWidth = 3
        box.borderColor = .controlAccentColor
        box.fillColor = .controlAccentColor.withAlphaComponent(0.15)
        return box
    }()

    override init(frame: NSRect) {
        super.init(frame: frame)
        registerForDraggedTypes([.fileURL])
    }

    required init?(coder: NSCoder) { fatalError() }

    private func urls(_ info: NSDraggingInfo) -> [URL] {
        info.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        highlighted = !urls(sender).isEmpty
        return highlighted ? .copy : []
    }

    override func draggingExited(_ sender: NSDraggingInfo?) { highlighted = false }
    override func draggingEnded(_ sender: NSDraggingInfo) { highlighted = false }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        onDrop?(urls(sender))
        return true
    }
}
