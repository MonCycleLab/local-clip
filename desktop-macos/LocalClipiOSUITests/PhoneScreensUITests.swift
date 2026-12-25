import XCTest

/// T9: the designed screens over fixed state (`-uiTestScenario`, debug
/// builds); actions are recorded into the hidden "action-log" element.
final class PhoneScreensUITests: XCTestCase {
    private var app: XCUIApplication!

    override func setUp() {
        continueAfterFailure = false
    }

    private func launch(_ scenario: String) {
        app = XCUIApplication()
        app.launchArguments = ["-uiTestScenario", scenario]
        app.launch()
    }

    private var log: String { app.staticTexts["action-log"].label }

    /// The log updates after the tap's animation; wait for it.
    private func expectLog(_ want: String, file: StaticString = #filePath, line: UInt = #line) {
        let e = app.staticTexts["action-log"]
        let done = expectation(for: NSPredicate(format: "label == %@", want), evaluatedWith: e)
        if XCTWaiter().wait(for: [done], timeout: 5) != .completed {
            XCTFail("log is \"\(e.exists ? e.label : "<missing>")\", want \"\(want)\"", file: file, line: line)
        }
    }

    private func text(_ s: String) -> XCUIElement { app.staticTexts[s] }

    /// Any element by accessibility identifier (SwiftUI picks the element type).
    private func el(_ id: String) -> XCUIElement { app.descendants(matching: .any)[id].firstMatch }

    private func button(startingWith prefix: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", prefix)).firstMatch
    }

    /// Dialog buttons animate in; tap once they can take the tap.
    private func tapWhenReady(_ e: XCUIElement, file: StaticString = #filePath, line: UInt = #line) {
        waitFor(e, file: file, line: line)
        let ready = expectation(for: NSPredicate(format: "hittable == true"), evaluatedWith: e)
        wait(for: [ready], timeout: 5)
        e.tap()
    }

    private func waitFor(_ e: XCUIElement, _ timeout: TimeInterval = 5, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(e.waitForExistence(timeout: timeout), "missing \(e)", file: file, line: line)
    }

    func testFirstLaunchIntroThenJoinOnTheSixthDigitThenAllowPaste() {
        launch("first")
        waitFor(text("Find your devices on Wi‑Fi"))
        app.buttons["continue"].tap()
        waitFor(text("Start a group"))
        let field = app.textFields["code-input"]
        field.tap()
        field.typeText("427315")
        waitFor(text("Allow paste from other apps"))
        expectLog("join")
        app.buttons["not-now"].tap()
        waitFor(el("capsule"))
        expectLog("join,onboarded")
        app.buttons["open-group"].tap()
        waitFor(text("427 315"))
    }

    func testNewGroupFromFirstLaunch() {
        launch("first")
        app.buttons["continue"].tap()
        app.buttons["new-group"].tap()
        waitFor(text("Allow paste from other apps"))
        app.buttons["open-settings"].tap()
        expectLog("create,settings,onboarded")
    }

    func testLostSecretSkipsTheIntroAndSaysSo() {
        launch("lost")
        waitFor(text("The saved group can't be read. Join again or start a new group."))
    }

    func testMainCardsConnectionAndCapsule() {
        launch("cards")
        waitFor(el("connection"))
        XCTAssertTrue(text("Meeting moved to 3:30").exists)
        XCTAssertTrue(text("From Studio PC").exists)
        XCTAssertTrue(text("On clipboard").exists)
        XCTAssertTrue(text("Sent to 2 devices").exists)
        XCTAssertTrue(text("2 min ago").exists)
        XCTAssertTrue(text("Synced").exists)
        el("capsule").tap()
        app.buttons["Copy"].tap()
        expectLog("sync,copy")
    }

    func testReceivedSettlesToSynced() {
        launch("received")
        waitFor(text("Received from Studio PC"))
        waitFor(text("Synced"), 6)
    }

    func testCapsuleTexts() {
        let want = ["Tap to sync", "Syncing…", "Sent to 1 device", "No devices online", "Sync unavailable",
                    "Sync unavailable", "Sent to 0 devices", "Too large to fetch", "Not available right now"]
        for (i, t) in want.enumerated() {
            launch("capsule-\(i)")
            waitFor(text(t))
        }
    }

    func testConflictCard() {
        launch("choice")
        waitFor(text("Choose one to keep"))
        XCTAssertTrue(text("New content on the phone").exists)
        button(startingWith: "Use from MacBook Pro").tap()
        button(startingWith: "Keep the iPhone's").tap()
        expectLog("remote,local")
    }

    func testSensitiveSkippedOffersSend() {
        launch("sensitive")
        waitFor(text("Sensitive copy skipped"))
        XCTAssertFalse(text("secret").exists)
        app.buttons["send-sensitive"].tap()
        expectLog("sendSensitive")
    }

    func testOfflineShowsBannerAndWifiRow() {
        launch("offline")
        waitFor(text("Local network access is off"))
        XCTAssertTrue(text("Not on Wi‑Fi").exists)
        XCTAssertFalse(el("connection").exists)
        app.buttons["Fix"].tap()
        expectLog("settings")
    }

    func testReceiveOnlyHint() {
        launch("receiveOnly")
        waitFor(text("Receive only"))
        app.buttons["allow-paste"].tap()
        expectLog("settings")
    }

    func testGroupPageCopyAndStopSyncing() {
        launch("cards")
        app.buttons["open-group"].tap()
        waitFor(text("427 315"))
        XCTAssertTrue(text("This device").exists)
        app.buttons["copy-code"].tap()
        app.buttons["More, Studio PC"].tap()
        waitFor(text("Stop syncing with Studio PC?"))
        tapWhenReady(app.buttons["Stop syncing"])
        expectLog("copyCode,block:win-1")
    }

    func testGroupPageStartNewGroup() {
        launch("cards")
        app.buttons["open-group"].tap()
        app.buttons["Start a new group"].tap()
        waitFor(text("Start a new group?"))
        tapWhenReady(app.buttons["Start new group"])
        expectLog("create")
    }

    func testJoinAnotherGroup() {
        launch("cards")
        app.buttons["open-group"].tap()
        app.buttons["join-another"].tap()
        let field = app.textFields["code-input"]
        waitFor(field)
        field.tap()
        field.typeText("123456")
        waitFor(el("capsule"))
        expectLog("join")
        app.buttons["open-group"].tap()
        waitFor(text("123 456"))
    }

    func testSettingsRename() {
        launch("cards")
        app.buttons["open-settings"].tap()
        waitFor(text("Test iPhone"))
        XCTAssertTrue(text("Source code on GitHub").exists)
        app.buttons["device-name"].tap()
        let field = app.alerts.textFields.firstMatch
        waitFor(field)
        field.typeText(" 2")
        app.alerts.buttons["Save"].tap()
        expectLog("rename:Test iPhone 2")
    }
}
