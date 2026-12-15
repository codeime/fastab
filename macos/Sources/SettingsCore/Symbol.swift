/// Every SF Symbol the window draws. A misspelled name draws nothing and raises
/// nothing, so a test looks each one up.
public enum Symbol: String, CaseIterable, Sendable {
    // The toolbar, outlined.
    case tabAppearance = "paintpalette"
    case tabGeneral = "gearshape"
    case tabCompletion = "keyboard"
    case tabPermissions = "lock.shield"
    case tabUpdates = "arrow.down.circle"
    case tabAbout = "info.circle"

    // Rows and pages.
    case appearance = "circle.lefthalf.filled"
    case arrowUp = "arrow.up"
    case bolt = "bolt.fill"
    case calendar
    case check = "checkmark"
    case checkSeal = "checkmark.seal.fill"
    case clock = "clock.fill"
    case document = "doc.text.fill"
    case download = "arrow.down.circle.fill"
    case ellipsis
    case feedback = "exclamationmark.bubble.fill"
    case fuzzy = "text.magnifyingglass"
    case globe
    case height = "arrow.up.and.down"
    case home = "house.fill"
    case keyboard = "keyboard.fill"
    case layers = "square.stack.3d.up.fill"
    case lock = "lock.fill"
    case menuBar = "menubar.rectangle"
    case moon = "moon.fill"
    case pin = "pin.fill"
    case pointer = "cursorarrow.rays"
    case power
    case pulse = "waveform.path.ecg"
    case refresh = "arrow.clockwise"
    case shield = "shield.fill"
    case sort = "arrow.up.arrow.down"
    case space = "character.cursor.ibeam"
    case sparkle = "sparkles"
    case star = "star.fill"
    case tab = "arrow.right.to.line"
    case terminal = "terminal.fill"
    case textSize = "textformat.size"
    case type = "textformat"
    case warning = "exclamationmark.triangle.fill"
    case width = "arrow.left.and.right"
}
