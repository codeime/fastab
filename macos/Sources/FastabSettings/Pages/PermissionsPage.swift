import SettingsCore
import SwiftUI

struct PermissionsPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        Grid(horizontalSpacing: PageLayout.gap) {
            GridRow {
                ForEach(Permission.allCases, id: \.self) { card($0) }
            }
        }
        if let permissions = model.state?.permissions {
            if permissions.accessibility.needsRepair {
                // Where macOS keeps it, which takes more than a card's width.
                Text(Permission.accessibility.guide(model))
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let error = permissions.error { ErrorText(error) }
        }
        HStack {
            Spacer()
            CheckAgainButton()
        }
    }

    private func card(_ permission: Permission) -> some View {
        VStack(spacing: 10) {
            IconTile(symbol: permission.symbol, color: permission.color, side: 44)
                .padding(.top, 6)
            VStack(spacing: 4) {
                Text(permission.title(model)).font(.system(size: 13, weight: .semibold))
                RequirementTag(permission: permission)
            }
            Text(permission.summary(model))
                .font(.system(size: 11))
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 4)
            PermissionControl(permission: permission)
                .frame(minHeight: 24)
        }
        .padding(14)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .cardBackground()
    }
}

struct RequirementTag: View {
    @EnvironmentObject private var model: SettingsModel
    let permission: Permission

    var body: some View {
        Text(permission.isRequired ? model.text("Required", "必需") : model.text("Optional", "非必选"))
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
        case .accessibility: model.text("Accessibility", "辅助功能权限")
        case .shell: model.text("Shell Integration", "Shell 集成")
        case .inputMethod: model.text("Input Method", "输入法集成")
        }
    }

    /// One line; the long one names where macOS keeps the setting.
    func summary(_ model: SettingsModel) -> String {
        switch self {
        case .accessibility:
            model.text("Reads the focused terminal to place completions.", "读取聚焦的终端窗口，定位补全弹窗。")
        case .shell:
            model.text("Adds hooks to .zshrc / .bashrc.", "在 .zshrc / .bashrc 中安装钩子。")
        case .inputMethod:
            model.text("Cursor tracking in Kitty, Ghostty and others.", "Kitty、Ghostty 等终端的光标跟踪。")
        }
    }

    func guide(_ model: SettingsModel) -> String {
        switch self {
        case .accessibility:
            model.hello?.accessibilityGuide.text(zh: model.isChinese) ?? summary(model)
        case .shell:
            model.text(
                "Injects hooks into .zshrc / .bashrc so FasTab can track your shell state.",
                "向 .zshrc / .bashrc 注入钩子，使 FasTab 能够跟踪 Shell 状态。")
        case .inputMethod:
            model.text(
                "Optional cursor tracking in Kitty, Alacritty, Zed, Ghostty, WezTerm, and Otty.",
                "可选：用于 Kitty、Alacritty、Zed、Ghostty、WezTerm 和 Otty 的光标跟踪。")
        }
    }

    func repairLabel(_ model: SettingsModel) -> String {
        switch self {
        case .accessibility: model.text("Grant", "授予权限")
        case .shell: model.text("Install", "安装钩子")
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
