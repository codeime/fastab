import SettingsCore
import SwiftUI

struct AppearancePage: View {
    @EnvironmentObject private var model: SettingsModel

    private static let fonts = ["Menlo", "Monaco", "Hack", "SF Mono", "JetBrains Mono"]

    var body: some View {
        TileSection(model.text("Completion Theme", "补全主题")) {
            HStack(alignment: .top, spacing: 16) {
                CompletionPreview().frame(width: 250)
                ThemeGrid()
            }
            .padding(14)
            .cardBackground()
        }
        TileSection(model.text("Completion Window", "补全弹窗")) {
            TileGrid {
                GridRow {
                    ChoiceTile(
                        (.type, .blue), model.text("Font", "字体"), choices: fonts,
                        selection: model.choice("autocomplete.fontFamily"))
                    NumberTile((.textSize, .teal), model.text("Font Size", "字体大小"), "autocomplete.fontSize", 10...24)
                }
                GridRow {
                    NumberTile(
                        (.width, .purple), model.text("Max Width", "最大宽度"), "autocomplete.width", 150...800, step: 10)
                    NumberTile(
                        (.height, .purple), model.text("Max Height", "最大高度"), "autocomplete.height", 80...600, step: 10)
                }
                GridRow {
                    ChoiceTile(
                        (.ellipsis, .orange), model.text("Long Text", "超长文本"),
                        choices: [
                            Choice(id: "scroll", label: model.text("Scroll", "滚动")),
                            Choice(id: "ellipsis", label: model.text("Ellipsis", "省略")),
                        ], selection: model.choice("autocomplete.overflow"))
                    ChoiceTile(
                        (.appearance, .gray), model.text("Settings Theme", "设置界面主题"), choices: themes,
                        selection: model.choice("dashboard.theme"))
                }
            }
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

private struct NumberTile: View {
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
        Tile(icon, title) {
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

/// Every completion theme as its own colors; a click picks one.
private struct ThemeGrid: View {
    @EnvironmentObject private var model: SettingsModel

    private static let columns = 4

    var body: some View {
        let themes = model.hello?.themes ?? []
        Grid(horizontalSpacing: 10, verticalSpacing: 10) {
            ForEach(Array(stride(from: 0, to: themes.count, by: Self.columns)), id: \.self) { start in
                GridRow {
                    ForEach(start..<start + Self.columns, id: \.self) { index in
                        if index < themes.count {
                            swatch(themes[index])
                        } else {
                            Color.clear.frame(height: 1)
                        }
                    }
                }
            }
        }
    }

    private func swatch(_ theme: Theme) -> some View {
        let name = theme.name.text(zh: model.isChinese)
        let chosen = model.theme(named: model.string("autocomplete.theme"))?.id == theme.id
        return Button {
            model.set("autocomplete.theme", .string(theme.id))
        } label: {
            VStack(spacing: 4) {
                HStack(spacing: 0) {
                    // `system` has no colors of its own: half light, half dark.
                    if let popup = theme.popup {
                        sample(popup)
                    } else {
                        sample(model.theme(named: "light")?.popup)
                        sample(model.theme(named: "dark")?.popup)
                    }
                }
                .frame(height: 30)
                .clipShape(RoundedRectangle(cornerRadius: 6))
                .overlay {
                    RoundedRectangle(cornerRadius: 6)
                        .strokeBorder(
                            chosen ? (model.accent ?? .accentColor) : Color.primary.opacity(0.15),
                            lineWidth: chosen ? 2 : 1)
                }
                Text(name)
                    .font(.system(size: 10, weight: chosen ? .semibold : .regular))
                    .foregroundStyle(chosen ? .primary : .secondary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
            .frame(maxWidth: .infinity)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(name)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }

    private func sample(_ popup: Theme.Popup?) -> some View {
        ZStack {
            Color(rgb: popup?.background ?? 0x808080)
            VStack(alignment: .leading, spacing: 3) {
                bar(popup?.selected, 30)
                bar(popup?.text, 22)
                bar(popup?.muted, 14)
            }
        }
    }

    private func bar(_ color: UInt32?, _ width: CGFloat) -> some View {
        Capsule().fill(Color(rgb: color ?? 0xffffff)).frame(width: width, height: 3)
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
