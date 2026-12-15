import SettingsCore
import SwiftUI

struct AppearancePage: View {
    @EnvironmentObject private var model: SettingsModel

    private static let fonts = ["Menlo", "Monaco", "Hack", "SF Mono", "JetBrains Mono"]

    var body: some View {
        Section(model.text("Theme", "主题")) {
            ChoiceRow(
                key: "dashboard.theme", choices: themes,
                label: RowLabel(
                    symbol: .appearance, color: .gray, title: model.text("Interface Theme", "界面主题")))
            ChoiceRow(
                key: "autocomplete.theme", choices: themes,
                label: RowLabel(
                    symbol: .sparkle, color: .indigo, title: model.text("Completion Theme", "补全主题"),
                    detail: model.text("Appearance of terminal suggestions", "仅改变终端中补全弹窗的外观")))
            CompletionPreview()
        }
        Section(model.text("Typography & Size", "字体与尺寸")) {
            ChoiceRow(
                key: "autocomplete.fontFamily", choices: fonts,
                label: RowLabel(
                    symbol: .type, color: .blue, title: model.text("Font Family", "字体名称"),
                    detail: model.text("Font used in the autocomplete popup", "补全弹窗使用的等宽字体")))
            NumberRow(
                key: "autocomplete.fontSize", range: 10...24, step: 1,
                label: RowLabel(symbol: .textSize, color: .teal, title: model.text("Font Size", "字体大小")))
            NumberRow(
                key: "autocomplete.width", range: 150...800, step: 10,
                label: RowLabel(symbol: .width, color: .purple, title: model.text("Max Width", "最大宽度")))
            NumberRow(
                key: "autocomplete.height", range: 80...600, step: 10,
                label: RowLabel(symbol: .height, color: .purple, title: model.text("Max Height", "最大高度")))
            ChoiceRow(
                key: "autocomplete.overflow",
                choices: [
                    Choice(id: "scroll", label: model.text("Scroll", "滚动")),
                    Choice(id: "ellipsis", label: model.text("Ellipsis", "省略")),
                ],
                label: RowLabel(
                    symbol: .ellipsis, color: .orange, title: model.text("Long Text", "超长文本"),
                    detail: model.text("Scroll the selected item or ellipsize", "滚动选中项，或使用省略号截断")))
        }
    }

    private var themes: [Choice] {
        (model.hello?.themes ?? []).map { Choice(id: $0.id, label: $0.name.text(zh: model.isChinese)) }
    }

    private var fonts: [Choice] {
        [Choice(id: "", label: model.text("System Default", "系统默认"))]
            + Self.fonts.map { Choice(id: $0, label: $0) }
    }
}

struct NumberRow: View {
    @EnvironmentObject private var model: SettingsModel
    let key: String
    let range: ClosedRange<Int>
    let step: Int
    let label: RowLabel

    var body: some View {
        LabeledContent {
            Stepper(value: model.number(key), in: range, step: step) {
                Text("\(model.int(key))").monospacedDigit()
            }
            .accessibilityLabel(label.title)
            .accessibilityValue("\(model.int(key))")
        } label: {
            label
        }
    }
}

/// The completion list in the chosen colors.
private struct CompletionPreview: View {
    @EnvironmentObject private var model: SettingsModel
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        if let colors = model.popupColors(dark: colorScheme == .dark) {
            VStack(alignment: .leading, spacing: 0) {
                Text(verbatim: "$ git ch")
                    .foregroundStyle(Color(rgb: colors.muted))
                    .padding(8)
                Rectangle().fill(Color(rgb: colors.border)).frame(height: 1)
                row("checkout", model.text("Switch branches", "切换分支"), colors, selected: true)
                row("cherry-pick", model.text("Apply a commit", "应用指定提交"), colors)
                row("check-ref-format", model.text("Validate a ref", "检查引用名称"), colors)
            }
            .font(.custom("Menlo", size: 12))
            .background(Color(rgb: colors.background))
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(Color(rgb: colors.border)) }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(model.text("Completion theme preview", "补全主题预览"))
        }
    }

    private func row(_ name: String, _ detail: String, _ colors: Theme.Popup, selected: Bool = false) -> some View {
        HStack {
            Text(verbatim: name)
                .foregroundStyle(Color(rgb: selected ? colors.selectedText : colors.text))
            Spacer()
            Text(detail)
                .font(.custom("Menlo", size: 10))
                .foregroundStyle(Color(rgb: selected ? colors.selectedText : colors.muted))
        }
        .padding(.horizontal, 8)
        .frame(height: 24)
        .background(Color(rgb: selected ? colors.selected : colors.background))
    }
}
