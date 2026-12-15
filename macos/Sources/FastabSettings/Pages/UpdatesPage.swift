import SettingsCore
import SwiftUI

struct UpdatesPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        let version = model.hello?.version ?? ""
        Section {
            if let update = model.state?.update { SoftwareUpdateRow(update: update) }
            Toggle(isOn: model.toggle("app.disableAutoupdates", inverted: true)) {
                RowLabel(
                    symbol: .refresh, color: .green, title: model.text("Check Automatically", "自动检查更新"),
                    detail: model.text(
                        "Periodically check for new versions in the background", "在后台定期检查新版本"))
            }
            ChoiceRow(
                key: "app.updateInterval",
                choices: [
                    Choice(id: "daily", label: model.text("Daily", "每天")),
                    Choice(id: "weekly", label: model.text("Weekly", "每周")),
                    Choice(id: "monthly", label: model.text("Monthly", "每月")),
                ],
                label: RowLabel(symbol: .calendar, color: .orange, title: model.text("Check Frequency", "检查频率"))
            )
            .disabled(model.bool("app.disableAutoupdates"))
        } footer: {
            Text(model.text("Current version: v\(version)", "当前版本：v\(version)"))
                .font(.caption)
                .foregroundStyle(.secondary)
        }
        if let update = model.state?.update, let release = update.release {
            Section(model.text("Release Details", "更新详情")) {
                ReleaseCard(release: release, update: update, current: version)
            }
        }
    }
}

/// Where things stand. While a release is on offer the card below has every
/// action, so none appears twice.
private struct SoftwareUpdateRow: View {
    @EnvironmentObject private var model: SettingsModel
    let update: UpdateStatus

    var body: some View {
        HStack(spacing: 10) {
            IconTile(symbol: .download, color: .blue)
            VStack(alignment: .leading, spacing: 2) {
                Text(model.text("Software Update", "软件更新"))
                Text(status)
                    .font(.caption)
                    .foregroundStyle(color)
                    .textSelection(.enabled)
            }
            Spacer()
            if update.release == nil {
                Button(buttonLabel) { model.perform(.checkUpdate) }
                    .disabled(update.phase == .checking)
            }
        }
    }

    private var buttonLabel: String {
        switch update.phase {
        case .checking: model.text("Checking…", "检查中…")
        case .failed: model.text("Try Again", "重试检查")
        default: model.text("Check Now", "检查更新")
        }
    }

    private var color: Color {
        switch update.phase {
        case .idle, .checking: .secondary
        case .upToDate: .green
        case .available, .downloading, .installing: .accentColor
        case .failed: .red
        }
    }

    private var status: String {
        switch update.phase {
        case .idle:
            guard let lastCheck = update.lastCheck else { return model.text("Never checked", "尚未检查过更新") }
            let time = Format.checkTime(lastCheck, zh: model.isChinese)
            return model.text("Last checked: \(time)", "上次检查：\(time)")
        case .checking:
            return model.text("Checking for updates…", "正在检查更新…")
        case .upToDate:
            return model.text("FasTab is up to date", "已是最新版本")
        case .available:
            let version = update.release?.version ?? ""
            return model.text("New version available: v\(version)", "有新版本可用：v\(version)")
        case .downloading:
            let percent = Int(update.fraction * 100)
            return model.text("Downloading update… \(percent)%", "正在下载更新… \(percent)%")
        case .installing:
            return model.text("Verifying and installing…", "正在验证并安装更新…")
        case .failed:
            // The card has the whole message when there is a release.
            return update.release == nil
                ? update.message ?? "" : model.text("The update did not finish", "更新未完成")
        }
    }
}

private struct ReleaseCard: View {
    @EnvironmentObject private var model: SettingsModel
    let release: UpdateStatus.Release
    let update: UpdateStatus
    let current: String

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                AppIcon(side: 44)
                VStack(alignment: .leading, spacing: 2) {
                    Text(
                        model.text(
                            "FasTab v\(release.version) is available", "发现新版本 FasTab v\(release.version)")
                    )
                    .font(.headline)
                    Text(
                        model.text(
                            "Currently on v\(current) · Replaces in place and relaunches",
                            "当前版本 v\(current) · 将自动替换并重启")
                    )
                    .font(.caption)
                    .foregroundStyle(.secondary)
                }
            }
            notes
            if update.phase == .failed, let message = update.message { ErrorText(message) }
            Label(
                model.text(
                    "Signature-verified before replacing. Settings and unchanged IME sessions stay intact.",
                    "更新前会校验签名并保留现有配置；若输入法未变化，已打开的终端无需重连。"),
                systemImage: Symbol.shield.rawValue
            )
            .font(.caption)
            .foregroundStyle(.secondary)
            actions
        }
        .padding(.vertical, 4)
    }

    @ViewBuilder private var notes: some View {
        let notes = model.isChinese ? release.notesZh : release.notesEn
        if notes.isEmpty {
            if let url = URL(string: release.pageUrl) {
                Link(model.text("View Release Notes on GitHub", "在 GitHub 查看更新说明"), destination: url)
            }
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(Array(notes.enumerated()), id: \.offset) { _, note in
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            Text(verbatim: "•").foregroundStyle(.secondary)
                            Text(note).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
            }
            .frame(maxHeight: 160)
        }
    }

    @ViewBuilder private var actions: some View {
        if update.isWorking {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    if update.phase == .downloading && update.total > 0 {
                        ProgressView(value: update.fraction)
                    } else {
                        ProgressView().progressViewStyle(.linear)
                    }
                    Text(progress)
                        .font(.caption)
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
                Button(model.text("Cancel", "取消")) { model.perform(.cancelUpdate) }
                    .disabled(update.phase == .installing)
            }
        } else {
            HStack {
                Spacer()
                Button(model.text("Skip This Version", "跳过此版本")) { model.perform(.skipUpdate) }
                Button(
                    update.phase == .failed
                        ? model.text("Retry Install", "重试安装")
                        : model.text("Install & Relaunch", "安装并重启")
                ) {
                    model.perform(.installUpdate)
                }
                .keyboardShortcut(.defaultAction)
            }
        }
    }

    private var progress: String {
        if update.phase == .installing {
            return model.text("Verifying signature and installing…", "正在校验签名并安装…")
        }
        let received = Format.megabytes(update.received)
        return update.total > 0 ? "\(received) / \(Format.megabytes(update.total))" : received
    }
}
