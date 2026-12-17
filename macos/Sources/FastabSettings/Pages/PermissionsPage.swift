import SettingsCore
import SwiftUI
import UniformTypeIdentifiers

struct PermissionsPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        // With a required one missing, the setup page is on show instead.
        HStack(spacing: 12) {
            Image(.check)
                .font(.system(size: 15, weight: .bold))
                .foregroundStyle(.white)
                .frame(width: 32, height: 32)
                .background(.green, in: Circle())
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(model.text("All Set", "一切就绪")).font(.system(size: 15, weight: .semibold))
                Text(model.text("Open a new terminal window to use completions.", "打开新的终端窗口即可使用补全。"))
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
            }
            Spacer()
            CheckAgainButton()
        }
        PermissionRows(showsLinks: true)
        if let error = model.state?.permissions.error { ErrorText(error) }
    }
}

/// The same rows in setup and on the Permissions page.
struct PermissionRows: View {
    @EnvironmentObject private var model: SettingsModel
    let showsLinks: Bool

    private static let side: CGFloat = 34

    var body: some View {
        RowCard {
            ForEach(Permission.allCases, id: \.self) { permission in
                if permission != Permission.allCases.first { RowDivider(side: Self.side) }
                row(permission)
            }
        }
    }

    private func row(_ permission: Permission) -> some View {
        HStack(spacing: 11) {
            IconTile(symbol: permission.symbol, color: permission.color, side: Self.side)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 7) {
                    Text(permission.title(model)).fontWeight(.semibold)
                    RequirementTag(permission: permission)
                }
                HStack(spacing: 5) {
                    Text(permission.summary(model))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    if showsLinks { link(permission) }
                }
                .font(.system(size: 11))
            }
            Spacer(minLength: 8)
            PermissionControl(permission: permission)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(minHeight: 62)
    }

    @ViewBuilder private func link(_ permission: Permission) -> some View {
        switch permission {
        case .accessibility:
            LinkText(model.text("Privacy", "隐私说明")) { open(PageLinks.privacy) }
        case .shell:
            if let file = ShellFile.first {
                LinkText(model.text("View \(file.lastPathComponent)", "查看 \(file.lastPathComponent)")) {
                    ShellFile.open(file)
                }
            }
        case .inputMethod:
            LinkText(model.text("Terminals", "支持的终端")) { open(model.hello?.links.homepage) }
        }
    }
}

private enum ShellFile {
    static let first: URL? = {
        let home = FileManager.default.homeDirectoryForCurrentUser
        return [".zshrc", ".bashrc", ".config/fish/config.fish"].map { home.appendingPathComponent($0) }
            .first { FileManager.default.fileExists(atPath: $0.path) }
    }()

    /// Nothing claims a file without an extension, so name the text editor.
    @MainActor static func open(_ file: URL) {
        guard let editor = NSWorkspace.shared.urlForApplication(toOpen: .plainText) else { return }
        NSWorkspace.shared.open([file], withApplicationAt: editor, configuration: NSWorkspace.OpenConfiguration())
    }
}

struct RequirementTag: View {
    @EnvironmentObject private var model: SettingsModel
    let permission: Permission

    var body: some View {
        Text(permission.isRequired ? model.text("Required", "必需") : model.text("Optional", "可选"))
            .font(.system(size: 10))
            .foregroundStyle(.secondary)
            .padding(.horizontal, 6)
            .padding(.vertical, 1)
            .overlay { Capsule().strokeBorder(Color.primary.opacity(0.15)) }
    }
}

struct CheckAgainButton: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        Button(model.text("Check Again", "重新检查")) {
            model.perform(.checkPermissions(reset: true))
        }
        .disabled(model.state?.permissions.repairing != nil || model.state?.permissions.isChecking == true)
    }
}

/// "Allowed", or the way to grant it.
struct PermissionControl: View {
    @EnvironmentObject private var model: SettingsModel
    let permission: Permission

    var body: some View {
        if let permissions = model.state?.permissions {
            switch permissions[permission] {
            case .ready:
                StatusPill(text: model.text("Allowed", "已允许"), color: .green, symbol: .check)
            case .checking:
                Text(model.text("Checking…", "检查中…")).foregroundStyle(.secondary)
            case .missing, .error:
                HStack(spacing: 8) {
                    if permissions[permission] == .error {
                        StatusPill(text: errorLabel, color: .orange)
                    }
                    // Return grants what has to be granted next.
                    if permissions.next == permission {
                        button(permissions).keyboardShortcut(.defaultAction)
                    } else {
                        button(permissions)
                    }
                }
                .fixedSize()
            }
        }
    }

    private var errorLabel: String {
        permission == .inputMethod
            ? model.text("Check failed", "检查失败") : model.text("Needs attention", "需要处理")
    }

    private func button(_ permissions: Permissions) -> some View {
        Button(
            permissions.repairing == permission
                ? model.text("Working…", "处理中…") : permission.repairLabel(model)
        ) {
            model.repair(permission)
        }
        .disabled(permissions.repairing != nil)
        .accessibilityLabel("\(permission.repairLabel(model)) \(permission.title(model))")
    }
}

@MainActor
extension Permission {
    func title(_ model: SettingsModel) -> String {
        switch self {
        case .accessibility: model.text("Accessibility", "辅助功能")
        case .shell: model.text("Shell Integration", "Shell 集成")
        case .inputMethod: model.text("Input Method", "输入法")
        }
    }

    func summary(_ model: SettingsModel) -> String {
        switch self {
        case .accessibility:
            model.text("Finds the cursor, so the list opens beside it.", "读取当前终端窗口的位置，让补全贴着光标出现")
        case .shell:
            model.text("Adds hooks to .zshrc and .bashrc.", "在 .zshrc 和 .bashrc 中加入钩子")
        case .inputMethod:
            model.text("Follows the cursor in Ghostty, Kitty, Zed and others.", "在 Ghostty、Kitty、Zed 等终端里跟踪光标")
        }
    }

    func repairLabel(_ model: SettingsModel) -> String {
        switch self {
        case .accessibility: model.text("Grant", "前往允许")
        case .shell: model.text("Install", "安装")
        case .inputMethod: model.text("Enable", "启用")
        }
    }

    var symbol: Symbol {
        switch self {
        case .accessibility: .shield
        case .shell: .terminal
        case .inputMethod: .keyboard
        }
    }

    var color: Color {
        switch self {
        case .accessibility: .blue
        case .shell: .purple
        case .inputMethod: .green
        }
    }
}
