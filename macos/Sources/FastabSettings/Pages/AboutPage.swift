import SettingsCore
import SwiftUI

struct AboutPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        let version = model.hello?.version ?? ""
        let doctor = "\(model.hello?.cli ?? "ftab") doctor"
        let links = model.hello?.links
        VStack(spacing: 4) {
            AppIcon(side: 72)
            Text(verbatim: "FasTab").font(.system(size: 20, weight: .bold)).padding(.top, 4)
            HStack(spacing: 8) {
                Text(model.text("Version \(version)", "版本 \(version)"))
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                CopyButton(text: "FasTab \(version)", label: model.text("Copy", "复制"))
                    .controlSize(.small)
            }
        }
        .frame(maxWidth: .infinity)
        Grid(horizontalSpacing: PageLayout.gap, verticalSpacing: PageLayout.gap) {
            GridRow {
                LinkTile((.home, .blue), model.text("Homepage", "项目主页"), links?.homepage)
                LinkTile((.star, .purple), model.text("Release Notes", "发行说明"), links?.releases)
                LinkTile((.feedback, .orange), model.text("Feedback", "反馈问题"), links?.issues)
            }
            GridRow {
                LinkTile(
                    (.lock, .green), model.text("Privacy Policy", "隐私政策"), "https://fastab.app/privacy-policy")
                LinkTile((.document, .gray), model.text("Licenses", "开源许可证")) { model.perform(.openLicenses) }
                LinkTile(
                    copiedDoctor ? (.check, .green) : (.pulse, .teal),
                    copiedDoctor ? model.text("Copied", "已复制") : model.text("Copy “\(doctor)”", "复制“\(doctor)”")
                ) {
                    copy(doctor)
                }
                .help(
                    model.text(
                        "Run it in your terminal to inspect permissions and engine status",
                        "在终端运行以检查权限、Shell 集成和补全引擎"))
            }
        }
        VStack(spacing: 4) {
            Text(model.text("MIT License. Built on the work of:", "MIT 许可。基于以下项目："))
            HStack(spacing: 14) {
                Link(destination: URL(string: "https://github.com/chen86860/easy-complete")!) {
                    Text(verbatim: "Easy Complete")
                }
                Link(destination: URL(string: "https://github.com/aws/amazon-q-developer-cli")!) {
                    Text(verbatim: "Amazon Q Developer CLI")
                }
                Link(destination: URL(string: "https://github.com/withfig/autocomplete")!) {
                    Text(verbatim: "Fig")
                }
            }
        }
        .font(.system(size: 11))
        .foregroundStyle(.secondary)
        .frame(maxWidth: .infinity)
    }

    @State private var copiedDoctor = false

    private func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        copiedDoctor = true
        Task {
            try? await Task.sleep(for: .seconds(2))
            copiedDoctor = false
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

/// A card that is one button.
private struct LinkTile: View {
    let icon: (Symbol, Color)
    let title: String
    let open: () -> Void
    @State private var hovering = false

    init(_ icon: (Symbol, Color), _ title: String, open: @escaping () -> Void) {
        self.icon = icon
        self.title = title
        self.open = open
    }

    init(_ icon: (Symbol, Color), _ title: String, _ address: String?) {
        self.init(icon, title) {
            if let address, let url = URL(string: address) { NSWorkspace.shared.open(url) }
        }
    }

    var body: some View {
        Button(action: open) {
            VStack(spacing: 8) {
                IconTile(symbol: icon.0, color: icon.1, side: 32)
                Text(title).font(.system(size: 12, weight: .medium))
            }
            .padding(12)
            .frame(maxWidth: .infinity)
            .background(Color.primary.opacity(hovering ? 0.04 : 0), in: RoundedRectangle(cornerRadius: 10))
            .cardBackground()
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
    }
}
