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
    case update = "arrow.down.circle.fill"
    case calendar
    case check = "checkmark"
    case checkSeal = "checkmark.seal.fill"
    case document = "doc.text.fill"
    case feedback = "exclamationmark.bubble.fill"
    case home = "house.fill"
    case keyboard = "keyboard.fill"
    case lock = "lock.fill"
    case pulse = "waveform.path.ecg"
    case refresh = "arrow.clockwise"
    case shield = "shield.fill"
    case star = "star.fill"
    case terminal = "terminal.fill"
}
