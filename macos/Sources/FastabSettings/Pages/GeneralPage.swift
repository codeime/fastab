import SettingsCore
import SwiftUI

struct GeneralPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        Card(model.text("App", "应用")) {
            ToggleRow((.power, .pink), model.text("Launch at Login", "登录时打开"), isOn: launchAtLogin)
            ToggleRow(
                (.moon, .indigo), model.text("Silent Launch", "静默启动"),
                model.text(
                    "Start in the background without opening this window", "启动时不打开设置窗口，直接在后台运行"),
                isOn: model.toggle("app.silentLaunch"))
            ToggleRow(
                (.menuBar, .teal), model.text("Show Menu Bar Icon", "显示菜单栏图标"),
                model.text("When hidden, launch FasTab again to open settings", "隐藏后，再次启动 FasTab 可打开设置"),
                isOn: model.toggle("app.hideMenubarIcon", inverted: true))
            ChoiceRow(
                (.globe, .blue), model.text("Language", "语言"), choices: model.languages,
                selection: model.language)
        } note: {
            if let error = model.state?.loginItem.error {
                ErrorText(model.text("Could not change the login item: \(error)", "无法更改登录项：\(error)"))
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
