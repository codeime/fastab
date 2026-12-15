import AppKit
import SettingsCore
import SwiftUI

@MainActor
final class SettingsWindowController: NSObject, NSWindowDelegate {
    private static let settingsSize = NSSize(width: 760, height: 600)
    private static let setupSize = NSSize(width: 560, height: 520)

    private let model: SettingsModel
    private let window: NSWindow
    private var compact: Bool?
    /// The first page after "Checking" is a correction, not a change to watch.
    private var sizeSettled = false

    init(model: SettingsModel) {
        self.model = model
        window = NSWindow(
            contentRect: NSRect(origin: .zero, size: Self.settingsSize),
            styleMask: [.titled, .closable, .miniaturizable, .fullSizeContentView],
            backing: .buffered, defer: true)
        super.init()
        window.delegate = self
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.tabbingMode = .disallowed
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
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
        window.performClose(nil)
    }

    /// Follows the language, the theme and the page on show.
    func refresh() {
        window.title = model.text("FasTab Settings", "FasTab 设置")
        window.standardWindowButton(.closeButton)?.isEnabled = model.mayClose
        window.appearance =
            switch model.theme?.appearance {
            case .light: NSAppearance(named: .aqua)
            case .dark: NSAppearance(named: .darkAqua)
            case .system, nil: nil
            }
        if let wanted = model.screen.isCompact {
            resize(compact: wanted, animate: sizeSettled && window.isVisible)
            sizeSettled = true
        } else if compact == nil, let state = model.state {
            // Guess the page that follows, so that it usually need not resize.
            resize(compact: state.permissions.accessibility == .missing, animate: false)
        }
    }

    /// Keeps the top edge and the horizontal center.
    private func resize(compact wanted: Bool, animate: Bool) {
        guard compact != wanted else { return }
        compact = wanted
        let size = wanted ? Self.setupSize : Self.settingsSize
        let old = window.frame
        let frame = NSRect(
            x: old.midX - size.width / 2, y: old.maxY - size.height, width: size.width, height: size.height)
        let reduceMotion = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        window.setFrame(frame, display: true, animate: animate && !reduceMotion)
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool { model.mayClose }

    func windowDidBecomeKey(_ notification: Notification) {
        // The user may be back from System Settings.
        guard model.state?.permissions.repairing == nil else { return }
        model.perform(.checkPermissions(reset: false))
    }
}
