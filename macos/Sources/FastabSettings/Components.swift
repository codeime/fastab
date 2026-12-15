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

/// Tiles under a small heading.
struct TileSection<Content: View>: View {
    let title: String
    let content: Content

    init(_ title: String, @ViewBuilder content: () -> Content) {
        self.title = title
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title)
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(.secondary)
                .padding(.leading, 4)
                .accessibilityAddTraits(.isHeader)
            VStack(spacing: PageLayout.gap) { content }
        }
    }
}

/// Two tiles side by side, equally wide and equally tall.
struct TileGrid<Rows: View>: View {
    let rows: Rows

    init(@ViewBuilder rows: () -> Rows) {
        self.rows = rows()
    }

    var body: some View {
        Grid(horizontalSpacing: PageLayout.gap, verticalSpacing: PageLayout.gap) { rows }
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

/// One setting on a card of its own: icon, title and an optional second line,
/// then the control.
struct Tile<Control: View>: View {
    let icon: (Symbol, Color)
    let title: String
    let detail: String?
    let control: Control

    init(
        _ icon: (Symbol, Color), _ title: String, _ detail: String? = nil,
        @ViewBuilder control: () -> Control
    ) {
        self.icon = icon
        self.title = title
        self.detail = detail
        self.control = control()
    }

    var body: some View {
        HStack(spacing: 10) {
            IconTile(symbol: icon.0, color: icon.1, side: 28)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 13, weight: .medium))
                    .fixedSize(horizontal: false, vertical: true)
                if let detail {
                    Text(detail)
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 8)
            control.controlSize(.small)
        }
        .padding(12)
        .frame(maxWidth: .infinity, minHeight: 56, maxHeight: .infinity)
        .cardBackground()
    }
}

struct ToggleTile: View {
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
        Tile(icon, title, detail) {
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
struct ChoiceMenu: View {
    let title: String
    let choices: [Choice]
    let selection: Binding<String>

    var body: some View {
        let current = selection.wrappedValue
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

struct ChoiceTile: View {
    let icon: (Symbol, Color)
    let title: String
    let choices: [Choice]
    let selection: Binding<String>

    init(_ icon: (Symbol, Color), _ title: String, choices: [Choice], selection: Binding<String>) {
        self.icon = icon
        self.title = title
        self.choices = choices
        self.selection = selection
    }

    var body: some View {
        Tile(icon, title) { ChoiceMenu(title: title, choices: choices, selection: selection) }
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
