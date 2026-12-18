import Combine
import Foundation

public enum SettingsPage: String, CaseIterable, Identifiable, Sendable {
    case appearance, general, completion, permissions, updates, about

    public var id: String { rawValue }

    /// The tray and the CLI still send the paths of the old web dashboard.
    public init(path: String) {
        let path = path.lowercased()
        if path.contains("update") {
            self = .updates
        } else if path.contains("permission") {
            self = .permissions
        } else if path.contains("general") {
            self = .general
        } else if path.contains("behavior") || path.contains("autocomplete") {
            self = .completion
        } else if path.contains("about") || path.contains("help") || path.contains("troubleshoot") {
            self = .about
        } else {
            self = .appearance
        }
    }
}

extension SettingsPage {
    /// A path that asks for an update check, from the menu bar or a check in the
    /// background. It shows the update window and leaves the settings closed.
    public static func isUpdateCheck(_ path: String) -> Bool {
        SettingsPage(path: path) == .updates && path.contains("check=1")
    }
}

/// What fills the window. Setup comes before the settings.
public enum Screen: Equatable, Sendable {
    case checking
    /// A required permission is missing.
    case gate
    /// Setup just finished; the window closes by itself after `remaining` seconds.
    case done(remaining: Int)
    case settings
}

@MainActor
public final class SettingsModel: ObservableObject {
    public static let doneSeconds = 6

    @Published public private(set) var hello: Hello?
    @Published public private(set) var state: HostState?
    @Published public private(set) var screen: Screen = .checking
    @Published public var page: SettingsPage = .appearance
    /// Whether the update window is on show. It follows a check from start to end
    /// and then the download; the Updates page only says where things stand.
    @Published public private(set) var showsUpdate = false

    /// Closes the window.
    public var onFinished: () -> Void = {}

    private let send: (Request) -> Void
    private let preferredLanguages: () -> [String]
    private lazy var systemIsChinese: Bool = preferredLanguages().first?.hasPrefix("zh") == true
    private var countdown: Timer?

    public init(
        preferredLanguages: @escaping () -> [String] = { Locale.preferredLanguages },
        send: @escaping (Request) -> Void
    ) {
        self.preferredLanguages = preferredLanguages
        self.send = send
    }

    // MARK: From the desktop app

    public func receive(_ hello: Hello) {
        self.hello = hello
    }

    public func receive(_ state: HostState) {
        guard self.state != state else { return }
        let checked = self.state?.update.phase == .checking && state.update.phase != .checking
        self.state = state
        // Every check here was asked for, so its result is worth a window.
        if checked && !showsUpdate { showsUpdate = true }
        advance(to: state.permissions)
    }

    private func advance(to permissions: Permissions) {
        if case .done = screen {
            // A check alone does not take "All Set" away; a lost grant does.
            if permissions.isChecking || permissions.allRequiredReady { return }
            stopCountdown()
        }
        if permissions.isChecking {
            if screen != .checking { screen = .checking }
        } else if !permissions.allRequiredReady {
            sawGate = true
            if screen != .gate { screen = .gate }
        } else if sawGate {
            sawGate = false
            startCountdown()
        } else if screen != .settings {
            screen = .settings
        }
    }

    /// "All Set" is only for someone who was shown what was missing.
    private var sawGate = false

    private func startCountdown() {
        screen = .done(remaining: Self.doneSeconds)
        countdown = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] timer in
            // The run loop keeps a timer whose model is gone.
            guard let self else { return timer.invalidate() }
            MainActor.assumeIsolated { self.tick() }
        }
    }

    private func stopCountdown() {
        countdown?.invalidate()
        countdown = nil
    }

    /// One second of the countdown.
    func tick() {
        guard case .done(let remaining) = screen else { return }
        if remaining > 1 {
            screen = .done(remaining: remaining - 1)
        } else {
            finishSetup()
        }
    }

    // MARK: From the window

    public func finishSetup() {
        stopCountdown()
        onFinished()
    }

    public func openSettings() {
        stopCountdown()
        screen = .settings
    }

    /// Setup that was closed at "All Set" is over.
    public func settingsClosed() {
        guard case .done = screen else { return }
        openSettings()
    }

    // MARK: The update window

    public func showUpdate() {
        showsUpdate = true
    }

    /// The bundle is being replaced; leaving now would lose the report of it.
    public var mayCloseUpdate: Bool { state?.update.phase != .installing }

    /// Later. Nobody watches a download without its window, so that stops.
    public func closeUpdate() {
        guard showsUpdate, mayCloseUpdate else { return }
        showsUpdate = false
        if state?.update.phase == .downloading { send(.cancelUpdate) }
    }

    public func skipUpdate() {
        send(.skipUpdate)
        closeUpdate()
    }

    // MARK: Requests

    public func perform(_ request: Request) {
        send(request)
    }

    /// Shown at once. The desktop app answers with the state it ended up with,
    /// which takes a refused change back.
    public func set(_ key: String, _ value: SettingValue) {
        guard state?.settings[key] != value else { return }
        state?.settings[key] = value
        send(.set(key: key, value: value))
    }

    public func setLaunchAtLogin(_ enabled: Bool) {
        state?.loginItem.enabled = enabled
        send(.setLaunchAtLogin(enabled))
    }

    public func repair(_ permission: Permission) {
        guard state?.permissions.repairing == nil else { return }
        state?.permissions.repairing = permission
        send(.repair(permission))
    }

    public func repairAll() {
        guard state?.permissions.repairing == nil else { return }
        // The desktop app starts with the same one.
        state?.permissions.repairing = state?.permissions.next ?? .accessibility
        send(.repairAll)
    }

    // MARK: Reading

    public func bool(_ key: String) -> Bool {
        if case .bool(let value)? = state?.settings[key] { value } else { false }
    }

    public func int(_ key: String) -> Int {
        if case .int(let value)? = state?.settings[key] { value } else { 0 }
    }

    public func string(_ key: String) -> String {
        if case .string(let value)? = state?.settings[key] { value } else { "" }
    }

    public var isChinese: Bool {
        switch string("dashboard.language") {
        case "zh-CN", "zh": true
        case "en": false
        default: systemIsChinese
        }
    }

    public func text(_ en: String, _ zh: String) -> String {
        isChinese ? zh : en
    }

    /// This window's own, which the completion list's themes do not change.
    public var appearance: Theme.Appearance {
        Theme.Appearance(rawValue: string("dashboard.theme")) ?? .system
    }

    public func theme(named id: String) -> Theme? {
        hello?.themes.first { $0.id.caseInsensitiveCompare(id) == .orderedSame }
    }

    /// The completion list's colors. `system` follows this window.
    public func popupColors(dark: Bool) -> Theme.Popup? {
        let chosen = theme(named: string("autocomplete.theme"))
        if let chosen, chosen.appearance == .system {
            return theme(named: dark ? "dark" : "light")?.popup
        }
        // The completion list falls back to dark for a name it does not know.
        return chosen?.popup ?? theme(named: "dark")?.popup
    }
}
