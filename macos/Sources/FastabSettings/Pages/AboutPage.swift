import SettingsCore
import SwiftUI

struct AboutPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        let version = model.hello?.version ?? ""
        let doctor = "\(model.hello?.cli ?? "ftab") doctor"
        let links = model.hello?.links
        HStack(spacing: 12) {
            AppIcon(side: 48)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: "FasTab").font(.system(size: 17, weight: .bold))
                HStack(spacing: 6) {
                    Text(model.text("Version \(version)", "版本 \(version)"))
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                    CopyButton(text: "FasTab \(version)", label: model.text("Copy", "复制"))
                }
                .font(.system(size: 12))
            }
        }
        .padding(.leading, 4)
        RowCard {
            Row((.home, .blue), model.text("Project Page", "项目主页")) {
                LinkText(repository(links?.homepage)) { open(links?.homepage) }
            }
            RowDivider()
            Row((.star, .purple), model.text("Release Notes", "发行说明")) {
                LinkText("Releases") { open(links?.releases) }
            }
            RowDivider()
            Row((.feedback, .orange), model.text("Report an Issue", "反馈问题")) {
                LinkText("Issues") { open(links?.issues) }
            }
            RowDivider()
            Row((.lock, .green), model.text("Privacy Policy", "隐私政策")) {
                LinkText("fastab.app") { open(PageLinks.privacy) }
            }
            RowDivider()
            Row(
                (.pulse, .teal), model.text("Diagnostics", "诊断命令"),
                model.text("Run it in a terminal when completions fail", "补全不正常时，在终端运行它")
            ) {
                CopyButton(text: doctor, label: model.text("Copy \(doctor)", "复制 \(doctor)"))
            }
            RowDivider()
            Row((.document, .gray), model.text("Licenses", "许可证")) {
                LinkText("MIT") { model.perform(.openLicenses) }
            }
        }
        HStack(spacing: 4) {
            Text(model.text("Built on", "基于"))
            credit("Easy Complete", "https://github.com/chen86860/easy-complete")
            Text(verbatim: "·")
            credit("Amazon Q Developer CLI", "https://github.com/aws/amazon-q-developer-cli")
            Text(verbatim: "·")
            credit("Fig", "https://github.com/withfig/autocomplete")
        }
        .font(.system(size: 11))
        .foregroundStyle(.secondary)
        .padding(.leading, 6)
        .padding(.top, -7)
    }

    private func credit(_ name: String, _ address: String) -> some View {
        Button(name) { open(address) }.buttonStyle(.link)
    }

    /// "owner/name" of a GitHub address.
    private func repository(_ address: String?) -> String {
        guard let path = address.flatMap(URL.init(string:))?.path.dropFirst(), !path.isEmpty else { return "GitHub" }
        return String(path)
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
        .buttonStyle(.link)
        .fixedSize()
        .task(id: copies) {
            // Another copy starts the two seconds again.
            guard copied, (try? await Task.sleep(for: .seconds(2))) != nil else { return }
            copied = false
        }
    }
}
