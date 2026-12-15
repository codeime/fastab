import SettingsCore
import SwiftUI

/// The completion list. This window's own theme is on the General page.
struct AppearancePage: View {
    @EnvironmentObject private var model: SettingsModel

    private static let fonts = ["Menlo", "Monaco", "Hack", "SF Mono", "JetBrains Mono"]

    var body: some View {
        FormRow(model.text("Theme", "主题")) {
            ThemeMenu()
            CompletionPreview().frame(width: 300)
        }
        FormRow(model.text("Font", "字体")) {
            ChoiceMenu(
                title: model.text("Font", "字体"), choices: fonts,
                selection: model.choice("autocomplete.fontFamily"))
        }
        NumberRow(model.text("Font Size", "字号"), "autocomplete.fontSize", 10...24, unit: " pt")
        Divider()
        NumberRow(model.text("Max Width", "最大宽度"), "autocomplete.width", 150...800, step: 10)
        NumberRow(model.text("Max Height", "最大高度"), "autocomplete.height", 80...600, step: 10)
        FormRow(model.text("Long Descriptions", "描述过长时")) {
            Segments(
                title: model.text("Long Descriptions", "描述过长时"),
                choices: [
                    ("scroll", model.text("Scroll", "滚动显示")),
                    ("ellipsis", model.text("Cut Off", "末尾省略")),
                ], selection: model.choice("autocomplete.overflow"))
        }
    }

    private var fonts: [Choice] {
        [Choice(id: "", label: model.text("System Default", "系统默认"))]
            + Self.fonts.map { Choice(id: $0, label: $0) }
    }
}

/// The light themes, then the dark ones.
private struct ThemeMenu: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        let themes = model.hello?.themes ?? []
        let current = model.string("autocomplete.theme")
        Picker(model.text("Theme", "主题"), selection: model.choice("autocomplete.theme")) {
            // A theme file this window does not know.
            if !themes.contains(where: { $0.id == current }) { Text(current).tag(current) }
            items(themes.filter { $0.appearance == .system })
            Section(model.text("Light", "浅色")) { items(themes.filter { $0.appearance == .light }) }
            Section(model.text("Dark", "深色")) { items(themes.filter { $0.appearance == .dark }) }
        }
        .labelsHidden()
        .pickerStyle(.menu)
        .fixedSize()
    }

    private func items(_ themes: [Theme]) -> some View {
        ForEach(themes, id: \.id) { Text($0.name.text(zh: model.isChinese)).tag($0.id) }
    }
}

private struct NumberRow: View {
    @EnvironmentObject private var model: SettingsModel
    let title: String
    let key: String
    let range: ClosedRange<Int>
    let step: Int
    let unit: String
    /// Where the knob is during a drag. Saving waits until it is let go: every
    /// change rewrites settings.json.
    @State private var dragged: Int?
    @State private var dragging = false

    init(_ title: String, _ key: String, _ range: ClosedRange<Int>, step: Int = 1, unit: String = "") {
        self.title = title
        self.key = key
        self.range = range
        self.step = step
        self.unit = unit
    }

    var body: some View {
        let shown = dragged ?? model.int(key)
        FormRow(title, alignment: .center) {
            HStack(spacing: 14) {
                // Not `step:`, which would draw a tick for every value.
                Slider(value: value, in: Double(range.lowerBound)...Double(range.upperBound)) {
                    Text(title)
                } onEditingChanged: { editing in
                    dragging = editing
                    if !editing, let value = dragged {
                        dragged = nil
                        model.set(key, .int(value))
                    }
                }
                .labelsHidden()
                .frame(width: 230)
                .accessibilityValue("\(shown)\(unit)")
                Text("\(shown)\(unit)")
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
            }
        }
    }

    private var value: Binding<Double> {
        Binding(
            get: { Double(dragged ?? model.int(key)) },
            set: {
                let rounded = Int(($0 / Double(step)).rounded()) * step
                let value = min(max(rounded, range.lowerBound), range.upperBound)
                if dragging { dragged = value } else { model.set(key, .int(value)) }
            })
    }
}

/// The completion list in the chosen colors and font.
private struct CompletionPreview: View {
    @EnvironmentObject private var model: SettingsModel
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        if let colors = model.popupColors(dark: colorScheme == .dark) {
            VStack(spacing: 0) {
                row("checkout", model.text("Switch branches", "切换分支"), colors, selected: true)
                row("cherry-pick", model.text("Apply a commit", "应用指定提交"), colors)
                row("check-ignore", model.text("Debug ignore rules", "检查忽略规则"), colors)
                row("check-ref-format", model.text("Validate a ref", "检查引用名称"), colors)
            }
            .background(Color(rgb: colors.background))
            .clipShape(RoundedRectangle(cornerRadius: 7))
            .overlay { RoundedRectangle(cornerRadius: 7).strokeBorder(Color(rgb: colors.border)) }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(model.text("Completion theme preview", "补全主题预览"))
        }
    }

    private func row(_ name: String, _ detail: String, _ colors: Theme.Popup, selected: Bool = false) -> some View {
        let chosen = model.string("autocomplete.fontFamily")
        let family = chosen.isEmpty ? "Menlo" : chosen
        return HStack {
            Text(verbatim: name)
                .font(.custom(family, fixedSize: 12))
                .foregroundStyle(Color(rgb: selected ? colors.selectedText : colors.text))
            Spacer()
            Text(detail)
                .font(.custom(family, fixedSize: 11))
                .foregroundStyle(Color(rgb: selected ? colors.selectedText : colors.muted))
        }
        .lineLimit(1)
        .padding(.horizontal, 10)
        .frame(height: 25)
        .background(Color(rgb: selected ? colors.selected : colors.background))
    }
}
