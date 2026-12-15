import SettingsCore
import SwiftUI

struct GeneralPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        FormRow(model.text("Startup", "启动")) {
            CheckRow(model.text("Open Fastab at login", "登录时打开 Fastab"), isOn: launchAtLogin)
            CheckRow(
                model.text("Start without opening this window", "启动时不显示设置窗口"),
                isOn: model.toggle("app.silentLaunch"))
            if let error = model.state?.loginItem.error {
                ErrorText(model.text("Could not change the login item: \(error)", "无法更改登录项：\(error)"))
            }
        }
        FormRow(model.text("Menu Bar", "菜单栏")) {
            CheckRow(
                model.text("Show icon", "显示图标"),
                model.text("When hidden, open Fastab again for settings", "隐藏后，再次打开 Fastab 即可进入设置"),
                isOn: model.toggle("app.hideMenubarIcon", inverted: true))
        }
        Divider()
        FormRow(model.text("Language", "语言")) {
            ChoiceMenu(
                title: model.text("Language", "语言"), choices: model.languages, selection: model.language)
        }
        FormRow(model.text("This Window", "设置窗口"), alignment: .top) { WindowThemes() }
    }

    /// The system's login item, not a preference.
    private var launchAtLogin: Binding<Bool> {
        Binding(
            get: { model.state?.loginItem.enabled ?? false },
            set: { model.setLaunchAtLogin($0) })
    }
}

/// The three plain themes as pictures, the named ones in a menu.
private struct WindowThemes: View {
    @EnvironmentObject private var model: SettingsModel

    private static let plain = ["system", "light", "dark"]

    var body: some View {
        let named = (model.hello?.themes ?? []).filter { !Self.plain.contains($0.id) }
        let current = model.string("dashboard.theme")
        HStack(spacing: 14) {
            picture("system", model.text("System", "跟随系统"), [false, true])
            picture("light", model.text("Light", "浅色"), [false])
            picture("dark", model.text("Dark", "深色"), [true])
        }
        if !named.isEmpty {
            Menu {
                ForEach(named, id: \.id) { theme in
                    Toggle(
                        theme.name.text(zh: model.isChinese),
                        isOn: Binding(
                            get: { theme.id == current },
                            set: { _ in model.set("dashboard.theme", .string(theme.id)) }))
                }
            } label: {
                Text(
                    named.first { $0.id == current }?.name.text(zh: model.isChinese)
                        ?? model.text("More Themes", "更多主题"))
            }
            .fixedSize()
        }
    }

    private func picture(_ id: String, _ name: String, _ halves: [Bool]) -> some View {
        let chosen = model.string("dashboard.theme") == id
        let accent = model.accent ?? .accentColor
        return Button {
            model.set("dashboard.theme", .string(id))
        } label: {
            VStack(spacing: 6) {
                HStack(spacing: 0) {
                    ForEach(halves, id: \.self) { dark in
                        ZStack {
                            Color(rgb: dark ? 0x2b2b2f : 0xf1f1f4)
                            VStack(alignment: .leading, spacing: 5) {
                                let line = Color(rgb: dark ? 0x5a5a62 : 0xc4c4cc)
                                Capsule().fill(line).frame(width: 30, height: 5)
                                Capsule().fill(line).frame(width: 22, height: 5)
                                Capsule().fill(accent).frame(width: 14, height: 5)
                            }
                        }
                    }
                }
                .frame(width: 92, height: 58)
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .overlay {
                    RoundedRectangle(cornerRadius: 8)
                        .strokeBorder(
                            chosen ? accent : Color.primary.opacity(0.2), lineWidth: chosen ? 2.5 : 1)
                }
                Text(name)
                    .font(.system(size: 11, weight: chosen ? .semibold : .regular))
                    .foregroundStyle(chosen ? .primary : .secondary)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }
}
