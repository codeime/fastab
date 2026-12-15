import Foundation

/// The socket to the desktop app. It is also this process's lifetime: the
/// desktop app going away, however it went, ends it.
public final class HostConnection: @unchecked Sendable {
    private let descriptor: Int32
    private let writing = NSLock()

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
    /// callbacks run on that thread, in order.
    public func start(
        onMessage: @escaping @Sendable (HostMessage) -> Void,
        onClose: @escaping @Sendable () -> Void
    ) {
        let thread = Thread { [self] in
            readMessages(onMessage)
            onClose()
        }
        thread.name = "settings-host"
        thread.start()
    }

    private func readMessages(_ onMessage: (HostMessage) -> Void) {
        let decoder = JSONDecoder()
        var unread = Data()
        var buffer = [UInt8](repeating: 0, count: 16 * 1024)
        while true {
            let count = Darwin.read(descriptor, &buffer, buffer.count)
            if count < 0 && errno == EINTR { continue }
            guard count > 0 else { return }
            unread.append(contentsOf: buffer[..<count])
            while let end = unread.firstIndex(of: UInt8(ascii: "\n")) {
                let line = Data(unread[unread.startIndex..<end])
                unread = Data(unread[unread.index(after: end)...])
                do {
                    onMessage(try decoder.decode(HostMessage.self, from: line))
                } catch {
                    NSLog("Ignoring an unreadable message from the desktop app: %@", String(describing: error))
                }
            }
        }
    }

    /// Returns once the desktop app has the request, so that quitting right
    /// after cannot lose it.
    public func send(_ request: Request) {
        guard var line = try? JSONEncoder().encode(request) else { return }
        line.append(UInt8(ascii: "\n"))
        writing.lock()
        defer { writing.unlock() }
        line.withUnsafeBytes { bytes in
            var sent = 0
            while sent < bytes.count {
                let count = Darwin.write(descriptor, bytes.baseAddress! + sent, bytes.count - sent)
                if count < 0 && errno == EINTR { continue }
                guard count > 0 else { return }
                sent += count
            }
        }
    }
}
