import SettingsCore
import SwiftUI

/// The completion list. This window's own theme is on the General page.
struct AppearancePage: View {
    @EnvironmentObject private var model: SettingsModel

    private static let control: CGFloat = 150
    private static let sizes = (10...24).map { Choice(id: $0, label: "\($0) pt") }
    private static let fonts = ["Menlo", "Monaco", "Hack", "SF Mono", "JetBrains Mono"]

    var body: some View {
        // What the three rows change floats beside them, level with the first.
        RowCard {
            HStack(alignment: .top, spacing: 0) {
                VStack(spacing: 0) {
                    Row((.theme, .purple), model.text("Theme", "主题")) {
                        ThemeMenu(
                            title: model.text("Theme", "主题"), key: "autocomplete.theme", width: Self.control)
                    }
                    RowDivider()
                    Row((.font, .blue), model.text("Font", "字体")) {
                        ChoiceMenu(
                            title: model.text("Font", "字体"), choices: fonts,
                            selection: model.choice("autocomplete.fontFamily"), width: Self.control)
                    }
                    RowDivider()
                    Row((.fontSize, .orange), model.text("Font Size", "字号")) {
                        ChoiceMenu(
                            title: model.text("Font Size", "字号"), choices: Self.sizes,
                            selection: model.number("autocomplete.fontSize"), width: Self.control)
                    }
                }
                .frame(width: 304)
                CompletionPreview(size: model.int("autocomplete.fontSize"))
                    .padding(.vertical, 10)
                    .padding(.trailing, 14)
            }
        }
        RowCard {
            NumberRow(
                (.width, .green), model.text("Max Width", "最大宽度"), "autocomplete.width", 150...800, step: 10)
            RowDivider()
            NumberRow(
                (.height, .green), model.text("Max Height", "最大高度"), "autocomplete.height", 80...600, step: 10)
            RowDivider()
            Row((.longText, .teal), model.text("Long Names", "名称过长时")) {
                Segments(
                    title: model.text("Long Names", "名称过长时"),
                    choices: [
                        ("scroll", model.text("Scroll", "滚动显示")),
                        ("ellipsis", model.text("Cut Off", "末尾省略")),
                    ], selection: model.choice("autocomplete.overflow"))
            }
        }
    }

    private var fonts: [Choice<String>] {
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
    /// Where the knob is during a drag. Saving waits until it is let go: every
    /// change rewrites settings.json.
    @State private var dragged: Int?
    @State private var dragging = false

    init(
        _ icon: (Symbol, Color), _ title: String, _ key: String, _ range: ClosedRange<Int>, step: Int
    ) {
        self.icon = icon
        self.title = title
        self.key = key
        self.range = range
        self.step = step
    }

    var body: some View {
        let shown = dragged ?? model.int(key)
        Row(icon, title) {
            HStack(spacing: 12) {
                Text("\(shown)")
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                    .fixedSize()
                    .accessibilityHidden(true)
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
                .frame(width: 200)
                .accessibilityValue("\(shown)")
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

/// The real list in small: its colors, its font at its size, and its
/// proportions. It shows as many rows as fit beside the settings.
private struct CompletionPreview: View {
    @EnvironmentObject private var model: SettingsModel
    @Environment(\.colorScheme) private var colorScheme
    let size: Int

    init(size: Int) {
        // Zero until the desktop app has sent the settings.
        self.size = min(max(size, 10), 24)
    }

    private static let height: CGFloat = 120
    private static let names = [
        "checkout", "cherry-pick", "check-ignore", "check-ref-format", "checkout-index", "cherry",
    ]

    var body: some View {
        if let colors = model.popupColors(dark: colorScheme == .dark) {
            let chosen = model.string("autocomplete.fontFamily")
            let font = Font.custom(chosen.isEmpty ? "Monaco" : chosen, fixedSize: CGFloat(size))
            let row = CGFloat(size) * 1.5625
            // One of them is the description.
            let rows = max(Int(Self.height / row) - 1, 1)
            let shape = RoundedRectangle(cornerRadius: 6, style: .continuous)
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Self.names.prefix(rows), id: \.self) { name in
                    let selected = name == Self.names[0]
                    HStack(spacing: 5) {
                        Text(verbatim: "$")
                            .font(.system(size: row * 0.5, weight: .semibold, design: .rounded))
                            .foregroundStyle(.white)
                            .frame(width: row * 0.75, height: row * 0.75)
                            .background(Color(rgb: 0x8a3fd1), in: RoundedRectangle(cornerRadius: row * 0.19))
                        Text(verbatim: name).foregroundStyle(Color(rgb: selected ? colors.selectedText : colors.text))
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, 5)
                    .frame(height: row)
                    .background(Color(rgb: selected ? colors.selected : colors.background))
                }
                Text(model.text("Switch branches", "切换分支"))
                    // Only a font the user chose is for descriptions too.
                    .font(chosen.isEmpty ? .system(size: CGFloat(size)) : font)
                    .italic()
                    .foregroundStyle(Color(rgb: colors.muted))
                    .padding(.horizontal, 5)
                    .frame(maxWidth: .infinity, minHeight: row, maxHeight: row, alignment: .leading)
                    .overlay(alignment: .top) { Color(rgb: colors.border).frame(height: 1) }
            }
            .font(font)
            .lineLimit(1)
            .background(Color(rgb: colors.background))
            .clipShape(shape)
            .overlay { shape.strokeBorder(Color(rgb: colors.border)) }
            .shadow(color: .black.opacity(0.18), radius: 6, y: 2)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(model.text("Completion theme preview", "补全主题预览"))
        }
    }
}
