import XCTest

@testable import SettingsCore

/// The fixture the Rust side is tested against, too.
enum Fixture {
    static func object() throws -> [String: Any] {
        let file = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .appendingPathComponent("../../../crates/fastab_desktop/testdata/settings-protocol.json")
            .standardizedFileURL
        let value = try JSONSerialization.jsonObject(with: Data(contentsOf: file))
        return try XCTUnwrap(value as? [String: Any])
    }

    static func message(_ name: String) throws -> HostMessage {
        let part = try XCTUnwrap(object()[name])
        return try JSONDecoder().decode(HostMessage.self, from: JSONSerialization.data(withJSONObject: part))
    }

    static func hello() throws -> Hello {
        guard case .hello(let hello) = try message("hello") else { throw XCTSkip("not a hello") }
        return hello
    }

    static func state() throws -> HostState {
        guard case .state(let state) = try message("state") else { throw XCTSkip("not a state") }
        return state
    }
}

final class ProtocolTests: XCTestCase {
    func testHelloIsRead() throws {
        guard case .hello(let hello) = try Fixture.message("hello") else { return XCTFail("not a hello") }
        XCTAssertEqual(hello.protocol, 2)
        XCTAssertEqual(hello.cli, "ftab")
        XCTAssertEqual(hello.accessibilityHint, Localized(en: "hint", zh: "提示"))
        XCTAssertEqual(hello.links.issues, "https://example.com/issues")
        XCTAssertEqual(hello.themes.map(\.id), ["system", "nord"])
        XCTAssertEqual(hello.themes[1].appearance, .dark)
        XCTAssertEqual(hello.themes[1].popup?.selectedText, 6)
    }

    func testStateIsRead() throws {
        guard case .state(let state) = try Fixture.message("state") else { return XCTFail("not a state") }
        XCTAssertEqual(state.settings["autocomplete.fuzzySearch"], .bool(true))
        XCTAssertEqual(state.settings["autocomplete.fontSize"], .int(13))
        XCTAssertEqual(state.settings["dashboard.language"], .string("zh-CN"))
        XCTAssertEqual(
            state.permissions,
            Permissions(
                accessibility: .missing, shell: .ready, inputMethod: .checking, error: "refused",
                repairing: .inputMethod, guide: .toggle))
        XCTAssertTrue(state.loginItem.enabled)
        XCTAssertNil(state.loginItem.error)
        XCTAssertEqual(state.update.phase, .downloading)
        XCTAssertEqual(state.update.release?.notesEn, ["Faster", "Smaller"])
        XCTAssertEqual(state.update.fraction, 0.25)
        XCTAssertEqual(state.update.lastCheck, 1_700_000_000)
    }

    func testWindowCommandsAreRead() throws {
        func read(_ json: String) throws -> HostMessage {
            try JSONDecoder().decode(HostMessage.self, from: Data(json.utf8))
        }
        XCTAssertEqual(try read(#"{"Show":{"path":null}}"#), .show(path: nil))
        XCTAssertEqual(try read(#"{"Show":{"path":"/about"}}"#), .show(path: "/about"))
        XCTAssertEqual(try read(#""Close""#), .close)
        XCTAssertThrowsError(try read(#""Dance""#))
        XCTAssertThrowsError(try read(#"{"Dance":{}}"#))
    }

    func testRequestsAreWrittenAsTheFixtureHasThem() throws {
        let requests: [Request] = [
            .set(key: "autocomplete.fontSize", value: .int(14)),
            .set(key: "autocomplete.fuzzySearch", value: .bool(false)),
            .set(key: "autocomplete.theme", value: .string("nord")),
            .setLaunchAtLogin(true),
            .checkPermissions(reset: true),
            .repair(.inputMethod),
            .repairAll,
            .closeGuide,
            .promptAgain,
            .checkUpdate,
            .installUpdate,
            .cancelUpdate,
            .skipUpdate,
            .openLicenses,
        ]
        let written = try JSONSerialization.jsonObject(with: JSONEncoder().encode(requests))
        XCTAssertEqual(written as? NSArray, try Fixture.object()["requests"] as? NSArray)

        let window = try JSONEncoder().encode([Request.shown, .quit])
        XCTAssertEqual(String(decoding: window, as: UTF8.self), #"["Shown","Quit"]"#)
    }
}

final class HostConnectionTests: XCTestCase {
    private final class Log: @unchecked Sendable {
        private let lock = NSLock()
        private var entries: [HostMessage] = []
        func append(_ message: HostMessage) { lock.withLock { entries.append(message) } }
        var all: [HostMessage] { lock.withLock { entries } }
    }

    func testMessagesArriveInOrderAndTheHostLeavingIsReported() throws {
        var ends: [Int32] = [0, 0]
        XCTAssertEqual(socketpair(AF_UNIX, SOCK_STREAM, 0, &ends), 0)
        let connection = HostConnection(descriptor: ends[0])
        let host = FileHandle(fileDescriptor: ends[1], closeOnDealloc: true)

        connection.send(.shown)
        XCTAssertEqual(String(decoding: host.availableData, as: UTF8.self), "\"Shown\"\n")

        let log = Log()
        let closed = expectation(description: "closed")
        connection.start(onMessage: { log.append($0) }, onClose: { closed.fulfill() })
        // Split inside a message, with one that cannot be read between two.
        try host.write(contentsOf: Data("{\"Show\":{\"pa".utf8))
        Thread.sleep(forTimeInterval: 0.05)
        try host.write(contentsOf: Data("th\":\"/about\"}}\nnot json\n\"Close\"\n".utf8))
        try host.close()
        wait(for: [closed], timeout: 5)
        XCTAssertEqual(log.all, [.show(path: "/about"), .close])

        // The desktop app has gone; this must not raise SIGPIPE.
        connection.send(.quit)
    }

    func testSeveralMessagesInOneReadAllArrive() throws {
        var ends: [Int32] = [0, 0]
        XCTAssertEqual(socketpair(AF_UNIX, SOCK_STREAM, 0, &ends), 0)
        let connection = HostConnection(descriptor: ends[0])
        let host = FileHandle(fileDescriptor: ends[1], closeOnDealloc: true)
        try host.write(contentsOf: Data(String(repeating: "\"Close\"\n", count: 100).utf8))
        try host.close()

        let log = Log()
        let closed = expectation(description: "closed")
        connection.start(onMessage: { log.append($0) }, onClose: { closed.fulfill() })
        // A second reader would take some of them.
        connection.start(onMessage: { _ in XCTFail("read twice") }, onClose: { XCTFail("closed twice") })
        wait(for: [closed], timeout: 5)
        XCTAssertEqual(log.all, Array(repeating: .close, count: 100))
    }

    func testARequestCutShortEndsTheConnection() {
        var ends: [Int32] = [0, 0]
        XCTAssertEqual(socketpair(AF_UNIX, SOCK_STREAM, 0, &ends), 0)
        let connection = HostConnection(descriptor: ends[0])
        let host = FileHandle(fileDescriptor: ends[1], closeOnDealloc: true)
        let closed = expectation(description: "closed")
        connection.start(onMessage: { _ in }, onClose: { closed.fulfill() })
        // Nobody reads, so only the start of this fits.
        connection.send(.set(key: String(repeating: "a", count: 4_000_000), value: .bool(true)))
        wait(for: [closed], timeout: 5)
        // Nothing follows the part that was sent.
        connection.send(.quit)
        XCTAssertFalse(String(decoding: host.readDataToEndOfFile(), as: UTF8.self).contains("Quit"))
    }

    func testAMissingSocketIsAnError() {
        XCTAssertThrowsError(try HostConnection(path: "/tmp/fastab-no-such.sock"))
        XCTAssertThrowsError(try HostConnection(path: String(repeating: "a", count: 200)))
    }
}
