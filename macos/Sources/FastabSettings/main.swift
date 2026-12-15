import AppKit
import SettingsCore

// The desktop app starts this with `--settings-window <socket>`. Opened by hand
// there is nothing to show: every value comes over that socket.
let arguments = CommandLine.arguments
guard let flag = arguments.firstIndex(of: "--settings-window"), flag + 1 < arguments.count else {
    FileHandle.standardError.write(Data("FasTab opens this window itself; use `ftab dashboard`.\n".utf8))
    exit(2)
}

// Read by libmalloc before main; nothing this process starts should inherit it.
unsetenv("MallocSpaceEfficient")

let connection: HostConnection
do {
    connection = try HostConnection(path: arguments[flag + 1])
} catch {
    NSLog("Could not reach the desktop app: %@", String(describing: error))
    exit(1)
}

let application = NSApplication.shared
let delegate = AppDelegate(connection: connection)
application.delegate = delegate
application.setActivationPolicy(.regular)
application.run()
