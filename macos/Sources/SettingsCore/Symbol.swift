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
    case danger = "exclamationmark.triangle.fill"
    case execute = "bolt.fill"
    case first = "pin.fill"
    case font = "textformat"
    case fontSize = "ruler.fill"
    case fuzzy = "wand.and.stars"
    case height = "arrow.up.and.down"
    case history = "clock.fill"
    case language = "globe"
    case list = "list.bullet"
    case longText = "ellipsis"
    case menuBar = "menubar.rectangle"
    case merge = "square.stack.fill"
    case power
    case sort = "arrow.up.arrow.down"
    case theme = "paintbrush.fill"
    case trailingSpace = "arrow.right.to.line"
    case upKey = "arrow.up"
    case width = "arrow.left.and.right"
    case window = "macwindow"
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

    // The card beside System Settings.
    case close = "xmark"
    case drag = "hand.draw.fill"
    case grip = "line.3.horizontal"
    case hand = "hand.point.up.left.fill"
    case leftArrow = "arrow.left"
    case rightArrow = "arrow.right"
    case switches = "switch.2"
}
