import SettingsCore
import SwiftUI

struct AboutPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        let version = model.hello?.version ?? ""
        let doctor = "\(model.hello?.cli ?? "ftab") doctor"
        Section {
            HStack(spacing: 14) {
                AppIcon(side: 52)
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: "FasTab").font(.title3.bold())
                    Text(verbatim: "FasTab for Mac · v\(version)").foregroundStyle(.secondary)
                }
                Spacer()
                CopyButton(
                    text: "FasTab \(version)", label: model.text("Copy Version", "复制版本号"))
            }
        }
        Section(model.text("Troubleshooting", "故障排查")) {
            HStack(spacing: 10) {
                RowLabel(
                    symbol: .pulse, color: .teal, title: model.text("Built-in Diagnostic", "内置诊断命令"),
                    detail: model.text(
                        "Run in your terminal to inspect permissions and engine status",
                        "在终端运行以检查权限、Shell 集成和补全引擎"))
                Spacer()
                Text(verbatim: doctor)
                    .font(.caption.monospaced())
                    .textSelection(.enabled)
                    .fixedSize()
                CopyButton(text: doctor, label: model.text("Copy", "复制"))
            }
        }
        Section {
            LinkRow(
                symbol: .home, color: .blue, title: model.text("Homepage", "项目主页"), detail: "GitHub",
                address: model.hello?.links.homepage)
            LinkRow(
                symbol: .star, color: .purple, title: model.text("Release Notes", "发行说明"), detail: "Releases",
                address: model.hello?.links.releases)
            LinkRow(
                symbol: .feedback, color: .orange, title: model.text("Feedback", "反馈问题"), detail: "Issues",
                address: model.hello?.links.issues)
            LinkRow(
                symbol: .lock, color: .green, title: model.text("Privacy Policy", "隐私政策"),
                detail: "fastab.app", address: "https://fastab.app/privacy-policy")
            LinkRow(
                symbol: .document, color: .gray, title: model.text("Open Source Licenses", "开源许可证"),
                detail: "MIT"
            ) {
                model.perform(.openLicenses)
            }
        } header: {
            Text(model.text("Links", "链接"))
        } footer: {
            Text(
                model.text(
                    "MIT License. Forked from Easy Complete, based on Amazon Q Developer CLI and Fig.",
                    "MIT 许可。Fork 自 Easy Complete，基于 Amazon Q Developer CLI 与 Fig。")
            )
            .font(.caption)
            .foregroundStyle(.secondary)
        }
        Section(model.text("Acknowledgments", "致谢")) {
            LinkRow(
                title: "Easy Complete", detail: "chen86860/easy-complete",
                address: "https://github.com/chen86860/easy-complete")
            LinkRow(
                title: "Amazon Q Developer CLI", detail: "aws/amazon-q-developer-cli",
                address: "https://github.com/aws/amazon-q-developer-cli")
            LinkRow(
                title: "Fig", detail: "withfig/autocomplete", address: "https://github.com/withfig/autocomplete")
        }
    }
}

private struct CopyButton: View {
    @EnvironmentObject private var model: SettingsModel
    let text: String
    let label: String
    @State private var copies = 0
    @State private var copied = false

    var body: some View {
        Button(copied ? model.text("Copied", "已复制") : label) {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
            copied = true
            copies += 1
        }
        .fixedSize()
        .task(id: copies) {
            // Another copy starts the two seconds again.
            guard copied, (try? await Task.sleep(for: .seconds(2))) != nil else { return }
            copied = false
        }
    }
}

private struct LinkRow: View {
    let symbol: Symbol?
    let color: Color
    let title: String
    let detail: String
    let open: () -> Void

    init(
        symbol: Symbol? = nil, color: Color = .gray, title: String, detail: String,
        open: @escaping () -> Void
    ) {
        self.symbol = symbol
        self.color = color
        self.title = title
        self.detail = detail
        self.open = open
    }

    init(symbol: Symbol? = nil, color: Color = .gray, title: String, detail: String, address: String?) {
        self.init(symbol: symbol, color: color, title: title, detail: detail) {
            if let address, let url = URL(string: address) { NSWorkspace.shared.open(url) }
        }
    }

    var body: some View {
        Button(action: open) {
            HStack(spacing: 10) {
                if let symbol { IconTile(symbol: symbol, color: color) }
                Text(title)
                Spacer()
                Text(detail).foregroundStyle(.secondary)
                Image(systemName: "chevron.right")
                    .imageScale(.small)
                    .foregroundStyle(.tertiary)
                    .accessibilityHidden(true)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(.isLink)
    }
}
