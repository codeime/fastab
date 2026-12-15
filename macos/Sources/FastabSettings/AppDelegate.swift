import AppKit
import Combine
import SettingsCore

private let protocolVersion = 1

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private let connection: HostConnection
    private let model: SettingsModel
    private lazy var settings = SettingsWindowController(model: model)
    private lazy var update = UpdateWindowController(model: model)
    private lazy var menu = MainMenu(model: model, showSettings: { [weak self] in self?.settings.show() })
    private var changes: AnyCancellable?

    init(connection: HostConnection) {
        self.connection = connection
        model = SettingsModel(send: { connection.send($0) })
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        model.onFinished = { [weak self] in self?.settings.close() }
        // Published before the change, so look at the model one turn later.
        changes = model.objectWillChange
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.refresh() }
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
                exit(0)
            })
    }

    private func receive(_ message: HostMessage) {
        switch message {
        case .hello(let hello):
            guard hello.protocol == protocolVersion else {
                // The bundle was replaced under a desktop app that still runs.
                let alert = NSAlert()
                alert.messageText = model.text("Restart FasTab", "请重新启动 FasTab")
                alert.informativeText = model.text(
                    "FasTab was updated while it was running.", "FasTab 在运行期间被更新。")
                NSApp.activate(ignoringOtherApps: true)
                alert.runModal()
                exit(1)
            }
            model.receive(hello)
        case .state(let state):
            model.receive(state)
        case .show(let path):
            if let path, SettingsPage.isUpdateCheck(path) {
                model.showUpdate()
                refresh()
            } else {
                if let path { model.page = SettingsPage(path: path) }
                refresh()
                settings.show()
            }
            connection.send(.shown)
        case .close:
            NSApp.terminate(nil)
        }
    }

    private func refresh() {
        menu.refresh()
        settings.refresh()
        update.refresh()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        settings.show()
        return false
    }

    func applicationSupportsSecureRestorableState(_ app: NSApplication) -> Bool { true }
}
