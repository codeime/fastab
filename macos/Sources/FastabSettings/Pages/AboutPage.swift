import SettingsCore
import SwiftUI

struct AboutPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        let version = model.hello?.version ?? ""
        let doctor = "\(model.hello?.cli ?? "ftab") doctor"
        HStack(spacing: 10) {
            AppIcon(side: 44)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: "FasTab").font(.system(size: 17, weight: .bold))
                Text(verbatim: "FasTab for Mac · v\(version)")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
            }
            Spacer()
            CopyButton(text: "FasTab \(version)", label: model.text("Copy Version", "复制版本号"))
                .controlSize(.small)
        }
        .padding(.horizontal, 6)
        Card(model.text("Troubleshooting", "故障排查")) {
            Row(
                (.pulse, .teal), model.text("Built-in Diagnostic", "内置诊断命令"),
                model.text(
                    "Run in your terminal to inspect permissions and engine status",
                    "在终端运行以检查权限、Shell 集成和补全引擎")
            ) {
                Text(verbatim: doctor)
                    .font(.system(size: 11, design: .monospaced))
                    .textSelection(.enabled)
                    .fixedSize()
                CopyButton(text: doctor, label: model.text("Copy", "复制"))
            }
        }
        Card(model.text("Links", "链接")) {
            let links = model.hello?.links
            LinkRow((.home, .blue), model.text("Homepage", "项目主页"), "GitHub", links?.homepage)
            LinkRow((.star, .purple), model.text("Release Notes", "发行说明"), "Releases", links?.releases)
            LinkRow((.feedback, .orange), model.text("Feedback", "反馈问题"), "Issues", links?.issues)
            LinkRow(
                (.lock, .green), model.text("Privacy Policy", "隐私政策"), "fastab.app",
                "https://fastab.app/privacy-policy")
            Row((.document, .gray), model.text("Open Source Licenses", "开源许可证")) {
                Button("MIT ›") { model.perform(.openLicenses) }
                    .buttonStyle(.link)
            }
        } note: {
            Text(
                model.text(
                    "MIT License. Forked from Easy Complete, based on Amazon Q Developer CLI and Fig.",
                    "MIT 许可。Fork 自 Easy Complete，基于 Amazon Q Developer CLI 与 Fig。"))
        }
        Card(model.text("Acknowledgments", "致谢")) {
            LinkRow(
                nil, "Easy Complete", "chen86860/easy-complete", "https://github.com/chen86860/easy-complete")
            LinkRow(
                nil, "Amazon Q Developer CLI", "aws/amazon-q-developer-cli",
                "https://github.com/aws/amazon-q-developer-cli")
            LinkRow(nil, "Fig", "withfig/autocomplete", "https://github.com/withfig/autocomplete")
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
    let icon: (Symbol, Color)?
    let title: String
    let label: String
    let address: String?

    init(_ icon: (Symbol, Color)?, _ title: String, _ label: String, _ address: String?) {
        self.icon = icon
        self.title = title
        self.label = label
        self.address = address
    }

    var body: some View {
        Row(icon, title) {
            if let address, let url = URL(string: address) {
                Link("\(label) ›", destination: url)
            }
        }
    }
}
