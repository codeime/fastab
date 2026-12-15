import SettingsCore
import SwiftUI

struct GeneralPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        Section {
            Toggle(isOn: launchAtLogin) {
                RowLabel(symbol: .power, color: .pink, title: model.text("Launch at Login", "登录时打开"))
            }
            Toggle(isOn: model.toggle("app.silentLaunch")) {
                RowLabel(
                    symbol: .moon, color: .indigo, title: model.text("Silent Launch", "静默启动"),
                    detail: model.text(
                        "Start in the background without opening this window",
                        "启动时不打开设置窗口，直接在后台运行"))
            }
            Toggle(isOn: model.toggle("app.hideMenubarIcon", inverted: true)) {
                RowLabel(
                    symbol: .menuBar, color: .teal, title: model.text("Show Menu Bar Icon", "显示菜单栏图标"),
                    detail: model.text(
                        "When hidden, launch FasTab again to open settings",
                        "隐藏后，再次启动 FasTab 可打开设置"))
            }
            Picker(selection: model.language) {
                ForEach(LanguagePicker.choices(model)) { Text($0.label).tag($0.id) }
            } label: {
                RowLabel(symbol: .globe, color: .blue, title: model.text("Language", "语言"))
            }
        } header: {
            Text(model.text("App", "应用"))
        } footer: {
            if let error = model.state?.loginItem.error {
                Text(model.text("Could not change the login item: \(error)", "无法更改登录项：\(error)"))
                    .font(.caption)
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
            }
        }
    }

    /// The system's login item, not a preference.
    private var launchAtLogin: Binding<Bool> {
        Binding(
            get: { model.state?.loginItem.enabled ?? false },
            set: { model.setLaunchAtLogin($0) })
    }
}
