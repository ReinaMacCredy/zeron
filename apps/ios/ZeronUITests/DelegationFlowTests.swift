import XCTest

final class DelegationFlowTests: XCTestCase {
    override func setUp() {
        continueAfterFailure = false
    }

    func testCompanionsListDelegatedSubagentsAndAllowTheirApproval() {
        let app = XCUIApplication()
        app.launchArguments = ["-demo", "-fast", "-route", "chat:chat-release", "-companions"]
        app.launchFresh()
        let list = app.collectionViews["companions"]
        XCTAssertTrue(list.waitForExistence(timeout: 10))
        XCTAssertTrue(list.cells["companion-thread-chat-release-audit"].waitForExistence(timeout: 10))
        for chat in ["chat-release-branch", "chat-release-notes"] {
            XCTAssertTrue(threadRow(list, chat).exists, chat)
        }
        XCTAssertTrue(threadRow(list, "chat-release-bench").exists, "finished work is ready for review")
        XCTAssertTrue(list.buttons["Ready for review \u{00B7} 1"].exists)
        XCTAssertTrue(list.cells["companion-new-thread"].exists, "none of them is the person's own")
        let audit = list.cells["companion-thread-chat-release-audit"]
        for _ in 0..<4 where !(audit.exists && audit.isHittable) { list.swipeDown(velocity: .slow) }
        XCTAssertTrue(audit.waitForExistence(timeout: 5))

        XCTAssertTrue(audit.staticTexts["cargo fuzz run parse -- -max_total_time=60"].exists)
        XCTAssertTrue(audit.buttons["delegated-deny"].exists)
        let allow = audit.buttons["delegated-allow"]
        XCTAssertTrue(allow.exists)
        allow.tap()

        XCTAssertTrue(allow.waitForNonExistence(timeout: 10))
        XCTAssertEqual(app.state, .runningForeground)
        XCTAssertTrue(audit.exists)
        XCTAssertFalse(audit.buttons["delegated-deny"].exists)
        Thread.sleep(forTimeInterval: 1.5)
        XCTAssertEqual(app.state, .runningForeground)
        XCTAssertTrue(audit.exists)
    }

    func testACommandThatPushesIsAnsweredInItsThread() {
        let app = launch("chat-agents")
        let list = app.collectionViews["companions"]
        let push = threadRow(list, "chat-tag")
        XCTAssertTrue(push.staticTexts["git push origin v0.3.21"].waitForExistence(timeout: 10))
        XCTAssertFalse(push.buttons["delegated-allow"].exists)
        XCTAssertFalse(push.buttons["delegated-deny"].exists)
        push.buttons["delegated-open"].tap()
        XCTAssertTrue(app.buttons["question-option-0"].waitForExistence(timeout: 10), "its thread takes the answer")
        XCTAssertFalse(list.exists)
    }

    func testQuestionOptionAnswersIt() {
        let app = launch()
        let list = app.collectionViews["companions"]
        let branch = threadRow(list, "chat-release-branch")
        XCTAssertTrue(branch.exists)
        XCTAssertTrue(branch.staticTexts["Which branch should 0.3.21 be cut from?"].exists)
        for option in ["main", "release/0.3", "next"] {
            XCTAssertTrue(branch.buttons[option].exists, option)
        }
        XCTAssertTrue(branch.buttons["delegated-open"].exists)
        branch.buttons["release/0.3"].tap()
        XCTAssertTrue(branch.buttons["release/0.3"].waitForNonExistence(timeout: 10))
        XCTAssertEqual(app.state, .runningForeground)
        XCTAssertTrue(branch.waitForExistence(timeout: 5), "the answered child stays in the list")
    }

    func testAnswerInItsChatOpensTheChild() {
        let app = launch()
        let list = app.collectionViews["companions"]
        let branch = threadRow(list, "chat-release-branch")
        XCTAssertTrue(branch.exists)
        branch.buttons["delegated-open"].tap()
        let title = app.buttons["session-title"]
        XCTAssertTrue(title.waitForExistence(timeout: 10))
        XCTAssertTrue((title.value as? String ?? "").hasPrefix("\u{21B3}"), "a child's title line names its lead")
        XCTAssertFalse(app.navigationBars.buttons["drawer-button"].exists, "a child keeps its back button")
        XCTAssertFalse(list.exists)
    }

    private func launch(_ chat: String = "chat-release") -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-demo", "-fast", "-route", "chat:\(chat)", "-companions"]
        app.launchFresh()
        XCTAssertTrue(app.collectionViews["companions"].waitForExistence(timeout: 10))
        return app
    }

    private func threadRow(_ list: XCUIElement, _ chat: String) -> XCUIElement {
        let row = list.cells["companion-thread-\(chat)"]
        for _ in 0..<4 where !(row.exists && row.isHittable) { list.swipeUp(velocity: .slow) }
        return row
    }
}
