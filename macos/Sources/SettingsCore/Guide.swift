import CoreGraphics
import Foundation

/// How System Settings takes an app into its Accessibility list. Only the
/// desktop app asks for the permission; it says which of the two applies.
public enum GuideKind: String, Decodable, Sendable {
    /// Fastab.app is dragged into the list.
    case drag
    /// macOS 27.3 and later refuse a dropped app: its own prompt adds the row,
    /// and the user switches it on.
    case toggle

    /// The three steps on the card.
    public func steps(_ direction: GuideDirection, chinese: Bool) -> [String] {
        guard self == .drag else {
            return chinese
                ? ["找到 Fastab", "打开右侧开关", "确认系统提示"]
                : ["Find Fastab", "Turn on switch", "Confirm prompt"]
        }
        let drag =
            switch direction {
            case .up: chinese ? "向上拖进列表" : "Drag up to list"
            case .left: chinese ? "向左拖进列表" : "Drag left to list"
            case .right: chinese ? "向右拖进列表" : "Drag right to list"
            }
        return chinese ? ["按住下方条目", drag, "打开开关"] : ["Hold row below", drag, "Turn it on"]
    }
}

/// Where the list is, seen from the card.
public enum GuideDirection: Equatable, Sendable {
    case up, left, right

    /// The way there, with y pointing up.
    public var vector: CGVector {
        switch self {
        case .up: CGVector(dx: 0, dy: 1)
        case .left: CGVector(dx: -1, dy: 0)
        case .right: CGVector(dx: 1, dy: 0)
        }
    }
}

/// The card's place beside the System Settings window, in Cocoa coordinates.
public struct GuidePlace: Equatable, Sendable {
    public static let size = CGSize(width: 420, height: 176)
    private static let gap: CGFloat = 10

    public let frame: CGRect
    public let direction: GuideDirection

    /// Below the content of the window; without room there beside it, then over
    /// its sidebar, and only then over its bottom edge.
    public init(settings: CGRect, screen: CGRect) {
        let size = Self.size
        let sidebar = min(settings.width * 0.35, 232)
        let center = settings.minX + sidebar + (settings.width - sidebar - size.width) / 2
        let candidates: [(CGPoint, GuideDirection)] = [
            (CGPoint(x: center, y: settings.minY - size.height - Self.gap), .up),
            (CGPoint(x: settings.maxX + Self.gap, y: settings.minY + 40), .left),
            (CGPoint(x: settings.minX + sidebar - size.width, y: settings.minY + 40), .right),
        ]
        let (origin, direction) =
            candidates.first { screen.contains(CGRect(origin: $0.0, size: size)) }
            ?? (CGPoint(x: center, y: settings.minY + 18), .up)
        self.direction = direction
        frame = CGRect(
            x: max(screen.minX + 8, min(origin.x, screen.maxX - size.width - 8)),
            y: max(screen.minY + 4, min(origin.y, screen.maxY - size.height - 4)),
            width: size.width, height: size.height)
    }

    /// `frame` moved away from the list, for the card to slide in from.
    public func start(distance: CGFloat) -> CGRect {
        frame.offsetBy(dx: -direction.vector.dx * distance, dy: -direction.vector.dy * distance)
    }
}

/// Decides from one look at System Settings after another what the card does.
public struct GuideTracker {
    public enum Sighting: Equatable, Sendable {
        /// Its window, in any coordinates that stay the same.
        case window(CGRect)
        /// It has a window, but not on this Space.
        case elsewhere
        case missing(running: Bool)
    }

    public enum Step: Equatable, Sendable {
        case wait, dock, hide, close
    }

    /// A window that just opened is still growing into place.
    static let settle: TimeInterval = 0.35
    static let hideAfter: TimeInterval = 0.3
    static let closeAfter: TimeInterval = 2
    static let giveUpAfter: TimeInterval = 8

    private let started: TimeInterval
    private var lastSeen: TimeInterval?
    private var window: CGRect?
    private var still: TimeInterval
    private var docked = false

    public init(now: TimeInterval) {
        started = now
        still = now
    }

    public mutating func step(_ sighting: Sighting, now: TimeInterval) -> Step {
        switch sighting {
        case .window(let frame):
            lastSeen = now
            if window != frame {
                window = frame
                still = now
            }
            // One that is being dragged is followed, once the card is there.
            guard docked || now - still >= Self.settle else { return .wait }
            docked = true
            return .dock
        case .elsewhere:
            lastSeen = now
            return hide()
        case .missing(let running):
            guard let lastSeen else {
                // It never opened.
                return now - started >= Self.giveUpAfter ? .close : .wait
            }
            if !running || now - lastSeen >= Self.closeAfter { return .close }
            return now - lastSeen >= Self.hideAfter ? hide() : .wait
        }
    }

    private mutating func hide() -> Step {
        window = nil
        docked = false
        return .hide
    }
}
