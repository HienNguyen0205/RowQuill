import SQLite3
import XCTest

final class InstalledAppTests: XCTestCase {
    @MainActor
    func testInstalledBundleProcessesKeyboardAndRestoresWorkspace() {
        continueAfterFailure = false
        let appURL = URL(fileURLWithPath: workspaceRoot)
            .appendingPathComponent("Applications")
            .appendingPathComponent("RowQuill.app")
        let app = XCUIApplication(url: appURL)
        app.launchEnvironment["ROWQUILL_ACCEPTANCE_WORKSPACE"] = workspaceRoot
        app.launch()
        defer { app.terminate() }
        XCTAssertTrue(app.buttons["New console"].firstMatch.waitForExistence(timeout: 20))
        expectWorkspace("1:0")

        app.typeKey("t", modifierFlags: .command)
        expectWorkspace("2:0")
        app.typeKey("b", modifierFlags: .command)
        expectWorkspace("2:1")

        app.terminate()
        app.launch()
        XCTAssertTrue(app.buttons["New console"].firstMatch.waitForExistence(timeout: 20))
        app.typeKey("t", modifierFlags: .command)
        expectWorkspace("3:1")
    }

    private func expectWorkspace(_ expected: String, file: StaticString = #filePath, line: UInt = #line) {
        let deadline = Date().addingTimeInterval(20)
        var actual: String?
        repeat {
            actual = workspaceState()
            if actual == expected { return }
            RunLoop.current.run(until: Date().addingTimeInterval(0.25))
        } while Date() < deadline
        XCTAssertEqual(actual, expected, "Expected an update in the installed app's workspace", file: file, line: line)
    }

    private func workspaceState() -> String? {
        var database: OpaquePointer?
        let status = sqlite3_open_v2("\(workspaceRoot)/workspace.sqlite", &database, SQLITE_OPEN_READONLY, nil)
        defer { sqlite3_close(database) }
        guard status == SQLITE_OK else { return nil }

        let sql = """
        SELECT json_array_length(snapshot, '$.tabs') || ':' ||
               json_extract(snapshot, '$.layout.explorerHidden')
        FROM workspace WHERE singleton = 1
        """
        var statement: OpaquePointer?
        defer { sqlite3_finalize(statement) }
        guard sqlite3_prepare_v2(database, sql, -1, &statement, nil) == SQLITE_OK,
              sqlite3_step(statement) == SQLITE_ROW,
              let value = sqlite3_column_text(statement, 0) else { return nil }
        return String(cString: value)
    }
}
