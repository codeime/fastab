import ImageIO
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

    /// Older builds saved "zh".
    var language: Binding<String> {
        Binding(
            get: {
                let value = self.string("dashboard.language")
                return value == "zh" ? "zh-CN" : value
            },
            set: { self.set("dashboard.language", .string($0)) })
    }

    var languages: [Choice<String>] {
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

struct Choice<ID: Hashable>: Identifiable {
    let id: ID
    let label: String
}

/// A pop-up menu. A stored value that is no longer offered stays visible, so
/// that the menu never claims something else is chosen.
struct ChoiceMenu<Value: Hashable>: View {
    let title: String
    let choices: [Choice<Value>]
    let selection: Binding<Value>
    /// Room for the menu, at the end of which it stands.
    var width: CGFloat?

    var body: some View {
        let current = selection.wrappedValue
        Picker(title, selection: selection) {
            if !choices.contains(where: { $0.id == current }) {
                Text(String(describing: current)).tag(current)
            }
            ForEach(choices) { Text($0.label).tag($0.id) }
        }
        .labelsHidden()
        .pickerStyle(.menu)
        .fixedSize(horizontal: width == nil, vertical: true)
        .frame(width: width, alignment: .trailing)
    }
}

/// The light themes, then the dark ones.
struct ThemeMenu: View {
    @EnvironmentObject private var model: SettingsModel
    let title: String
    let key: String
    var width: CGFloat?

    var body: some View {
        let themes = model.hello?.themes ?? []
        let known = model.theme(named: model.string(key))
        // Names are stored in either case.
        let current = known?.id ?? model.string(key)
        Picker(title, selection: Binding(get: { current }, set: { model.set(key, .string($0)) })) {
            // A theme file this window does not know.
            if known == nil { Text(current).tag(current) }
            items(themes.filter { $0.appearance == .system })
            Section(model.text("Light", "浅色")) { items(themes.filter { $0.appearance == .light }) }
            Section(model.text("Dark", "深色")) { items(themes.filter { $0.appearance == .dark }) }
        }
        .labelsHidden()
        .pickerStyle(.menu)
        .fixedSize(horizontal: width == nil, vertical: true)
        .frame(width: width, alignment: .trailing)
    }

    private func items(_ themes: [Theme]) -> some View {
        ForEach(themes, id: \.id) { Text($0.name.text(zh: model.isChinese)).tag($0.id) }
    }
}

/// A few choices that exclude each other, all in sight.
struct Segments<Value: Hashable>: View {
    let title: String
    let choices: [(Value, String)]
    let selection: Binding<Value>

    var body: some View {
        Picker(title, selection: selection) {
            ForEach(choices, id: \.0) { Text($0.1).tag($0.0) }
        }
        .labelsHidden()
        .pickerStyle(.segmented)
        .fixedSize()
    }
}

/// A white symbol on a colored tile, as System Settings marks its rows.
struct IconTile: View {
    let symbol: Symbol
    let color: Color
    var side: CGFloat = 26

    var body: some View {
        Image(symbol)
            .font(.system(size: side * 0.5, weight: .semibold))
            .foregroundStyle(.white)
            .frame(width: side, height: side)
            .background(color, in: RoundedRectangle(cornerRadius: side * 0.25))
            .accessibilityHidden(true)
    }
}

/// Rows on one card, as in SnipLite.
struct RowCard<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        VStack(spacing: 0) { content }.cardBackground()
    }
}

struct RowDivider: View {
    var side: CGFloat = 26

    var body: some View {
        Divider().padding(.leading, side + 25).padding(.trailing, 14)
    }
}

/// Icon, title and an optional second line, then the control at the end.
struct Row<Control: View>: View {
    let icon: (Symbol, Color)
    let title: String
    let detail: String?
    let detailColor: Color
    let control: Control

    init(
        _ icon: (Symbol, Color), _ title: String, _ detail: String? = nil,
        detailColor: Color = .secondary, @ViewBuilder control: () -> Control
    ) {
        self.icon = icon
        self.title = title
        self.detail = detail
        self.detailColor = detailColor
        self.control = control()
    }

    var body: some View {
        HStack(spacing: 11) {
            IconTile(symbol: icon.0, color: icon.1)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                if let detail {
                    Text(detail)
                        .font(.system(size: 11))
                        .foregroundStyle(detailColor)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 8)
            control
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .frame(minHeight: 46)
    }
}

/// A row that turns something on or off.
struct SwitchRow: View {
    let icon: (Symbol, Color)
    let title: String
    let detail: String?
    let detailColor: Color
    let isOn: Binding<Bool>

    init(
        _ icon: (Symbol, Color), _ title: String, _ detail: String? = nil,
        detailColor: Color = .secondary, isOn: Binding<Bool>
    ) {
        self.icon = icon
        self.title = title
        self.detail = detail
        self.detailColor = detailColor
        self.isOn = isOn
    }

    var body: some View {
        Row(icon, title, detail, detailColor: detailColor) {
            Toggle(title, isOn: isOn)
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
        }
    }
}

/// A small line under a card.
struct Note: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(text)
            .font(.system(size: 11))
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.leading, 6)
    }
}

/// Text that goes somewhere, in the accent color.
struct LinkText: View {
    let text: String
    let action: () -> Void

    init(_ text: String, action: @escaping () -> Void) {
        self.text = text
        self.action = action
    }

    var body: some View {
        Button("\(text) ›", action: action).buttonStyle(.link).fixedSize()
    }
}

enum PageLinks {
    static let privacy = "https://fastab.app/privacy-policy"
}

@MainActor func open(_ address: String?) {
    if let address, let url = URL(string: address) { NSWorkspace.shared.open(url) }
}

struct AppIcon: View {
    let side: CGFloat

    /// Only the 128-point size. `applicationIconImage` decodes every size up to
    /// 1024 pixels, 4 MB for an icon shown at 60 points.
    private static let image: NSImage = {
        guard let file = Bundle.main.url(forResource: "icon", withExtension: "icns"),
            let source = CGImageSourceCreateWithURL(file as CFURL, nil)
        else { return NSApp.applicationIconImage }
        let sizes = (0..<CGImageSourceGetCount(source)).compactMap { index -> (index: Int, width: Int)? in
            let properties = CGImageSourceCopyPropertiesAtIndex(source, index, nil) as? [CFString: Any]
            return (properties?[kCGImagePropertyPixelWidth] as? Int).map { (index, $0) }
        }
        guard let best = sizes.filter({ $0.width >= 128 }).min(by: { $0.width < $1.width }),
            let image = CGImageSourceCreateImageAtIndex(source, best.index, nil)
        else { return NSApp.applicationIconImage }
        return NSImage(cgImage: image, size: NSSize(width: 128, height: 128))
    }()

    var body: some View {
        Image(nsImage: Self.image)
            .resizable()
            .interpolation(.high)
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
