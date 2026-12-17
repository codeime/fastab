import Foundation

/// The socket to the desktop app. It is also this process's lifetime: the
/// desktop app going away, however it went, ends it.
public final class HostConnection: @unchecked Sendable {
    private let descriptor: Int32
    /// No state of this window is near it. A line this long is no message.
    private static let longestLine = 4 * 1024 * 1024

    private let lock = NSLock()
    // Under `lock`.
    private let encoder = JSONEncoder()
    private var started = false
    /// Half of a request went out. Whatever followed would be read as the rest.
    private var broken = false

    public struct ConnectionError: Error, CustomStringConvertible {
        public let description: String
    }

    public convenience init(path: String) throws {
        let descriptor = socket(AF_UNIX, SOCK_STREAM, 0)
        guard descriptor >= 0 else {
            throw ConnectionError(description: "socket: \(String(cString: strerror(errno)))")
        }
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: address.sun_path) else {
            Darwin.close(descriptor)
            throw ConnectionError(description: "the socket path is too long")
        }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: bytes) }
        let connected = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(descriptor, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard connected == 0 else {
            let reason = String(cString: strerror(errno))
            Darwin.close(descriptor)
            throw ConnectionError(description: "connect: \(reason)")
        }
        self.init(descriptor: descriptor)
    }

    /// Takes over a connected socket.
    public init(descriptor: Int32) {
        self.descriptor = descriptor
        // A write to a desktop app that has gone fails instead of killing this
        // process, and one that stopped reading holds the main thread for at
        // most a second.
        var enabled: Int32 = 1
        setsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &enabled, socklen_t(MemoryLayout<Int32>.size))
        var timeout = timeval(tv_sec: 1, tv_usec: 0)
        setsockopt(descriptor, SOL_SOCKET, SO_SNDTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
    }

    deinit {
        Darwin.close(descriptor)
    }

    /// Reads on a thread of its own until the desktop app goes away. Both
    /// callbacks run on that thread, in order. Only the first call counts.
    public func start(
        onMessage: @escaping @Sendable (HostMessage) -> Void,
        onClose: @escaping @Sendable () -> Void
    ) {
        let first = lock.withLock {
            defer { started = true }
            return !started
        }
        guard first else { return }
        let thread = Thread { [self] in
            readMessages(onMessage)
            onClose()
        }
        thread.name = "settings-host"
        thread.start()
    }

    private func readMessages(_ onMessage: (HostMessage) -> Void) {
        let decoder = JSONDecoder()
        var unread: [UInt8] = []
        var buffer = [UInt8](repeating: 0, count: 16 * 1024)
        while true {
            let count = Darwin.read(descriptor, &buffer, buffer.count)
            if count < 0 && errno == EINTR { continue }
            guard count > 0 else { return }
            var search = unread.count
            var line = 0
            unread.append(contentsOf: buffer[..<count])
            while let end = unread[search...].firstIndex(of: UInt8(ascii: "\n")) {
                do {
                    onMessage(try decoder.decode(HostMessage.self, from: Data(unread[line..<end])))
                } catch {
                    NSLog("Ignoring an unreadable message from the desktop app: %@", String(describing: error))
                }
                line = end + 1
                search = line
            }
            unread.removeFirst(line)
            if unread.count > Self.longestLine {
                NSLog("The desktop app sent a line without an end")
                return
            }
        }
    }

    /// Returns once the desktop app has the request, so that quitting right
    /// after cannot lose it. A desktop app that takes only a part of it within a
    /// second is stuck; the connection ends there, and with it this process.
    public func send(_ request: Request) {
        lock.lock()
        defer { lock.unlock() }
        guard !broken, var line = try? encoder.encode(request) else { return }
        line.append(UInt8(ascii: "\n"))
        line.withUnsafeBytes { bytes in
            var sent = 0
            while sent < bytes.count {
                let count = Darwin.write(descriptor, bytes.baseAddress! + sent, bytes.count - sent)
                if count < 0 && errno == EINTR { continue }
                guard count > 0 else {
                    if sent > 0 {
                        broken = true
                        Darwin.shutdown(descriptor, SHUT_RDWR)
                    }
                    return
                }
                sent += count
            }
        }
    }
}
