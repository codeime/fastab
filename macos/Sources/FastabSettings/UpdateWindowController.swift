import AppKit
import SettingsCore
import SwiftUI

/// What a check found, and the update from there on. It floats by itself, so a
/// check from the menu bar does not open the settings.
@MainActor
final class UpdateWindowController: NSObject, NSWindowDelegate {
    private static let width: CGFloat = 480

    private let model: SettingsModel
    private(set) var window: NSWindow?
    /// What the height was measured for. Not how far a download is, which comes
    /// several times a second.
    private var measured: (update: UpdateStatus?, chinese: Bool, height: CGFloat)?

    init(model: SettingsModel) {
        self.model = model
    }

    /// Comes forward, also when it was open all along.
    func show() {
        refresh()
        guard let window else { return }
        NSApp.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    }

    func refresh() {
        guard model.showsUpdate else {
            if let window {
                self.window = nil
                window.close()
            }
            return
        }
        let isNew = window == nil
        let window = self.window ?? makeWindow()
        self.window = window
        window.title = model.text("Software Update", "软件更新")
        window.apply(model.appearance)
        window.standardWindowButton(.closeButton)?.isEnabled = model.mayCloseUpdate

        let screen = (window.screen ?? NSScreen.main)?.visibleFrame.height ?? 800
        let height = min(contentHeight(of: window), screen)
        let old = window.frame
        if old.height != height {
            window.setFrame(
                NSRect(x: old.minX, y: old.maxY - height, width: Self.width, height: height), display: true)
        }
        if isNew {
            window.center()
            NSApp.activate(ignoringOtherApps: true)
            window.makeKeyAndOrderFront(nil)
        }
    }

    private func contentHeight(of window: NSWindow) -> CGFloat {
        let update = model.state?.update.withoutProgress
        if let measured, measured.update == update, measured.chinese == model.isChinese {
            return measured.height
        }
        let height = window.fittingHeight(UpdatePrompt().environmentObject(model), width: Self.width)
        measured = (update, model.isChinese, height)
        return height
    }

    private func makeWindow() -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: Self.width, height: 200),
            styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: true)
        window.delegate = self
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isMovableByWindowBackground = true
        window.level = .floating
        window.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        window.standardWindowButton(.miniaturizeButton)?.isHidden = true
        window.standardWindowButton(.zoomButton)?.isHidden = true
        // Laid out under the title bar, as it is measured.
        let content = NSHostingView(rootView: UpdatePrompt().environmentObject(model).ignoresSafeArea())
        content.sizingOptions = []
        window.contentView = content
        return window
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool { model.mayCloseUpdate }

    func windowWillClose(_ notification: Notification) {
        window = nil
        model.closeUpdate()
    }
}
