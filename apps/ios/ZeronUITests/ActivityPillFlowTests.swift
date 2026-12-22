import XCTest

final class ActivityPillFlowTests: XCTestCase {
    override func setUp() {
        continueAfterFailure = false
    }

    private func launch() -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-demo", "-fast", "-route", "chat:chat-home"]
        app.launchFresh()
        return app
    }

    private func snapshot(_ app: XCUIApplication, _ name: String) {
        let screen = app.screenshot()
        let shot = XCTAttachment(screenshot: screen)
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
        if let dir = ProcessInfo.processInfo.environment["PROOF_DIR"] {
            try? screen.pngRepresentation.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
        }
    }

    private func tapTranscript(_ app: XCUIApplication) {
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)).tap()
    }

    private func count(_ app: XCUIApplication, _ text: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'activity-count-' AND label == %@", text)).firstMatch
    }

    func testActivityPillOpensTheActivitySheet() {
        let app = launch()
        let pill = app.buttons["activity-pill"]
        XCTAssertTrue(pill.waitForExistence(timeout: 15))
        XCTAssertTrue(pill.label.hasPrefix("3 working"), pill.label)
        XCTAssertTrue(pill.label.contains("1 shell"), pill.label)
        snapshot(app, "1-pill-keyboard-down")

        let input = app.textViews["composer-input"]
        input.tap()
        let tip = app.buttons["Continue"]
        if tip.waitForExistence(timeout: 2) { tip.tap() }
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5))
        XCTAssertTrue(pill.isHittable)
        XCTAssertLessThan(pill.frame.maxY, input.frame.minY)
        snapshot(app, "2-pill-keyboard-up")
        tapTranscript(app)
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 5))

        pill.tap()
        let sheet = app.collectionViews["companions"]
        XCTAssertTrue(sheet.waitForExistence(timeout: 5))
        XCTAssertTrue(count(app, "3 working").waitForExistence(timeout: 5))
        for text in ["1 shell", "1 failed", "1 done"] { XCTAssertTrue(count(app, text).exists, text) }
        XCTAssertFalse(sheet.staticTexts["activity-run-4-title"].exists, "failed work starts folded")
        count(app, "1 failed").tap()
        XCTAssertTrue(sheet.staticTexts["activity-run-4-title"].waitForExistence(timeout: 5), "its count leaves only failed work")
        XCTAssertTrue(sheet.staticTexts["activity-run-1-title"].waitForNonExistence(timeout: 5))
        snapshot(app, "3-only-failed")
        count(app, "1 failed").tap()
        XCTAssertTrue(sheet.staticTexts["activity-run-1-title"].waitForExistence(timeout: 5))
        sheet.descendants(matching: .any)["activity-fold-failed"].tap()
        XCTAssertTrue(sheet.staticTexts["activity-run-4-title"].waitForExistence(timeout: 5))
        XCTAssertEqual(sheet.staticTexts["activity-run-4-title"].label, "Reproduce the composer jump when the key…")
        XCTAssertTrue(sheet.staticTexts["activity-run-4-line"].label.hasPrefix("Failed"))
        let nested = sheet.staticTexts["activity-run-2-title"]
        XCTAssertEqual(nested.label, "Measure the picker hit areas")
        XCTAssertGreaterThan(nested.frame.minX, sheet.staticTexts["activity-run-1-title"].frame.minX)
        XCTAssertTrue(sheet.buttons["activity-run-1-stop"].exists)
        XCTAssertFalse(sheet.buttons["activity-run-0-stop"].exists)
        XCTAssertTrue(sheet.staticTexts["activity-shell-0-title"].exists)
        snapshot(app, "3-sheet-open")

        sheet.staticTexts["activity-shell-0-title"].tap()
        XCTAssertTrue(app.textViews["shell-output"].waitForExistence(timeout: 5))
        snapshot(app, "4-shell-output")
        app.buttons["shell-stop"].tap()
        XCTAssertTrue(app.textViews["shell-output"].waitForNonExistence(timeout: 5))
        XCTAssertTrue(sheet.exists, "stopping a shell keeps the sheet open")
        XCTAssertTrue(sheet.staticTexts["activity-shell-0-title"].waitForNonExistence(timeout: 5))

        sheet.buttons["activity-run-1-stop"].tap()
        XCTAssertTrue(count(app, "2 working").waitForExistence(timeout: 5))
        snapshot(app, "5-after-stop")

        app.buttons["side-pane-close"].tap()
        XCTAssertTrue(sheet.waitForNonExistence(timeout: 5))
        XCTAssertTrue(pill.label.hasPrefix("2 working"), pill.label)
        XCTAssertFalse(pill.label.contains("shell"), pill.label)
    }

    func testActivityButtonOpensTheSameSheet() {
        let app = launch()
        let button = app.buttons["session-companions"]
        XCTAssertTrue(button.waitForExistence(timeout: 15))
        XCTAssertEqual(button.label, "Activity")
        button.tap()
        XCTAssertTrue(app.collectionViews["companions"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.otherElements["activity-sheet"].exists)
    }
}
