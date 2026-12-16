import SettingsCore
import SwiftUI

struct GeneralPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        let loginError = model.state?.loginItem.error.map {
            model.text("Could not change the login item: \($0)", "无法更改登录项：\($0)")
        }
        RowCard {
            SwitchRow(
                (.power, .green), model.text("Open at Login", "登录时打开"), loginError, detailColor: .red,
                isOn: launchAtLogin)
            RowDivider()
            SwitchRow(
                (.window, .blue), model.text("Start Quietly", "安静启动"),
                model.text("Does not open this window at launch", "启动时不显示设置窗口"),
                isOn: model.toggle("app.silentLaunch"))
            RowDivider()
            SwitchRow(
                (.menuBar, .gray), model.text("Menu Bar Icon", "菜单栏图标"),
                model.text("When hidden, open Fastab again for settings", "隐藏后，再次打开 Fastab 即可进入设置"),
                isOn: model.toggle("app.hideMenubarIcon", inverted: true))
        }
        RowCard {
            Row((.language, .blue), model.text("Language", "语言")) {
                ChoiceMenu(
                    title: model.text("Language", "语言"), choices: model.languages, selection: model.language)
            }
            RowDivider()
            Row(
                (.theme, .purple), model.text("Window Theme", "窗口主题"),
                model.text("For this window; the list has its own", "只影响设置窗口，补全列表另有主题")
            ) {
                Segments(
                    title: model.text("Window Theme", "窗口主题"),
                    choices: [
                        ("system", model.text("System", "跟随系统")), ("light", model.text("Light", "浅色")),
                        ("dark", model.text("Dark", "深色")),
                    ], selection: model.choice("dashboard.theme"))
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
