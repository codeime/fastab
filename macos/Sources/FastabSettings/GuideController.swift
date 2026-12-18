import AppKit
import SettingsCore
import SwiftUI

/// The card beside System Settings that shows how to grant Accessibility, while
/// the desktop app wants it. That app asks for the permission, opens the list and
/// notices the grant; this one draws the card and follows the window.
@MainActor
final class GuideController {
    private static let interval: TimeInterval = 0.05

    private let model: SettingsModel
    private let card = GuideCardState()
    private(set) var panel: NSPanel?
    private var tracker = GuideTracker(now: 0)
    private var timer: Timer?
    private var place: GuidePlace?
    /// Closed here; the desktop app has not answered yet.
    private var closed = false

    init(model: SettingsModel) {
        self.model = model
        card.onClose = { [weak self] in self?.close() }
        card.onPromptAgain = { [weak model] in model?.perform(.promptAgain) }
        card.onDragEnded = { [weak self] in self?.refresh() }
    }

    func refresh() {
        // The card holds still under a drag.
        guard !card.isDragging else { return }
        guard let kind = model.state?.permissions.guide else {
            closed = false
            end()
            return
        }
        if card.kind != kind { card.kind = kind }
        let chinese = model.isChinese
        if card.isChinese != chinese { card.isChinese = chinese }
        guard timer == nil, !closed else { return }
        tracker = GuideTracker(now: ProcessInfo.processInfo.systemUptime)
        let timer = Timer(timeInterval: Self.interval, repeats: true) { [weak self] timer in
            guard let self else { return timer.invalidate() }
            MainActor.assumeIsolated { self.follow() }
        }
        timer.tolerance = Self.interval / 5
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    private func close() {
        closed = true
        end()
        model.perform(.closeGuide)
    }

    private func end() {
        timer?.invalidate()
        timer = nil
        place = nil
        panel?.orderOut(nil)
        panel = nil
    }

    private func follow() {
        guard !card.isDragging else { return }
        let sighting = SystemSettingsWindow.look()
        switch tracker.step(sighting, now: ProcessInfo.processInfo.systemUptime) {
        case .wait: break
        case .hide:
            place = nil
            panel?.orderOut(nil)
        case .close: close()
        case .dock:
            guard case .window(let window) = sighting else { return }
            let screens = NSScreen.screens
            let center = CGPoint(x: window.midX, y: window.midY)
            guard let screen = screens.first(where: { $0.frame.contains(center) }) ?? screens.first else { return }
            show(GuidePlace(settings: window, screen: screen.visibleFrame))
        }
    }

    func show(_ place: GuidePlace) {
        let before = self.place
        guard place != before else { return }
        self.place = place
        card.direction = place.direction
        let isNew = panel == nil
        let panel = self.panel ?? makePanel()
        self.panel = panel
        if before != nil || NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
            panel.setFrame(place.frame, display: true)
            panel.alphaValue = 1
            panel.orderFrontRegardless()
            return
        }
        panel.setFrame(place.start(distance: isNew ? 18 : 14), display: false)
        panel.alphaValue = 0
        panel.orderFrontRegardless()
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.34
            context.timingFunction = CAMediaTimingFunction(name: .easeOut)
            panel.animator().alphaValue = 1
            panel.animator().setFrame(place.frame, display: true)
        }
    }

    private func makePanel() -> NSPanel {
        // Neither showing nor using it takes the focus from System Settings.
        let panel = NSPanel(
            contentRect: NSRect(origin: .zero, size: GuidePlace.size),
            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.isReleasedWhenClosed = false
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.hidesOnDeactivate = false
        panel.level = .modalPanel
        panel.animationBehavior = .none
        panel.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle, .fullScreenAuxiliary]

        let background = NSVisualEffectView(frame: NSRect(origin: .zero, size: GuidePlace.size))
        background.material = .popover
        background.state = .active
        background.maskImage = Self.mask(radius: 18)
        let content = GuideHostingView(rootView: GuideCard(card: card))
        content.sizingOptions = []
        content.frame = background.bounds
        content.autoresizingMask = [.width, .height]
        background.addSubview(content)
        panel.contentView = background
        return panel
    }

    /// Rounds the material, and with it the window's shadow.
    private static func mask(radius: CGFloat) -> NSImage {
        let side = radius * 2 + 1
        let image = NSImage(size: NSSize(width: side, height: side), flipped: false) { rect in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            return true
        }
        image.capInsets = NSEdgeInsets(top: radius, left: radius, bottom: radius, right: radius)
        image.resizingMode = .stretch
        return image
    }
}

/// The first click on a window of an app in the background counts here.
private final class GuideHostingView: NSHostingView<GuideCard> {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

private enum SystemSettingsWindow {
    /// Frames and owners can be read without the Screen Recording permission.
    @MainActor static func look() -> GuideTracker.Sighting {
        let owners = ["com.apple.systempreferences", "com.apple.Settings"]
            .flatMap { NSRunningApplication.runningApplications(withBundleIdentifier: $0) }
            .filter { !$0.isTerminated }
            .map { Int($0.processIdentifier) }
        guard !owners.isEmpty else { return .missing(running: false) }

        let all =
            CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID)
            as? [[String: Any]] ?? []
        var isElsewhere = false
        var largest: CGRect?
        for window in all {
            guard let owner = window[kCGWindowOwnerPID as String] as? Int, owners.contains(owner),
                window[kCGWindowLayer as String] as? Int == 0,
                let bounds = window[kCGWindowBounds as String] as? NSDictionary,
                let frame = CGRect(dictionaryRepresentation: bounds), frame.width > 200, frame.height > 200
            else { continue }
            guard window[kCGWindowIsOnscreen as String] as? Bool == true else {
                isElsewhere = true
                continue
            }
            if frame.width * frame.height > (largest.map { $0.width * $0.height } ?? 0) { largest = frame }
        }
        guard let largest else { return isElsewhere ? .elsewhere : .missing(running: true) }
        // Quartz counts down from the top of the display with the menu bar.
        let top = NSScreen.screens.first?.frame.maxY ?? 0
        return .window(
            CGRect(x: largest.minX, y: top - largest.maxY, width: largest.width, height: largest.height))
    }
}
