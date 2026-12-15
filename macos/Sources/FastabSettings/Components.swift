import SettingsCore
import SwiftUI

extension Color {
    init(rgb: UInt32) {
        self.init(
            red: Double(rgb >> 16 & 0xff) / 255, green: Double(rgb >> 8 & 0xff) / 255,
            blue: Double(rgb & 0xff) / 255)
    }
}

extension Image {
    init(_ symbol: Symbol) {
        self.init(systemName: symbol.rawValue)
    }
}

extension SettingsModel {
    /// A named theme's accent; the system's otherwise.
    var accent: Color? { theme?.chrome.map { Color(rgb: $0.accent) } }

    func toggle(_ key: String, inverted: Bool = false) -> Binding<Bool> {
        Binding(
            get: { self.bool(key) != inverted },
            set: { self.set(key, .bool($0 != inverted)) })
    }

    func choice(_ key: String) -> Binding<String> {
        Binding(get: { self.string(key) }, set: { self.set(key, .string($0)) })
    }

    func number(_ key: String) -> Binding<Int> {
        Binding(get: { self.int(key) }, set: { self.set(key, .int($0)) })
    }

    /// Older builds saved "zh".
    var language: Binding<String> {
        Binding(
            get: {
                let value = self.string("dashboard.language")
                return value == "zh" ? "zh-CN" : value
            },
            set: { self.set("dashboard.language", .string($0)) })
    }

    var languages: [Choice] {
        [
            Choice(id: "system", label: text("Follow System", "跟随系统")),
            Choice(id: "en", label: "English"),
            Choice(id: "zh-CN", label: "简体中文"),
        ]
    }
}

extension View {
    /// The soft fill and hairline of a card.
    func cardBackground() -> some View {
        let shape = RoundedRectangle(cornerRadius: 10, style: .continuous)
        return background(Color.primary.opacity(0.035), in: shape)
            .overlay { shape.strokeBorder(Color.primary.opacity(0.08)) }
    }
}

/// Rows in one card, with a heading above it and a note under it.
struct Card<Rows: View, Note: View>: View {
    let title: String?
    let rows: Rows
    let note: Note

    init(_ title: String? = nil, @ViewBuilder rows: () -> Rows, @ViewBuilder note: () -> Note) {
        self.title = title
        self.rows = rows()
        self.note = note()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let title {
                Text(title)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .padding(.leading, 10)
                    .accessibilityAddTraits(.isHeader)
            }
            VStack(spacing: 0) { rows }
                // Each row draws the line above it; the first one's is cut off.
                .padding(.top, -1)
                .clipped()
                .cardBackground()
            note
                .font(.system(size: 11))
                .foregroundStyle(.secondary)
                .padding(.horizontal, 10)
        }
    }
}

extension Card where Note == EmptyView {
    init(_ title: String? = nil, @ViewBuilder rows: () -> Rows) {
        self.init(title, rows: rows, note: { EmptyView() })
    }
}

/// A white symbol on a colored tile, as System Settings marks its rows.
struct IconTile: View {
    let symbol: Symbol
    let color: Color
    var side: CGFloat = 24

    var body: some View {
        RoundedRectangle(cornerRadius: side * 0.25, style: .continuous)
            .fill(color.gradient)
            .frame(width: side, height: side)
            .overlay {
                Image(symbol)
                    .font(.system(size: side * 0.5, weight: .semibold))
                    .foregroundStyle(.white)
            }
            .accessibilityHidden(true)
    }
}

/// Tile, title and an optional second line, then the control at the end.
struct Row<Control: View>: View {
    let icon: (Symbol, Color)?
    let title: String
    let detail: String?
    let detailColor: Color
    let control: Control

    init(
        _ icon: (Symbol, Color)?, _ title: String, _ detail: String? = nil, detailColor: Color = .secondary,
        @ViewBuilder control: () -> Control
    ) {
        self.icon = icon
        self.title = title
        self.detail = detail
        self.detailColor = detailColor
        self.control = control()
    }

    var body: some View {
        VStack(spacing: 0) {
            Rectangle()
                .fill(Color.primary.opacity(0.1))
                .frame(height: 1)
                .padding(.leading, icon == nil ? 12 : 46)
                .padding(.trailing, 12)
            HStack(spacing: 10) {
                if let (symbol, color) = icon { IconTile(symbol: symbol, color: color) }
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.system(size: 13))
                    if let detail {
                        Text(detail)
                            .font(.system(size: 11))
                            .foregroundStyle(detailColor)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 12)
                control.controlSize(.small)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .frame(minHeight: 44)
        }
    }
}

struct ToggleRow: View {
    let icon: (Symbol, Color)
    let title: String
    let detail: String?
    let isOn: Binding<Bool>

    init(_ icon: (Symbol, Color), _ title: String, _ detail: String? = nil, isOn: Binding<Bool>) {
        self.icon = icon
        self.title = title
        self.detail = detail
        self.isOn = isOn
    }

    var body: some View {
        Row(icon, title, detail) {
            // The title is the switch's name for VoiceOver.
            Toggle(title, isOn: isOn)
                .labelsHidden()
                .toggleStyle(.switch)
        }
    }
}

struct Choice: Identifiable {
    let id: String
    let label: String
}

/// A pop-up menu. A stored value that is no longer offered stays visible, so
/// that the menu never claims something else is chosen.
struct ChoiceRow: View {
    let icon: (Symbol, Color)
    let title: String
    let detail: String?
    let choices: [Choice]
    let selection: Binding<String>

    init(
        _ icon: (Symbol, Color), _ title: String, _ detail: String? = nil, choices: [Choice],
        selection: Binding<String>
    ) {
        self.icon = icon
        self.title = title
        self.detail = detail
        self.choices = choices
        self.selection = selection
    }

    var body: some View {
        let current = selection.wrappedValue
        Row(icon, title, detail) {
            Picker(title, selection: selection) {
                if !choices.contains(where: { $0.id == current }) {
                    Text(current).tag(current)
                }
                ForEach(choices) { Text($0.label).tag($0.id) }
            }
            .labelsHidden()
            .pickerStyle(.menu)
            .fixedSize()
        }
    }
}

struct AppIcon: View {
    let side: CGFloat

    var body: some View {
        Image(nsImage: NSApp.applicationIconImage)
            .resizable()
            .frame(width: side, height: side)
            .accessibilityHidden(true)
    }
}

struct StatusPill: View {
    let text: String
    let color: Color
    var symbol: Symbol?

    var body: some View {
        HStack(spacing: 4) {
            if let symbol { Image(symbol).imageScale(.small) }
            Text(text)
        }
        .font(.system(size: 11, weight: .semibold))
        .foregroundStyle(color)
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .background(color.opacity(0.15), in: Capsule())
        .fixedSize()
    }
}

struct ErrorText: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(text)
            .font(.system(size: 11))
            .foregroundStyle(.red)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
    }
}
