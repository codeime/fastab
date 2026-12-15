import SettingsCore
import SwiftUI

struct UpdatePrompt: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 14) {
                AppIcon(side: 60)
                VStack(alignment: .leading, spacing: 3) {
                    Text(title)
                        .font(.system(size: 16, weight: .semibold))
                        .accessibilityAddTraits(.isHeader)
                    Text(subtitle)
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            if let update = model.state?.update, let release = update.release {
                ReleaseDetails(update: update, release: release)
            } else {
                plainActions
            }
        }
        .padding(.top, 34)
        .padding(.horizontal, 24)
        .padding(.bottom, 22)
        .frame(width: 480)
        .tint(model.accent)
    }

    private var phase: UpdateStatus.Phase { model.state?.update.phase ?? .checking }
    private var version: String { model.hello?.version ?? "" }

    private var title: String {
        if let release = model.state?.update.release {
            return model.text("Fastab v\(release.version) is available", "发现新版本 Fastab v\(release.version)")
        }
        return switch phase {
        case .upToDate: model.text("Fastab is up to date", "已是最新版本")
        case .failed: model.text("Could not check for updates", "检查更新失败")
        default: model.text("Checking for updates…", "正在检查更新…")
        }
    }

    private var subtitle: String {
        if model.state?.update.release != nil {
            return model.text(
                "Currently on v\(version) · Replaces in place and relaunches",
                "当前版本 v\(version) · 将自动替换并重启")
        }
        if phase == .failed, let message = model.state?.update.message { return message }
        return model.text("Current version: v\(version)", "当前版本：v\(version)")
    }

    /// Without a release there is nothing to decide.
    private var plainActions: some View {
        HStack(spacing: 10) {
            switch phase {
            case .upToDate:
                Spacer()
                Button(model.text("OK", "好")) { model.closeUpdate() }
                    .keyboardShortcut(.defaultAction)
            case .failed:
                Spacer()
                Button(model.text("Close", "关闭")) { model.closeUpdate() }
                    .keyboardShortcut(.cancelAction)
                Button(model.text("Try Again", "重试")) { model.perform(.checkUpdate) }
                    .keyboardShortcut(.defaultAction)
            default:
                ProgressView().progressViewStyle(.linear)
                Button(model.text("Close", "关闭")) { model.closeUpdate() }
                    .keyboardShortcut(.cancelAction)
            }
        }
        .controlSize(.large)
        .frame(height: 34)
    }
}

private struct ReleaseDetails: View {
    @EnvironmentObject private var model: SettingsModel
    let update: UpdateStatus
    let release: UpdateStatus.Release

    var body: some View {
        notes
        Label(
            model.text(
                "Signature-verified before replacing. Settings and unchanged IME sessions stay intact.",
                "更新前会校验签名并保留现有配置；若输入法未变化，已打开的终端无需重连。"),
            systemImage: Symbol.lock.rawValue
        )
        .font(.system(size: 11.5))
        .foregroundStyle(.secondary)
        .fixedSize(horizontal: false, vertical: true)
        if update.phase == .failed, let message = update.message { ErrorText(message) }
        // One height for both, so that the window stays still when work starts.
        Group {
            if update.isWorking { progress } else { actions }
        }
        .controlSize(.large)
        .frame(height: 34)
    }

    @ViewBuilder private var notes: some View {
        let notes = model.isChinese ? release.notesZh : release.notesEn
        if notes.isEmpty {
            if let url = URL(string: release.pageUrl) {
                Link(model.text("View Release Notes on GitHub", "在 GitHub 查看更新说明"), destination: url)
            }
        } else {
            UpTo(height: 190) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(Array(notes.enumerated()), id: \.offset) { _, note in
                            HStack(alignment: .firstTextBaseline, spacing: 6) {
                                Text(verbatim: "•").foregroundStyle(.secondary)
                                Text(note).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                    .font(.system(size: 12.5))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(10)
                    .textSelection(.enabled)
                }
            }
            .cardBackground()
        }
    }

    private var progress: some View {
        HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 2) {
                if update.phase == .downloading && update.total > 0 {
                    ProgressView(value: update.fraction)
                } else {
                    ProgressView().progressViewStyle(.linear)
                }
                Text(progressText)
                    .font(.system(size: 11))
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }
            .controlSize(.regular)
            Button(model.text("Cancel", "取消")) { model.perform(.cancelUpdate) }
                .keyboardShortcut(.cancelAction)
                .disabled(update.phase == .installing)
        }
    }

    private var actions: some View {
        HStack(spacing: 10) {
            Button(model.text("Skip This Version", "跳过此版本")) { model.skipUpdate() }
                .buttonStyle(.link)
            Spacer()
            Button(model.text("Later", "稍后")) { model.closeUpdate() }
                .keyboardShortcut(.cancelAction)
            Button(
                update.phase == .failed
                    ? model.text("Retry Install", "重试安装") : model.text("Install & Relaunch", "安装并重启")
            ) {
                model.perform(.installUpdate)
            }
            .keyboardShortcut(.defaultAction)
        }
    }

    private var progressText: String {
        if update.phase == .installing {
            return model.text("Verifying signature and installing…", "正在校验签名并安装…")
        }
        let received = Format.megabytes(update.received)
        return update.total > 0 ? "\(received) / \(Format.megabytes(update.total))" : received
    }
}

/// As tall as its content, up to a limit. A `maxHeight` frame would always take
/// the whole of it.
private struct UpTo: Layout {
    let height: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let content = subviews.first else { return .zero }
        let ideal = content.sizeThatFits(ProposedViewSize(width: proposal.width, height: nil))
        return CGSize(width: proposal.width ?? ideal.width, height: min(ideal.height, height))
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
    ) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }
}
