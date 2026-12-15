import SettingsCore
import SwiftUI

/// Where things stand. The release, its notes and every action on it are in the
/// update window, which opens when a check has a result.
struct UpdatesPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        if let update = model.state?.update {
            VStack(spacing: 8) {
                AppIcon(side: 72)
                Text(verbatim: "FasTab \(model.hello?.version ?? "")")
                    .font(.system(size: 17, weight: .bold))
                Text(status(update))
                    .font(.system(size: 12))
                    .foregroundStyle(color(update.phase))
                button(update)
                    .controlSize(.large)
                    .padding(.top, 6)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 10)
        }
        TileGrid {
            GridRow {
                ToggleTile(
                    (.refresh, .green), model.text("Check Automatically", "自动检查更新"),
                    model.text("Looks for new versions in the background", "在后台定期检查新版本"),
                    isOn: model.toggle("app.disableAutoupdates", inverted: true))
                ChoiceTile(
                    (.calendar, .orange), model.text("Check Frequency", "检查频率"),
                    choices: [
                        Choice(id: "daily", label: model.text("Daily", "每天")),
                        Choice(id: "weekly", label: model.text("Weekly", "每周")),
                        Choice(id: "monthly", label: model.text("Monthly", "每月")),
                    ], selection: model.choice("app.updateInterval")
                )
                .inactive(model.bool("app.disableAutoupdates"))
            }
        }
    }

    @ViewBuilder private func button(_ update: UpdateStatus) -> some View {
        if update.release != nil {
            Button(model.text("View Update", "查看更新")) { model.showUpdate() }
                .buttonStyle(.borderedProminent)
        } else {
            Button(
                update.phase == .checking
                    ? model.text("Checking…", "检查中…") : model.text("Check Now", "检查更新")
            ) {
                model.perform(.checkUpdate)
            }
            .disabled(update.phase == .checking)
        }
    }

    private func color(_ phase: UpdateStatus.Phase) -> Color {
        switch phase {
        case .idle, .checking: .secondary
        case .upToDate: .green
        case .available, .downloading, .installing: model.accent ?? .accentColor
        case .failed: .red
        }
    }

    private func status(_ update: UpdateStatus) -> String {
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
            return update.release == nil
                ? model.text("Could not check for updates", "检查更新失败")
                : model.text("The update did not finish", "更新未完成")
        }
    }
}
