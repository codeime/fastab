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
}

/// A white symbol on a colored tile, as System Settings marks its rows.
struct IconTile: View {
    let symbol: Symbol
    let color: Color
    var side: CGFloat = 22

    var body: some View {
        RoundedRectangle(cornerRadius: side * 0.25, style: .continuous)
            .fill(color.gradient)
            .frame(width: side, height: side)
            .overlay {
                Image(symbol)
                    .font(.system(size: side * 0.55, weight: .medium))
                    .foregroundStyle(.white)
            }
            .accessibilityHidden(true)
    }
}

/// The left side of a row: tile, title and an optional second line.
struct RowLabel: View {
    let symbol: Symbol
    let color: Color
    let title: String
    var detail: String?

    var body: some View {
        HStack(spacing: 10) {
            IconTile(symbol: symbol, color: color)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                if let detail {
                    Text(detail)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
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
    @EnvironmentObject private var model: SettingsModel
    let key: String
    let choices: [Choice]
    let label: RowLabel

    var body: some View {
        let current = model.string(key)
        Picker(selection: model.choice(key)) {
            if !choices.contains(where: { $0.id == current }) {
                Text(current).tag(current)
            }
            ForEach(choices) { Text($0.label).tag($0.id) }
        } label: {
            label
        }
        .pickerStyle(.menu)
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
        .font(.caption.weight(.semibold))
        .foregroundStyle(color)
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .background(color.opacity(0.15), in: Capsule())
    }
}

struct LanguagePicker: View {
    @EnvironmentObject private var model: SettingsModel

    static func choices(_ model: SettingsModel) -> [Choice] {
        [
            Choice(id: "system", label: model.text("Follow System", "跟随系统")),
            Choice(id: "en", label: "English"),
            Choice(id: "zh-CN", label: "简体中文"),
        ]
    }

    var body: some View {
        Picker(model.text("Display Language", "显示语言"), selection: model.language) {
            ForEach(Self.choices(model)) { Text($0.label).tag($0.id) }
        }
        .pickerStyle(.menu)
        .fixedSize()
    }
}

extension SettingsModel {
    /// Older builds saved "zh".
    var language: Binding<String> {
        Binding(
            get: {
                let value = self.string("dashboard.language")
                return value == "zh" ? "zh-CN" : value
            },
            set: { self.set("dashboard.language", .string($0)) })
    }
}
