import XCTest

@testable import SettingsCore

@MainActor
final class SettingsModelTests: XCTestCase {
    private var sent: [Request] = []

    private func model(languages: [String] = ["en-US"]) -> SettingsModel {
        sent = []
        return SettingsModel(preferredLanguages: { languages }, send: { [unowned self] in sent.append($0) })
    }

    private func state(
        _ accessibility: PermissionStatus, _ shell: PermissionStatus,
        update phase: UpdateStatus.Phase = .idle
    ) throws -> HostState {
        var state = try Fixture.state()
        state.permissions = Permissions(accessibility: accessibility, shell: shell, inputMethod: .missing)
        state.update.phase = phase
        return state
    }

    func testSettingsOpenDirectlyWhenNothingWasMissing() throws {
        let model = model()
        XCTAssertEqual(model.screen, .checking)
        model.receive(try state(.ready, .ready))
        XCTAssertEqual(model.screen, .settings)
    }

    func testTheGateLeadsToAllSetWhichClosesTheWindow() throws {
        let model = model()
        var finished = 0
        model.onFinished = { finished += 1 }
        model.receive(try state(.missing, .ready))
        XCTAssertEqual(model.screen, .gate)
        // "Check Again" in between does not forget that the gate was shown.
        model.receive(try state(.checking, .checking))
        XCTAssertEqual(model.screen, .checking)
        model.receive(try state(.ready, .ready))
        XCTAssertEqual(model.screen, .done(remaining: SettingsModel.doneSeconds))
        // Neither another state nor a check restarts or ends the countdown.
        model.tick()
        model.receive(try state(.ready, .ready))
        model.receive(try state(.checking, .ready))
        XCTAssertEqual(model.screen, .done(remaining: SettingsModel.doneSeconds - 1))
        for _ in 1..<SettingsModel.doneSeconds { model.tick() }
        XCTAssertEqual(finished, 1)
    }

    func testAGrantLostDuringAllSetBringsTheGateBack() throws {
        let model = model()
        model.receive(try state(.missing, .ready))
        model.receive(try state(.ready, .ready))
        model.receive(try state(.missing, .ready))
        XCTAssertEqual(model.screen, .gate)
    }

    func testAllSetDoesNotCloseOverARunningUpdate() throws {
        let model = model()
        model.onFinished = { XCTFail("closing would cancel the update") }
        model.receive(try state(.missing, .ready, update: .downloading))
        model.receive(try state(.ready, .ready, update: .downloading))
        model.finishSetup()
        XCTAssertEqual(model.screen, .settings)
    }

    func testOpenSettingsStaysOnTheSettings() throws {
        let model = model()
        model.receive(try state(.missing, .ready))
        model.receive(try state(.ready, .ready))
        model.openSettings()
        model.receive(try state(.ready, .ready))
        XCTAssertEqual(model.screen, .settings)
    }

    func testAChangeShowsAtOnceAndARefusedOneIsTakenBack() throws {
        let model = model()
        let before = try state(.ready, .ready)
        model.receive(before)
        model.set("autocomplete.fontSize", .int(14))
        XCTAssertEqual(model.int("autocomplete.fontSize"), 14)
        // The same value again is no change.
        model.set("autocomplete.fontSize", .int(14))
        XCTAssertEqual(sent, [.set(key: "autocomplete.fontSize", value: .int(14))])
        model.receive(before)
        XCTAssertEqual(model.int("autocomplete.fontSize"), 13)
    }

    func testOnlyOneRepairRunsAtATime() throws {
        let model = model()
        model.receive(try state(.missing, .missing))
        model.repair(.shell)
        model.repair(.accessibility)
        model.repairAll()
        XCTAssertEqual(sent, [.repair(.shell)])
    }

    func testTheWindowStaysWhileTheBundleIsReplaced() throws {
        let model = model()
        model.receive(try state(.ready, .ready, update: .downloading))
        XCTAssertTrue(model.mayClose)
        model.receive(try state(.ready, .ready, update: .installing))
        XCTAssertFalse(model.mayClose)
    }

    func testLanguageFollowsTheSettingAndThenTheSystem() throws {
        var state = try state(.ready, .ready)
        let model = model(languages: ["zh-Hans-CN"])
        // Nothing has arrived yet.
        XCTAssertTrue(model.isChinese)
        state.settings["dashboard.language"] = .string("en")
        model.receive(state)
        XCTAssertFalse(model.isChinese)
        state.settings["dashboard.language"] = .string("system")
        model.receive(state)
        XCTAssertTrue(model.isChinese)
        XCTAssertFalse(self.model().isChinese)
    }

    func testOldPathsOpenTheMatchingPage() {
        XCTAssertEqual(SettingsPage(path: "/"), .appearance)
        XCTAssertEqual(SettingsPage(path: "/autocomplete"), .completion)
        XCTAssertEqual(SettingsPage(path: "/updates?check=1"), .updates)
        XCTAssertEqual(SettingsPage(path: "/help"), .about)
        XCTAssertEqual(SettingsPage(path: "/Permissions"), .permissions)
        XCTAssertEqual(SettingsPage(path: "/general"), .general)
        // The AI page is hidden.
        XCTAssertEqual(SettingsPage(path: "/ai"), .appearance)
    }

    func testTheNextPermissionIsTheFirstRequiredOneMissing() {
        func next(_ accessibility: PermissionStatus, _ shell: PermissionStatus) -> Permission? {
            Permissions(accessibility: accessibility, shell: shell, inputMethod: .missing).next
        }
        XCTAssertEqual(next(.missing, .missing), .accessibility)
        XCTAssertEqual(next(.ready, .error), .shell)
        XCTAssertNil(next(.ready, .ready))
    }
}
