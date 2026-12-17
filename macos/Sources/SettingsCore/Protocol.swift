import Foundation

// One JSON value per line, between this app and the desktop app. The other end
// is `settings_session.rs` and `settings_process.rs`; both are tested against
// `crates/fastab_desktop/testdata/settings-protocol.json`.

public enum HostMessage: Equatable, Sendable {
    case hello(Hello)
    case state(HostState)
    /// Bring the window forward, on `path`'s page when one is named.
    case show(path: String?)
    case close
}

extension HostMessage: Decodable {
    private enum Key: String, CodingKey {
        case hello = "Hello"
        case state = "State"
        case show = "Show"
    }

    private struct Show: Decodable {
        let path: String?
    }

    public init(from decoder: any Decoder) throws {
        if let name = try? decoder.singleValueContainer().decode(String.self) {
            guard name == "Close" else {
                throw DecodingError.dataCorrupted(
                    .init(codingPath: decoder.codingPath, debugDescription: "Unknown message \(name)"))
            }
            self = .close
            return
        }
        let container = try decoder.container(keyedBy: Key.self)
        if container.contains(.hello) {
            self = .hello(try container.decode(Hello.self, forKey: .hello))
        } else if container.contains(.state) {
            self = .state(try container.decode(HostState.self, forKey: .state))
        } else {
            self = .show(path: try container.decode(Show.self, forKey: .show).path)
        }
    }
}

public struct Localized: Decodable, Equatable, Sendable {
    public let en: String
    public let zh: String

    public init(en: String, zh: String) {
        self.en = en
        self.zh = zh
    }

    public func text(zh useChinese: Bool) -> String {
        useChinese ? zh : en
    }
}

public struct Hello: Decodable, Equatable, Sendable {
    public struct Links: Decodable, Equatable, Sendable {
        public let homepage: String
        public let releases: String
        public let issues: String
    }

    public let `protocol`: Int
    public let version: String
    public let cli: String
    public let accessibilityHint: Localized
    public let links: Links
    public let themes: [Theme]
}

/// Colors are `0xRRGGBB`.
public struct Theme: Decodable, Equatable, Sendable, Identifiable {
    public enum Appearance: String, Decodable, Sendable {
        case system, light, dark
    }

    public struct Popup: Decodable, Equatable, Sendable {
        public let background: UInt32
        public let border: UInt32
        public let text: UInt32
        public let muted: UInt32
        public let selected: UInt32
        public let selectedText: UInt32
    }

    public let id: String
    public let name: Localized
    public let appearance: Appearance
    public let popup: Popup?
}

public struct HostState: Decodable, Equatable, Sendable {
    public var settings: [String: SettingValue]
    public var permissions: Permissions
    public var loginItem: LoginItem
    public var update: UpdateStatus
}

public enum SettingValue: Codable, Equatable, Sendable {
    case bool(Bool)
    case int(Int)
    case string(String)

    public init(from decoder: any Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let value = try? container.decode(Bool.self) {
            self = .bool(value)
        } else if let value = try? container.decode(Int.self) {
            self = .int(value)
        } else {
            self = .string(try container.decode(String.self))
        }
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .bool(let value): try container.encode(value)
        case .int(let value): try container.encode(value)
        case .string(let value): try container.encode(value)
        }
    }
}

public enum Permission: String, Codable, CaseIterable, Sendable {
    case accessibility, shell, inputMethod

    /// The input method is only for terminals that report no caret.
    public var isRequired: Bool { self != .inputMethod }
}

public enum PermissionStatus: String, Decodable, Sendable {
    case checking, ready, missing, error

    public var needsRepair: Bool { self == .missing || self == .error }
}

public struct Permissions: Decodable, Equatable, Sendable {
    public var accessibility: PermissionStatus
    public var shell: PermissionStatus
    public var inputMethod: PermissionStatus
    public var error: String?
    public var repairing: Permission?
    /// Set while the card beside System Settings is wanted.
    public var guide: GuideKind?

    public init(
        accessibility: PermissionStatus, shell: PermissionStatus, inputMethod: PermissionStatus,
        error: String? = nil, repairing: Permission? = nil, guide: GuideKind? = nil
    ) {
        self.accessibility = accessibility
        self.shell = shell
        self.inputMethod = inputMethod
        self.error = error
        self.repairing = repairing
        self.guide = guide
    }

    public subscript(permission: Permission) -> PermissionStatus {
        switch permission {
        case .accessibility: accessibility
        case .shell: shell
        case .inputMethod: inputMethod
        }
    }

    public var isChecking: Bool { accessibility == .checking || shell == .checking }
    public var allRequiredReady: Bool { accessibility == .ready && shell == .ready }

    /// The first required permission still to be granted.
    public var next: Permission? {
        Permission.allCases.first { $0.isRequired && self[$0].needsRepair }
    }
}

public struct LoginItem: Decodable, Equatable, Sendable {
    public var enabled: Bool
    public var error: String?
}

public struct UpdateStatus: Decodable, Equatable, Sendable {
    public enum Phase: String, Decodable, Sendable {
        case idle, checking, upToDate, available, downloading, installing, failed
    }

    public struct Release: Decodable, Equatable, Sendable {
        public let version: String
        public let pageUrl: String
        public let notesEn: [String]
        public let notesZh: [String]
    }

    public var phase: Phase
    public var message: String?
    public var release: Release?
    public var received: UInt64
    public var total: UInt64
    public var lastCheck: Int64?

    /// The same, however much of the download has arrived.
    public var withoutProgress: UpdateStatus {
        var status = self
        status.received = 0
        status.total = 0
        return status
    }

    public var isWorking: Bool { phase == .downloading || phase == .installing }

    public var fraction: Double {
        guard phase == .downloading else { return phase == .installing ? 1 : 0 }
        return total > 0 ? min(Double(received) / Double(total), 1) : 0
    }
}

/// From this app to the desktop app.
public enum Request: Equatable, Sendable {
    case shown
    case quit
    case set(key: String, value: SettingValue)
    case setLaunchAtLogin(Bool)
    /// `reset` shows "Checking" meanwhile.
    case checkPermissions(reset: Bool)
    case repair(Permission)
    case repairAll
    /// The card was closed, or System Settings was.
    case closeGuide
    /// Have macOS ask for Accessibility once more.
    case promptAgain
    case checkUpdate
    case installUpdate
    case cancelUpdate
    case skipUpdate
    case openLicenses
}

extension Request: Encodable {
    private struct Name: CodingKey {
        let stringValue: String
        var intValue: Int? { nil }
        init(_ name: String) { stringValue = name }
        init?(stringValue: String) { self.init(stringValue) }
        init?(intValue: Int) { nil }
    }

    public func encode(to encoder: any Encoder) throws {
        func name(_ value: String) throws {
            var container = encoder.singleValueContainer()
            try container.encode(value)
        }
        func fields(_ value: String) -> KeyedEncodingContainer<Name> {
            var container = encoder.container(keyedBy: Name.self)
            return container.nestedContainer(keyedBy: Name.self, forKey: Name(value))
        }
        switch self {
        case .shown: try name("Shown")
        case .quit: try name("Quit")
        case .set(let key, let value):
            var container = fields("Set")
            try container.encode(key, forKey: Name("key"))
            try container.encode(value, forKey: Name("value"))
        case .setLaunchAtLogin(let enabled):
            var container = fields("SetLaunchAtLogin")
            try container.encode(enabled, forKey: Name("enabled"))
        case .checkPermissions(let reset):
            var container = fields("CheckPermissions")
            try container.encode(reset, forKey: Name("reset"))
        case .repair(let permission):
            var container = fields("Repair")
            try container.encode(permission, forKey: Name("permission"))
        case .repairAll: try name("RepairAll")
        case .closeGuide: try name("CloseGuide")
        case .promptAgain: try name("PromptAgain")
        case .checkUpdate: try name("CheckUpdate")
        case .installUpdate: try name("InstallUpdate")
        case .cancelUpdate: try name("CancelUpdate")
        case .skipUpdate: try name("SkipUpdate")
        case .openLicenses: try name("OpenLicenses")
        }
    }
}
