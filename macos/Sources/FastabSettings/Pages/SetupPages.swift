import SettingsCore
import SwiftUI

/// The sidebar is not there yet, so this is the only way to the language.
private struct LanguageBar: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        HStack {
            Spacer()
            Picker(model.text("Display Language", "显示语言"), selection: model.language) {
                ForEach(model.languages) { Text($0.label).tag($0.id) }
            }
            .pickerStyle(.menu)
            .fixedSize()
        }
        .controlSize(.small)
        .padding(.horizontal, 24)
    }
}

struct CheckingPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        VStack {
            // Nothing to choose a language for until the desktop app answers.
            if model.state != nil { LanguageBar() }
            Spacer()
            AppIcon(side: 64)
            Text(model.text("Checking permissions…", "正在检查权限…"))
                .foregroundStyle(.secondary)
            Spacer()
        }
    }
}

struct GatePage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        VStack(spacing: 12) {
            LanguageBar()
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    header
                    rows
                    if let permissions = model.state?.permissions {
                        if permissions.accessibility != .ready, let hint = model.hello?.accessibilityHint {
                            Label {
                                Text(hint.text(zh: model.isChinese))
                                    .fixedSize(horizontal: false, vertical: true)
                            } icon: {
                                Image(.pointer)
                            }
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        }
                        if let error = permissions.error { ErrorText(error) }
                    }
                }
                .padding(.horizontal, 24)
            }
            HStack {
                Spacer()
                CheckAgainButton()
                Button(repairing ? model.text("Working…", "处理中…") : model.text("Fix All", "全部修复")) {
                    model.repairAll()
                }
                .disabled(repairing)
            }
            .padding([.horizontal, .bottom], 24)
        }
    }

    private var repairing: Bool { model.state?.permissions.repairing != nil }

    private var header: some View {
        HStack(spacing: 14) {
            AppIcon(side: 52)
            VStack(alignment: .leading, spacing: 4) {
                Text(model.text("Finish Setup", "完成设置"))
                    .font(.title2.bold())
                    .accessibilityAddTraits(.isHeader)
                Text(
                    model.text(
                        "Grant these so FasTab can show completions in your terminal.",
                        "授予以下权限后，FasTab 才能在终端里显示补全。")
                )
                .foregroundStyle(.secondary)
            }
        }
    }

    private var rows: some View {
        VStack(spacing: 0) {
            ForEach(Permission.allCases, id: \.self) { permission in
                if permission != Permission.allCases.first { Divider().padding(.leading, 48) }
                HStack(spacing: 10) {
                    IconTile(symbol: permission.symbol, color: permission.color, side: 26)
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text(permission.title(model)).fontWeight(.medium)
                            Text(
                                permission.isRequired
                                    ? model.text("Required", "必需") : model.text("Optional", "非必选")
                            )
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 1)
                            .overlay { Capsule().strokeBorder(.separator) }
                        }
                        Text(permission.summary(model))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 8)
                    PermissionControl(permission: permission)
                }
                .padding(12)
            }
        }
        .cardBackground()
    }
}

struct DonePage: View {
    @EnvironmentObject private var model: SettingsModel
    let remaining: Int

    var body: some View {
        VStack(spacing: 12) {
            Image(.checkSeal)
                .font(.system(size: 72))
                .foregroundStyle(.green)
                .accessibilityHidden(true)
            Text(model.text("All Set", "设置完成"))
                .font(.largeTitle.bold())
            Text(
                model.text(
                    "FasTab has what it needs. Open a new terminal window to start using completions.",
                    "FasTab 已获得所需权限，打开一个新的终端窗口即可使用补全。")
            )
            .multilineTextAlignment(.center)
            .foregroundStyle(.secondary)
            .frame(maxWidth: 360)
            HStack {
                Button(model.text("Open Settings", "打开设置")) { model.openSettings() }
                Button(model.text("Done", "完成")) { model.finishSetup() }
                    .keyboardShortcut(.defaultAction)
            }
            .controlSize(.large)
            .padding(.top, 12)
            Text(model.text("Closes automatically in \(remaining)s", "\(remaining) 秒后自动关闭"))
                .font(.caption)
                .monospacedDigit()
                .foregroundStyle(.secondary)
        }
        .padding(24)
    }
}
