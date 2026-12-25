import XCTest

final class NeedsYouFlowTests: XCTestCase {
    override func setUp() {
        continueAfterFailure = false
    }

    private func launch(_ route: String? = nil) -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-demo", "-fast"] + (route.map { ["-route", $0] } ?? [])
        app.launchFresh()
        return app
    }

    private func snapshot(_ app: XCUIApplication, _ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    private func row(_ app: XCUIApplication, _ fragment: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'needs-you-chat' AND identifier CONTAINS %@", fragment)).firstMatch
    }

    private func scrollTo(_ element: XCUIElement, in list: XCUIElement) {
        for _ in 0..<8 where !(element.exists && element.isHittable) {
            list.swipeUp()
        }
    }

    private func openCard(_ app: XCUIApplication) {
        let chip = app.buttons["needs-you-chip"]
        XCTAssertTrue(chip.waitForExistence(timeout: 20))
        chip.tap()
    }

    private func openList(_ app: XCUIApplication) -> XCUIElement {
        let waiting = app.buttons["needs-you-waiting"]
        XCTAssertTrue(waiting.waitForExistence(timeout: 5))
        waiting.tap()
        let list = app.scrollViews["needs-you-list"]
        XCTAssertTrue(list.waitForExistence(timeout: 5))
        return list
    }

    func testAQuestionIsAnsweredFromTheChipCard() {
        let app = launch()
        XCTAssertTrue(app.buttons["needs-you-chip"].waitForExistence(timeout: 20))
        snapshot(app, "sessions-needs-you")
        openCard(app)
        XCTAssertTrue(app.buttons["needs-you-close"].waitForExistence(timeout: 5))
        snapshot(app, "card")
        let list = openList(app)
        snapshot(app, "list")
        let picker = row(app, "chat-picker")
        scrollTo(picker, in: list)
        picker.tap()
        let first = app.buttons["question-option-0"]
        XCTAssertTrue(first.waitForExistence(timeout: 5))
        snapshot(app, "question")
        first.tap()
        app.buttons["question-next"].tap()
        let harness = app.buttons["question-option-1"]
        XCTAssertTrue(harness.waitForExistence(timeout: 5))
        harness.tap()
        app.buttons["question-next"].tap()
        XCTAssertTrue(app.buttons["question-back"].waitForNonExistence(timeout: 5), "the next question takes its place")
        _ = openList(app)
        XCTAssertTrue(picker.waitForNonExistence(timeout: 10))
        snapshot(app, "question-answered")
    }

    func testAnApprovalIsApprovedFromTheCard() {
        let app = launch()
        openCard(app)
        let list = openList(app)
        let approval = row(app, "chat-approve-test")
        scrollTo(approval, in: list)
        approval.tap()
        let approve = app.buttons["question-option-0"]
        XCTAssertTrue(approve.waitForExistence(timeout: 5))
        snapshot(app, "approval")
        approve.tap()
        sleep(1)
        _ = openList(app)
        XCTAssertTrue(approval.waitForNonExistence(timeout: 10))
        snapshot(app, "approval-answered")
    }

    func testADestructiveApprovalIsAnsweredInItsThread() {
        let app = launch()
        openCard(app)
        let list = openList(app)
        let approval = row(app, "chat-approve-push")
        scrollTo(approval, in: list)
        approval.tap()
        let open = app.buttons["question-open-thread"]
        XCTAssertTrue(open.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["question-option-0"].exists)
        snapshot(app, "destructive-approval")
        open.tap()
        let approve = app.buttons["question-option-0"]
        XCTAssertTrue(approve.waitForExistence(timeout: 10))
        snapshot(app, "destructive-approval-thread")
        approve.tap()
        XCTAssertTrue(approve.waitForNonExistence(timeout: 10))
        snapshot(app, "destructive-approval-answered")
    }

    func testAStepQuestionIsAnsweredFromTheCard() {
        let app = launch()
        openCard(app)
        let list = openList(app)
        let step = row(app, "chat-shelf-4")
        scrollTo(step, in: list)
        step.tap()
        let first = app.buttons["question-option-0"]
        XCTAssertTrue(first.waitForExistence(timeout: 5))
        snapshot(app, "step-question")
        first.tap()
        app.buttons["question-next"].tap()
        sleep(1)
        _ = openList(app)
        XCTAssertTrue(step.waitForNonExistence(timeout: 10))
        snapshot(app, "step-question-answered")
    }

    func testTheDrawerButtonCountsOtherChatsInASession() throws {
        try XCTSkipUnless(UIDevice.current.userInterfaceIdiom == .phone, "the iPad keeps the pill above the composer")
        let app = launch("chat:chat-blog")
        let drawer = app.navigationBars.buttons["drawer-button"]
        XCTAssertTrue(drawer.waitForExistence(timeout: 20))
        expectation(for: NSPredicate(format: "value CONTAINS 'need'"), evaluatedWith: drawer)
        waitForExpectations(timeout: 20)
        XCTAssertFalse(app.buttons["needs-you-pill"].exists, "no pill above the composer on the phone")
        snapshot(app, "drawer-count")
        drawer.tap()
        XCTAssertTrue(app.otherElements["drawer"].waitForExistence(timeout: 5))
        snapshot(app, "drawer-from-session")
    }

    func testTheInlineHtmlPage() {
        let app = launch("chat:chat-visuals")
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 20))
        let page = app.webViews["html-render-page"]
        for _ in 0..<6 where !(page.exists && page.isHittable) {
            app.swipeDown()
        }
        snapshot(app, "html-page")
        app.buttons["html-render-expand"].firstMatch.tap()
        let views = app.segmentedControls["html-sheet-view"]
        XCTAssertTrue(views.waitForExistence(timeout: 10))
        snapshot(app, "html-sheet-live")
        views.buttons["Source"].tap()
        let source = app.textViews["html-sheet-source"]
        XCTAssertTrue(source.waitForExistence(timeout: 5))
        XCTAssertTrue((source.value as? String ?? "").contains("<"))
        snapshot(app, "html-sheet-source")
        app.buttons["html-sheet-save"].tap()
        _ = app.buttons["Cancel"].waitForExistence(timeout: 10)
        snapshot(app, "html-sheet-save")
    }

    /// Drags the transcript until `element` sits between the top bar and the composer.
    private func reveal(_ app: XCUIApplication, _ element: XCUIElement) {
        XCTAssertTrue(element.waitForExistence(timeout: 20))
        for _ in 0..<16 {
            let f = element.frame
            if f.minY > 140, f.maxY < 560 { return }
            let by: CGFloat = f.minY <= 140 ? 0.18 : -0.18
            app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.45))
                .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.45 + by)))
        }
    }

    func testPicksOnAPageGoWithTheMessage() {
        let app = launch("chat:chat-visuals")
        XCTAssertTrue(app.textViews["composer-input"].waitForExistence(timeout: 20))
        let option = app.webViews["html-render-page"].switches["B · Checklist"]
        reveal(app, option)
        option.tap()
        let chip = app.buttons["composer-picks"]
        XCTAssertTrue(chip.waitForExistence(timeout: 5))
        snapshot(app, "picks-chosen")
        chip.tap()
        let group = app.buttons.matching(NSPredicate(format: "label CONTAINS 'Placement'")).firstMatch
        XCTAssertTrue(group.waitForExistence(timeout: 5))
        snapshot(app, "picks-tray")
        group.tap()
        let placement = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'In Settings'")).firstMatch
        XCTAssertTrue(placement.waitForExistence(timeout: 5))
        placement.tap()
        XCTAssertTrue(chip.waitForExistence(timeout: 5))
        snapshot(app, "picks-all-chosen")
        app.buttons["composer-send"].tap()
        expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: chip)
        waitForExpectations(timeout: 10)
        sleep(2)
        snapshot(app, "picks-sent")
    }

    /// A page another thread made is answered where it shows, and its thread has the answer.
    func testAnotherThreadsPageIsAnsweredFromHere() {
        let app = launch("chat:chat-hermes")
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 20))
        let page = app.webViews["html-render-page"]
        let option = page.switches["B · Checklist"]
        XCTAssertTrue(option.waitForExistence(timeout: 20))
        for _ in 0..<10 where page.frame.minY < 200 {
            app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.4))
                .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.55)))
        }
        snapshot(app, "shared-page")
        reveal(app, option)
        option.tap()
        let line = app.buttons["composer-goes-to-thread"]
        XCTAssertTrue(line.waitForExistence(timeout: 5))
        XCTAssertTrue(line.label.contains("Agent visuals"))
        input.tap()
        input.typeText("smaller")
        // (The keys land late the first time a simulator shows its keyboard.)
        expectation(for: NSPredicate(format: "value == 'smaller'"), evaluatedWith: input)
        waitForExpectations(timeout: 10)
        snapshot(app, "shared-goes-to")
        app.buttons["composer-send"].tap()
        expectation(for: NSPredicate(format: "isHittable == false"), evaluatedWith: line)
        waitForExpectations(timeout: 10)
        XCTAssertNotEqual(input.value as? String, "smaller", "what went leaves the composer")
        sleep(1)
        snapshot(app, "shared-sent")
        let from = app.links.matching(NSPredicate(format: "label CONTAINS 'Open chat'")).firstMatch
        let open = from.exists ? from : app.buttons.matching(NSPredicate(format: "label CONTAINS 'Open chat'")).firstMatch
        XCTAssertTrue(open.waitForExistence(timeout: 5))
        open.tap()
        sleep(3)
        snapshot(app, "shared-in-its-thread")
        XCTAssertTrue(app.webViews["html-render-page"].exists)
    }

    func testSkippingAPageClosesIt() {
        let app = launch("chat:chat-visuals")
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 20))
        let option = app.webViews["html-render-page"].switches["A · Progress"]
        reveal(app, option)
        input.tap()
        let chip = app.buttons["composer-picks"]
        XCTAssertTrue(chip.waitForExistence(timeout: 5))
        chip.tap()
        let skip = app.buttons["Skip this page"]
        XCTAssertTrue(skip.waitForExistence(timeout: 5))
        skip.tap()
        expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: chip)
        waitForExpectations(timeout: 10)
        reveal(app, option)
        option.tap()
        XCTAssertFalse(chip.waitForExistence(timeout: 2), "a closed page takes no picks")
        snapshot(app, "picks-closed")
        let page = app.webViews["html-render-page"]
        for _ in 0..<10 where page.frame.minY < 160 {
            app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.4))
                .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.55)))
        }
        snapshot(app, "picks-closed-header")
    }

    func testQuotingFromAPage() {
        let app = launch("chat:chat-visuals")
        XCTAssertTrue(app.textViews["composer-input"].waitForExistence(timeout: 20))
        let text = app.webViews["html-render-page"].staticTexts["Pair a host to run agents from your phone."]
        reveal(app, text)
        text.press(forDuration: 1.2)
        sleep(1)
        snapshot(app, "quote-menu")
        let shown = app.descendants(matching: .any).matching(identifier: "Quote in reply").firstMatch
        XCTAssertTrue(shown.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["Select Text"].exists, "the row's context menu stays shut over a page")
        shown.tap()
        let chip = app.buttons["composer-quotes"]
        XCTAssertTrue(chip.waitForExistence(timeout: 5))
        chip.tap()
        sleep(1)
        snapshot(app, "quote-chip")
    }

    func testAPageThatFailsToLoadOffersRetry() {
        let app = XCUIApplication()
        app.launchArguments = ["-demo", "-fast", "-flaky-pages", "-route", "chat:chat-visuals"]
        app.launchFresh()
        let loading = app.staticTexts["Loading page"].firstMatch
        let retry = app.buttons["html-render-retry"].firstMatch
        XCTAssertTrue(retry.waitForExistence(timeout: 30))
        let header = app.staticTexts["Onboarding card, three treatments"].firstMatch
        for _ in 0..<10 where !(header.isHittable && header.frame.minY > 120) {
            app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.3))
                .press(forDuration: 0.05, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.7)))
        }
        snapshot(app, "html-card-failed")
        retry.tap()
        XCTAssertTrue(loading.waitForExistence(timeout: 4))
        snapshot(app, "html-card-loading")
        XCTAssertTrue(retry.waitForExistence(timeout: 15))

        app.buttons["html-render-expand"].firstMatch.tap()
        XCTAssertTrue(app.segmentedControls["html-sheet-view"].waitForExistence(timeout: 10))
        XCTAssertTrue(loading.waitForExistence(timeout: 5))
        snapshot(app, "html-sheet-loading")
        let sheetRetry = app.otherElements["html-sheet-page"].buttons["html-render-retry"]
        XCTAssertTrue(sheetRetry.waitForExistence(timeout: 15))
        XCTAssertFalse(app.buttons["html-sheet-save"].isEnabled)
        snapshot(app, "html-sheet-failed")
        sheetRetry.tap()
        let rendered = app.staticTexts["Connect your Mac"].firstMatch
        XCTAssertTrue(rendered.waitForExistence(timeout: 15))
        XCTAssertTrue(app.buttons["html-sheet-save"].isEnabled)
        snapshot(app, "html-sheet-rendered")

        app.buttons["html-sheet-close"].tap()
        XCTAssertTrue(retry.waitForExistence(timeout: 5))
        retry.tap()
        XCTAssertTrue(rendered.waitForExistence(timeout: 10))
        snapshot(app, "html-card-rendered")
    }
}
