import AppKit
import SettingsCore
import SwiftUI

/// One page at a time under a toolbar of tabs, and the window as tall as the
/// page. Setup uses the same window without the toolbar.
@MainActor
final class SettingsWindowController: NSObject, NSWindowDelegate, NSToolbarDelegate {
    private static let setupSize = NSSize(width: PageLayout.width, height: 440)

    private let model: SettingsModel
    let window: NSWindow
    private var toolbar: NSToolbar?
    /// What the toolbar's labels are in.
    private var toolbarChinese: Bool?
    /// The first page after "Checking" is a correction, not a change to watch.
    private var sizeSettled = false
    private var compact = false

    init(model: SettingsModel) {
        self.model = model
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: PageLayout.width, height: 560),
            styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: true)
        super.init()
        window.delegate = self
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.tabbingMode = .disallowed
        window.toolbarStyle = .preference
        window.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        let content = NSHostingView(rootView: SettingsRoot().environmentObject(model))
        // The window decides its size, not the page in it.
        content.sizingOptions = []
        window.contentView = content
    }

    func show() {
        if !window.isVisible && !window.isMiniaturized { window.center() }
        NSApp.activate(ignoringOtherApps: true)
        window.deminiaturize(nil)
        window.makeKeyAndOrderFront(nil)
    }

    func close() {
        window.close()
    }

    /// Follows the language, the theme and the page on show.
    func refresh() {
        window.apply(model.appearance)
        switch model.screen {
        case .checking:
            // Guess the page that follows, so that it usually need not resize.
            if !sizeSettled, let state = model.state {
                layOut(compact: state.permissions.accessibility == .missing, animate: false)
            } else {
                layOut(compact: compact, animate: false)
            }
        case .gate, .done:
            layOut(compact: true, animate: sizeSettled)
            sizeSettled = true
        case .settings:
            layOut(compact: false, animate: sizeSettled)
            sizeSettled = true
        }
    }

    private func layOut(compact: Bool, animate: Bool) {
        // Only setup giving way to the settings is animated. Another tab has its
        // own height at once, which is how the user wants it.
        let animate = animate && self.compact != compact
        self.compact = compact
        let old = window.frame
        let showsTabs = model.screen == .settings
        window.title = showsTabs ? model.page.title(model) : "Fastab"
        window.titlebarAppearsTransparent = !showsTabs
        if showsTabs { refreshToolbar() } else if window.toolbar != nil { window.toolbar = nil }

        let size = compact ? Self.setupSize : pageSize()
        let content = window.frameRect(forContentRect: NSRect(origin: .zero, size: size))
        // The top edge and the horizontal center stay where they are.
        let frame = NSRect(
            x: (old.midX - content.width / 2).rounded(), y: old.maxY - content.height,
            width: content.width, height: content.height)
        guard window.frame != frame else { return }
        let reduceMotion = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        window.setFrame(frame, display: true, animate: animate && window.isVisible && !reduceMotion)
    }

    /// What a page's height depends on: of the desktop app's state, only what the
    /// page shows. A changed setting is not among it, nor is a download's progress.
    private struct Measured: Equatable {
        let page: SettingsPage
        let chinese: Bool
        let permissions: Permissions?
        let loginItem: LoginItem?
        let update: UpdateStatus?
    }

    private var measured: [SettingsPage: (Measured, height: CGFloat)] = [:]

    /// As tall as the page; one taller than the screen scrolls. Measuring builds
    /// the whole page a second time, so it is done only when it may differ.
    private func pageSize() -> NSSize {
        let state = model.state
        let now = Measured(
            page: model.page, chinese: model.isChinese,
            permissions: model.page == .permissions ? state?.permissions : nil,
            loginItem: model.page == .general ? state?.loginItem : nil,
            update: model.page == .updates ? state?.update.withoutProgress : nil)
        let height: CGFloat
        if let cached = measured[model.page], cached.0 == now {
            height = cached.height
        } else {
            height = window.fittingHeight(
                PageContent(page: model.page).environmentObject(model), width: PageLayout.width)
            measured[model.page] = (now, height)
        }
        let screen = (window.screen ?? NSScreen.main)?.visibleFrame.height ?? 800
        return NSSize(width: PageLayout.width, height: min(height, screen - 120))
    }

    // MARK: Tabs

    private func refreshToolbar() {
        if toolbar == nil || toolbarChinese != model.isChinese {
            toolbarChinese = model.isChinese
            // A toolbar caches its items, so another language needs another one.
            let toolbar = NSToolbar(identifier: "settings-\(model.isChinese ? "zh" : "en")")
            toolbar.delegate = self
            toolbar.displayMode = .iconAndLabel
            toolbar.allowsUserCustomization = false
            self.toolbar = toolbar
        }
        if window.toolbar !== toolbar { window.toolbar = toolbar }
        toolbar?.selectedItemIdentifier = NSToolbarItem.Identifier(model.page.rawValue)
    }

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        SettingsPage.allCases.map { NSToolbarItem.Identifier($0.rawValue) }
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar)
    }

    func toolbarSelectableItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar)
    }

    func toolbar(
        _ toolbar: NSToolbar, itemForItemIdentifier identifier: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        guard let page = SettingsPage(rawValue: identifier.rawValue) else { return nil }
        let item = NSToolbarItem(itemIdentifier: identifier)
        item.label = page.title(model)
        item.image = NSImage(systemSymbolName: page.symbol.rawValue, accessibilityDescription: item.label)
        item.target = self
        item.action = #selector(select(_:))
        return item
    }

    @objc private func select(_ item: NSToolbarItem) {
        guard let page = SettingsPage(rawValue: item.itemIdentifier.rawValue) else { return }
        model.page = page
    }

    func windowWillClose(_ notification: Notification) {
        model.settingsClosed()
    }

    func windowDidBecomeKey(_ notification: Notification) {
        // The user may be back from System Settings.
        guard model.state?.permissions.repairing == nil else { return }
        model.perform(.checkPermissions(reset: false))
    }
}

extension NSWindow {
    func apply(_ chosen: Theme.Appearance) {
        let target: NSAppearance.Name? =
            switch chosen {
            case .light: .aqua
            case .dark: .darkAqua
            case .system: nil
            }
        guard appearance?.name != target else { return }
        appearance = target.flatMap(NSAppearance.init(named:))
    }

    /// How tall `view` is at `width`, whatever the window's own size is now.
    func fittingHeight(_ view: some View, width: CGFloat) -> CGFloat {
        let size = NSHostingController(rootView: view)
            .sizeThatFits(in: NSSize(width: width, height: .greatestFiniteMagnitude))
        return size.height.rounded(.up)
    }
}
