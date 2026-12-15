import SettingsCore
import SwiftUI

struct AppearancePage: View {
    @EnvironmentObject private var model: SettingsModel

    private static let fonts = ["Menlo", "Monaco", "Hack", "SF Mono", "JetBrains Mono"]

    var body: some View {
        Card(model.text("Theme", "主题")) {
            ChoiceRow(
                (.appearance, .gray), model.text("Interface Theme", "界面主题"), choices: themes,
                selection: model.choice("dashboard.theme"))
            ChoiceRow(
                (.sparkle, .indigo), model.text("Completion Theme", "补全主题"),
                model.text("Appearance of terminal suggestions", "仅改变终端中补全弹窗的外观"), choices: themes,
                selection: model.choice("autocomplete.theme"))
            CompletionPreview()
        }
        Card(model.text("Typography & Size", "字体与尺寸")) {
            ChoiceRow(
                (.type, .blue), model.text("Font Family", "字体名称"),
                model.text("Font used in the autocomplete popup", "补全弹窗使用的等宽字体"), choices: fonts,
                selection: model.choice("autocomplete.fontFamily"))
            NumberRow((.textSize, .teal), model.text("Font Size", "字体大小"), "autocomplete.fontSize", 10...24)
            NumberRow(
                (.width, .purple), model.text("Max Width", "最大宽度"), "autocomplete.width", 150...800, step: 10)
            NumberRow(
                (.height, .purple), model.text("Max Height", "最大高度"), "autocomplete.height", 80...600, step: 10)
            ChoiceRow(
                (.ellipsis, .orange), model.text("Long Text", "超长文本"),
                model.text("Scroll the selected item or ellipsize", "滚动选中项，或使用省略号截断"),
                choices: [
                    Choice(id: "scroll", label: model.text("Scroll", "滚动")),
                    Choice(id: "ellipsis", label: model.text("Ellipsis", "省略")),
                ], selection: model.choice("autocomplete.overflow"))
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

private struct NumberRow: View {
    @EnvironmentObject private var model: SettingsModel
    let icon: (Symbol, Color)
    let title: String
    let key: String
    let range: ClosedRange<Int>
    let step: Int

    init(
        _ icon: (Symbol, Color), _ title: String, _ key: String, _ range: ClosedRange<Int>, step: Int = 1
    ) {
        self.icon = icon
        self.title = title
        self.key = key
        self.range = range
        self.step = step
    }

    var body: some View {
        Row(icon, title) {
            HStack(spacing: 6) {
                Text("\(model.int(key))")
                    .font(.system(size: 13))
                    .monospacedDigit()
                    .accessibilityHidden(true)
                Stepper(title, value: model.number(key), in: range, step: step)
                    .labelsHidden()
                    .accessibilityValue("\(model.int(key))")
            }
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
            .padding(.horizontal, 12)
            .padding(.bottom, 12)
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
