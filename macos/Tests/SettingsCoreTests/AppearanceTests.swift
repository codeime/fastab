import AppKit
import XCTest

@testable import SettingsCore

final class AppearanceTests: XCTestCase {
    func testEverySymbolExists() {
        for symbol in Symbol.allCases {
            XCTAssertNotNil(
                NSImage(systemSymbolName: symbol.rawValue, accessibilityDescription: nil), symbol.rawValue)
        }
    }

    func testFormats() {
        XCTAssertEqual(Format.megabytes(12_345_678), "12.3 MB")
        let utc = TimeZone(identifier: "UTC")!
        XCTAssertEqual(Format.checkTime(1_700_000_000, zh: false, timeZone: utc), "2023-11-14 22:13")
        XCTAssertEqual(Format.checkTime(1_700_000_000, zh: true, timeZone: utc), "2023年11月14日 22:13")
    }
}
