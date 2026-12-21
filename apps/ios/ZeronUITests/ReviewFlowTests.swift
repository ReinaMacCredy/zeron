import XCTest

final class ReviewFlowTests: XCTestCase {
    override func setUp() {
        continueAfterFailure = false
    }

    private func launch() -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-demo", "-fast", "-route", "chat:chat-tabs"]
        app.launchFresh()
        return app
    }

    private func snapshot(_ app: XCUIApplication, _ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    private func reviewRow(_ app: XCUIApplication) -> XCUIElement {
        let activity = app.buttons["session-companions"]
        XCTAssertTrue(activity.waitForExistence(timeout: 15))
        activity.tap()
        let list = app.collectionViews["companions"]
        XCTAssertTrue(list.waitForExistence(timeout: 15))
        let row = app.cells["activity-review"]
        scrollTo(row, in: list)
        XCTAssertTrue(row.waitForExistence(timeout: 15))
        return row
    }

    private func matching(_ query: XCUIElementQuery, prefix: String) -> XCUIElementQuery {
        query.matching(NSPredicate(format: "identifier BEGINSWITH %@", prefix))
    }

    func testFindingsSheetDismissAndDiffCardFix() {
        let app = launch()
        let row = reviewRow(app)
        let title = row.staticTexts["activity-review-title"]
        XCTAssertTrue(title.label.contains("3 findings"), title.label)
        snapshot(app, "review-ios-activity-findings")

        row.tap()
        let list = app.tables["review-findings"]
        XCTAssertTrue(list.waitForExistence(timeout: 10))
        XCTAssertTrue(app.navigationBars["Findings"].exists)
        XCTAssertTrue(list.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "1 fixed")).firstMatch.exists)
        XCTAssertEqual(matching(list.cells, prefix: "review-finding-").count, 6)
        snapshot(app, "review-ios-findings")

        let dismissButtons = matching(list.buttons, prefix: "review-dismiss-")
        XCTAssertEqual(dismissButtons.count, 3)
        list.buttons["review-dismiss-F6"].tap()
        expectation(for: NSPredicate(format: "count == 2"), evaluatedWith: dismissButtons)
        waitForExpectations(timeout: 5)

        list.cells["review-finding-F1"].tap()
        let card = app.cells["diff-finding-F1"]
        XCTAssertTrue(card.waitForExistence(timeout: 15))
        XCTAssertTrue(card.isHittable)
        snapshot(app, "review-ios-diff-card")
        app.buttons["finding-fix-F1"].tap()
        app.navigationBars.buttons.matching(NSPredicate(format: "label ==[c] 'close'")).firstMatch.tap()

        let fixAll = app.buttons["review-fix-all"]
        XCTAssertTrue(fixAll.waitForExistence(timeout: 5))
        fixAll.tap()
        let staged = app.buttons["composer-comments"]
        XCTAssertTrue(staged.waitForExistence(timeout: 10))
        XCTAssertTrue(staged.label.contains("2 comments"), staged.label)
        snapshot(app, "review-ios-staged-comments")
        staged.tap()
        let comment = app.collectionViews.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Status cache")).firstMatch
        XCTAssertTrue(comment.waitForExistence(timeout: 5))
        snapshot(app, "review-ios-staged-menu")
        comment.tap()
        expectation(for: NSPredicate(format: "label CONTAINS %@", "1 comment"), evaluatedWith: staged)
        waitForExpectations(timeout: 5)
    }

    func testReviewOptionsStartAReview() {
        let app = launch()
        let menu = app.buttons["session-title"]
        XCTAssertTrue(menu.waitForExistence(timeout: 10))
        menu.tap()
        let entry = app.buttons["Review changes"]
        XCTAssertTrue(entry.waitForExistence(timeout: 5))
        entry.tap()
        let options = app.tables["review-options"]
        XCTAssertTrue(options.waitForExistence(timeout: 10))
        XCTAssertTrue(options.cells["review-scope-uncommitted"].waitForExistence(timeout: 10))
        snapshot(app, "review-ios-options")

        options.cells["review-scope-commit"].tap()
        let commits = app.tables["review-commits"]
        XCTAssertTrue(commits.cells["review-commit-0"].waitForExistence(timeout: 10))
        snapshot(app, "review-ios-commits")
        commits.cells["review-commit-0"].tap()
        XCTAssertTrue(options.waitForExistence(timeout: 5))
        let start = app.buttons["review-start"]
        expectation(for: NSPredicate(format: "label BEGINSWITH 'Review '"), evaluatedWith: start)
        waitForExpectations(timeout: 10)

        options.cells["review-scope-uncommitted"].tap()
        let models = matching(options.buttons, prefix: "review-reviewer-models-").firstMatch
        XCTAssertTrue(models.waitForExistence(timeout: 10))
        models.tap()
        let page = app.tables["review-models"]
        XCTAssertTrue(page.cells["review-model-0-1"].waitForExistence(timeout: 10))
        snapshot(app, "review-ios-models")
        page.cells["review-model-0-1"].tap()
        app.navigationBars.buttons.element(boundBy: 0).tap()

        start.tap()
        XCTAssertTrue(options.waitForNonExistence(timeout: 5))
        let title = reviewRow(app).staticTexts["activity-review-title"]
        expectation(for: NSPredicate(format: "label CONTAINS 'finding'"), evaluatedWith: title)
        waitForExpectations(timeout: 20)
        snapshot(app, "review-ios-activity-done")
    }

    func testSessionInfoChangesRowOpensTheDiffWithCards() {
        let app = launch()
        let menu = app.buttons["session-title"]
        XCTAssertTrue(menu.waitForExistence(timeout: 10))
        menu.tap()
        let info = app.buttons["Session Info"]
        XCTAssertTrue(info.waitForExistence(timeout: 5))
        info.tap()
        let row = app.cells["info-changes"]
        XCTAssertTrue(row.waitForExistence(timeout: 15))
        XCTAssertTrue(row.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "file")).firstMatch.exists)
        snapshot(app, "review-ios-info-changes")
        row.tap()
        XCTAssertTrue(app.tables["diff-sheet"].waitForExistence(timeout: 10))
        XCTAssertTrue(matching(app.cells, prefix: "diff-finding-").firstMatch.waitForExistence(timeout: 15))
        snapshot(app, "review-ios-info-changes-diff")
    }

    func testCodeReviewSettingsPageFromTheMacPage() {
        let app = XCUIApplication()
        app.launchArguments = ["-demo", "-fast", "-route", "page:mac"]
        app.launchFresh()
        let link = app.cells["host-review"]
        XCTAssertTrue(link.waitForExistence(timeout: 15))
        link.tap()
        let reviewer = app.cells["host-review:reviewer"]
        XCTAssertTrue(reviewer.waitForExistence(timeout: 10))
        XCTAssertTrue(app.cells["host-instructions"].exists)
        snapshot(app, "review-ios-settings")
        reviewer.tap()
        XCTAssertTrue(app.cells["host-reviewer:auto"].waitForExistence(timeout: 10))
        snapshot(app, "review-ios-settings-reviewer")
    }

    func testActivitySheetOpensTheReviewerFindings() {
        let app = launch()
        let button = app.buttons["session-companions"]
        XCTAssertTrue(button.waitForExistence(timeout: 10))
        button.tap()
        let done = app.descendants(matching: .any)["activity-fold-done"]
        XCTAssertTrue(done.waitForExistence(timeout: 10))
        done.tap()
        let row = app.cells["activity-run-0"]
        XCTAssertTrue(row.waitForExistence(timeout: 10))
        XCTAssertEqual(row.staticTexts["activity-run-0-title"].label, "Review changes")
        snapshot(app, "review-ios-activity-sheet")
        row.tap()
        XCTAssertTrue(app.tables["review-findings"].waitForExistence(timeout: 10))
    }
}
