import XCTest

final class SessionFlowTests: XCTestCase {
    override func setUp() {
        continueAfterFailure = false
    }

    private func launch(_ args: [String] = [], fast: Bool = true) -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-demo"] + (fast ? ["-fast"] : []) + args
        app.launchFresh()
        return app
    }

    private func snapshot(_ app: XCUIApplication, _ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    func testFrontPageShowsFoldersAndRecents() {
        let app = launch(["-route", "drawer"])
        let pinned = app.cells["section-pinned"]
        XCTAssertTrue(app.cells["section-needs-you"].waitForExistence(timeout: 10))
        scrollTo(pinned, in: app.collectionViews.firstMatch)
        snapshot(app, "front-page")
        let wasCollapsed = pinned.value as? String == "Collapsed"
        pinned.tap()
        XCTAssertEqual(pinned.value as? String, wasCollapsed ? "Expanded" : "Collapsed")
        pinned.tap()
        XCTAssertEqual(pinned.value as? String, wasCollapsed ? "Collapsed" : "Expanded")
        pinned.press(forDuration: 0.8)
        app.buttons["Open"].tap()
        XCTAssertTrue(app.navigationBars["Pinned"].waitForExistence(timeout: 5))
        snapshot(app, "pinned-folder")
    }

    func testSendEchoesAndStreamsReply() {
        let app = launch(["-route", "chat:chat-deploy"])
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        input.typeText("Summarize the launch post in three bullets.")
        app.buttons["composer-send"].tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 3), "keyboard dismissed on send")
        let echo = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'You: Summarize the launch post'")).firstMatch
        XCTAssertTrue(echo.waitForExistence(timeout: 3))
        snapshot(app, "streaming")
        let reply = app.staticTexts.matching(identifier: "row-markdown").element(boundBy: 0)
        XCTAssertTrue(reply.waitForExistence(timeout: 15))
        XCTAssertTrue(app.buttons["Send message"].waitForExistence(timeout: 30))
        snapshot(app, "reply-complete")
    }

    func testLongDraftRestsAsWholeLinePreview() {
        let app = launch(["-route", "chat:chat-deploy"])
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        input.typeText("let's fix the new worktree icon it makes no sense, also let's make it so that there's no descriptions the line is too long and wraps onto a fourth line")
        snapshot(app, "draft-focused")
        app.buttons["drawer-button"].firstMatch.tap()
        let row = app.cells["session-chat-deploy"]
        XCTAssertTrue(app.cells["section-needs-you"].waitForExistence(timeout: 5))
        scrollTo(row, in: app.collectionViews.firstMatch)
        row.tap()
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 3))
        snapshot(app, "draft-resting")
        XCTAssertLessThan(input.frame.height, 90)
        input.tap()
        XCTAssertGreaterThan(input.frame.height, 90, "focusing restores the full draft")
        snapshot(app, "draft-reopened")
    }

    func testQuestionPanelAnswersAndResumes() {
        let app = launch(["-route", "chat:chat-deploy", "-fail-answer"])
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        input.typeText("Pick a tone for the post ?ask-twice")
        app.buttons["composer-send"].tap()
        let option = app.buttons["question-option-0"]
        let send = app.buttons["question-next"]
        let open = NSPredicate(format: "exists == true AND hittable == true AND selected == false")
        XCTAssertEqual(XCTWaiter.wait(for: [expectation(for: open, evaluatedWith: option)], timeout: 20), .completed)
        snapshot(app, "question")
        XCTAssertFalse(send.isEnabled, "nothing is picked yet")
        option.tap()
        XCTAssertTrue(option.isSelected)
        app.buttons["question-fold"].tap()
        let bar = app.buttons["question-answer"]
        XCTAssertTrue(bar.waitForExistence(timeout: 5))
        XCTAssertTrue(input.isHittable, "the composer is there while the question is folded")
        snapshot(app, "question-folded")
        bar.tap()
        XCTAssertTrue(option.waitForExistence(timeout: 5))
        XCTAssertTrue(option.isSelected, "the pick outlives folding")
        send.tap()
        sleep(1)
        XCTAssertTrue(option.isHittable, "an answer that did not go out leaves the question open")
        send.tap()
        XCTAssertEqual(XCTWaiter.wait(for: [expectation(for: open, evaluatedWith: option)], timeout: 20), .completed, "the same question asked again is open again")
        snapshot(app, "question-again")
        option.tap()
        send.tap()
        XCTAssertTrue(input.waitForExistence(timeout: 10), "composer returns after answering")
        XCTAssertTrue(option.waitForNonExistence(timeout: 5))
    }

    func testQueueWhileWorking() {
        let app = launch(["-route", "chat:chat-home", "-longreply"], fast: false)
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        input.typeText("Write a long reply please.")
        app.buttons["composer-send"].tap()
        XCTAssertTrue(app.buttons["Stop response"].waitForExistence(timeout: 5))
        input.tap()
        input.typeText("Then add a TL;DR.")
        XCTAssertTrue(app.buttons["Queue message"].waitForExistence(timeout: 2))
        app.buttons["Queue message"].tap()
        let pill = app.buttons["queue-pill"]
        XCTAssertTrue(pill.waitForExistence(timeout: 5))
        pill.tap()
        XCTAssertTrue(app.buttons["More queue actions"].waitForExistence(timeout: 5))
        snapshot(app, "queued")
        input.tap()
        input.typeText("And link the docs, with a much longer follow-up line that has to wrap or fade somewhere.")
        app.buttons["Queue message"].tap()
        let second = app.buttons.matching(NSPredicate(format: "label == 'More queue actions'")).element(boundBy: 1)
        XCTAssertTrue(second.waitForExistence(timeout: 5))
        XCTAssertTrue(second.isHittable, "the long row's actions stay on the card")
        XCTAssertLessThanOrEqual(second.frame.maxX, app.windows.firstMatch.frame.maxX)
        snapshot(app, "queued-two")
        app.scrollViews["transcript"].coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)).tap()
        sleep(1)
        snapshot(app, "queued-resting")
        let queued = app.buttons.matching(NSPredicate(format: "label == 'More queue actions'"))
        app.buttons.matching(NSPredicate(format: "label == 'Steer'")).element(boundBy: 0).tap()
        let oneLeft = NSPredicate(format: "count == 1")
        XCTAssertEqual(XCTWaiter.wait(for: [expectation(for: oneLeft, evaluatedWith: queued)], timeout: 10), .completed)
        XCTAssertTrue(app.scrollViews["transcript"].descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'Then add a TL;DR.'")).firstMatch.waitForExistence(timeout: 5))
        snapshot(app, "steered")

        input.tap()
        input.typeText("Compare this photo ?upload")
        app.buttons["Queue message"].tap()
        let uploading = { (words: String) in app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@ AND label CONTAINS 'Compare this photo'", words)).firstMatch }
        XCTAssertTrue(uploading("Uploading photo ·").waitForExistence(timeout: 5))
        snapshot(app, "queued-uploading")
        app.buttons.matching(NSPredicate(format: "label == 'Steer'")).element(boundBy: 1).tap()
        XCTAssertTrue(uploading("Sending photo ·").waitForExistence(timeout: 5))
        snapshot(app, "queued-uploading-sent")
    }

    func testJumpToLatestAfterScrollingUp() {
        let app = launch(["-route", "chat:chat-veil", "-big"])
        let transcript = app.scrollViews["transcript"]
        XCTAssertTrue(transcript.waitForExistence(timeout: 10))
        transcript.swipeDown(velocity: .fast)
        transcript.swipeDown(velocity: .fast)
        let jump = app.buttons["jump-to-latest"]
        XCTAssertTrue(jump.waitForExistence(timeout: 5))
        snapshot(app, "scrolled-up")
        jump.tap()
    }

    func testDrawerSearchRoundTrip() {
        let app = launch()
        XCTAssertTrue(app.staticTexts["What are we building?"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.buttons["new-session"].waitForExistence(timeout: 5))
        for (tab, row, capsule) in [("Home", "drawer-nav-sessions", "new-session"), ("More", "drawer-nav-more", "accessory-search")] {
            app.otherElements["shell-bar"].buttons[tab].tap()
            sleep(1)
            app.buttons["drawer-button"].firstMatch.tap()
            app.buttons["drawer-search"].tap()
            let field = app.searchFields["drawer-search-field"]
            XCTAssertTrue(field.waitForExistence(timeout: 5))
            field.typeText("wrangler")
            XCTAssertTrue(app.cells["session-chat-deploy"].waitForExistence(timeout: 5))
            app.buttons["Close"].firstMatch.tap()
            XCTAssertTrue(app.cells["section-needs-you"].waitForExistence(timeout: 5), "cancel restores the list")
            app.buttons[row].tap()
            sleep(2)
            let accessory = app.buttons[capsule]
            XCTAssertTrue(accessory.waitForExistence(timeout: 5), "accessory back after the drawer")
            XCTAssertTrue(accessory.isHittable, "accessory usable after the drawer")
        }
        // On More the capsule is the field: a thread by its words, and the capsule back after Close.
        app.buttons["accessory-search"].tap()
        let field = app.searchFields["drawer-search-field"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.typeText("cadence")
        XCTAssertTrue(app.cells["message-chat-veil"].waitForExistence(timeout: 8), "found by what was said in it")
        app.buttons["Close"].firstMatch.tap()
        XCTAssertTrue(app.buttons["more-tile-tasks"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["accessory-search"].isHittable, "the capsule is back")
    }

    func testTappingLinkOpensIt() {
        let app = launch(["-route", "chat:chat-cjk"])
        XCTAssertTrue(app.scrollViews["transcript"].waitForExistence(timeout: 10))
        let link = app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'transcript-link' AND value CONTAINS 'wikipedia'")).firstMatch
        XCTAssertTrue(link.waitForExistence(timeout: 10), "link exposed")
        for _ in 0..<4 where !link.isHittable { app.scrollViews["transcript"].swipeUp() }
        link.tap()
        XCTAssertTrue(app.buttons["Done"].waitForExistence(timeout: 8) || app.buttons["Close"].waitForExistence(timeout: 1), "link opened")
        snapshot(app, "link-opened")
    }

    func testNotificationTapOpensSession() throws {
        try XCTSkipUnless(FileManager.default.fileExists(atPath: "/tmp/zeron-push-host"), "no host push sender")
        let ready = "/tmp/zeron-push-ready"
        try? FileManager.default.removeItem(atPath: ready)
        let app = launch(["-route", "more"])
        XCTAssertTrue(app.cells["settings-notifications"].waitForExistence(timeout: 5))
        app.cells["settings-notifications"].tap()
        let toggle = app.switches["toggle-notify:enabled"]
        XCTAssertTrue(toggle.waitForExistence(timeout: 5))
        if (toggle.value as? String) != "1" {
            toggle.tap()
            let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
            let allow = springboard.buttons["Allow"]
            if allow.waitForExistence(timeout: 5) { allow.tap() }
        }
        XCTAssertTrue(app.switches["toggle-notify:done"].waitForExistence(timeout: 5), "kinds shown once on")
        snapshot(app, "notification-settings")
        XCUIDevice.shared.press(.home)
        FileManager.default.createFile(atPath: ready, contents: Data())
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        let banner = springboard.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'Run finished'")).firstMatch
        guard banner.waitForExistence(timeout: 45) else {
            throw XCTSkip("no notification delivered (host didn't push)")
        }
        banner.tap()
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Wrangler deploy hygiene'")).firstMatch.waitForExistence(timeout: 10), "tapped session opened")
        snapshot(app, "notification-opened")
    }

    func testUnknownChatRouteSaysItIsMissing() {
        let chatId = "missing-notification-chat-\(UUID().uuidString)"
        let app = launch(["-route", "chat:\(chatId)"])
        let notice = app.staticTexts["session-empty-notice"]
        XCTAssertTrue(notice.waitForExistence(timeout: 10))
        XCTAssertEqual(notice.label, "Can't open this session: it was deleted or isn't in your workspace")
        XCTAssertFalse(app.scrollViews["transcript"].exists, "failed open must not present a conversation")
        XCTAssertFalse(app.staticTexts["Unavailable"].exists)

        let prompt = app.staticTexts.matching(NSPredicate(
            format: "label == %@",
            "You: How does the layout engine avoid measuring text on the main thread?"
        )).firstMatch
        let reply = app.staticTexts.matching(NSPredicate(
            format: "label CONTAINS %@", "Plan for the rewrite"
        )).firstMatch
        XCTAssertFalse(prompt.exists, "fixture prompt must never appear for a missing chat")
        XCTAssertFalse(reply.exists, "fixture reply must never appear for a missing chat")
        XCTAssertFalse(app.cells["session-\(chatId)"].exists)
        snapshot(app, "unknown-chat-is-missing")
        app.buttons["drawer-button"].firstMatch.tap()
        app.buttons["drawer-nav-sessions"].tap()
        XCTAssertTrue(app.buttons["new-session"].waitForExistence(timeout: 5), "the way back to the sessions")
    }

    func testTabs() {
        let app = launch()
        let hero = app.staticTexts["What are we building?"]
        XCTAssertTrue(hero.waitForExistence(timeout: 10))
        XCTAssertFalse(app.otherElements["shell-bar"].buttons["Search"].exists, "search lives in the drawer")
        app.otherElements["shell-bar"].buttons["More"].tap()
        XCTAssertTrue(app.buttons["more-tile-tasks"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["accessory-search"].exists, "the capsule searches on More")
        snapshot(app, "more")
        let tasksTab = app.otherElements["shell-bar"].buttons["Tasks"]
        let wasPinned = tasksTab.exists
        app.buttons["more-tile-tasks"].press(forDuration: 0.8)
        XCTAssertTrue(wasPinned ? tasksTab.waitForNonExistence(timeout: 5) : tasksTab.waitForExistence(timeout: 5), "holding the tile toggles the Tasks tab")
        XCTAssertEqual(app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'tab-'")).count, wasPinned ? 3 : 4)
        snapshot(app, "tasks-pin-toggled")
        app.buttons["more-tile-tasks"].press(forDuration: 0.8)
        XCTAssertTrue(wasPinned ? tasksTab.waitForExistence(timeout: 5) : tasksTab.waitForNonExistence(timeout: 5))
        app.buttons["tab-bots"].tap()
        let pill = app.buttons["bot-name-pill"]
        XCTAssertTrue(pill.waitForExistence(timeout: 5), "the Bot tab shows its name pill")
        pill.tap()
        XCTAssertTrue(app.buttons["New conversation"].waitForExistence(timeout: 5), "the name pill opens the Bot menu")
        XCTAssertTrue(app.buttons["Bot details"].exists)
        snapshot(app, "bot-menu")
        app.buttons["Bot details"].tap()
        XCTAssertTrue(pill.waitForNonExistence(timeout: 5), "Bot details opens on top of the chat")
        app.navigationBars.buttons.element(boundBy: 0).tap()
        XCTAssertTrue(pill.waitForExistence(timeout: 5))
        app.otherElements["shell-bar"].buttons["More"].tap()
        XCTAssertTrue(app.buttons["more-settings"].waitForExistence(timeout: 5))
        app.buttons["more-settings"].tap()
        XCTAssertTrue(app.navigationBars["Settings"].waitForExistence(timeout: 5))
        snapshot(app, "settings")
        app.buttons["settings-close"].tap()
        XCTAssertTrue(app.navigationBars["Settings"].waitForNonExistence(timeout: 5))
        app.otherElements["shell-bar"].buttons["Home"].tap()
        XCTAssertTrue(hero.waitForExistence(timeout: 5))
    }

    func testMathSettings() {
        let app = launch(["-route", "more"])
        XCTAssertTrue(app.navigationBars["Settings"].waitForExistence(timeout: 10))
        app.cells["settings-appearance"].tap()
        XCTAssertTrue(app.navigationBars["Appearance"].waitForExistence(timeout: 5))
        let toggle = app.switches["toggle-math:render"]
        for _ in 0..<6 where !toggle.exists || !toggle.isHittable { app.swipeUp() }
        XCTAssertTrue(toggle.waitForExistence(timeout: 5))
        if (toggle.value as? String) != "1" { toggle.tap() }
        let font = app.cells["settings-math:font"]
        XCTAssertTrue(font.waitForExistence(timeout: 5), "font row shown while rendering")
        font.tap()
        for label in ["Fira Math", "STIX Two", "Computer Modern", "Libertinus", "Palatino", "Euler"] {
            XCTAssertTrue(app.buttons[label].waitForExistence(timeout: 5), label)
        }
        app.buttons["Computer Modern"].tap()
        XCTAssertTrue(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'The classic LaTeX look.'")).firstMatch.waitForExistence(timeout: 5))
        font.tap()
        XCTAssertTrue(app.buttons["Fira Math"].waitForExistence(timeout: 5))
        app.buttons["Fira Math"].tap()
        let size = app.cells["settings-math:size"]
        XCTAssertTrue(size.waitForExistence(timeout: 5), "size row shown while rendering")
        for _ in 0..<3 where !size.isHittable { app.swipeUp() }
        size.tap()
        XCTAssertTrue(app.buttons["150%"].waitForExistence(timeout: 5))
        app.buttons["135%"].tap()
        XCTAssertTrue(size.staticTexts["135%"].waitForExistence(timeout: 5))
        size.tap()
        XCTAssertTrue(app.buttons["100%"].waitForExistence(timeout: 5))
        app.buttons["100%"].tap()
        XCTAssertTrue(size.staticTexts["100%"].waitForExistence(timeout: 5))
        toggle.tap()
        XCTAssertFalse(font.waitForExistence(timeout: 1), "font row hidden while off")
        XCTAssertFalse(size.exists, "size row hidden while off")
        snapshot(app, "math-settings-off")
        toggle.tap()
        XCTAssertTrue(font.waitForExistence(timeout: 5))
        XCTAssertTrue(size.waitForExistence(timeout: 5))
    }

    func testNewSessionFromAccessory() {
        let app = launch()
        let accessory = app.buttons["new-session"]
        XCTAssertTrue(accessory.waitForExistence(timeout: 10))
        app.buttons["accessory-working"].tap()
        XCTAssertTrue(app.collectionViews["working-list"].cells.firstMatch.waitForExistence(timeout: 5), "the working count opens the working chats")
        app.buttons["working-close"].tap()
        XCTAssertTrue(app.collectionViews["working-list"].waitForNonExistence(timeout: 5))
        accessory.coordinate(withNormalizedOffset: CGVector(dx: 0.08, dy: 0.5)).tap()
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 5))
        snapshot(app, "new-session")
        input.typeText("Add a dark mode toggle to settings")
        app.buttons["composer-send"].tap()
        XCTAssertTrue(app.scrollViews["transcript"].waitForExistence(timeout: 10), "hands off into the new session")
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 3), "keyboard dismissed on send")
        XCTAssertTrue(app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'You: Add a dark mode toggle'")).firstMatch.waitForExistence(timeout: 5))
        sleep(1)
        XCTAssertFalse(app.buttons["Close"].exists, "sheet dismissed after the motion")
        snapshot(app, "new-session-created")
    }

    func testFileMentionSuggestions() {
        for route in [["-route", "chat:chat-deploy"], ["-route", "new"]] {
            let app = launch(route)
            let input = app.textViews["composer-input"]
            XCTAssertTrue(input.waitForExistence(timeout: 10))
            input.tap()
            input.typeText("Look at @lay")
            let first = app.buttons["mention-0"]
            XCTAssertTrue(first.waitForExistence(timeout: 5), "suggestions (\(route))")
            snapshot(app, "mentions")
            first.tap()
            XCTAssertTrue((input.value as? String ?? "").contains("@mod.rs"), "token inserted (\(route)): \(input.value ?? "")")
            app.terminate()
        }
    }

    func testThreadMentionIsOneChipInTheDraft() {
        let app = launch(["-route", "chat:chat-deploy"])
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        let value = { input.value as? String ?? "" }
        let settles = { (format: String, text: String) in
            XCTWaiter().wait(for: [XCTNSPredicateExpectation(predicate: NSPredicate(format: "value " + format + " %@", text), object: input)], timeout: 5) == .completed
        }
        input.tap()
        input.typeText("Hỏi @changelog")
        let thread = { app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'mention-thread-' AND label CONTAINS %@", $0)).firstMatch }
        XCTAssertTrue(thread("Changelog draft").waitForExistence(timeout: 5))
        thread("Changelog draft").tap()
        let chip = "Hỏi Changelog draft, thread "
        XCTAssertEqual(value(), chip)
        input.typeText("now")
        snapshot(app, "chip-typed")
        XCTAssertEqual(value(), chip + "now")
        input.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 5))
        XCTAssertEqual(value(), "Hỏi ", "one delete takes the chip")
        // (The simulator drops the first chords after typed text, plain words too.)
        for _ in 0..<5 where !value().contains("Changelog") {
            input.typeKey("z", modifierFlags: .command)
            sleep(1)
        }
        XCTAssertTrue(settles("BEGINSWITH", "Hỏi Changelog draft, thread"), "undo brings it back: \(value())")
        let kept = value()
        snapshot(app, "chip-undone")

        input.typeKey("a", modifierFlags: .command)
        input.typeKey("x", modifierFlags: .command)
        XCTAssertTrue(settles("==", ""), "cut: \(value())")
        input.typeKey("v", modifierFlags: .command)
        XCTAssertTrue(settles("==", kept), "the link pasted back is a chip: \(value())")
        input.typeText(" with @picker")
        XCTAssertTrue(thread("Model picker").waitForExistence(timeout: 5))
        thread("Model picker").tap()
        XCTAssertEqual(value(), kept + " with Model picker catalog sync, thread ", "typed on after the paste")
        snapshot(app, "chip-two")
        let long = "Dựng lại mọi màn hình của app điện thoại 🌏 trên cùng một bộ phần dùng chung"
        UIPasteboard.general.string = "[\(long)](zeron-chat:chat-long-gone)"
        input.typeKey("v", modifierFlags: .command)
        XCTAssertTrue(settles("ENDSWITH", "\(long), thread"), value())
        snapshot(app, "chip-long")

        app.buttons["drawer-button"].firstMatch.tap()
        let row = app.cells["session-chat-deploy"]
        XCTAssertTrue(app.cells["section-needs-you"].waitForExistence(timeout: 5))
        scrollTo(row, in: app.collectionViews.firstMatch)
        row.tap()
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        XCTAssertTrue(value().contains("Changelog draft, thread") && value().contains("Model picker catalog sync, thread"), "the kept draft: \(value())")
        snapshot(app, "chip-draft-resting")
        input.tap()
        app.buttons["composer-send"].tap()
        let links = app.links.matching(NSPredicate(format: "value == 'zeron-chat://open?id=chat-hermes'"))
        XCTAssertTrue(links.firstMatch.waitForExistence(timeout: 5), "sent as the link")
        snapshot(app, "chip-sent")
        app.links.matching(NSPredicate(format: "value == 'zeron-chat://open?id=chat-long-gone'")).firstMatch.tap()
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Can't open this thread")).firstMatch.waitForExistence(timeout: 3))
        snapshot(app, "chip-gone")
        links.firstMatch.tap()
        XCTAssertTrue(app.descendants(matching: .any).matching(NSPredicate(format: "identifier == 'session-title' AND label CONTAINS 'Changelog draft'")).firstMatch.waitForExistence(timeout: 5), "a tap opens it")
    }

    func testArchiveWithUndo() {
        let app = launch(["-route", "drawer"])
        let cell = app.cells["session-chat-deploy"]
        XCTAssertTrue(app.cells["section-needs-you"].waitForExistence(timeout: 10))
        // Recent sits below the inline sections; bring the row clear of the accessory.
        let list = app.collectionViews.firstMatch
        scrollTo(cell, in: list)
        if cell.frame.maxY > list.frame.maxY - 130 {
            list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6))
                .press(forDuration: 0.05, thenDragTo: list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3)), withVelocity: .default, thenHoldForDuration: 0.1)
        }
        cell.swipeRight()
        app.buttons["Archive"].tap()
        let undo = app.buttons["toast-action"]
        XCTAssertTrue(undo.waitForExistence(timeout: 3))
        snapshot(app, "archive-undo")
        undo.tap()
        XCTAssertTrue(app.cells["session-chat-deploy"].waitForExistence(timeout: 5), "unarchived session returns")
    }

    func testSessionMenuHeaderAndDelete() {
        let app = launch(["-route", "drawer"])
        let cell = app.cells["session-chat-cjk"]
        XCTAssertTrue(app.cells["section-needs-you"].waitForExistence(timeout: 10))
        scrollTo(cell, in: app.collectionViews.firstMatch)
        XCTAssertTrue(cell.waitForExistence(timeout: 5))
        cell.press(forDuration: 1.0)
        XCTAssertTrue(app.buttons["Delete"].waitForExistence(timeout: 5), "Delete in the list's menu")
        snapshot(app, "list-menu-delete")
        app.buttons["Delete"].tap()
        XCTAssertTrue(app.alerts["Delete session?"].waitForExistence(timeout: 5))
        snapshot(app, "delete-confirm")
        app.alerts.buttons["Cancel"].tap()
        XCTAssertTrue(cell.waitForExistence(timeout: 5), "cancel keeps the session")

        cell.tap()
        XCTAssertTrue(app.scrollViews["transcript"].waitForExistence(timeout: 10))
        let menu = app.buttons.matching(NSPredicate(format: "identifier IN {'session-title', 'BottomOverflowBarButtonItem'}")).firstMatch
        XCTAssertTrue(menu.waitForExistence(timeout: 5))
        snapshot(app, "session-bar")
        menu.tap()
        let header = app.staticTexts.matching(NSPredicate(format: "label CONTAINS '多言語'")).firstMatch
        XCTAssertTrue(header.waitForExistence(timeout: 5), "title heads the menu")
        snapshot(app, "session-menu")
        app.buttons["Delete"].tap()
        XCTAssertTrue(app.alerts["Delete session?"].waitForExistence(timeout: 5))
        app.alerts.buttons["Delete"].tap()
        XCTAssertTrue(app.staticTexts["What are we building?"].waitForExistence(timeout: 5), "back on Home")
        app.buttons["drawer-button"].firstMatch.tap()
        XCTAssertTrue(app.otherElements["drawer"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.cells["session-chat-cjk"].waitForExistence(timeout: 2), "deleted")
    }

    func testNewProjectFolderBrowser() {
        let app = launch(["-route", "new"])
        let pill = app.buttons["home-run-in"]
        XCTAssertTrue(pill.waitForExistence(timeout: 10))
        pill.tap()
        let sheet = app.collectionViews["run-in-sheet"]
        XCTAssertTrue(sheet.waitForExistence(timeout: 5))
        sheet.swipeUp()
        let add = sheet.cells["run-in-new-project"]
        XCTAssertTrue(add.waitForExistence(timeout: 5))
        add.tap()
        let use = app.buttons["use-folder"]
        XCTAssertTrue(use.waitForExistence(timeout: 5))
        let firstFolder = app.collectionViews.cells.element(boundBy: 0)
        XCTAssertTrue(firstFolder.waitForExistence(timeout: 5))
        snapshot(app, "new-project")
        firstFolder.tap()
        XCTAssertTrue(use.waitForExistence(timeout: 5))
        use.tap()
        XCTAssertTrue(sheet.waitForExistence(timeout: 10), "back on Run in after creating")
        XCTAssertFalse(use.exists)
    }

    func testProjectPickerGroupsClonesAndHostPicksCheckout() {
        let app = launch(["-route", "new"])
        let pill = app.buttons["home-run-in"]
        XCTAssertTrue(pill.waitForExistence(timeout: 10))
        pill.tap()
        let sheet = app.collectionViews["run-in-sheet"]
        let projects = sheet.cells.matching(NSPredicate(format: "identifier BEGINSWITH 'run-in-project-'"))
        let zeron = projects.matching(NSPredicate(format: "label == 'zeron' OR label BEGINSWITH 'zeron,'"))
        XCTAssertTrue(zeron.firstMatch.waitForExistence(timeout: 5))
        XCTAssertEqual(zeron.count, 1, "one entry for both clones")
        snapshot(app, "run-in-projects")
        zeron.firstMatch.tap()
        XCTAssertTrue(sheet.waitForNonExistence(timeout: 5), "picking a project closes the sheet")
        let device = app.buttons["home-device"]
        device.tap()
        func item(_ name: String) -> XCUIElement {
            app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'run-in-device-' AND label BEGINSWITH %@", name)).firstMatch
        }
        XCTAssertTrue(item("hetzner-01").waitForExistence(timeout: 5))
        XCTAssertTrue(item("MacBook Pro").exists)
        XCTAssertEqual(item("Mac Studio").label, "Mac Studio, This project is not on it", "a host without a checkout says so")
        snapshot(app, "run-in-devices")
        item("hetzner-01").tap()
        expectation(for: NSPredicate(format: "value == 'hetzner-01'"), evaluatedWith: device)
        waitForExpectations(timeout: 5)
        XCTAssertTrue((pill.value as? String ?? "").hasPrefix("zeron"), "the project stays picked")
        snapshot(app, "picked-clone")
    }

    func testToolGroupExpandsAndShowsDetail() {
        let app = launch(["-route", "chat:chat-veil"])
        let rows = app.descendants(matching: .any).matching(identifier: "row-tools")
        let group = rows.matching(NSPredicate(format: "NOT (label BEGINSWITH 'Worked for')")).firstMatch
        if !group.waitForExistence(timeout: 10) {
            let fold = rows.matching(NSPredicate(format: "label BEGINSWITH 'Worked for'")).firstMatch
            XCTAssertTrue(fold.waitForExistence(timeout: 5))
            expandButton(on: fold, in: app)?.tap()
            XCTAssertTrue(group.waitForExistence(timeout: 5))
        }
        let expand = expandButton(on: group, in: app)
        XCTAssertNotNil(expand, "the tool group has its own Expand")
        expand?.tap()
        let detail = app.buttons["Show details"].firstMatch
        XCTAssertTrue(detail.waitForExistence(timeout: 5))
        snapshot(app, "tools-expanded")
        detail.tap()
        XCTAssertTrue(app.buttons["Hide details"].firstMatch.waitForExistence(timeout: 5))
        sleep(1)
        snapshot(app, "tool-detail")
    }

    func testEffortPickerInSession() {
        let app = launch(["-route", "chat:chat-deploy"])
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        let control = app.buttons["composer-model"]
        XCTAssertTrue(control.waitForExistence(timeout: 5))
        let effort = app.descendants(matching: .any)["model-effort"]
        control.tap()
        XCTAssertTrue(effort.waitForExistence(timeout: 5), "the model card shows the effort slider")
        snapshot(app, "model-card")
        effort.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.5)).tap()
        XCTAssertTrue(["Low", "Medium", "High", "Max"].contains(effort.value as? String ?? ""), "a stop sets an effort, got \(String(describing: effort.value))")
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.12)).tap()
        XCTAssertTrue(effort.waitForNonExistence(timeout: 5), "a tap outside closes the card")
        XCTAssertTrue(input.waitForExistence(timeout: 5))
        XCTAssertEqual(app.state, .runningForeground)
        control.tap()
        XCTAssertTrue(effort.waitForExistence(timeout: 5))
        XCTAssertEqual(app.state, .runningForeground)
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.12)).tap()
        XCTAssertTrue(effort.waitForNonExistence(timeout: 5))
        app.buttons["composer-context"].tap()
        XCTAssertTrue(app.descendants(matching: .any)["context-readout"].waitForExistence(timeout: 5), "the ring opens the Context card")
        let size = app.descendants(matching: .any)["context-size"]
        XCTAssertTrue(size.exists)
        size.coordinate(withNormalizedOffset: CGVector(dx: 0.3, dy: 0.3)).tap()
        let extend = app.buttons["context-extend-1"]
        XCTAssertTrue(extend.waitForExistence(timeout: 5), "below the last stop the card offers how far the agent may extend")
        extend.tap()
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS 'asks at'")).firstMatch.waitForExistence(timeout: 5))
        snapshot(app, "context-card")
    }

    func testAutoChatShowsAutoAndTakesAnotherAccess() {
        let app = launch(["-route", "chat:chat-ios-scroll"])
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        let control = app.buttons["composer-model"]
        XCTAssertTrue(control.waitForExistence(timeout: 5))
        control.tap()
        let access = app.buttons["model-access"]
        XCTAssertTrue(access.waitForExistence(timeout: 5))
        XCTAssertEqual(access.label, "Access: Auto")
        let row = { (title: String, hint: String) in
            app.buttons.matching(NSPredicate(format: "label == %@ OR (label BEGINSWITH %@ AND label CONTAINS %@)", title, title, hint)).firstMatch
        }
        let auto = row("Auto", "A model approves safe actions")
        let edits = row("Auto-accept edits", "Apply edits")

        access.tap()
        XCTAssertTrue(auto.waitForExistence(timeout: 5), "the menu lists Auto")
        snapshot(app, "access-auto")
        XCTAssertTrue(auto.isSelected, "an Auto chat ticks Auto")
        XCTAssertFalse(edits.isSelected)

        edits.tap()
        expectation(for: NSPredicate(format: "label == 'Access: Auto-accept edits'"), evaluatedWith: access)
        waitForExpectations(timeout: 5)
        access.tap()
        XCTAssertTrue(edits.waitForExistence(timeout: 5))
        snapshot(app, "access-accept-edits")
        XCTAssertTrue(edits.isSelected, "the pick is applied")
        XCTAssertFalse(auto.isSelected)
    }

    func testModelControlNamesAModelAtOnce() {
        let app = launch(["-route", "new"])
        let control = app.buttons["composer-model"]
        XCTAssertTrue(control.waitForExistence(timeout: 10))
        XCTAssertFalse(control.label.contains("Claude Code"), "the control shows a model, got \(control.label)")
    }

    func testNewSessionRemembersDraftWhenClosed() {
        let app = launch()
        let accessory = app.buttons["new-session"]
        XCTAssertTrue(accessory.waitForExistence(timeout: 10))
        accessory.coordinate(withNormalizedOffset: CGVector(dx: 0.08, dy: 0.5)).tap()
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 5))
        input.typeText("Half-written idea")
        let control = app.buttons["composer-model"]
        XCTAssertTrue(control.waitForExistence(timeout: 5))
        control.tap()
        let effort = app.descendants(matching: .any)["model-effort"]
        XCTAssertTrue(effort.waitForExistence(timeout: 5))
        effort.coordinate(withNormalizedOffset: CGVector(dx: 0.02, dy: 0.5)).tap()
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.12)).tap()
        XCTAssertTrue(effort.waitForNonExistence(timeout: 5))
        XCTAssertTrue(control.label.contains("Low"))
        app.buttons["drawer-button"].firstMatch.tap()
        app.buttons["drawer-nav-more"].tap()
        XCTAssertTrue(input.waitForNonExistence(timeout: 5), "Home left compose")
        app.buttons["drawer-button"].firstMatch.tap()
        app.buttons["drawer-nav-sessions"].tap()

        XCTAssertTrue(accessory.waitForExistence(timeout: 5))
        accessory.coordinate(withNormalizedOffset: CGVector(dx: 0.08, dy: 0.5)).tap()
        XCTAssertTrue(input.waitForExistence(timeout: 5))
        XCTAssertEqual(input.value as? String, "Half-written idea", "typed text comes back")
        XCTAssertTrue(app.buttons["composer-model"].label.contains("Low"), "picked effort comes back")

        app.buttons["composer-send"].tap()
        XCTAssertTrue(app.scrollViews["transcript"].waitForExistence(timeout: 10))
        app.buttons["drawer-button"].firstMatch.tap()
        app.buttons["drawer-nav-sessions"].tap()
        XCTAssertTrue(accessory.waitForExistence(timeout: 5))
        accessory.coordinate(withNormalizedOffset: CGVector(dx: 0.08, dy: 0.5)).tap()
        XCTAssertTrue(input.waitForExistence(timeout: 5))
        XCTAssertNotEqual(input.value as? String, "Half-written idea")
    }

    func testEffortPickerInNewSession() {
        let app = launch(["-route", "new"])
        let control = app.buttons["composer-model"]
        XCTAssertTrue(control.waitForExistence(timeout: 10))
        control.tap()
        let effort = app.descendants(matching: .any)["model-effort"]
        XCTAssertTrue(effort.waitForExistence(timeout: 5))
        effort.coordinate(withNormalizedOffset: CGVector(dx: 0.98, dy: 0.5)).tap()
        let picked = effort.value as? String ?? "-"
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.12)).tap()
        XCTAssertTrue(effort.waitForNonExistence(timeout: 5))
        XCTAssertTrue(control.label.contains(picked), "the control shows the picked effort, got \(control.label)")
        XCTAssertEqual(app.state, .runningForeground)
    }

    func testAttachMenuOpens() {
        for route in [["-route", "chat:chat-deploy"], ["-route", "new"]] {
            let app = launch(route)
            let attach = app.buttons["composer-attach"]
            XCTAssertTrue(attach.waitForExistence(timeout: 10))
            attach.tap()
            XCTAssertTrue(app.buttons["attach-photos"].waitForExistence(timeout: 5), "attach menu opens (\(route))")
            snapshot(app, "attach-menu")
            app.terminate()
        }
        let app = launch(["-route", "chat:chat-deploy"])
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        input.typeText("Draft")
        app.buttons["composer-attach"].tap()
        XCTAssertTrue(app.buttons["attach-photos"].waitForExistence(timeout: 5), "attach menu opens from the card")
    }

    /// Needs `simctl privacy grant photos` and `simctl addmedia` on the simulator.
    func testAttachCardOverKeyboardAddsRecentPhotos() throws {
        let app = launch(["-route", "chat:chat-ios-keyboard"])
        let input = app.textViews["composer-input"]
        let attach = app.buttons["composer-attach"]
        let photos = app.buttons["attach-photos"]
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        sleep(1)
        snapshot(app, "keyboard-open")

        attach.tap()
        XCTAssertTrue(photos.waitForExistence(timeout: 5))
        sleep(1)
        snapshot(app, "attach-menu")
        XCTAssertTrue(app.buttons["attach-files"].isHittable, "card rows reachable")
        XCTAssertTrue(keyboard.exists, "the keys stay up under the menu")
        keyboard.keys.element(matching: NSPredicate(format: "label ==[c] 'p'")).tap()
        XCTAssertEqual((input.value as? String)?.lowercased(), "p", "a key beside the menu types")
        XCTAssertTrue(photos.exists, "typing leaves the menu open")
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.15)).tap()
        XCTAssertTrue(photos.waitForNonExistence(timeout: 5), "the scrim closes the card")
        XCTAssertTrue(keyboard.exists, "keyboard stays")

        attach.tap()
        XCTAssertTrue(photos.waitForExistence(timeout: 5))
        photos.tap()
        let grid = app.collectionViews["attach-grid"]
        try XCTSkipUnless(grid.waitForExistence(timeout: 5), "needs photo access and library images")
        let photoCells = grid.cells.matching(NSPredicate(format: "label == 'Photo'"))
        XCTAssertTrue(photoCells.element(boundBy: 1).waitForExistence(timeout: 5))
        sleep(1)
        snapshot(app, "attach-grid")
        XCTAssertEqual(app.buttons["attach-grid-main"].label, "All Photos")
        photoCells.element(boundBy: 0).tap()
        photoCells.element(boundBy: 1).tap()
        XCTAssertEqual(app.buttons["attach-grid-main"].label, "Add 2")
        sleep(1)
        snapshot(app, "attach-grid-selected")
        app.buttons["attach-grid-main"].tap()
        let removeButtons = app.buttons.matching(identifier: "Remove image")
        expectation(for: NSPredicate(format: "count == 2"), evaluatedWith: removeButtons)
        waitForExpectations(timeout: 10)
        XCTAssertFalse(grid.exists, "card closed")
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5), "keyboard back after the grid")
        sleep(1)
        snapshot(app, "attached")

        let first = app.buttons["Image 1 of 2"]
        XCTAssertTrue(first.waitForExistence(timeout: 5))
        first.tap()
        let close = app.buttons["attachment-preview-close"]
        XCTAssertTrue(close.waitForExistence(timeout: 5), "preview opens")
        sleep(1)
        snapshot(app, "attachment-preview")
        close.tap()
        XCTAssertTrue(close.waitForNonExistence(timeout: 5), "preview closes")

        first.tap()
        let remove = app.buttons["attachment-preview-remove"]
        XCTAssertTrue(remove.waitForExistence(timeout: 5))
        remove.tap()
        expectation(for: NSPredicate(format: "count == 1"), evaluatedWith: removeButtons)
        waitForExpectations(timeout: 5)
        XCTAssertTrue(app.buttons["Image 1 of 1"].exists, "labels renumber")
        sleep(1)
        snapshot(app, "removed")
        removeButtons.firstMatch.tap()
        expectation(for: NSPredicate(format: "count == 0"), evaluatedWith: removeButtons)
        waitForExpectations(timeout: 5)

        attach.tap()
        XCTAssertTrue(photos.waitForExistence(timeout: 5))
        photos.tap()
        XCTAssertTrue(photoCells.element(boundBy: 0).waitForExistence(timeout: 5))
        photoCells.element(boundBy: 0).tap()
        app.buttons["attach-grid-main"].tap()
        expectation(for: NSPredicate(format: "count == 1"), evaluatedWith: removeButtons)
        waitForExpectations(timeout: 10)

        attach.tap()
        XCTAssertTrue(photos.waitForExistence(timeout: 5))
        photos.tap()
        XCTAssertTrue(photoCells.element(boundBy: 0).waitForExistence(timeout: 5))
        XCTAssertEqual(photoCells.element(boundBy: 0).value as? String, "Selected, 1", "an attached photo shows picked when the grid reopens")
        XCTAssertEqual(app.buttons["attach-grid-main"].label, "All Photos")
        sleep(1)
        snapshot(app, "attach-grid-reopened")
        photoCells.element(boundBy: 0).tap()
        XCTAssertEqual(app.buttons["attach-grid-main"].label, "Done")
        app.buttons["attach-grid-main"].tap()
        expectation(for: NSPredicate(format: "count == 0"), evaluatedWith: removeButtons)
        waitForExpectations(timeout: 10)
    }

    /// Run after `simctl privacy revoke photos`, with TEST_RUNNER_ZERON_PHOTOS_DENIED=1.
    func testAttachPhotosFallsBackToPickerWhenDenied() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["ZERON_PHOTOS_DENIED"] == "1", "needs photo access revoked")
        let app = launch(["-route", "chat:chat-ios-keyboard"])
        XCTAssertTrue(app.textViews["composer-input"].waitForExistence(timeout: 10))
        app.buttons["composer-attach"].tap()
        let photos = app.buttons["attach-photos"]
        XCTAssertTrue(photos.waitForExistence(timeout: 5))
        photos.tap()
        XCTAssertTrue(photos.waitForNonExistence(timeout: 5), "card closes")
        XCTAssertFalse(app.collectionViews["attach-grid"].exists, "no inline grid")
        sleep(3)
        snapshot(app, "photos-denied-picker")
    }

    func testModelPickerInSession() {
        let app = launch(["-route", "chat:chat-deploy"])
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        let control = app.buttons["composer-model"]
        XCTAssertTrue(control.waitForExistence(timeout: 5))
        control.tap()
        XCTAssertTrue(app.textFields["models-search"].waitForExistence(timeout: 5), "the sheet opens on the models")
        let item = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'model-row-' AND NOT identifier BEGINSWITH 'model-row-profile-'")).firstMatch
        XCTAssertTrue(item.waitForExistence(timeout: 5), "models load")
        snapshot(app, "model-card-models")
        item.tap()
        XCTAssertTrue(app.staticTexts["model-title"].exists, "a pick keeps the sheet open")
        XCTAssertTrue(input.waitForExistence(timeout: 5))
        XCTAssertEqual(app.state, .runningForeground)
    }

    /// Regression: a drag that starts at the tail re-latched follow at once,
    /// so the list sprang back to the bottom on release while streaming.
    func testScrollingUpWhileStreamingStaysPut() {
        let app = launch(["-route", "chat:chat-veil", "-big", "-longreply"], fast: false)
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        input.typeText("Walk me through the veil")
        app.buttons["composer-send"].tap()
        let transcript = app.scrollViews["transcript"]
        sleep(2)
        let from = transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.3))
        from.press(forDuration: 0.05, thenDragTo: transcript.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75)), withVelocity: .slow, thenHoldForDuration: 0.1)
        sleep(3)
        XCTAssertTrue(app.buttons["jump-to-latest"].isHittable, "stays scrolled up while the reply streams")
        snapshot(app, "scrolled-up-streaming")
    }

    func testToolGroupsRenderLikeDesktop() {
        let app = launch(["-route", "chat:chat-veil", "-big"])
        let transcript = app.scrollViews["transcript"]
        XCTAssertTrue(transcript.waitForExistence(timeout: 10))
        for _ in 0..<1 {
            let expand = app.buttons["Expand"].firstMatch
            guard expand.exists, expand.isHittable else { break }
            expand.tap()
            sleep(1)
        }
        snapshot(app, "tool-groups")
        let details = app.buttons.matching(identifier: "Show details")
        if details.count > 1 {
            details.element(boundBy: 1).tap()
            sleep(1)
            snapshot(app, "tool-row-detail")
        }
        app.terminate()
        let live = launch(["-route", "chat:chat-home"], fast: false)
        let input = live.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        input.typeText("Refactor the layout pass")
        live.buttons["composer-send"].tap()
        for k in 0..<6 {
            sleep(1)
            snapshot(live, "live-tools-\(k)")
        }
    }

    func testCancelledSwipeBackKeepsStreaming() {
        let app = launch(["-route", "chat:chat-deploy"], fast: false)
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        input.typeText("Summarize the launch post in three bullets.")
        app.buttons["composer-send"].tap()
        sleep(1)
        let window = app.windows.firstMatch
        let start = window.coordinate(withNormalizedOffset: CGVector(dx: 0.01, dy: 0.5))
        start.press(forDuration: 0.05, thenDragTo: window.coordinate(withNormalizedOffset: CGVector(dx: 0.15, dy: 0.5)), withVelocity: .slow, thenHoldForDuration: 0.3)
        sleep(1)
        XCTAssertTrue(input.exists, "still on the session")
        XCTAssertFalse(app.buttons["new-session"].isHittable, "no New session accessory over the session")
        // The reply keeps streaming to completion.
        XCTAssertTrue(app.staticTexts.matching(identifier: "row-markdown").element(boundBy: 0).waitForExistence(timeout: 20))
        XCTAssertTrue(app.buttons["Send message"].waitForExistence(timeout: 40), "turn settles (updates still arriving)")
    }

    func testTapOutsideMinimizesComposer() {
        let app = launch(["-route", "chat:chat-deploy"])
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        input.typeText("Half-written thought")
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 3))
        XCTAssertTrue(app.buttons["composer-model"].isHittable, "card toolbar while composing")
        app.scrollViews["transcript"].coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.35)).tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 3), "keyboard dismissed")
        sleep(1)
        XCTAssertFalse(app.buttons["composer-model"].isHittable, "composer rests as the capsule")
        XCTAssertTrue((input.value as? String ?? "").hasPrefix("Half-written"), "draft kept")
        snapshot(app, "composer-minimized")
    }

    func testQueueSurvivesNavigatingAway() {
        let app = launch(["-route", "chat:chat-home", "-longreply"], fast: false)
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        input.typeText("Write a long reply please.")
        app.buttons["composer-send"].tap()
        XCTAssertTrue(app.buttons["Stop response"].waitForExistence(timeout: 5))
        input.tap()
        input.typeText("Then add a TL;DR.")
        app.buttons["Queue message"].tap()
        let queued = app.buttons["queue-pill"]
        XCTAssertTrue(queued.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["More queue actions"].exists, "the queue rows stay closed behind the pill")
        queued.tap()
        XCTAssertTrue(app.buttons["More queue actions"].waitForExistence(timeout: 5))
        app.buttons["drawer-button"].firstMatch.tap()
        app.buttons["drawer-nav-sessions"].tap()
        let accessory = app.buttons["new-session"]
        XCTAssertTrue(accessory.waitForExistence(timeout: 5))
        XCTAssertGreaterThan(accessory.frame.minY, app.windows.firstMatch.frame.height * 0.6, "accessory sits above the tab bar")
        app.buttons["drawer-button"].firstMatch.tap()
        app.buttons["drawer-search"].tap()
        let field = app.searchFields["drawer-search-field"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        field.typeText("Downloads")
        let home = app.cells["session-chat-home"].firstMatch
        XCTAssertTrue(home.waitForExistence(timeout: 5))
        home.tap()
        XCTAssertTrue(queued.waitForExistence(timeout: 5), "queue shows again after coming back")
        queued.tap()
        let more = app.buttons["More queue actions"]
        XCTAssertTrue(more.waitForExistence(timeout: 5))
        XCTAssertTrue(more.isHittable, "queue shows again after coming back")
        snapshot(app, "queue-after-return")
    }

    func testWallpaperSettings() throws {
        let path = "/tmp/wall-test.png"
        try XCTSkipUnless(FileManager.default.fileExists(atPath: path), "needs a host image at \(path)")
        let app = launch(["-wallpaper", path, "-wallpaper-effect", "halftone", "-wallpaperSync", "NO", "-route", "more"])
        XCTAssertTrue(app.navigationBars["Settings"].waitForExistence(timeout: 10))
        app.cells["settings-appearance"].tap()
        XCTAssertTrue(app.navigationBars["Appearance"].waitForExistence(timeout: 5))
        let effect = app.cells["settings-wallpaper:effect"]
        for _ in 0..<4 where !effect.isHittable { app.swipeUp() }
        XCTAssertTrue(effect.waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Halftone'")).firstMatch.exists)
        snapshot(app, "wallpaper-settings")
        let chats = app.switches["toggle-wallpaper:chats"]
        for _ in 0..<4 where !chats.isHittable { app.swipeUp() }
        if chats.value as? String == "0" { chats.tap() }
        let blur = app.staticTexts["Blur"]
        for _ in 0..<4 where !blur.isHittable { app.swipeUp() }
        XCTAssertTrue(app.cells["settings-wallpaper:placement"].exists)
        XCTAssertTrue(app.sliders["slider-wallpaper:opacity"].exists)
        let scrim = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'so text stays readable.'")).firstMatch
        if !scrim.exists { app.swipeUp() }
        XCTAssertTrue(scrim.exists)
        snapshot(app, "chat-background-settings")
        let remove = app.staticTexts["Remove Wallpaper"]
        for _ in 0..<4 where !remove.isHittable { app.swipeDown() }
        remove.tap()
        let choose = app.staticTexts["Choose Wallpaper…"]
        for _ in 0..<3 where !choose.waitForExistence(timeout: 2) { app.swipeDown() }
        XCTAssertTrue(choose.exists)
        XCTAssertFalse(effect.exists)
    }

    func testNewSessionHeadlineStaysAboveComposer() {
        let app = launch(["-route", "new"])
        let hero = app.staticTexts["What are we building?"]
        XCTAssertTrue(hero.waitForExistence(timeout: 5))
        app.textViews["composer-input"].tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5))
        sleep(1)
        let composer = app.textViews["composer-input"]
        XCTAssertLessThan(hero.frame.maxY, composer.frame.minY - 8, "headline clear of the composer")
        snapshot(app, "new-session-headline")
    }

    func testImageUploadShowsRingOnThumbnail() {
        let size = CGSize(width: 240, height: 180)
        UIPasteboard.general.image = UIGraphicsImageRenderer(size: size).image { ctx in
            UIColor.systemTeal.setFill(); ctx.fill(CGRect(origin: .zero, size: size))
            UIColor.systemPink.setFill(); ctx.fill(CGRect(x: 60, y: 40, width: 120, height: 100))
        }
        let app = launch(["-route", "chat:chat-deploy"], fast: false)
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        // By the edit menu: iOS asks before the attach card's row may read another app's picture, and the iOS 27 simulator can't show that question, so it refuses.
        input.tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5))
        input.press(forDuration: 1.2)
        let paste = app.descendants(matching: .any).matching(NSPredicate(format: "label == 'Paste'")).firstMatch
        XCTAssertTrue(paste.waitForExistence(timeout: 5))
        paste.tap()
        XCTAssertTrue(app.descendants(matching: .any).matching(NSPredicate(format: "label == 'Image 1 of 1'")).firstMatch.waitForExistence(timeout: 5), "the picture is in the composer")
        input.typeText("What's in this image?")
        app.buttons["composer-send"].tap()
        let ring = app.descendants(matching: .any)["upload-progress"].firstMatch
        XCTAssertTrue(ring.waitForExistence(timeout: 5), "ring on the pending thumbnail")
        snapshot(app, "upload-ring")
        XCTAssertFalse(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Uploading'")).firstMatch.exists, "no upload banner")
        XCTAssertTrue(app.staticTexts.matching(identifier: "row-markdown").element(boundBy: 0).waitForExistence(timeout: 20), "the turn runs once uploaded")
    }

    func testSendGlidesPromptToTopWithRunway() {
        let app = launch(["-route", "chat:chat-veil", "-big"], fast: false)
        let input = app.textViews["composer-input"]
        XCTAssertTrue(input.waitForExistence(timeout: 10))
        input.tap()
        input.typeText("Runway check: summarize the veil work")
        app.buttons["composer-send"].tap()
        let prompt = app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'You: Runway check'")).firstMatch
        XCTAssertTrue(prompt.waitForExistence(timeout: 5))
        sleep(1)
        let top = app.scrollViews["transcript"].frame.minY
        XCTAssertLessThan(prompt.frame.minY - top, 200, "prompt glided to the top of the transcript")
        snapshot(app, "runway")
        XCTAssertFalse(app.buttons["jump-to-latest"].isHittable, "held runway is 'the bottom'")
    }

    func testPullToRefreshEnds() {
        let app = launch(["-route", "drawer"])
        let list = app.collectionViews.firstMatch
        let first = app.cells["section-needs-you"]
        XCTAssertTrue(first.waitForExistence(timeout: 10))
        sleep(1)
        let restingY = first.frame.minY
        let start = list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.25))
        start.press(forDuration: 0.05, thenDragTo: list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.85)))
        sleep(4)
        XCTAssertEqual(first.frame.minY, restingY, accuracy: 4, "refresh ended and the list settled back")
    }

    func testRowsStackHarnessMarksAndShowTheInstanceIcon() {
        let app = launch(["-route", "drawer"])
        XCTAssertTrue(app.cells["section-needs-you"].waitForExistence(timeout: 10))
        let list = app.collectionViews.firstMatch
        let veil = app.cells["session-chat-veil"].firstMatch
        scrollTo(veil, in: list)
        XCTAssertTrue(veil.isHittable)
        if veil.frame.maxY > app.windows.firstMatch.frame.height * 0.6 {
            list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.75))
                .press(forDuration: 0.05, thenDragTo: list.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.4)))
        }
        snapshot(app, "d11-stacked-marks")
        let acp = app.cells["session-chat-acp"].firstMatch
        scrollTo(acp, in: list)
        XCTAssertTrue(acp.isHittable)
        sleep(2)
        snapshot(app, "d11-acp-instance-icon")
    }

    private func expandButton(on row: XCUIElement, in app: XCUIApplication) -> XCUIElement? {
        app.buttons.matching(NSPredicate(format: "label == 'Expand'")).allElementsBoundByIndex
            .first { row.frame.intersects($0.frame) }
    }
}
