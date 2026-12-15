import SettingsCore
import SwiftUI

struct GeneralPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        TileGrid {
            GridRow {
                ToggleTile(
                    (.power, .pink), model.text("Launch at Login", "登录时打开"),
                    model.text("Ready as soon as you open a terminal", "打开终端即可使用补全"), isOn: launchAtLogin)
                ToggleTile(
                    (.moon, .indigo), model.text("Silent Launch", "静默启动"),
                    model.text("Start without opening this window", "启动时不打开设置窗口"),
                    isOn: model.toggle("app.silentLaunch"))
            }
            GridRow {
                ToggleTile(
                    (.menuBar, .teal), model.text("Menu Bar Icon", "菜单栏图标"),
                    model.text("When hidden, launch FasTab again for settings", "隐藏后，再次启动 FasTab 可打开设置"),
                    isOn: model.toggle("app.hideMenubarIcon", inverted: true))
                ChoiceTile(
                    (.globe, .blue), model.text("Language", "语言"), choices: model.languages,
                    selection: model.language)
            }
        }
        if let error = model.state?.loginItem.error {
            ErrorText(model.text("Could not change the login item: \(error)", "无法更改登录项：\(error)"))
        }
    }

    /// The system's login item, not a preference.
    private var launchAtLogin: Binding<Bool> {
        Binding(
            get: { model.state?.loginItem.enabled ?? false },
            set: { model.setLaunchAtLogin($0) })
    }
}
