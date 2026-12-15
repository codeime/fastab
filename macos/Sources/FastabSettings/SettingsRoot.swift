import SettingsCore
import SwiftUI

struct SettingsRoot: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        Group {
            switch model.screen {
            case .checking: CheckingPage()
            case .gate: GatePage()
            case .done(let remaining): DonePage(remaining: remaining)
            case .settings: SettingsPages()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(background.ignoresSafeArea())
        .tint(model.theme?.chrome.map { Color(rgb: $0.accent) })
    }

    private var background: Color {
        model.theme?.chrome.map { Color(rgb: $0.bg) } ?? Color(nsColor: .windowBackgroundColor)
    }
}

struct SettingsPages: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        HStack(spacing: 0) {
            sidebar
                .frame(width: 220)
            Divider()
                .ignoresSafeArea()
            VStack(alignment: .leading, spacing: 0) {
                Text(model.page.title(model))
                    .font(.title2.weight(.semibold))
                    .accessibilityAddTraits(.isHeader)
                    .padding(.horizontal, 20)
                    .padding(.top, 4)
                Form { page }
                    .formStyle(.grouped)
                    .scrollContentBackground(.hidden)
                    // A page starts at its top.
                    .id(model.page)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private var sidebar: some View {
        List(selection: selection) {
            ForEach(SettingsPage.allCases) { page in
                HStack(spacing: 8) {
                    IconTile(symbol: page.symbol, color: page.color)
                    Text(page.title(model))
                }
                .padding(.vertical, 2)
                .tag(page)
            }
        }
        .listStyle(.sidebar)
        .scrollContentBackground(model.theme?.chrome == nil ? .automatic : .hidden)
        .background {
            if let chrome = model.theme?.chrome {
                Color(rgb: chrome.sidebar).ignoresSafeArea()
            }
        }
    }

    /// A click beside the rows clears a list's selection; a page stays chosen.
    private var selection: Binding<SettingsPage?> {
        Binding(get: { model.page }, set: { if let page = $0 { model.page = page } })
    }

    @ViewBuilder private var page: some View {
        switch model.page {
        case .appearance: AppearancePage()
        case .general: GeneralPage()
        case .completion: CompletionPage()
        case .permissions: PermissionsPage()
        case .updates: UpdatesPage()
        case .about: AboutPage()
        }
    }
}

extension SettingsPage {
    @MainActor func title(_ model: SettingsModel) -> String {
        switch self {
        case .appearance: model.text("Appearance", "外观")
        case .general: model.text("General", "通用")
        case .completion: model.text("Completion", "补全")
        case .permissions: model.text("Permissions", "权限")
        case .updates: model.text("Updates", "更新")
        case .about: model.text("About", "关于")
        }
    }

    var symbol: Symbol {
        switch self {
        case .appearance: .appearance
        case .general: .gear
        case .completion: .keyboard
        case .permissions: .shieldCheck
        case .updates: .download
        case .about: .info
        }
    }

    var color: Color {
        switch self {
        case .appearance: .indigo
        case .general, .about: .gray
        case .completion: .blue
        case .permissions: .green
        case .updates: .teal
        }
    }
}
