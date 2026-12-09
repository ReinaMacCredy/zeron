import XCTest

/// Drives every glass transition slowly (for screen recordings / visual
/// review): the drawer, push + pop, tab switches, Home's compose mode, and
/// scroll-driven tab bar minimize.
final class TransitionTourTests: XCTestCase {
    func testTour() {
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launchFresh()
        let hero = app.staticTexts["What are we building?"]
        XCTAssertTrue(hero.waitForExistence(timeout: 10))
        sleep(1)
        app.buttons["drawer-button"].firstMatch.tap()
        sleep(1)
        scrollTo(app.cells["session-chat-cjk"], in: app.collectionViews.firstMatch)
        app.cells.matching(identifier: "session-chat-cjk").firstMatch.tap()
        XCTAssertTrue(app.scrollViews["transcript"].waitForExistence(timeout: 5))
        sleep(2)
        app.buttons["drawer-button"].firstMatch.tap()
        sleep(1)
        app.buttons["drawer-nav-sessions"].tap()
        sleep(2)
        // Tabs.
        app.otherElements["shell-bar"].buttons["More"].tap()
        sleep(1)
        // Scroll to minimize the tab bar, then back.
        let list = app.scrollViews["more-grid"]
        list.swipeUp(velocity: .slow)
        sleep(1)
        list.swipeDown(velocity: .slow)
        sleep(1)
        app.otherElements["shell-bar"].buttons["Home"].tap()
        sleep(1)
        app.buttons["new-session"].coordinate(withNormalizedOffset: CGVector(dx: 0.08, dy: 0.5)).tap()
        sleep(2)
        hero.tap()
        sleep(2)
    }
}

extension TransitionTourTests {
    /// Just push + pop (fast iteration on the tab bar / accessory handoff).
    func testPushPop() {
        let app = XCUIApplication()
        app.launchArguments = ["-demo"]
        app.launchFresh()
        XCTAssertTrue(app.staticTexts["What are we building?"].waitForExistence(timeout: 10))
        sleep(1)
        app.buttons["drawer-button"].firstMatch.tap()
        sleep(1)
        scrollTo(app.cells["session-chat-cjk"], in: app.collectionViews.firstMatch)
        app.cells.matching(identifier: "session-chat-cjk").firstMatch.tap()
        sleep(2)
        app.buttons["drawer-button"].firstMatch.tap()
        sleep(1)
        app.buttons["drawer-nav-sessions"].tap()
        sleep(2)
    }
}
