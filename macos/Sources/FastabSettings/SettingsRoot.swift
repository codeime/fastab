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
            case .settings:
                // Scrolls only when the page is taller than the screen.
                ScrollView { PageContent(page: model.page) }
                    .id(model.page)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .tint(model.accent)
    }
}

enum PageLayout {
    static let width: CGFloat = 680
    /// Between tiles.
    static let gap: CGFloat = 12
}

/// A page at its natural height, which is what the window is sized to.
struct PageContent: View {
    let page: SettingsPage

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            switch page {
            case .appearance: AppearancePage()
            case .general: GeneralPage()
            case .completion: CompletionPage()
            case .permissions: PermissionsPage()
            case .updates: UpdatesPage()
            case .about: AboutPage()
            }
        }
        .padding(.horizontal, 28)
        .padding(.top, 22)
        .padding(.bottom, 36)
        .frame(width: PageLayout.width, alignment: .leading)
        // Tiles fill the height of their row, not all the height on offer.
        .fixedSize(horizontal: false, vertical: true)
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
        case .appearance: .tabAppearance
        case .general: .tabGeneral
        case .completion: .tabCompletion
        case .permissions: .tabPermissions
        case .updates: .tabUpdates
        case .about: .tabAbout
        }
    }
}
