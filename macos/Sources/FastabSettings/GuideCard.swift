import AppKit
import SettingsCore
import SwiftUI

@MainActor
final class GuideCardState: ObservableObject {
    @Published var kind = GuideKind.drag
    @Published var direction = GuideDirection.up
    @Published var isChinese = false
    @Published var isDragging = false

    var onClose: () -> Void = {}
    var onPromptAgain: () -> Void = {}
    var onDragEnded: () -> Void = {}
}

/// A title, three steps, and Fastab as a row like those in the list: to be
/// dragged there, or with a button where the list takes no dragged app.
struct GuideCard: View {
    @ObservedObject var card: GuideCardState

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header.frame(height: 28)
            Spacer(minLength: 0)
            steps
            Spacer(minLength: 0)
            row.frame(height: 50)
        }
        .padding(.horizontal, 18)
        .padding(.top, 16)
        .padding(.bottom, 18)
        .frame(width: GuidePlace.size.width, height: GuidePlace.size.height)
    }

    private func text(_ en: String, _ zh: String) -> String { card.isChinese ? zh : en }

    private var header: some View {
        HStack(spacing: 10) {
            IconTile(symbol: card.kind == .drag ? .drag : .switches, color: .accentColor, side: 28)
            Text(
                card.kind == .drag
                    ? text("Drag Fastab into the list", "把 Fastab 拖进列表以授权")
                    : text("Enable Fastab in the list", "在列表中开启 Fastab")
            )
            .font(.system(size: 14, weight: .semibold))
            .lineLimit(1)
            Spacer(minLength: 8)
            Pulse { progress in
                let vector = card.direction.vector
                Image(arrow)
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(Color.accentColor)
                    .offset(x: vector.dx * 5 * progress, y: -vector.dy * 5 * progress)
            }
            .accessibilityHidden(true)
            Button {
                card.onClose()
            } label: {
                Image(.close)
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(.tertiary)
                    .frame(width: 22, height: 22)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(text("Close", "关闭"))
        }
    }

    private var arrow: Symbol {
        switch card.direction {
        case .up: .upKey
        case .left: .leftArrow
        case .right: .rightArrow
        }
    }

    private var steps: some View {
        HStack(spacing: 0) {
            let steps = card.kind.steps(card.direction, chinese: card.isChinese)
            ForEach(Array(steps.enumerated()), id: \.offset) { index, step in
                HStack(spacing: 5) {
                    Text("\(index + 1)")
                        .font(.system(size: 10, weight: .bold))
                        .foregroundStyle(.white)
                        .frame(width: 16, height: 16)
                        .background(Color.accentColor, in: Circle())
                    Text(step)
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    @ViewBuilder private var row: some View {
        switch card.kind {
        case .drag:
            GuideAppRow { Image(.grip).font(.system(size: 12, weight: .medium)).foregroundStyle(.tertiary) }
                .background {
                    Pulse { progress in
                        RoundedRectangle(cornerRadius: 12)
                            .fill(Color.accentColor.opacity(0.01))
                            .shadow(color: .accentColor.opacity(0.15 + 0.5 * progress), radius: 6)
                    }
                }
                .overlay(alignment: .leading) {
                    if !card.isDragging { Hand(direction: card.direction).offset(x: 124) }
                }
                .overlay { DragSource(card: card) }
                .accessibilityLabel("Fastab")
        case .toggle:
            GuideAppRow {
                Button(text("Prompt Again", "重新提示")) { card.onPromptAgain() }
            }
        }
    }
}

/// Fastab with its icon, and what the caller puts at the end.
private struct GuideAppRow<Trailing: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    var isOpaque = false
    @ViewBuilder let trailing: Trailing

    var body: some View {
        HStack(spacing: 10) {
            AppIcon(side: 28)
            Text("Fastab").font(.system(size: 13, weight: .medium))
            Spacer(minLength: 8)
            trailing
        }
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(fill, in: RoundedRectangle(cornerRadius: 12))
        .overlay {
            RoundedRectangle(cornerRadius: 12).strokeBorder(Color.accentColor.opacity(0.75), lineWidth: 1.5)
        }
    }

    private var fill: Color {
        if colorScheme == .light { return .white.opacity(0.92) }
        // Under the pointer there is no card behind it.
        return isOpaque ? Color(white: 0.22).opacity(0.94) : .white.opacity(0.08)
    }
}

/// Goes from 0 to 1 and back for as long as it is on show.
private struct Pulse<Content: View>: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ViewBuilder let content: (Double) -> Content

    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 30, paused: reduceMotion)) { timeline in
            let turn = timeline.date.timeIntervalSinceReferenceDate / 1.7
            content(reduceMotion ? 0.5 : (1 - cos(turn * 2 * .pi)) / 2)
        }
    }
}

/// A hand that takes hold of the row and pulls it toward the list, over and over.
private struct Hand: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let direction: GuideDirection

    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 30, paused: reduceMotion)) { timeline in
            let turn = timeline.date.timeIntervalSinceReferenceDate / 1.8
            let time = reduceMotion ? 0.25 : turn - turn.rounded(.down)
            let distance = 34 * eased(time, from: 0.25, to: 0.8)
            Image(.hand)
                .font(.system(size: 24, weight: .medium))
                .foregroundStyle(Color.accentColor)
                .scaleEffect(1.15 - 0.25 * eased(time, from: 0, to: 0.25))
                .opacity(eased(time, from: 0, to: 0.15) - eased(time, from: 0.7, to: 0.95))
                .offset(x: direction.vector.dx * distance, y: -direction.vector.dy * distance)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func eased(_ time: Double, from start: Double, to end: Double) -> Double {
        let part = min(max((time - start) / (end - start), 0), 1)
        return part * part * (3 - 2 * part)
    }
}

enum FastabApp {
    /// What the user grants the permission to: the app this one is inside of, at
    /// `Fastab.app/Contents/Helpers/FastabSettings.app`.
    static let url: URL = {
        let own = Bundle.main.bundleURL
        let app = own.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        return own.pathExtension == "app" && app.pathExtension == "app" ? app : own
    }()
}

/// Takes the drag for the row it lies over. SwiftUI's own drag offers a copy
/// only, and not from a window in the background.
private struct DragSource: NSViewRepresentable {
    let card: GuideCardState

    func makeNSView(context: Context) -> DragSourceView { DragSourceView(card: card) }
    func updateNSView(_ view: DragSourceView, context: Context) {}
}

private final class DragSourceView: NSView, NSDraggingSource {
    private let card: GuideCardState

    init(card: GuideCardState) {
        self.card = card
        super.init(frame: .zero)
    }

    required init?(coder: NSCoder) { fatalError("not from a nib") }

    override var mouseDownCanMoveWindow: Bool { false }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func resetCursorRects() { addCursorRect(bounds, cursor: .openHand) }
    /// Not passed on, so that the drags that follow come here.
    override func mouseDown(with event: NSEvent) {}

    override func mouseDragged(with event: NSEvent) {
        guard !card.isDragging else { return }
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        let picture = ImageRenderer(
            content: GuideAppRow(isOpaque: true) { EmptyView() }
                .frame(width: bounds.width, height: bounds.height)
                .environment(\.colorScheme, dark ? .dark : .light))
        picture.scale = window?.backingScaleFactor ?? 2
        let item = NSDraggingItem(pasteboardWriter: FastabApp.url as NSURL)
        item.setDraggingFrame(bounds, contents: picture.nsImage)
        card.isDragging = true
        beginDraggingSession(with: [item], event: event, source: self)
    }

    func draggingSession(
        _ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext
    ) -> NSDragOperation {
        [.copy, .link, .generic]
    }

    func draggingSession(
        _ session: NSDraggingSession, endedAt screenPoint: NSPoint, operation: NSDragOperation
    ) {
        card.isDragging = false
        card.onDragEnded()
    }
}
