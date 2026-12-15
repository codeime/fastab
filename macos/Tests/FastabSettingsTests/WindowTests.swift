import AppKit
import SettingsCore
import XCTest

@testable import FastabSettings

/// Lays out the real windows, which nothing else in CI looks at. With
/// `SNAPSHOT_DIR` set, each one is also written there as a PNG.
@MainActor
final class WindowTests: XCTestCase {
    private func message(_ name: String) throws -> HostMessage {
        let file = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .appendingPathComponent("../../../crates/fastab_desktop/testdata/settings-protocol.json")
            .standardizedFileURL
        let fixture = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any]
        let part = try XCTUnwrap(fixture?[name])
        return try JSONDecoder().decode(HostMessage.self, from: JSONSerialization.data(withJSONObject: part))
    }

    private func model(
        language: String, _ change: (inout HostState) -> Void = { _ in }
    ) throws -> SettingsModel {
        let model = SettingsModel(send: { _ in })
        guard case .hello(let hello) = try message("hello"), case .state(var state) = try message("state") else {
            throw XCTSkip("the fixture changed")
        }
        state.settings["dashboard.language"] = .string(language)
        state.settings["autocomplete.theme"] = .string("nord")
        state.permissions = Permissions(accessibility: .ready, shell: .ready, inputMethod: .missing)
        state.update.phase = .idle
        state.update.release = nil
        change(&state)
        model.receive(hello)
        model.receive(state)
        return model
    }

    private func snapshot(_ window: NSWindow, _ name: String) throws {
        guard let directory = ProcessInfo.processInfo.environment["SNAPSHOT_DIR"] else { return }
        // SwiftUI fills in its controls on the run loop.
        RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.5))
        let view = try XCTUnwrap(window.contentView?.superview)
        let image = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: image)
        let data = try XCTUnwrap(image.representation(using: .png, properties: [:]))
        try data.write(to: URL(fileURLWithPath: directory).appendingPathComponent("\(name).png"))
    }

    func testEveryPageFitsItsWindow() throws {
        for language in ["en", "zh-CN"] {
            let model = try model(language: language)
            let controller = SettingsWindowController(model: model)
            var heights: Set<CGFloat> = []
            for page in SettingsPage.allCases {
                model.page = page
                controller.refresh()
                controller.window.orderFrontRegardless()
                let content = controller.window.contentLayoutRect.size
                XCTAssertEqual(content.width, PageLayout.width, "\(page) \(language)")
                XCTAssertGreaterThan(content.height, 120, "\(page) \(language)")
                XCTAssertLessThan(content.height, 900, "\(page) \(language)")
                XCTAssertEqual(
                    controller.window.toolbar?.selectedItemIdentifier?.rawValue, page.rawValue)
                heights.insert(content.height)
                try snapshot(controller.window, "\(language)-\(page)")
            }
            // Each page has its own height.
            XCTAssertGreaterThan(heights.count, 3)
            controller.close()
        }
    }

    func testSetupHasNoTabs() throws {
        let model = try model(language: "en") {
            $0.permissions = Permissions(accessibility: .missing, shell: .error, inputMethod: .missing)
        }
        let controller = SettingsWindowController(model: model)
        controller.refresh()
        controller.window.orderFrontRegardless()
        XCTAssertNil(controller.window.toolbar)
        try snapshot(controller.window, "en-gate")
        controller.close()
    }

    func testTheUpdateWindowFollowsTheCheck() throws {
        for phase in [UpdateStatus.Phase.checking, .upToDate, .failed, .available, .downloading] {
            let model = try model(language: "zh-CN") { $0.update.phase = phase }
            if phase == .available || phase == .downloading, case .state(let fixture) = try message("state") {
                var state = try XCTUnwrap(model.state)
                state.update = fixture.update
                state.update.phase = phase
                model.receive(state)
            }
            let controller = UpdateWindowController(model: model)
            controller.refresh()
            XCTAssertNil(controller.window)
            model.showUpdate()
            controller.refresh()
            let window = try XCTUnwrap(controller.window)
            XCTAssertGreaterThan(window.frame.height, 130, "\(phase)")
            XCTAssertLessThan(window.frame.height, 420, "\(phase)")
            try snapshot(window, "update-\(phase)")
            // The close button is Later.
            window.close()
            XCTAssertFalse(model.showsUpdate)
            XCTAssertNil(controller.window)
        }
    }
}
