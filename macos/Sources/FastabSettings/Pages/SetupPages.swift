import SettingsCore
import SwiftUI

/// The tabs are not there yet, so this is the only way to the language.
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
                VStack(alignment: .leading, spacing: 10) {
                    header.padding(.bottom, 8)
                    PermissionRows(showsLinks: false)
                    if let permissions = model.state?.permissions {
                        if permissions.accessibility != .ready, let hint = model.hello?.accessibilityHint {
                            Note(hint.text(zh: model.isChinese))
                        }
                        if let error = permissions.error { ErrorText(error) }
                    }
                }
                .padding(.horizontal, 32)
            }
            HStack {
                Spacer()
                CheckAgainButton()
                Button(repairing ? model.text("Working…", "处理中…") : model.text("Fix All", "全部修复")) {
                    model.repairAll()
                }
                .disabled(repairing)
            }
            .padding(.horizontal, 32)
            .padding(.bottom, 24)
        }
        .font(.system(size: 13))
    }

    private var repairing: Bool { model.state?.permissions.repairing != nil }

    private var header: some View {
        HStack(spacing: 14) {
            AppIcon(side: 56)
            VStack(alignment: .leading, spacing: 4) {
                Text(model.text("Finish Setup", "完成设置"))
                    .font(.system(size: 20, weight: .bold))
                    .accessibilityAddTraits(.isHeader)
                Text(
                    model.text(
                        "Allow these so FasTab can show completions in your terminal.",
                        "允许以下权限后，FasTab 才能在终端里显示补全。")
                )
                .foregroundStyle(.secondary)
            }
        }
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
