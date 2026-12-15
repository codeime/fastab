import AppKit
import SettingsCore

@MainActor
final class MainMenu: NSObject {
    private let model: SettingsModel
    private var builtChinese: Bool?

    init(model: SettingsModel) {
        self.model = model
    }

    /// Rebuilt only when the language changes, so that an open menu stays open.
    func refresh() {
        guard builtChinese != model.isChinese else { return }
        builtChinese = model.isChinese
        let main = NSMenu()

        let services = NSMenu()
        let app = NSMenu()
        app.addItem(item("About FasTab", "关于 FasTab", #selector(showAbout)))
        app.addItem(item("Check for Updates…", "检查更新…", #selector(checkForUpdates)))
        app.addItem(.separator())
        let servicesItem = NSMenuItem(title: model.text("Services", "服务"), action: nil, keyEquivalent: "")
        servicesItem.submenu = services
        app.addItem(servicesItem)
        app.addItem(.separator())
        app.addItem(system("Hide FasTab", "隐藏 FasTab", #selector(NSApplication.hide(_:)), "h"))
        let others = system(
            "Hide Others", "隐藏其他", #selector(NSApplication.hideOtherApplications(_:)), "h")
        others.keyEquivalentModifierMask = [.command, .option]
        app.addItem(others)
        app.addItem(system("Show All", "全部显示", #selector(NSApplication.unhideAllApplications(_:))))
        app.addItem(.separator())
        app.addItem(item("Quit FasTab", "退出 FasTab", #selector(quit), "q"))
        add(app, "FasTab", "FasTab", to: main)

        let file = NSMenu()
        file.addItem(system("Close Window", "关闭窗口", #selector(NSWindow.performClose(_:)), "w"))
        add(file, "File", "文件", to: main)

        let edit = NSMenu()
        edit.addItem(system("Copy", "拷贝", #selector(NSText.copy(_:)), "c"))
        edit.addItem(system("Select All", "全选", #selector(NSText.selectAll(_:)), "a"))
        add(edit, "Edit", "编辑", to: main)

        let window = NSMenu()
        window.addItem(system("Minimize", "最小化", #selector(NSWindow.performMiniaturize(_:)), "m"))
        add(window, "Window", "窗口", to: main)

        let help = NSMenu()
        help.addItem(item("FasTab on GitHub", "在 GitHub 上查看 FasTab", #selector(openHomepage)))
        help.addItem(item("Release Notes", "发行说明", #selector(openReleases)))
        help.addItem(item("Report an Issue", "反馈问题", #selector(openIssues)))
        add(help, "Help", "帮助", to: main)

        NSApp.mainMenu = main
        NSApp.servicesMenu = services
        NSApp.windowsMenu = window
        NSApp.helpMenu = help
    }

    private func add(_ menu: NSMenu, _ en: String, _ zh: String, to main: NSMenu) {
        menu.title = model.text(en, zh)
        let holder = NSMenuItem()
        holder.submenu = menu
        main.addItem(holder)
    }

    /// Handled here.
    private func item(_ en: String, _ zh: String, _ action: Selector, _ key: String = "") -> NSMenuItem {
        let item = NSMenuItem(title: model.text(en, zh), action: action, keyEquivalent: key)
        item.target = self
        return item
    }

    /// Handled by whatever has the focus, or by the application.
    private func system(_ en: String, _ zh: String, _ action: Selector, _ key: String = "") -> NSMenuItem {
        NSMenuItem(title: model.text(en, zh), action: action, keyEquivalent: key)
    }

    @objc private func showAbout() { show(.about) }

    @objc private func checkForUpdates() {
        show(.updates)
        model.perform(.checkUpdate)
    }

    private func show(_ page: SettingsPage) {
        model.page = page
        // The app may have been hidden or its window minimized.
        _ = NSApp.delegate?.applicationShouldHandleReopen?(NSApp, hasVisibleWindows: true)
    }

    /// Quit means FasTab as a whole, not this window.
    @objc private func quit() {
        model.perform(.quit)
        NSApp.terminate(nil)
    }

    @objc private func openHomepage() { open(model.hello?.links.homepage) }
    @objc private func openReleases() { open(model.hello?.links.releases) }
    @objc private func openIssues() { open(model.hello?.links.issues) }

    private func open(_ link: String?) {
        guard let link, let url = URL(string: link) else { return }
        NSWorkspace.shared.open(url)
    }
}
