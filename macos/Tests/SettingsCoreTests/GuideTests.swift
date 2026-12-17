import CoreGraphics
import XCTest

@testable import SettingsCore

final class GuideTests: XCTestCase {
    private let screen = CGRect(x: 0, y: 40, width: 1440, height: 835)

    func testTheCardGoesWhereThereIsRoom() {
        let below = GuidePlace(settings: CGRect(x: 350, y: 260, width: 720, height: 540), screen: screen)
        XCTAssertEqual(below.direction, .up)
        XCTAssertEqual(below.frame.maxY, 250)
        XCTAssertEqual(below.frame.size, GuidePlace.size)

        let beside = GuidePlace(settings: CGRect(x: 100, y: 50, width: 700, height: 600), screen: screen)
        XCTAssertEqual(beside.direction, .left)
        XCTAssertEqual(beside.frame.minX, 810)

        let sidebar = GuidePlace(settings: CGRect(x: 700, y: 50, width: 720, height: 600), screen: screen)
        XCTAssertEqual(sidebar.direction, .right)
        XCTAssertLessThan(sidebar.frame.minX, 700)

        let full = GuidePlace(settings: screen, screen: screen)
        XCTAssertEqual(full.direction, .up)
        XCTAssertTrue(screen.contains(full.frame))
    }

    func testTheCardSlidesInTowardTheList() {
        let place = GuidePlace(settings: CGRect(x: 350, y: 260, width: 720, height: 540), screen: screen)
        XCTAssertEqual(place.start(distance: 18).minY, place.frame.minY - 18)
        let beside = GuidePlace(settings: CGRect(x: 100, y: 50, width: 700, height: 600), screen: screen)
        XCTAssertEqual(beside.start(distance: 18).minX, beside.frame.minX + 18)
    }

    func testTheStepsNameTheDirectionAndNeverDragFrom27Point3() {
        XCTAssertEqual(GuideKind.drag.steps(.up, chinese: true)[1], "向上拖进列表")
        XCTAssertEqual(GuideKind.drag.steps(.left, chinese: true)[1], "向左拖进列表")
        XCTAssertEqual(GuideKind.drag.steps(.right, chinese: false)[1], "Drag right to list")
        for step in GuideKind.toggle.steps(.up, chinese: true) + GuideKind.toggle.steps(.up, chinese: false) {
            XCTAssertFalse(step.contains("拖") || step.lowercased().contains("drag"), step)
        }
    }

    func testTheCardWaitsForTheWindowToStayPut() {
        var tracker = GuideTracker(now: 0)
        let opening = CGRect(x: 0, y: 0, width: 300, height: 300)
        let open = CGRect(x: 0, y: 0, width: 700, height: 600)
        XCTAssertEqual(tracker.step(.missing(running: false), now: 1), .wait)
        XCTAssertEqual(tracker.step(.window(opening), now: 2), .wait)
        XCTAssertEqual(tracker.step(.window(open), now: 2.2), .wait)
        XCTAssertEqual(tracker.step(.window(open), now: 2.4), .wait)
        XCTAssertEqual(tracker.step(.window(open), now: 2.6), .dock)
        // From here on it follows.
        XCTAssertEqual(tracker.step(.window(opening), now: 2.7), .dock)
    }

    func testTheCardHidesWithTheWindowAndClosesWhenItIsGone() {
        var tracker = GuideTracker(now: 0)
        let window = CGRect(x: 0, y: 0, width: 700, height: 600)
        _ = tracker.step(.window(window), now: 0)
        XCTAssertEqual(tracker.step(.window(window), now: 1), .dock)
        // On another Space for as long as the user likes.
        XCTAssertEqual(tracker.step(.elsewhere, now: 2), .hide)
        XCTAssertEqual(tracker.step(.elsewhere, now: 60), .hide)
        XCTAssertEqual(tracker.step(.window(window), now: 61), .wait)
        XCTAssertEqual(tracker.step(.window(window), now: 62), .dock)
        XCTAssertEqual(tracker.step(.missing(running: true), now: 62.1), .wait)
        XCTAssertEqual(tracker.step(.missing(running: true), now: 62.5), .hide)
        XCTAssertEqual(tracker.step(.missing(running: true), now: 64.1), .close)
        _ = tracker.step(.window(window), now: 65)
        XCTAssertEqual(tracker.step(.missing(running: false), now: 65.1), .close)
    }

    func testSettingsThatNeverOpenEndTheGuide() {
        var tracker = GuideTracker(now: 10)
        XCTAssertEqual(tracker.step(.missing(running: true), now: 17), .wait)
        XCTAssertEqual(tracker.step(.missing(running: true), now: 18), .close)
    }
}
