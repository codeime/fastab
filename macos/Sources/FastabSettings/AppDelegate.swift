import AppKit
import Combine
import SettingsCore

private let protocolVersion = 2

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private let connection: HostConnection
    private let model: SettingsModel
    /// Made when it is first shown. An update check alone never shows it.
    private var settings: SettingsWindowController?
    private lazy var update = UpdateWindowController(model: model)
    private lazy var guide = GuideController(model: model)
    private lazy var menu = MainMenu(
        model: model, showSettings: { [weak self] in self?.showSettings() },
        showUpdate: { [weak self] in self?.showUpdate() })
    private var changes: AnyCancellable?
    private var refreshes = false

    init(connection: HostConnection) {
        self.connection = connection
        model = SettingsModel(send: { connection.send($0) })
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        model.onFinished = { [weak self] in self?.settings?.close() }
        changes = model.objectWillChange.sink { [weak self] _ in self?.refreshSoon() }
        refresh()

        connection.start(
            onMessage: { [weak self] message in
                DispatchQueue.main.async {
                    MainActor.assumeIsolated { self?.receive(message) }
                }
            },
            onClose: {
                DispatchQueue.main.async {
                    MainActor.assumeIsolated { NSApp.terminate(nil) }
                }
                // A stuck main thread must not outlive the desktop app.
                Thread.sleep(forTimeInterval: 2)
                // Not `exit`, whose cleanup would race with the main thread's.
                _exit(0)
            })
    }

    private func receive(_ message: HostMessage) {
        switch message {
        case .hello(let hello):
            guard hello.protocol == protocolVersion else {
                // The bundle was replaced under a desktop app that still runs.
                let alert = NSAlert()
                alert.messageText = model.text("Restart Fastab", "请重新启动 Fastab")
                alert.informativeText = model.text(
                    "Fastab was updated while it was running.", "Fastab 在运行期间被更新。")
                NSApp.activate(ignoringOtherApps: true)
                alert.runModal()
                exit(1)
            }
            model.receive(hello)
        case .state(let state):
            model.receive(state)
        case .show(let path):
            if let path, SettingsPage.isUpdateCheck(path) {
                showUpdate()
            } else {
                if let path { model.page = SettingsPage(path: path) }
                showSettings()
            }
            connection.send(.shown)
        case .close:
            NSApp.terminate(nil)
        }
    }

    private func showSettings() {
        let settings = self.settings ?? SettingsWindowController(model: model)
        self.settings = settings
        menu.refresh()
        settings.refresh()
        settings.show()
    }

    private func showUpdate() {
        model.showUpdate()
        menu.refresh()
        update.show()
    }

    /// Several values of the model change at a time, and each is published before
    /// it changes, so look at them together one turn later.
    private func refreshSoon() {
        guard !refreshes else { return }
        refreshes = true
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated {
                self?.refreshes = false
                self?.refresh()
            }
        }
    }

    private func refresh() {
        menu.refresh()
        // One that is closed catches up when it is shown.
        if let settings, settings.window.isVisible || settings.window.isMiniaturized { settings.refresh() }
        update.refresh()
        guide.refresh()
    }

    func applicationDidUnhide(_ notification: Notification) {
        refresh()
    }

    /// The card outlives the window it was asked for from. The desktop app shows
    /// that again when the card has gone.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        model.state?.permissions.guide == nil
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        // Activating brings what is open forward, the update window alone too.
        // The card beside System Settings is not one to come back to.
        if hasVisibleWindows, model.state?.permissions.guide == nil { return true }
        showSettings()
        return false
    }

    func applicationSupportsSecureRestorableState(_ app: NSApplication) -> Bool { true }
}
