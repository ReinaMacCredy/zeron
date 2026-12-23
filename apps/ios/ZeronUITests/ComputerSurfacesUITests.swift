import XCTest

final class ComputerSurfacesUITests: XCTestCase {
    override func setUp() {
        continueAfterFailure = false
    }

    private func launch(_ args: [String] = [], chat: String = "chat-computer") -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-demo", "-fast", "-route", "chat:\(chat)"] + args
        app.launchFresh()
        return app
    }

    private func snapshot(_ app: XCUIApplication, _ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    private func label(_ app: XCUIApplication, containing texts: String...) -> XCUIElement {
        let predicates = texts.map { NSPredicate(format: "label CONTAINS %@", $0) }
        return app.descendants(matching: .any).matching(NSCompoundPredicate(andPredicateWithSubpredicates: predicates)).firstMatch
    }

    func testConsentCardIsAnsweredFromThePhone() {
        let app = launch()
        let allow = app.buttons["computer-consent-allow"]
        XCTAssertTrue(allow.waitForExistence(timeout: 10))
        XCTAssertTrue(app.buttons["computer-consent-deny"].exists)
        XCTAssertTrue(app.buttons["computer-consent-always"].exists)
        XCTAssertTrue(label(app, containing: "Elevated Risk").exists, "Terminal carries the risk band")
        XCTAssertTrue(app.textViews["composer-input"].exists, "a consent card never replaces the composer")
        snapshot(app, "consent-open")
        allow.tap()
        XCTAssertTrue(allow.waitForNonExistence(timeout: 5))
        XCTAssertTrue(label(app, containing: "Allowed Terminal for this task").waitForExistence(timeout: 5))
        XCTAssertTrue(label(app, containing: "Pasted 4 into Terminal").waitForExistence(timeout: 15))
        snapshot(app, "consent-allowed")
    }

    func testEnableOnTheDeniedCardPrefixesTheDraft() {
        let app = launch()
        let enable = app.buttons["computer-denied-enable"]
        XCTAssertTrue(app.scrollViews["transcript"].waitForExistence(timeout: 10))
        for _ in 0..<6 where !(enable.exists && enable.isHittable) {
            app.scrollViews["transcript"].swipeDown()
        }
        XCTAssertTrue(enable.waitForExistence(timeout: 10))
        enable.tap()
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 5))
        XCTAssertEqual(input.value as? String, "/computer-use ")
        snapshot(app, "denied-enable")
    }

    func testALiveRunHidesToALineAndOpensFullScreen() {
        let app = launch(["-still", "-hiddenRuns", "()"])
        let picture = app.buttons["control-picture"]
        XCTAssertTrue(picture.waitForExistence(timeout: 10))
        sleep(1)
        snapshot(app, "app-card")
        app.buttons["control-fold"].firstMatch.tap()
        XCTAssertTrue(picture.waitForNonExistence(timeout: 5))
        XCTAssertTrue(app.buttons["control-stop"].exists, "the line keeps its Stop")
        snapshot(app, "app-line")
        app.buttons["control-fold"].firstMatch.tap()
        XCTAssertTrue(picture.waitForExistence(timeout: 5))
        picture.tap()
        let step = app.staticTexts["control-run-step"]
        XCTAssertTrue(step.waitForExistence(timeout: 5))
        XCTAssertEqual(step.label, "Clicking in Calculator")
        app.collectionViews["control-run-pages"].swipeRight()
        XCTAssertTrue(app.staticTexts["4 of 5"].waitForExistence(timeout: 5))
        XCTAssertEqual(step.label, "Pressed key in Calculator")
        sleep(1)
        snapshot(app, "app-full-screen")
        app.buttons["control-run-close"].tap()
        XCTAssertTrue(picture.waitForExistence(timeout: 5))
    }

    func testASiteIsAllowedThenTheBrowserRunsAndFolds() {
        let app = launch(["-still", "-hiddenRuns", "()"], chat: "chat-browser")
        let allow = app.buttons["computer-consent-allow"]
        XCTAssertTrue(allow.waitForExistence(timeout: 10))
        XCTAssertTrue(label(app, containing: "Waiting for your answer").exists)
        XCTAssertTrue(label(app, containing: "Used shop.example", "3 steps").waitForExistence(timeout: 5), "the older run")
        snapshot(app, "browser-asks")
        allow.tap()
        XCTAssertTrue(label(app, containing: "I stopped before payment").waitForExistence(timeout: 15))
        XCTAssertTrue(app.buttons["control-picture"].waitForNonExistence(timeout: 6), "a finished card folds by itself")
        XCTAssertTrue(label(app, containing: "Used shop.example", "6 steps").exists)
        snapshot(app, "browser-done")
    }

    func testASignInIsAnnouncedWithoutAField() {
        let app = launch(["-still", "-hiddenRuns", "()", "-send-on-open", "?signin"], chat: "chat-deploy")
        XCTAssertTrue(label(app, containing: "Sign in to shop.example on your Mac").waitForExistence(timeout: 15))
        XCTAssertTrue(label(app, containing: "Waiting for you to sign in").waitForExistence(timeout: 5))
        snapshot(app, "sign-in")
    }
}
