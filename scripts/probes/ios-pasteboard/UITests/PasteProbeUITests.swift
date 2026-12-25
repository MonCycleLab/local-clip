import UIKit
import XCTest

/// The test runner is a different app from PasteProbe, so what it puts on the
/// pasteboard counts as "from another app" for PasteProbe.
final class PasteProbeUITests: XCTestCase {
    private let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")

    override func setUp() {
        continueAfterFailure = false
    }

    private func putConcealedText() {
        UIPasteboard.general.setItems([[
            "public.utf8-plain-text": "t0-probe-text",
            "org.nspasteboard.ConcealedType": Data(),
        ]])
    }

    /// The paste prompt, wherever the system shows it.
    private func pastePrompt(in app: XCUIApplication) -> XCUIElement? {
        for root in [app, springboard] {
            for label in ["Allow Paste", "Don’t Allow Paste", "Don't Allow Paste"] {
                let b = root.buttons[label]
                if b.exists { return b }
            }
        }
        return nil
    }

    private func launch(_ mode: String) -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-mode", mode]
        app.launch()
        return app
    }

    func testMetadataQueriesDoNotPrompt() {
        putConcealedText()
        let app = launch("meta")
        let label = app.staticTexts["result"]
        XCTAssertTrue(label.waitForExistence(timeout: 10))
        // Give a prompt time to appear before deciding there is none.
        let end = Date().addingTimeInterval(4)
        var prompt: XCUIElement?
        while Date() < end, prompt == nil {
            prompt = pastePrompt(in: app)
            usleep(200_000)
        }
        print("PROBE meta_result \(label.label)")
        print("PROBE meta_prompt \(prompt == nil ? "none" : "SHOWN")")
        XCTAssertNil(prompt, "metadata queries raised the paste prompt")
        XCTAssertTrue(label.label.contains("hasStrings=true"))
        XCTAssertTrue(label.label.contains("concealed=true"))
        app.terminate()
    }

    func testReadingStringPrompts() {
        putConcealedText()
        let app = launch("read")
        let end = Date().addingTimeInterval(10)
        var prompt: XCUIElement?
        while Date() < end, prompt == nil {
            prompt = pastePrompt(in: app)
            usleep(200_000)
        }
        print("PROBE read_prompt \(prompt == nil ? "none" : "shown")")
        XCTAssertNotNil(prompt, "positive control: reading string should prompt")
        if let allow = [app, springboard].map({ $0.buttons["Allow Paste"] }).first(where: { $0.exists }) {
            allow.tap()
        }
        let label = app.staticTexts["result"]
        let ok = NSPredicate(format: "label == %@", "read=t0-probe-text")
        expectation(for: ok, evaluatedWith: label)
        waitForExpectations(timeout: 10)
        print("PROBE read_after_allow \(label.label)")
        app.terminate()
    }
}
