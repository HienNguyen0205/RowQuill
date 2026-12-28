import AppKit
import CoreGraphics
import Foundation

guard CommandLine.arguments.count == 3,
      let pid = pid_t(CommandLine.arguments[1]),
      let code = CGKeyCode(CommandLine.arguments[2]),
      let app = NSRunningApplication(processIdentifier: pid) else {
    fatalError("Expected the running Rowquill PID and a macOS key code")
}

_ = app.activate()
Thread.sleep(forTimeInterval: 0.25)

for pressed in [true, false] {
    guard let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: pressed) else {
        fatalError("Could not create a keyboard event")
    }
    event.flags = .maskCommand
    event.postToPid(pid)
}
