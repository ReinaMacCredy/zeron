import UIKit

final class SessionViewController: UIViewController, UIGestureRecognizerDelegate {
    private let app: AppModel
    let chatId: String
    /// `nil` until the chat is loaded: the screen stands there from the tap on.
    private var source: SessionSource!
    private lazy var relay = FrameRelay { [weak self] in self?.applyFrame() }
    private lazy var engine = TranscriptView(text: TextEngine.shared, listener: relay)
    private lazy var list = TranscriptListView(engine: engine)
    private let composer = ComposerBar()
    private let picks = PagePicks()
    private let questions = QuestionPanel()
    private lazy var dock = AskDock(composer: composer, panel: questions)
    private var foldedAsk: String?
    private let queue = QueuePanel()
    private let notice = NoticeLine()
    private let needsYou = NeedsYouPill()
    private var needsYouRow: UIStackView!
    private let activity = ActivityPill()
    private let queuePill = QueuePill()
    private var pillRow: UIStackView!
    private var queueOpen = false
    private var sendingSince: Date?
    private static let sendingQuiet: TimeInterval = 0.6
    private var pendingToken: AnyObject?
    private weak var runView: ControlRunViewController?
    private let titleView = SessionTitleView()
    private var companionsItem: UIBarButtonItem!
    private var drawerItem: UIBarButtonItem?
    private var companionTokens: [AnyObject] = []
    private var threads = ThreadList(groups: [], archived: 0)
    private var terminalCount = 0
    var isCompanion = false
    let embedded: Bool
    var placeholder: String? { didSet { if isViewLoaded, placeholder != oldValue { render(animated: false) } } }
    var onBarItemsChange: (([UIBarButtonItem]) -> Void)?
    private var barItems: [UIBarButtonItem] = []
    private let moveNotice = MoveNotice()
    private let bottom = UIStackView()
    private var bottomRest: NSLayoutConstraint?
    private let jump = Glass.circleButton(symbol: "arrow.down", size: 40, pointSize: 15)
    private var shown = SessionChrome()
    private let openedAt = CACurrentMediaTime()
    private var reportedOpen = false
    private var routedPanel = false
    private var sought: MessagePlace?
    private var landedOnSought = false
    /// The words sought are in work that is just unfolding.
    private var unfolding = false

    init(app: AppModel, chatId: String, embedded: Bool = false) {
        self.app = app
        self.chatId = chatId
        self.embedded = embedded
        super.init(nibName: nil, bundle: nil)
        Self.dropLayoutsWhenMemoryIsShort(app)
    }

    required init?(coder: NSCoder) { fatalError() }

    private static var memoryObserver: NSObjectProtocol?

    /// The core keeps what a chat's rows look like after its screen is gone, so no one screen can listen for this.
    private static func dropLayoutsWhenMemoryIsShort(_ app: AppModel) {
        guard memoryObserver == nil else { return }
        memoryObserver = NotificationCenter.default.addObserver(forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: .main) { [weak app] _ in
            if let client = app?.client { dropKeptLayouts(client: client) }
        }
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        wallpaper.behindChat = true
        view.addSubview(wallpaper)
        // The app can be killed in the background: the draft goes to disk first.
        backgroundObserver = NotificationCenter.default.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
            self?.saveDraft()
        }
        foregroundObserver = NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
            self?.render(animated: false)
        }
        navigationItem.largeTitleDisplayMode = .never
        navigationItem.titleView = titleView
        titleView.menu = sessionMenu(title: "", subtitle: "")
        companionsItem = UIBarButtonItem(image: UIImage(systemName: "sidebar.right"), primaryAction: UIAction { [weak self] _ in
            self?.togglePane()
        })
        companionsItem.accessibilityLabel = "Activity"
        companionsItem.accessibilityIdentifier = "session-companions"
        companionsItem.menuRepresentation = UIAction(title: "Activity", image: UIImage(systemName: "sidebar.right")) { [weak self] _ in
            self?.togglePane()
        }
        let voiceBar = VoiceBarItem(app: app, host: self)
        self.voiceBar = voiceBar
        #if compiler(>=6.4)
        if #available(iOS 27.1, *) {
            voiceBar.item.axisBehavior = .verticalPreferred
            registerForTraitChanges(UITraitCollection.systemTraitsAffectingVerticalBarEdge) { (self: SessionViewController, _) in
                self.syncBarItems()
            }
        }
        #endif
        voiceToken = app.voice.observe { [weak self] in self?.syncBarItems() }
        hostsToken = app.observe { [weak self] in self?.syncBarItems() }
        syncBarItems()

        if let source = app.sessionSource(chatId) { return fill(from: source) }
        if let row = app.row(chatId) {
            let project = row.project?.name ?? "No project"
            shown.title = row.title
            shown.subtitle = row.deviceName.map { "\(project) @ \($0)" } ?? project
        }
        syncTitle()
        load()
    }

    private func load() {
        app.loadSession(chatId) { [weak self] source in
            guard let self, !self.tornDown else { return }
            guard let source else {
                self.renderEmptyNotice(.missing)
                self.companionsItem.isHidden = true
                self.rowToken = self.app.observeWorkspace { [weak self] in
                    guard let self, self.app.row(self.chatId) != nil else { return }
                    self.rowToken = nil
                    self.load()
                }
                return
            }
            self.fill(from: source)
            guard self.viewIfLoaded?.window != nil else { return }
            let foot = [self.bottom, self.bottomFade]
            foot.forEach { $0.alpha = 0 }
            UIView.animate(withDuration: 0.18, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) { foot.forEach { $0.alpha = 1 } }
            if self.landed { self.settleOpening() }
        }
    }

    private func fill(from source: SessionSource) {
        self.source = source
        companionsItem.isHidden = false
        list.frame = view.bounds
        list.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        list.accessibilityIdentifier = "transcript"
        list.imageLoader = { [weak self] ref, iv in self?.source.loadImage(ref, into: iv) }
        list.imageFetcher = { [weak self] ref in self?.source.openImage(ref) }
        // An error card's "Log in": that provider's sign-in, started at once.
        list.onAction = { [weak self] action in
            guard let self, action == "sign-in", let target = self.source.signInTarget() else { return }
            let accounts = AgentAccountsViewController(app: self.app, target: target, signIn: true)
            let nav = UINavigationController(rootViewController: accounts)
            if let sheet = nav.sheetPresentationController {
                sheet.detents = [.medium(), .large()]
                sheet.prefersGrabberVisible = true
            }
            self.present(nav, animated: true)
        }
        list.onSubagent = { [weak self] doc, title, running in
            guard let self else { return }
            self.presentCompanion(SubagentViewController(app: self.app, parentId: self.chatId, docId: doc, title: title, running: running))
        }
        list.onOpenChat = { [weak self] id in
            guard let self else { return }
            let refusal = id == self.chatId ? "You're already in this thread"
                : self.app.row(id) == nil ? "Can't open this thread: it was deleted or isn't in your workspace" : nil
            if let refusal { return Toast.show(refusal, in: self.view.window, above: self.bottom) }
            if !self.embedded, self.mainShell != nil, let nav = self.navigationController {
                nav.pushViewController(SessionViewController(app: self.app, chatId: id), animated: true)
            } else {
                self.router?.openSession(id)
            }
        }
        list.htmlLoader = { [weak self] device, path in self?.source.htmlPage(deviceId: device, path: path) }
        list.pagePicks = picks
        picks.closePage = { [weak self] title in self?.source.closePickPage(title) }
        picks.onChange = { [weak self] in self?.syncPicks() }
        list.textFetcher = { [weak self] ref in await self?.source.attachmentText(ref) }
        list.fileFetcher = { [weak self] path in self?.source.chatFile(path) }
        // Hidden while following (the runway glide and tail spring travel).
        list.onDistanceFromBottom = { [weak self] d in
            guard let self else { return }
            self.setJumpVisible(d > 140 && !self.list.following && !self.list.editsVisual)
        }
        list.onCardAction = { [weak self] action in self?.perform(action) }
        list.branchBlocked = { [weak self] rewind in await self?.source.branchBlocked(rewind: rewind) }
        list.onBranch = { [weak self] offer in self?.confirmBranch(offer) }
        list.onSkill = { [weak self] name, path in self?.openSkill(name, path: path) }
        list.onLimit = { [weak self] id in self?.openLimitCard(id) }
        list.onPullRequest = { [weak self] url in
            guard let self else { return }
            (self.view.window?.rootViewController as? AppRouter)?.openPullRequest(url: url, deviceId: self.app.row(self.chatId)?.deviceId)
        }
        list.onQuote = { [weak self] quote in
            guard let self else { return }
            if self.dock.shown == .question { self.setAskFolded(true) }
            if let had = self.composer.quotes.first(where: { $0.same(as: quote) }) {
                self.list.reveal(had)
            } else {
                self.list.hold(quote)
                self.composer.quotes.append(quote)
            }
            self.composer.becomeFirstResponder()
        }
        composer.onQuotesChange = { [weak self] in
            guard let self else { return }
            self.list.quotes = self.composer.quotes
        }
        list.onVisualSend = { [weak self] text in self?.sendFromVisual(text) ?? false }
        engine.setControlHidden(hidden: HiddenRuns.contains(chatId))
        list.onRunHidden = { [chatId] hidden in HiddenRuns.set(chatId, hidden) }
        list.runPicture = { [weak self] turn, seq in await self?.source.controlPicture(turn, seq) }
        list.onRunOpen = { [weak self] turn, view in self?.openRun(turn, from: view) }
        list.onRunStop = { [weak self] in self?.stopRun() }
        view.addSubview(list)
        // Tapping the transcript puts the composer (and keyboard) away.
        let dismissTap = UITapGestureRecognizer(target: self, action: #selector(dismissComposer))
        dismissTap.cancelsTouchesInView = false
        dismissTap.delegate = self
        list.addGestureRecognizer(dismissTap)
        setContentScrollView(list, for: .top)
        list.topEdgeEffect.style = .soft
        list.bottomEdgeEffect.isHidden = true

        composer.onSend = { [weak self] text, images, mode in
            guard let self else { return .kept }
            if self.editingQueueId != nil {
                self.endEdit(commit: text)
                return .replaced
            }
            // An immediate send (new turn, steer, stop-and-send) gets the
            // desktop runway; a message queued behind a live turn keeps the
            // live turn's runway and just follows.
            if self.source.runsClaudeCode, opensUsagePage(text: text, skills: self.source.skillNames) {
                DispatchQueue.main.async { self.composer.resignFirstResponder() }
                self.openUsage()
                return .sent
            }
            if self.source.runsClaudeCode, isClaudeCardCommand(text: text, skills: self.source.skillNames) {
                DispatchQueue.main.async { self.composer.resignFirstResponder() }
                self.source.runClaudeCard(text)
                return .sent
            }
            if self.source.runsClaudeCode, opensConfigPanel(text: text) {
                DispatchQueue.main.async { self.composer.resignFirstResponder() }
                self.openClaudeConfig()
                return .sent
            }
            if let command = compactCommand(text: text) {
                self.source.compact(focus: command.focus)
                DispatchQueue.main.async { self.composer.resignFirstResponder() }
                return .sent
            }
            if let command = sidechatCommand(text: text) {
                DispatchQueue.main.async { self.composer.resignFirstResponder() }
                guard let id = self.app.openThread(from: self.chatId, prompt: command.prompt) else {
                    Toast.show("Couldn't start a thread", in: self.view.window)
                    return .kept
                }
                self.openSideChat(id)
                return .sent
            }
            let queued = self.shown.running && mode == .queue
            if self.cloudOutOfCredits {
                self.notice.nudge()
                return .kept
            }
            guard self.source.send(text: text, images: images, mode: mode) else { return .kept }
            DispatchQueue.main.async { self.composer.resignFirstResponder() }
            if queued { self.list.expectQueuedTurn() } else { self.list.beginOwnTurn() }
            return .sent
        }
        composer.onStop = { [weak self] in self?.source.stop() }
        composer.onCommentRemove = { [weak self] id in self?.source.removeStagedComment(id) }
        composer.onCommentsClear = { [weak self] in self?.source.clearStagedComments() }
        composer.picksMenu = { [weak self] in self?.picks.menu() }
        // (A queued message being edited keeps what it carried; a command's words are its arguments.)
        composer.composePicks = { [weak self] words in
            guard let self, self.editingQueueId == nil, !words.hasPrefix("/") else { return words }
            return self.picks.compose(words)
        }
        composer.onPicksSent = { [weak self] in self?.picks.sent() }
        composer.onSendAway = { [weak self] words, dressed, images, mode in
            guard let self, self.editingQueueId == nil else { return .none }
            let answers = self.picks.answers(words)
            guard !answers.isEmpty else { return .none }
            let here = self.picks.picksHere
            // (Each leaves the draft as it goes, so sending again after a failure repeats none.)
            for answer in answers {
                guard self.source.send(text: dressed(answer.text), images: images, to: answer.chatId, mode: mode) else { return .failed }
                self.picks.answerSent(answer)
            }
            let names = answers.map { self.app.row($0.chatId)?.title ?? $0.name }.joined(separator: ", ")
            Toast.show("Sent to \(names)", in: self.view.window, above: self.bottom)
            if !here { DispatchQueue.main.async { self.composer.resignFirstResponder() } }
            return here ? .partly : .all
        }
        composer.onGoesToOpen = { [weak self] id in self?.list.onOpenChat?(id) }
        composer.onGoesToClear = { [weak self] in self?.picks.clearAway() }
        composer.chipSource = { [weak self] in self?.app.client?.composerChips(text: $0) ?? [] }
        composer.text = Drafts.load(chatId)
        composer.images = Drafts.images(chatId)
        composer.onDraftChange = { [weak self] in self?.saveDraft() }
        composer.mentionSearch = { [weak self] q in await self?.source.searchFiles(q) ?? [] }
        composer.threadSearch = { [weak self] q in self?.source.threadMentions(q) ?? [] }
        composer.invocationCatalog = { [weak self] skill in await self?.source.invocationCatalog(skill: skill) }
        composer.onWorkspaceCommand = { [weak self] command in self?.run(command) }
        composer.onWholeDraftPick = { [weak self] entry in
            guard let self, self.source.runsClaudeCode, opensConfigPanel(text: entry.insert) else { return false }
            DispatchQueue.main.async { self.composer.resignFirstResponder() }
            self.openClaudeConfig()
            return true
        }
        composer.onHeightChange = { [weak self] in self?.view.setNeedsLayout() }
        composer.onActionChange = { [weak self] in self?.render(animated: true) }
        composer.onModelTap = { [weak self] in
            guard let self, let card = self.source.modelCardController() else { return }
            self.composer.showCard(card, from: .model)
        }
        composer.onContextTap = { [weak self] in
            guard let self, let card = self.source.contextCardController() else { return }
            self.composer.showCard(card, from: .context)
        }
        questions.onSubmit = { [weak self] answers in
            guard let self, let ask = self.shown.ask else { return false }
            let sent = self.source.answer(requestId: ask.id, answers: answers)
            Toast.show(sent ? self.answeredNote(ask, answers) : "Couldn't send. Try again.", in: self.view.window, above: self.bottom)
            return sent
        }
        questions.onResize = { [weak self] in
            guard let self else { return }
            Ease.run(0.32) { self.view.layoutIfNeeded() }
        }
        questions.onFold = { [weak self] in self?.setAskFolded(true) }
        dock.bar.addAction(UIAction { [weak self] _ in self?.setAskFolded(false) }, for: .touchUpInside)
        queue.onAction = { [weak self] id, action in
            guard let self else { return }
            if action == .edit { self.beginEdit(id) } else { self.source.queueAction(id, action) }
        }
        queue.loadImage = { [weak self] ref, view in self?.source.loadImage(ref, into: view) }
        notice.onTap = { [weak self] in
            guard let self else { return }
            if self.editingQueueId != nil { self.endEdit(commit: nil) }
            guard !self.notice.credits else { return }
            if case .notDelivered = self.shown.banner { self.retry() }
            if case .limit = self.shown.banner { self.limitActions() }
            if case let .offer(title, body) = self.shown.banner { self.offerCompaction(title: title, body: body) }
        }
        notice.onDiscard = { [weak self] in
            let alert = UIAlertController(title: "Discard this message?", message: "It has not reached the host yet. Its attachments stop uploading.", preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: "Keep", style: .cancel))
            alert.addAction(UIAlertAction(title: "Discard", style: .destructive) { _ in self?.source.discardPending() })
            self?.present(alert, animated: true)
        }

        // Watched whatever the row says now: a just-created Cloud chat's row
        // may not have arrived yet.
        cloudToken = app.cloud.observe { [weak self] in
            guard let self, self.isCloud else { return }
            self.render(animated: true)
        }

        bottom.axis = .vertical
        bottom.spacing = 8
        bottom.alignment = .fill
        bottom.translatesAutoresizingMaskIntoConstraints = false
        activity.addAction(UIAction { [weak self] _ in self?.showCompanions() }, for: .touchUpInside)
        queuePill.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            self.queueOpen.toggle()
            self.render(animated: true)
        }, for: .touchUpInside)
        let gap = UIView()
        gap.setContentHuggingPriority(UILayoutPriority(1), for: .horizontal)
        gap.widthAnchor.constraint(greaterThanOrEqualToConstant: 0).isActive = true
        activity.setContentHuggingPriority(.required, for: .horizontal)
        pillRow = UIStackView(arrangedSubviews: [activity, gap, queuePill])
        pillRow.axis = .horizontal
        needsYouRow = UIStackView(arrangedSubviews: [needsYou, UIView()])
        needsYouRow.axis = .horizontal
        needsYouRow.isHidden = true
        needsYou.addAction(UIAction { [weak self] _ in self?.openNeedsYou() }, for: .touchUpInside)
        activity.isHidden = true
        queuePill.isHidden = true
        pillRow.spacing = 6
        pillRow.alignment = .center
        notice.onAddCredits = { [weak self] in
            guard let self else { return }
            CloudRoutes.openBilling(app: self.app, from: self)
        }
        notice.isHidden = true
        moveNotice.onOpen = { [weak self] in
            guard let self, let id = self.shown.moveChatId else { return }
            self.router?.openSession(id)
        }
        moveNotice.onCancel = { [weak self] in
            guard let self, let client = self.app.client else { return }
            let id = self.chatId
            Task { @MainActor [weak self] in
                do { try await client.cancelMove(chatId: id) } catch {
                    Toast.show(Self.hostFailure(error, fallback: "Couldn't reach the host. Try again."), in: self?.view.window)
                }
            }
        }
        moveNotice.isHidden = true
        for v in [needsYouRow!, notice, pillRow!, queue, moveNotice, dock] { bottom.addArrangedSubview(v) }
        queue.isHidden = true
        queue.alpha = 0
        pillRow.isHidden = true
        view.addSubview(bottom)
        bottomFade.translatesAutoresizingMaskIntoConstraints = false
        view.insertSubview(bottomFade, belowSubview: bottom)
        NSLayoutConstraint.activate([
            bottomFade.topAnchor.constraint(equalTo: bottom.topAnchor, constant: -44),
            bottomFade.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            bottomFade.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            bottomFade.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])

        jump.addAction(UIAction { [weak self] _ in self?.list.scrollToBottom(animated: true) }, for: .touchUpInside)
        jump.accessibilityIdentifier = "jump-to-latest"
        jump.accessibilityLabel = "Jump to latest"
        jump.alpha = 0
        jump.transform = CGAffineTransform(scaleX: 0.6, y: 0.6)
        view.addSubview(jump)

        NSLayoutConstraint.activate([
            bottom.centerXAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerXAnchor),
            bottom.leadingAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 12),
            bottom.widthAnchor.constraint(lessThanOrEqualToConstant: 768),
            {
                let fill = bottom.widthAnchor.constraint(equalTo: view.safeAreaLayoutGuide.widthAnchor, constant: -24)
                fill.priority = .defaultHigh
                return fill
            }(),
            jump.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -16),
            jump.bottomAnchor.constraint(equalTo: bottom.topAnchor, constant: -12),
        ])
        bottomRest = pinAboveKeyboard(bottom)
        let clearOfBar = bottom.topAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.topAnchor, constant: 8)
        clearOfBar.priority = .defaultHigh + 1
        askCap = questions.heightAnchor.constraint(lessThanOrEqualToConstant: 470)
        NSLayoutConstraint.activate([clearOfBar, askCap])

        source.onChange = { [weak self] in self?.render(animated: true) }
        source.onPresent = { [weak self] vc in
            guard var top: UIViewController = self else { return }
            while let next = top.presentedViewController, !next.isBeingDismissed { top = next }
            top.present(vc, animated: true)
        }
        render(animated: false)
        pendingToken = app.observeNeedsYou { [weak self] in self?.syncNeedsYou(animated: true) }
        syncNeedsYou(animated: false)
        Self.liveSessions[chatId, default: []].append(WeakSession(self))
        companionTokens = [
            app.observeSession(chatId) { [weak self] in self?.scheduleCompanionSync() },
            app.observe { [weak self] in self?.scheduleCompanionSync() },
            app.observeWorkspace { [weak self] in
                TranscriptPerf.time(.workspace) { self?.engine.workspaceChanged() }
                self?.composer.refreshChips()
            },
            app.terminals.observe { [weak self] chat in
                guard let self, chat == self.chatId else { return }
                self.scheduleCompanionSync()
            },
        ]
        syncCompanions(animated: false)
        // Last: it changes the chat list, which the core then reads again for whoever asks it something about a chat.
        source.attach(engine)
        app.markSeen(chatId)
    }

    private final class WeakSession {
        weak var session: SessionViewController?
        init(_ session: SessionViewController) { self.session = session }
    }

    nonisolated(unsafe) private static var liveSessions: [String: [WeakSession]] = [:]

    static func live(_ chatId: String) -> SessionViewController? {
        liveSessions[chatId]?.last { $0.session != nil }?.session
    }

    var menuElements: [UIMenuElement] { sessionMenuItems(header: nil) }

    var transcript: UIScrollView { list }

    var isTyping: Bool { composer.textView.isFirstResponder }

    func appendToComposer(_ text: String) {
        let current = composer.text
        composer.text = current.isEmpty ? text : current + (current.hasSuffix("\n") ? "" : "\n") + text
        saveDraft()
    }

    private var parentId: String? { app.row(chatId)?.parentChatId }

    private var companionSyncScheduled = false

    private func scheduleCompanionSync() {
        guard !companionSyncScheduled else { return }
        companionSyncScheduled = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { [weak self] in
            guard let self else { return }
            self.companionSyncScheduled = false
            self.syncCompanions()
        }
    }

    private func syncCompanions(animated: Bool = true) {
        threads = app.threads(of: chatId)
        terminalCount = app.terminals.tabs(for: chatId).count
        syncLeftItems()
        if view.window != nil, navigationController?.topViewController === self { setPopGestures(enabled: drawerItem == nil) }
        syncTitle()
        let summary = activitySummary
        if summary.isEmpty != activity.isHidden { render(animated: animated) } else { syncActivity(summary) }
    }

    private var activitySummary: ActivitySummary {
        ActivitySummary(threads: threads, background: shown.background, terminals: terminalCount)
    }

    private func syncActivity(_ summary: ActivitySummary) {
        activity.configure(summary)
        companionsItem.badge = summary.asking > 0 ? {
            var badge = UIBarButtonItem.Badge.count(summary.asking)
            badge.backgroundColor = Palette.warning
            badge.foregroundColor = Palette.dual(.white, .black)
            return badge
        }() : summary.working > 0 ? {
            var badge = UIBarButtonItem.Badge.count(summary.working)
            badge.backgroundColor = Palette.accent
            badge.foregroundColor = .white
            return badge
        }() : nil
    }

    private func syncTitle() {
        let row = app.row(chatId)
        let line: NSAttributedString
        if let parentId {
            let lead = app.row(parentId)
            let device = row?.deviceName ?? lead?.deviceName
            let text = (["\u{21B3} \(lead?.title ?? "")"] + [device].compactMap { $0 }).joined(separator: " \u{00B7} ")
            line = NSAttributedString(string: text, attributes: [.font: Fonts.ui(.sans, 11), .foregroundColor: Palette.tertiary])
        } else {
            line = Self.placeLine(row, fallback: shown.subtitle)
        }
        titleView.configure(mark: BrandMarks.image(for: row?.harness, side: 16), title: shown.title, line: line)
        titleView.isHidden = shown.title.isEmpty
    }

    private static func placeLine(_ row: SessionRow?, fallback: String) -> NSAttributedString {
        let font = Fonts.ui(.sans, 11)
        let plain: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: Palette.tertiary]
        let text = NSMutableAttributedString()
        if let name = row?.project?.name { text.append(NSAttributedString(string: name, attributes: plain)) }
        let separator = { if text.length > 0 { text.append(NSAttributedString(string: " \u{00B7} ", attributes: plain)) } }
        if let pr = row?.pullRequest {
            separator()
            let state: SessionRowVM.PR = switch pr.state { case .open: .open; case .merged: .merged; case .closed: .closed }
            let tone = PRBadgeView.tone(state)
            let icon = NSTextAttachment(image: PRIcon.image(side: 10).withTintColor(tone, renderingMode: .alwaysOriginal))
            icon.bounds = CGRect(x: 0, y: (font.capHeight - 10) / 2, width: 10, height: 10)
            text.append(NSAttributedString(attachment: icon))
            text.append(NSAttributedString(string: "\u{2009}\(pr.number)", attributes: [.font: Fonts.ui(.sansSemibold, 11), .foregroundColor: tone]))
        } else if let branch = row?.branch, !branch.isEmpty {
            separator()
            text.append(NSAttributedString(string: branch, attributes: plain))
        }
        return text.length > 0 ? text : NSAttributedString(string: fallback, attributes: plain)
    }

    func presentCompanion(_ vc: UIViewController) {
        if !isCompanion, let split = splitViewController as? SplitRootController, !split.isCollapsed {
            split.showCompanion(vc, for: chatId)
        } else {
            navigationController?.pushViewController(vc, animated: presentedViewController == nil)
        }
    }

    func openSideChat(_ id: String) {
        if embedded { return router?.openSession(id) ?? () }
        let vc = SessionViewController(app: app, chatId: id)
        vc.isCompanion = true
        presentCompanion(vc)
    }

    func showCompanions() {
        if !isCompanion, let split = splitViewController as? SplitRootController, !split.isCollapsed {
            split.toggleCompanions(for: chatId)
            return
        }
        openPane(.activity)
    }

    private var paneNav: UINavigationController?
    private var pane: SidePaneController? { paneNav?.viewControllers.first as? SidePaneController }

    private func togglePane() {
        if !isCompanion, let split = splitViewController as? SplitRootController, !split.isCollapsed { return showCompanions() }
        openPane()
    }

    /// The pane this chat opens, kept so its tabs hold their place.
    @discardableResult
    func openPane(_ tab: SidePaneController.Tab? = nil) -> DrawerTransition? {
        guard presentedViewController == nil, source != nil else { return nil }
        let row = app.row(chatId)
        let place = SidePaneController.Place(deviceId: row?.deviceId ?? "", projectId: row?.project?.id, chatId: chatId, cwd: row?.cwd)
        let pane = self.pane.flatMap { $0.place == place ? $0 : nil } ?? SidePaneController(app: app, place: place, source: source)
        let nav = pane.nav
        paneNav = nav
        pane.openChat = { [weak self] id in self?.openSideChat(id) }
        if let tab { pane.show(tab) }
        view.endEditing(true)
        pane.transition.open(nav, over: self)
        return pane.transition
    }

    private var expandedSplit: SplitRootController? {
        (splitViewController as? SplitRootController).flatMap { $0.isCollapsed ? nil : $0 }
    }

    func openTerminal() {
        guard expandedSplit != nil else {
            openPane(.terminal)
            return
        }
        let tabs = app.terminals.tabs(for: chatId)
        presentCompanion(TerminalViewController(app: app, chatId: chatId, tab: tabs.first(where: \.isLive)))
    }

    override var keyCommands: [UIKeyCommand]? {
        [
            UIKeyCommand(title: "Terminal", action: #selector(terminalCommand), input: "j", modifierFlags: .command),
            UIKeyCommand(title: "Activity", action: #selector(companionsCommand), input: "0", modifierFlags: [.command, .alternate]),
        ]
    }

    @objc private func terminalCommand() { openTerminal() }
    @objc private func companionsCommand() { showCompanions() }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        setAccessory(visible: false)
        syncLeftItems()
        syncNeedsYou(animated: false)
        // Coming back on screen (e.g. after a second copy of this chat was
        // popped and detached it): live again.
        if hasAppeared { source?.reattach() }
        composer.preferredDelivery = UserDefaults.standard.string(forKey: "followUpBehavior") == "steer" ? .steer : .queue
        if hasAppeared { render(animated: false) }
    }

    private var hasAppeared = false
    var relocating = false
    private var backgroundObserver: NSObjectProtocol?
    private var foregroundObserver: NSObjectProtocol?
    private var voiceBar: VoiceBarItem?
    private var voiceToken: AnyObject?
    private var hostsToken: AnyObject?
    private var rowToken: AnyObject?

    deinit {
        for case let observer? in [backgroundObserver, foregroundObserver] { NotificationCenter.default.removeObserver(observer) }
    }

    private func setAccessory(visible: Bool) {
        guard !embedded, let tabs = tabBarController as? MainTabController else { return }
        // Our bottom glass (composer stack) and the tab bar's glass never
        // overlap: the stack fades opposite to the tab bar, tracking an
        // interactive swipe-back too.
        let bottomStack = bottom
        let jumpButton = jump
        if transitionCoordinator != nil { bottomStack.alpha = visible ? 1 : 0 }
        tabs.transitionAccessory(visible: visible, with: transitionCoordinator, alongside: {
            if visible { jumpButton.alpha = 0 }
            bottomStack.alpha = visible ? 0 : 1
        }, completion: { cancelled in
            if cancelled { bottomStack.alpha = 1 }
        })
    }

    // MARK: Opening (loader, then the transcript)

    /// Shown while a pushed session loads.
    private let loader = StatusGlyph(.spinner)
    private var holdingTranscript = false
    private var landed = false

    override func viewIsAppearing(_ animated: Bool) {
        super.viewIsAppearing(animated)
        guard !hasAppeared, source == nil || (animated && transitionCoordinator != nil), list.alpha > 0 else { return }
        holdingTranscript = true
        list.alpha = 0
        if loader.superview == nil {
            loader.translatesAutoresizingMaskIntoConstraints = false
            view.insertSubview(loader, aboveSubview: wallpaper)
            NSLayoutConstraint.activate([
                loader.centerXAnchor.constraint(equalTo: view.centerXAnchor),
                loader.centerYAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerYAnchor, constant: -40),
                loader.widthAnchor.constraint(equalToConstant: 12),
                loader.heightAnchor.constraint(equalToConstant: 12),
            ])
            loader.transform = CGAffineTransform(scaleX: 1.75, y: 1.75)
        }
        loader.alpha = 0
        loader.accessibilityIdentifier = "session-loading"
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { [weak self] in
            guard let self, self.holdingTranscript, !self.reportedOpen else { return }
            self.loader.alpha = 1
        }
    }

    private var emptyNoticeRow: (stack: UIStackView, glyph: StatusGlyph, label: UILabel)?

    private func renderEmptyNotice(_ notice: SessionChrome.EmptyNotice?) {
        guard let notice else {
            emptyNoticeRow?.stack.isHidden = true
            return
        }
        if holdingTranscript {
            reportedOpen = true
            showTranscriptIfReady()
        }
        let row = emptyNoticeRow ?? makeEmptyNotice()
        emptyNoticeRow = row
        row.label.text = notice.text
        row.glyph.kind = notice.isWorking ? .spinner : .dot(Palette.warning)
        row.stack.isHidden = false
    }

    private func makeEmptyNotice() -> (stack: UIStackView, glyph: StatusGlyph, label: UILabel) {
        let glyph = StatusGlyph(.none)
        glyph.setContentHuggingPriority(.required, for: .horizontal)
        let label = UILabel()
        label.font = Fonts.ui(.sans, 14)
        label.textColor = Palette.tertiary
        label.numberOfLines = 0
        label.textAlignment = .center
        label.accessibilityIdentifier = "session-empty-notice"
        let stack = UIStackView(arrangedSubviews: [glyph, label])
        stack.axis = .horizontal
        stack.alignment = .center
        stack.spacing = 8
        stack.translatesAutoresizingMaskIntoConstraints = false
        stack.isUserInteractionEnabled = false
        view.insertSubview(stack, aboveSubview: source == nil ? wallpaper : list)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerYAnchor, constant: -40),
            stack.leadingAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 32),
            stack.trailingAnchor.constraint(lessThanOrEqualTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -32),
            glyph.widthAnchor.constraint(equalToConstant: 12),
            glyph.heightAnchor.constraint(equalToConstant: 12),
        ])
        return (stack, glyph, label)
    }

    private func showTranscriptIfReady() {
        guard holdingTranscript, landed, reportedOpen, !unfolding else { return }
        holdingTranscript = false
        list.settleEdgeEffect()
        let reveal = {
            self.list.alpha = 1
            self.loader.alpha = 0
        }
        if UIAccessibility.isReduceMotionEnabled { return reveal() }
        UIView.animate(withDuration: 0.18, delay: 0, options: [.curveEaseOut, .allowUserInteraction], animations: reveal)
    }

    #if DEBUG
    private static var debugCompanionShown = false
    private static var debugSendDone = false

    private func debugOpenCompanion(_ args: [String]) {
        func value(_ flag: String) -> String? {
            args.firstIndex(of: flag).flatMap { $0 + 1 < args.count ? args[$0 + 1] : nil }
        }
        if args.contains("-companions") || args.contains("-companions-large") {
            showCompanions()
        } else if let tab = value("-pane").flatMap(SidePaneController.Tab.init) {
            openPane(tab)
        } else if args.contains("-terminal") {
            let vc = TerminalViewController(app: app, chatId: chatId, tab: nil)
            vc.script = args.contains("-terminal-demo") ? ["git log --oneline -5", "cargo test -p zeron-veil"] : []
            presentCompanion(vc)
        } else if let tool = value("-subagent"), let row = app.sessionSubagents(chatId).first(where: { $0.id == tool || $0.docId?.hasSuffix(tool) == true }), let doc = row.docId {
            presentCompanion(SubagentViewController(app: app, parentId: chatId, docId: doc, title: row.title, running: row.state == .running))
        } else if let side = value("-side-chat") {
            openSideChat(side)
        }
    }
    #endif

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        hasAppeared = true
        landed = true
        // A transition that ended early can leave the foot faded out.
        if !arriving { bottom.alpha = 1 }
        app.openChatIds.insert(chatId)
        if embedded { app.markSeen(chatId) }
        if !isCompanion, !embedded { (splitViewController as? SplitRootController)?.sessionDidAppear(chatId) }
        list.settleEdgeEffect()
        landOnSought()
        setPopGestures(enabled: drawerItem == nil)
        #if DEBUG
        // Screenshots: open a companion once.
        let args = ProcessInfo.processInfo.arguments
        if !Self.debugCompanionShown, !isCompanion, parentId == nil {
            Self.debugCompanionShown = true
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) { [weak self] in self?.debugOpenCompanion(args) }
        }
        #endif
        if source != nil { settleOpening() } else { showTranscriptIfReady() }
        (tabBarController as? MainTabController)?.syncAccessory()
    }

    /// On screen with its chat loaded, whichever came last.
    private func settleOpening() {
        #if DEBUG
        let args = ProcessInfo.processInfo.arguments
        if !Self.debugSendDone, !isCompanion, let i = args.firstIndex(of: "-send-on-open"), i + 1 < args.count {
            Self.debugSendDone = true
            _ = source.send(text: args[i + 1], images: [], mode: .queue)
        }
        #endif
        landOnPage()
        showTranscriptIfReady()
        openRoutedPanel()
        if holdingTranscript {
            DispatchQueue.main.asyncAfter(deadline: .now() + 8) { [weak self] in
                guard let self, self.holdingTranscript else { return }
                self.reportedOpen = true
                self.showTranscriptIfReady()
            }
        }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        if editingQueueId != nil { endEdit(commit: nil) }
        saveDraft()
        setPopGestures(enabled: true)
        if isMovingFromParent { setAccessory(visible: true) }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        app.openChatIds.remove(chatId)
        if embedded { app.markSeen(chatId) }
        if relocating || navigationController?.viewControllers.contains(self) == true { return }
        if isMovingFromParent || navigationController == nil { teardown() }
    }

    override func didMove(toParent parent: UIViewController?) {
        super.didMove(toParent: parent)
        if parent == nil, !relocating { teardown() }
        if parent != nil { syncLeftItems() }
    }

    var opensDrawer: Bool { drawerItem != nil }

    /// Back leads where the session was opened: the chat it was opened over, else the sidebar.
    private func syncLeftItems() {
        guard !embedded else { return }
        let own = drawerItem
        drawerItem = overSession ? nil : mainShell.map { own ?? $0.drawerButton(excluding: chatId) }
        if let drawerItem {
            navigationItem.hidesBackButton = true
            if navigationItem.leftBarButtonItems?.first !== drawerItem { navigationItem.leftBarButtonItems = [drawerItem] }
        } else if let own {
            navigationItem.hidesBackButton = false
            if navigationItem.leftBarButtonItems?.contains(where: { $0 === own }) == true { navigationItem.leftBarButtonItems = nil }
        }
    }

    private var overSession: Bool {
        guard let stack = navigationController?.viewControllers, let i = stack.firstIndex(of: self), i > 0 else { return false }
        return stack[i - 1] is SessionViewController
    }

    private func setPopGestures(enabled: Bool) {
        guard !embedded, let nav = navigationController else { return }
        nav.interactivePopGestureRecognizer?.isEnabled = enabled
        nav.interactiveContentPopGestureRecognizer?.isEnabled = enabled
    }

    private var tornDown = false

    private func teardown() {
        guard !tornDown else { return }
        tornDown = true
        Self.liveSessions[chatId]?.removeAll { $0.session == nil || $0.session === self }
        if app.freshSideChats.contains(chatId), source?.isUnused == true, !Drafts.has(chatId), app.row(chatId)?.preview == nil {
            app.forgetFreshSideChat(chatId)
            app.delete(chatId)
        }
        if mainShell != nil, !isCompanion, !embedded { (splitViewController as? SplitRootController)?.sessionDidClose(chatId) }
        // Another copy of this chat may be on screen by now: detaching under it stops what it shows from updating.
        if Self.live(chatId) == nil { source?.detach() }
        engine.close()
        app.markSeen(chatId)
    }

    private var arriving = false

    func prepareArrival() {
        arriving = true
        loadViewIfNeeded()
        list.beginOwnTurn()
        list.alpha = 0
        bottom.alpha = 0
        view.layoutIfNeeded()
    }

    func arrivalComposerFrame(in window: UIWindow) -> CGRect? {
        view.layoutIfNeeded()
        return composer.convert(composer.bounds, to: window)
    }

    func arrivalBubbleFrame(in window: UIWindow) -> CGRect? {
        list.layoutIfNeeded()
        return list.firstUserBubble(in: window)
    }

    func revealArrivalComposer() { bottom.alpha = 1 }
    func revealArrivalTranscript() { list.alpha = 1 }
    func finishArrival() {
        arriving = false
        list.alpha = 1
        bottom.alpha = 1
    }

    private func perform(_ action: CardAction) {
        switch action {
        case let .consent(requestId, questionId, answer, _):
            source.answerConsent(requestId: requestId, questionId: questionId, answer: answer)
        case .enableComputer:
            composer.text = computerUseEnablingDraft(draft: composer.text)
            composer.becomeFirstResponder()
        case .openClaudeConfig:
            openClaudeConfig()
        case .openClaudeStatus:
            openClaudeConfig(tab: .status)
        case .openClaudePermissions:
            openClaudeConfig(query: "permission")
        case .openUsage:
            openUsage()
        case .openSettings:
            router?.showSettings()
        case .openDocs:
            let nav = UINavigationController(rootViewController: DocsViewController())
            if let s = nav.sheetPresentationController { s.detents = [.large()]; s.prefersGrabberVisible = true }
            present(nav, animated: true)
        case .compact:
            source.compact(focus: nil)
        case let .pickModel(id, label):
            source.applyChip(ChipWrite(model: id, modelLabel: label, reasoning: nil, permission: nil))
        case let .copyText(text):
            UIPasteboard.general.string = text
        case let .retryCard(messageId, command):
            source.retryClaudeCard(messageId: messageId, command: command)
        case .openClaudeHooks:
            openClaudeSettingsFile()
        case .exportChat:
            exportChat()
        }
    }

    private func openClaudeSettingsFile() {
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let file = try await self.source.claudeSettingsFile()
                let name = (file.path as NSString).lastPathComponent
                FileViewerController.present(title: name, path: file.path, text: file.text, from: self)
            } catch {
                let message: String
                switch error as? CoreError {
                case let .NotFound(text), let .HostError(text): message = text
                default: message = "Couldn't open Claude Code's settings.json. Try again."
                }
                Toast.show(message, in: self.view.window, above: self.bottom)
            }
        }
    }

    private func exportChat() {
        guard let export = source.exportMarkdown() else { return }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(export.fileName)
        do {
            try export.markdown.write(to: url, atomically: true, encoding: .utf8)
        } catch {
            Toast.show("Couldn't export the chat. Try again.", in: view.window, above: bottom)
            return
        }
        let share = UIActivityViewController(activityItems: [url], applicationActivities: nil)
        share.popoverPresentationController?.sourceView = bottom
        share.popoverPresentationController?.sourceRect = bottom.bounds
        present(share, animated: true)
    }

    private func openClaudeConfig(tab: ConfigTab = .config, query: String = "") {
        guard let panel = source.claudeConfigPanel() else { return }
        let sheet = ClaudeConfigSheet(panel: panel, tab: tab, query: query)
        sheet.applyChip = { [weak self] write in self?.source.applyChip(write) }
        sheet.openUsage = { [weak self] in self?.openUsage() }
        sheet.onCloseFailed = { [weak self] error in
            Toast.show("Couldn't add the settings summary: \(error)", in: self?.view.window, above: self?.bottom)
        }
        let nav = UINavigationController(rootViewController: sheet)
        nav.presentationController?.delegate = sheet
        if let s = nav.sheetPresentationController { s.detents = [.medium(), .large()]; s.prefersGrabberVisible = true }
        present(nav, animated: true)
    }

    private func openUsage() {
        guard let page = source.usagePage() else { return }
        presentPageSheet(page)
    }

    private func confirmBranch(_ offer: BranchOffer) {
        let sheet = UIAlertController(title: offer.title, message: "\(offer.context)\n\n\(offer.detail)", preferredStyle: .actionSheet)
        sheet.addAction(UIAlertAction(title: offer.option, style: offer.rewind ? .destructive : .default) { [weak self] _ in
            guard let self else { return }
            Task { @MainActor [weak self] in
                guard let self else { return }
                do {
                    if offer.rewind {
                        self.composer.text = try await self.source.rewind(to: offer.entryId)
                        self.composer.becomeFirstResponder()
                    } else {
                        let id = try await self.source.fork(from: offer.entryId)
                        (self.view.window?.rootViewController as? AppRouter)?.openSession(id)
                    }
                } catch {
                    Toast.show(Self.branchFailure(error, rewind: offer.rewind), in: self.view.window)
                }
            }
        })
        sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        sheet.popoverPresentationController?.sourceView = list
        present(sheet, animated: true)
    }

    private func openLimitCard(_ id: String) {
        let open: () -> Void = { [weak self] in (self?.view.window?.rootViewController as? AppRouter)?.openSession(id) }
        guard let card = source.limitCard(chatId: id) else {
            open()
            return
        }
        let sheet = LimitCardViewController(card: card)
        sheet.onResolve = { [weak self] choice in
            do {
                try await self?.source.resolveLimit(chatId: id, choice: choice)
                return true
            } catch {
                Toast.show(Self.hostFailure(error, fallback: "Couldn't reach the host. Try again."), in: self?.view.window)
                return false
            }
        }
        sheet.onOpenChat = open
        let nav = UINavigationController(rootViewController: sheet)
        if let s = nav.sheetPresentationController { s.detents = [.medium(), .large()]; s.prefersGrabberVisible = true }
        present(nav, animated: true)
    }

    private func openInfo() {
        let info = SessionInfoViewController(sources: engine.frame().sources())
        info.loadUsage = { [weak self] in await self?.source.chatUsage() }
        info.loadChanges = { [weak self] in await self?.source.chatChanges() }
        info.openChanges = { [weak self, weak info] title in
            guard let self, let info else { return }
            self.source.openChanges(from: info, title: title)
        }
        info.openSource = { [weak self, weak info] item in
            guard let info, let load = self?.source.openImage(item.reference) else { return }
            info.present(ImageViewer(load: load, source: info.view), animated: true)
        }
        let nav = UINavigationController(rootViewController: info)
        if let s = nav.sheetPresentationController { s.detents = [.medium(), .large()]; s.prefersGrabberVisible = true }
        present(nav, animated: true)
    }

    private func openAgentTerminal() {
        guard expandedSplit != nil else {
            openPane(.terminal)
            return
        }
        let nav = UINavigationController(rootViewController: AgentTerminalViewController(source: source))
        if let s = nav.sheetPresentationController { s.detents = [.medium(), .large()]; s.selectedDetentIdentifier = .large; s.prefersGrabberVisible = true }
        present(nav, animated: true)
    }

    private func run(_ command: WorkspaceCommand) {
        switch command {
        case .model: composer.openModelCard()
        case .new: router?.presentNewSession(prompt: nil)
        case .resume: router?.showSearch()
        case .settings: router?.showSettings()
        case .diff:
            Task { @MainActor [weak self] in
                guard let self else { return }
                guard let changes = await self.source.chatChanges() else {
                    return Toast.show("No changes in this chat yet", in: self.view.window, above: self.bottom)
                }
                self.source.openChanges(from: self, title: changes.title)
            }
        case .files:
            composer.beginFileMention()
        case .terminal: openAgentTerminal()
        case .rename: renameChat()
        case .stop: source.stop()
        }
    }

    private func renameChat() {
        let alert = UIAlertController(title: "Rename Session", message: nil, preferredStyle: .alert)
        alert.addTextField { [weak self] field in field.text = self.flatMap { $0.app.row($0.chatId)?.title } }
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: "Rename", style: .default) { [weak self] _ in
            let title = alert.textFields?.first?.text?.trimmingCharacters(in: .whitespaces) ?? ""
            guard let self, !title.isEmpty else { return }
            self.app.rename(self.chatId, title)
        })
        present(alert, animated: true)
    }

    private func openProjectActions() {
        guard expandedSplit != nil else {
            openPane(.run)
            return
        }
        let actions = ProjectActionsViewController(source: source)
        actions.openTerminal = { [weak actions] id in
            actions?.navigationController?.pushViewController(AgentTerminalViewController(source: self.source, terminalId: id), animated: true)
        }
        let nav = UINavigationController(rootViewController: actions)
        if let s = nav.sheetPresentationController { s.detents = [.medium(), .large()]; s.prefersGrabberVisible = true }
        present(nav, animated: true)
    }

    private func openRun(_ turn: String, from view: UIView) {
        let run = ControlRunViewController(
            run: { [weak self] in self?.source.controlRun(turn) },
            picture: { [weak self] seq in await self?.source.controlPicture(turn, seq) },
            onStop: { [weak self] in self?.stopRun() },
            source: view
        )
        runView = run
        present(run, animated: true)
    }

    private func stopRun() {
        Task { @MainActor [weak self] in
            do {
                try await self?.source.stopControl()
            } catch {
                Toast.show(Self.hostFailure(error, fallback: "Couldn't reach the host. Try again."), in: self?.view.window)
            }
        }
    }

    private func openRoutedPanel() {
        let args = ProcessInfo.processInfo.arguments
        guard !routedPanel, let i = args.firstIndex(of: "-route"), i + 1 < args.count else { return }
        let parts = args[i + 1].dropFirst(5).split(separator: "/", maxSplits: 1).map(String.init)
        guard args[i + 1].hasPrefix("chat:"), parts.count == 2, parts[0] == chatId else { return }
        routedPanel = true
        switch parts[1] {
        case "terminal": openAgentTerminal()
        case "actions": openProjectActions()
        default: break
        }
    }

    private func limitActions() {
        guard let limit = shown.limitPill else { return }
        let sheet = UIAlertController(title: limit.text, message: nil, preferredStyle: .actionSheet)
        let run = { [weak self] (work: @escaping (SessionSource) async throws -> Void) in
            _ = Task { @MainActor in
                guard let self else { return }
                do { try await work(self.source) } catch {
                    Toast.show(Self.hostFailure(error, fallback: "Couldn't reach the host. Try again."), in: self.view.window)
                }
            }
        }
        let id = chatId
        if let model = limit.switchTo {
            sheet.addAction(UIAlertAction(title: "Switch to \(model)", style: .default) { _ in
                run { try await $0.resolveLimit(chatId: id, choice: "switch") }
            })
        }
        if let action = limit.action {
            sheet.addAction(UIAlertAction(title: action, style: .default) { _ in
                run { try await $0.setLimitResume(chatId: id, auto: !limit.auto) }
            })
        }
        sheet.addAction(UIAlertAction(title: "Close", style: .cancel))
        sheet.popoverPresentationController?.sourceView = notice
        present(sheet, animated: true)
    }

    private static func hostFailure(_ error: Error, fallback: String) -> String {
        switch error as? CoreError {
        case let .NotFound(text), let .HostError(text): text
        default: fallback
        }
    }

    private func openSkill(_ name: String, path: String?) {
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let file = try await self.source.skillFile(name: name, path: path)
                FileViewerController.present(title: name, path: file.path, text: file.text, from: self)
            } catch {
                let message: String
                switch error as? CoreError {
                case let .NotFound(text), let .HostError(text): message = text
                default: message = "Couldn't open \(name)'s SKILL.md. Try again."
                }
                Toast.show(message, in: self.view.window)
            }
        }
    }

    private static func branchFailure(_ error: Error, rewind: Bool) -> String {
        if case let .HostError(message) = error as? CoreError { return message }
        return rewind ? "Couldn't rewind. Try again." : "Couldn't fork. Try again."
    }

    @objc private func dismissComposer() {
        if composer.textView.isFirstResponder { composer.resignFirstResponder() }
    }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        if g.view === list, composer.convert(composer.bounds, to: list).insetBy(dx: -16, dy: -12).contains(touch.location(in: list)) { return false }
        var v = touch.view
        while let view = v, view !== list {
            if view is UIControl { return false }
            v = view.superview
        }
        return true
    }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
        other.view.map { $0 === list || $0.isDescendant(of: list) } ?? false
    }

    private let bottomFade = EdgeFadeOverlay()

    override func viewWillLayoutSubviews() {
        super.viewWillLayoutSubviews()
        bottomRest?.constant = -composerRestGap
        askCap?.constant = max(view.bounds.height * 0.55, min(300, view.bounds.height * 0.9))
    }

    private let wallpaper = WallpaperView()

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        wallpaper.frame = view.bounds
        guard source != nil else { return }
        let covered = view.bounds.maxY - bottom.frame.minY + 8
        let inset = max(0, covered - view.safeAreaInsets.bottom)
        if abs(list.contentInset.bottom - inset) > 0.5 {
            let following = list.following
            list.contentInset.bottom = inset
            list.verticalScrollIndicatorInsets.bottom = inset
            if following { list.contentOffset.y = list.maxOffsetY }
            list.keepHeld()
        }
    }

    private var askCap: NSLayoutConstraint!

    private func setAskFolded(_ folded: Bool) {
        foldedAsk = folded ? shown.ask?.id : nil
        render(animated: true)
    }

    private func answeredNote(_ ask: SessionChrome.Ask, _ answers: QuestionPanel.Answers) -> String {
        guard let labels = answers.first?.labels else {
            return "Skipped, \(app.row(chatId)?.harnessLabel ?? "the agent") goes on without an answer"
        }
        guard let approval = ask.approval, let options = ask.questions.first?.options else { return "Answer sent" }
        return labels == [options[Int(approval.allow)]] ? "Allowed" : "Denied"
    }

    /// As the desktop: refused while the agent waits on an answer, else sent as the composer's own words are.
    private func sendFromVisual(_ text: String) -> Bool {
        if shown.ask != nil, !shown.running {
            Toast.show("Answer the agent's question first: that wasn't sent.", in: view.window, above: bottom)
            return false
        }
        guard !cloudOutOfCredits else {
            notice.nudge()
            return false
        }
        let running = shown.running
        let steers = running && composer.canSteer && composer.preferredDelivery == .steer
        guard source.sendAlone(text: text, mode: steers ? .steer : .queue) else {
            Toast.show("Couldn't send. Try again.", in: view.window, above: bottom)
            return false
        }
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        view.endEditing(true)
        if running, !steers { list.expectQueuedTurn() } else { list.beginOwnTurn() }
        return true
    }

    private var editingQueueId: String?
    private var stashedDraft = ""
    private var stashedImages: [StagedImage] = []
    private var stashed = false

    private func saveDraft() {
        guard source != nil else { return }
        Drafts.save(chatId, stashed ? stashedDraft : composer.text, images: stashed ? stashedImages : composer.images)
    }

    private var takingBack = false

    /// A message the host took and lost may have run there, so it comes back to the composer
    /// and only the person sends it again. The rest go out again by themselves.
    private func retry() {
        let lost = source.lostSends
        guard !lost.isEmpty else { return source.retryDelivery() }
        guard !takingBack else { return }
        takingBack = true
        Task { @MainActor [weak self] in
            defer { self?.takingBack = false }
            for send in lost {
                guard let files = try? await self?.source.files(of: send) else {
                    Toast.show("Couldn't get this message's files back. Try again when the host is online.", in: self?.view.window, above: self?.bottom)
                    return
                }
                guard let self, self.view.window != nil, self.editingQueueId == nil else { return }
                guard files.count <= self.composer.room else {
                    Toast.show("This message's files don't fit next to the ones in your draft.", in: self.view.window, above: self.bottom)
                    return
                }
                guard self.source.takeBack(send) else { continue }
                if !send.visibleText.isEmpty { self.appendToComposer(send.visibleText) }
                self.composer.addImages(files)
                self.composer.becomeFirstResponder()
            }
            self?.source.retryDelivery()
        }
    }

    private var editPending = false

    private func beginEdit(_ id: String) {
        guard !editPending else { return }
        editPending = true
        let switching = editingQueueId != nil
        if switching {
            editingQueueId = nil
            restoreStash()
            composer.placeholder = shown.placeholder
            render(animated: true)
        }
        Task { @MainActor in
            defer { editPending = false }
            if switching { await source.finishEdit(text: nil) }
            guard let text = await source.beginEdit(id) else {
                let alert = UIAlertController(title: "Can't edit right now", message: "Another device is editing this message, or it was just sent.", preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: "OK", style: .default))
                present(alert, animated: true)
                return
            }
            guard view.window != nil else {
                await source.finishEdit(text: nil)
                return
            }
            if !stashed {
                stashedDraft = composer.text
                stashedImages = composer.images
                stashed = true
            }
            editingQueueId = id
            composer.images = []
            composer.text = text
            render(animated: true)
            composer.placeholder = "Edit queued message"
            composer.prediction = nil
            composer.becomeFirstResponder()
        }
    }

    private func restoreStash() {
        guard stashed else { return }
        composer.text = stashedDraft
        composer.images = stashedImages
        stashedImages = []
        stashed = false
    }

    private func endEdit(commit text: String?) {
        editingQueueId = nil
        restoreStash()
        composer.placeholder = shown.placeholder
        Task { await source.finishEdit(text: text) }
        render(animated: true)
    }

    func showLatest() { list.scrollToBottom(animated: false) }

    /// Opened under the drawer or a sheet, its soft edge never came: that scroll has to be seen.
    func uncovered() { list.stirEdgeEffect() }

    /// Opens on a message a search found, once the transcript has it.
    func seek(_ place: MessagePlace) {
        sought = place
        landedOnSought = false
        landOnSought(asked: true)
    }

    private func landOnSought(asked: Bool = false) {
        guard let place = sought else { return }
        // The person has scrolled off on their own.
        guard asked || landedOnSought || list.following else { return sought = nil }
        let landing = list.land(on: place, flash: hasAppeared)
        guard landing != .missing else { return }
        landedOnSought = true
        if landing == .opening {
            unfolding = true
            // (Opened from the sidebar, the chat stands on screen already, at its end.)
            holdingTranscript = true
            list.alpha = 0
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [weak self] in self?.unfolded() }
            return
        }
        if hasAppeared {
            sought = nil
            list.stirEdgeEffect()
        }
        unfolded()
    }

    private func unfolded() {
        guard unfolding else { return }
        unfolding = false
        showTranscriptIfReady()
    }

    private func applyFrame() {
        let frame = engine.frame()
        list.apply(frame)
        runView?.refresh()
        if holdingTranscript, !landedOnSought { list.scrollToBottom(animated: false) }
        landOnSought()
        if !reportedOpen, frame.rowCount() > 0 {
            reportedOpen = true
            // Pages and visuals get their height once they are drawn: the slide hides that, a chat that comes after it waits for it.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { [weak self] in self?.showTranscriptIfReady() }
            let ms = (CACurrentMediaTime() - openedAt) * 1000
            let json = String(format: "{\"openMs\":%.1f,\"rows\":%d,\"layoutPassMs\":%.2f}", ms, frame.rowCount(), Double(frame.buildMicros()) / 1000)
            NSLog("OPEN %@", json)
            if ProcessInfo.processInfo.arguments.contains("-measureopen") {
                let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
                try? json.write(to: docs.appendingPathComponent("open.json"), atomically: true, encoding: .utf8)
            }
        }
    }

    private func setJumpVisible(_ visible: Bool) {
        guard (jump.alpha > 0.5) != visible else { return }
        UIView.animate(withDuration: 0.35, delay: 0, usingSpringWithDamping: 0.8, initialSpringVelocity: 0, options: [.allowUserInteraction, .beginFromCurrentState]) {
            self.jump.alpha = visible ? 1 : 0
            self.jump.transform = visible ? .identity : CGAffineTransform(scaleX: 0.6, y: 0.6)
        }
    }

    private var cloudToken: AnyObject?

    private var isCloud: Bool { app.row(chatId)?.isCloud == true }

    private var cloudOutOfCredits: Bool { isCloud && app.cloud.outOfCredits }

    private func settled(_ banner: SessionChrome.Banner) -> SessionChrome.Banner {
        guard banner == .sending(progress: nil) else {
            sendingSince = nil
            return banner
        }
        guard let since = sendingSince else {
            let since = Date()
            sendingSince = since
            DispatchQueue.main.asyncAfter(deadline: .now() + Self.sendingQuiet) { [weak self] in
                guard let self, self.sendingSince == since else { return }
                self.render(animated: true)
            }
            return .none
        }
        return Date().timeIntervalSince(since) < Self.sendingQuiet ? .none : banner
    }

    private func cloudBanner(_ banner: SessionChrome.Banner) -> SessionChrome.Banner {
        guard case .notDelivered = banner, isCloud else { return banner }
        let cloud = app.cloud
        cloud.refreshSessions()
        if cloud.outOfCredits {
            return .none
        }
        if let error = cloud.sessionError(chat: chatId, device: app.row(chatId)?.deviceId) {
            return .failed("Cloud machine: \(error) · Tap to retry")
        }
        return banner
    }

    /// Opened from a page another chat shows, this one starts at it once its rows are laid out.
    private func landOnPage() {
        guard let landing = PageLanding.next, landing.chatId == chatId else { return }
        PageLanding.next = nil
        Task { @MainActor [weak self] in
            for _ in 0 ..< 40 {
                guard let self, !self.list.isDragging else { return }
                if self.list.reveal(page: landing.card) {
                    self.landedOnSought = true
                    return
                }
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    private func syncPicks() {
        composer.picks = picks.waiting.map { .init(title: $0.title, detail: $0.leftLabel, drafted: picks.drafted) }
        composer.goesTo = picks.threads.map { thread in
            let row = app.row(thread.chatId)
            return .init(id: thread.chatId, title: row?.title ?? thread.name, harness: row?.harness)
        }
    }

    private func render(animated wanted: Bool) {
        guard source != nil else { return }
        let animated = wanted && view.window != nil && UIApplication.shared.applicationState != .background
        var c = source.chrome
        if let placeholder, !c.closed { c.placeholder = placeholder }
        if c.banner == .none, let notice = followUpNotice(queueing: composer.isQueueing, steer: composer.preferredDelivery == .steer, canSteer: c.canSteer) {
            c.banner = .notice(notice)
        }
        let old = shown
        shown = c
        if let error = c.error, error != old.error {
            Toast.show(error, in: view.window)
            DispatchQueue.main.async { self.source.clearQueueError() }
        }
        if c.title != old.title || c.subtitle != old.subtitle || navigationItem.title == nil {
            navigationItem.title = c.title
            titleView.menu = sessionMenu(title: c.title, subtitle: c.subtitle)
        }
        syncTitle()
        picks.update(pages: c.pickPages)
        list.uploadProgress = c.uploadProgress
        renderEmptyNotice(c.emptyNotice)
        composer.running = c.running
        composer.resumable = c.resumable
        composer.canSteer = c.canSteer
        composer.placeholder = c.placeholder
        composer.closed = c.closed
        composer.prediction = editingQueueId == nil ? c.prediction : nil
        composer.controls = c.controls
        composer.comments = c.comments
        composer.accessMenu = { [weak self] in self?.source.accessMenu() }
        if c.queue.isEmpty { queueOpen = false }
        let banner: SessionChrome.Banner = editingQueueId != nil ? .editing : settled(cloudBanner(c.banner))
        let credits = editingQueueId == nil && cloudOutOfCredits
        notice.show(banner, credits: credits)
        let summary = activitySummary
        syncActivity(summary)
        if c.ask?.id != foldedAsk { foldedAsk = nil }
        let asking = c.ask != nil && foldedAsk == nil
        let noticeWanted = credits || banner != .none
        let queueWanted = !c.queue.isEmpty && !asking && (queueOpen || editingQueueId != nil)
        let queuePillWanted = !c.queue.isEmpty && !asking
        let rowWanted = !summary.isEmpty || queuePillWanted
        let queueFlip = queue.isHidden == queueWanted
        let structural = old.queue.count != c.queue.count || notice.isHidden == noticeWanted || pillRow.isHidden == rowWanted || queueFlip || (old.move == nil) != (c.move == nil)
        queuePill.configure(count: c.queue.count)
        queuePill.setOpen(queueWanted, animated: animated)
        let changes = {
            let hide = { (v: UIView, hidden: Bool) in if v.isHidden != hidden { v.isHidden = hidden } }
            hide(self.queue, !queueWanted)
            self.queue.alpha = queueWanted ? 1 : 0
            self.queue.configure(c.queue)
            hide(self.notice, !noticeWanted)
            hide(self.activity, summary.isEmpty)
            hide(self.queuePill, !queuePillWanted)
            hide(self.pillRow, !rowWanted)
            self.moveNotice.configure(c.move, canOpen: c.moveChatId != nil)
            hide(self.moveNotice, c.move == nil)
            self.bottom.layoutIfNeeded()
            self.view.layoutIfNeeded()
        }
        if animated, structural, UIAccessibility.isReduceMotionEnabled {
            UIView.transition(with: bottom, duration: 0.12, options: [.transitionCrossDissolve, .allowUserInteraction, .beginFromCurrentState], animations: changes)
        } else if animated, structural {
            UIView.animate(withDuration: 0.38, delay: 0, usingSpringWithDamping: 0.86, initialSpringVelocity: 0, options: [.allowUserInteraction, .beginFromCurrentState], animations: changes)
        } else {
            changes()
        }
        if let ask = c.ask {
            questions.configure(ask)
            dock.bar.text = questions.headline
        }
        dock.show(c.ask == nil ? .composer : asking ? .question : .folded, animated: animated) { [weak self] in
            self?.view.layoutIfNeeded()
        }
        // After the panel has its place: putting the keyboard away lays the screen out inside its own animation.
        if asking { composer.resignFirstResponder() } else { questions.endEditing(true) }
    }

    private func syncNeedsYou(animated: Bool) {
        guard source != nil else { return }
        let waiting = mainShell == nil && !embedded ? NeedsYou.waiting(app, excluding: chatId) : []
        let show = !waiting.isEmpty
        if show { needsYou.configure(waiting, app: app) }
        guard needsYouRow.isHidden == show else { return }
        let apply = {
            self.needsYouRow.isHidden = !show
            self.needsYou.alpha = show ? 1 : 0
            self.needsYou.transform = show ? .identity : CGAffineTransform(translationX: 0, y: 10).scaledBy(x: 0.92, y: 0.92)
            self.bottom.layoutIfNeeded()
            self.view.layoutIfNeeded()
        }
        guard animated, view.window != nil, !UIAccessibility.isReduceMotionEnabled else { return apply() }
        if show {
            needsYou.alpha = 0
            needsYou.transform = CGAffineTransform(translationX: 0, y: 10).scaledBy(x: 0.92, y: 0.92)
        }
        UIView.animate(withDuration: 0.42, delay: 0, usingSpringWithDamping: 0.72, initialSpringVelocity: 0, options: [.allowUserInteraction, .beginFromCurrentState], animations: apply)
    }

    private func openNeedsYou() {
        let editing = composer.textView.isFirstResponder
        composer.resignFirstResponder()
        NeedsYou.present(app: app, from: self, excluding: chatId, source: needsYou, onClose: { [weak self] in
            guard let self, editing, self.view.window != nil, self.dock.shown != .question else { return }
            self.composer.becomeFirstResponder()
        })
    }

    private func compactAction() -> UIAction {
        let blocked = source.compactBlocked
        let action = UIAction(title: "Compact Context", subtitle: blocked, image: UIImage(systemName: "arrow.down.right.and.arrow.up.left")) { [weak self] _ in
            self?.source.compact(focus: nil)
        }
        if blocked != nil { action.attributes = .disabled }
        return action
    }

    private func offerCompaction(title: String, body: String) {
        let sheet = UIAlertController(title: title, message: body, preferredStyle: .actionSheet)
        sheet.addAction(UIAlertAction(title: "Compact", style: .default) { [weak self] _ in self?.source.compact(focus: nil) })
        sheet.addAction(UIAlertAction(title: "Keep full history", style: .cancel) { [weak self] _ in self?.source.keepFullHistory() })
        sheet.popoverPresentationController?.sourceView = notice
        present(sheet, animated: true)
    }

    /// Whether the bar is the vertical strip at the screen's edge (iPhone Duo).
    private var onVerticalBar: Bool {
        #if compiler(>=6.4)
        if #available(iOS 27.1, *) { return traitCollection.verticalBarEdge != .unspecified }
        #endif
        return false
    }

    private func syncBarItems() {
        guard let voiceBar else { return }
        var items: [UIBarButtonItem] = [companionsItem]
        if app.voice.live { items.append(voiceBar.item) }
        if embedded {
            guard items.count != barItems.count || !zip(items, barItems).allSatisfy({ $0 === $1 }) else { return }
            barItems = items
            return onBarItemsChange?(items) ?? ()
        }
        let vertical = onVerticalBar
        if vertical != (navigationItem.additionalOverflowItems != nil) {
            navigationItem.additionalOverflowItems = vertical ? UIDeferredMenuElement.uncached { [weak self] done in
                guard let self else { return done([]) }
                done(self.sessionMenuItems(header: Self.menuHeader(title: self.shown.title, subtitle: self.shown.subtitle)))
            } : nil
        }
        let current = navigationItem.rightBarButtonItems ?? []
        guard current.count != items.count || !zip(current, items).allSatisfy({ $0 === $1 }) else { return }
        navigationItem.setRightBarButtonItems(items, animated: view.window != nil)
    }

    private func sessionMenu(title: String, subtitle: String) -> UIMenu {
        UIMenu(title: Self.menuHeader(title: title, subtitle: subtitle), children: [UIDeferredMenuElement.uncached { [weak self] done in
            done(self?.sessionMenuItems(header: nil) ?? [])
        }])
    }

    private static func menuHeader(title: String, subtitle: String) -> String {
        subtitle.isEmpty ? title : "\(title)\n\(subtitle)"
    }

    private func sessionMenuItems(header: String?) -> [UIMenuElement] {
        guard source != nil else { return [] }
        let vm = self.app.session(self.chatId)
        let pinned = vm?.pinned ?? false
        let companions = UIMenu(options: .displayInline, children: [
            UIAction(title: "New Thread From This Chat", image: UIImage(systemName: "bubble.left.and.text.bubble.right")) { _ in
                guard let id = self.app.newThread(from: self.chatId) else { return }
                self.openSideChat(id)
            },
            UIAction(title: "Fork This Chat", image: UIImage(systemName: "arrow.triangle.branch")) { _ in self.fork() },
        ])
        let items: [UIMenuElement?] = [
            self.leadAction(),
            companions,
            UIAction(title: pinned ? "Unpin" : "Pin", image: UIImage(systemName: pinned ? "pin.slash" : "pin")) { _ in self.app.setPinned(self.chatId, !pinned) },
            UIAction(title: "Session Info", image: UIImage(systemName: "info.circle")) { _ in self.openInfo() },
            UIAction(title: "Terminal", image: UIImage(systemName: "apple.terminal")) { _ in self.openAgentTerminal() },
            UIAction(title: "Project Actions", image: UIImage(systemName: "play.rectangle")) { _ in self.openProjectActions() },
            self.source.pullRequestMenu(),
            UIAction(title: "Copy Transcript", image: UIImage(systemName: "doc.on.doc")) { _ in
                UIPasteboard.general.string = self.engine.frame().plainText()
            },
            self.activityAction(),
            self.source.reviewAction(),
            self.source.handoffMenu { [weak self] id in self?.router?.openSession(id) },
            self.compactAction(),
            UIAction(title: "Archive", image: UIImage(systemName: "archivebox")) { _ in
                self.app.archive(self.chatId)
                self.leave()
            },
            UIAction(title: "Delete", image: UIImage(systemName: "trash"), attributes: .destructive) { _ in
                self.confirmDelete(app: self.app, self.chatId) { self.leave() }
            },
        ]
        let voice = self.app.voice.available && !self.app.voice.live
            ? [UIAction(title: "Voice", image: UIImage(systemName: "waveform")) { _ in self.openVoice(app: self.app, source: nil) }]
            : []
        let all: [UIMenuElement] = voice + items.compactMap { $0 }
        guard let header else { return all }
        return [UIMenu(title: header, options: .displayInline, children: all)]
    }

    private func leadAction() -> UIAction? {
        guard !overSession, let lead = parentId.flatMap(app.row) else { return nil }
        return UIAction(title: "Open Main Thread", subtitle: lead.title, image: UIImage(systemName: "arrow.turn.left.up")) { [weak self] _ in
            self?.router?.openSession(lead.id)
        }
    }

    private func activityAction() -> UIAction? {
        let summary = activitySummary
        guard !summary.isEmpty else { return nil }
        return UIAction(title: "Activity", subtitle: summary.line, image: UIImage(systemName: "square.stack.3d.up")) { [weak self] _ in
            self?.showCompanions()
        }
    }

    private func fork() {
        Toast.show("Forking…", in: view.window)
        Task { @MainActor in
            do {
                let id = try await app.forkSideChat(sourceId: chatId)
                UINotificationFeedbackGenerator().notificationOccurred(.success)
                openSideChat(id)
            } catch {
                Toast.show(CompanionsViewController.forkError(error), in: view.window)
            }
        }
    }

    private func leave() {
        if embedded { return }
        if isCompanion {
            if let nav = navigationController, nav.viewControllers.count > 1 {
                nav.popViewController(animated: true)
            } else {
                (splitViewController as? SplitRootController)?.closeCompanion(self)
            }
            return
        }
        if let split = splitViewController as? SplitRootController, !split.isCollapsed {
            split.showDraft(prompt: nil, focus: false)
        } else {
            navigationController?.popViewController(animated: true)
        }
    }
}

extension UIViewController {
    func confirmDelete(app: AppModel?, _ id: String, then: @escaping () -> Void) {
        guard let app else { return }
        let row = app.row(id)
        let title = row.map { $0.hasTitle ? $0.title : "New session" } ?? "This session"
        let message = row?.isCloud == true
            ? "\u{201C}\(title)\u{201D} and its Cloud machine will be permanently deleted, with anything not pushed from it. This can\u{2019}t be undone."
            : "\u{201C}\(title)\u{201D} will be permanently deleted. This can\u{2019}t be undone."
        let alert = UIAlertController(title: "Delete session?", message: message, preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: "Delete", style: .destructive) { _ in
            app.delete(id)
            then()
        })
        present(alert, animated: true)
    }

    func pinAboveKeyboard(_ bar: UIView) -> NSLayoutConstraint {
        view.keyboardLayoutGuide.usesBottomSafeArea = false
        let rest = bar.bottomAnchor.constraint(lessThanOrEqualTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -composerRestGap)
        let down = bar.bottomAnchor.constraint(equalTo: view.bottomAnchor)
        down.priority = .defaultLow
        NSLayoutConstraint.activate([
            bar.bottomAnchor.constraint(lessThanOrEqualTo: view.keyboardLayoutGuide.topAnchor, constant: -8),
            rest,
            down,
        ])
        return rest
    }

    var composerRestGap: CGFloat {
        guard mainShell == nil, let split = splitViewController as? SplitRootController,
              let window = view.window, let middle = split.sidebarToolbarMidY(in: window)
        else { return 8 }
        let y = view.convert(CGPoint(x: 0, y: middle), from: window).y
        let safeBottom = view.bounds.maxY - view.safeAreaInsets.bottom
        return (safeBottom - y - ComposerBar.restHeight / 2).rounded()
    }
}

final class MoveNotice: UIView {
    var onOpen: (() -> Void)?
    var onCancel: (() -> Void)?
    private let glass = Glass.surface()
    private let title = UILabel()
    private let detail = UILabel()
    private lazy var openButton = Self.button(id: "move-open", filled: true) { [weak self] in self?.onOpen?() }
    private lazy var cancelButton = Self.button(id: "move-cancel", filled: false) { [weak self] in self?.onCancel?() }

    override init(frame: CGRect) {
        super.init(frame: frame)
        glass.translatesAutoresizingMaskIntoConstraints = false
        addSubview(glass)
        title.font = Fonts.ui(.sansMedium, 14)
        title.numberOfLines = 0
        detail.font = Fonts.ui(.sans, 13)
        detail.textColor = Palette.secondary
        detail.numberOfLines = 0
        let labels = UIStackView(arrangedSubviews: [title, detail])
        labels.axis = .vertical
        labels.spacing = 2
        labels.setContentHuggingPriority(UILayoutPriority(1), for: .horizontal)
        let row = UIStackView(arrangedSubviews: [labels, cancelButton, openButton])
        row.alignment = .center
        row.spacing = 8
        row.translatesAutoresizingMaskIntoConstraints = false
        glass.contentView.addSubview(row)
        NSLayoutConstraint.activate([
            glass.topAnchor.constraint(equalTo: topAnchor),
            glass.bottomAnchor.constraint(equalTo: bottomAnchor),
            glass.leadingAnchor.constraint(equalTo: leadingAnchor),
            glass.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.topAnchor.constraint(equalTo: glass.contentView.topAnchor, constant: 8),
            row.bottomAnchor.constraint(equalTo: glass.contentView.bottomAnchor, constant: -8),
            row.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor, constant: 14),
            row.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor, constant: -6),
        ])
        accessibilityIdentifier = "move-notice"
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(_ banner: MoveBanner?, canOpen: Bool) {
        title.text = banner?.title
        title.textColor = banner?.failed == true ? Palette.danger : Palette.text
        detail.text = banner?.detail
        detail.isHidden = banner?.detail == nil
        openButton.configuration?.title = banner?.open
        openButton.isHidden = banner?.open == nil || !canOpen
        cancelButton.configuration?.title = banner?.cancel
        cancelButton.isHidden = banner?.cancel == nil
    }

    private static func button(id: String, filled: Bool, action: @escaping () -> Void) -> UIButton {
        var c: UIButton.Configuration = filled ? .filled() : .plain()
        c.baseBackgroundColor = Palette.text
        c.baseForegroundColor = filled ? Palette.background : Palette.text
        c.cornerStyle = .capsule
        c.contentInsets = NSDirectionalEdgeInsets(top: 6, leading: 12, bottom: 6, trailing: 12)
        c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { a in
            var a = a
            a.font = Fonts.ui(.sansSemibold, 13)
            return a
        }
        let button = UIButton(configuration: c, primaryAction: UIAction { _ in action() })
        button.setContentHuggingPriority(.required, for: .horizontal)
        button.setContentCompressionResistancePriority(.required, for: .horizontal)
        button.accessibilityIdentifier = id
        return button
    }
}

final class NoticeLine: UIControl {
    var onTap: (() -> Void)?
    var onAddCredits: (() -> Void)?
    var onDiscard: (() -> Void)?
    private(set) var banner: SessionChrome.Banner = .none
    private(set) var credits = false
    private let glass = Glass.surface(radius: 16)
    private let glyph = StatusGlyph(.none)
    private let label = UILabel()
    private let row = UIStackView()
    private lazy var button: UIButton = {
        var c = UIButton.Configuration.filled()
        c.title = "Add credits"
        c.baseBackgroundColor = Palette.text
        c.baseForegroundColor = Palette.background
        c.cornerStyle = .capsule
        c.contentInsets = NSDirectionalEdgeInsets(top: 5, leading: 11, bottom: 5, trailing: 11)
        c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { a in
            var a = a
            a.font = Fonts.ui(.sansSemibold, 12.5)
            return a
        }
        let button = UIButton(configuration: c, primaryAction: UIAction { [weak self] _ in self?.onAddCredits?() })
        button.setContentHuggingPriority(.required, for: .horizontal)
        button.setContentCompressionResistancePriority(.required, for: .horizontal)
        button.accessibilityIdentifier = "add-credits"
        return button
    }()
    private lazy var discard: UIButton = {
        var c = UIButton.Configuration.plain()
        c.image = UIImage(systemName: "xmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold))
        c.baseForegroundColor = Palette.secondary
        c.contentInsets = NSDirectionalEdgeInsets(top: 6, leading: 8, bottom: 6, trailing: 8)
        let button = UIButton(configuration: c, primaryAction: UIAction { [weak self] _ in self?.onDiscard?() })
        button.setContentHuggingPriority(.required, for: .horizontal)
        button.setContentCompressionResistancePriority(.required, for: .horizontal)
        button.accessibilityLabel = "Discard message"
        button.accessibilityIdentifier = "notice-discard"
        return button
    }()
    private var timer: Timer?

    override init(frame: CGRect) {
        super.init(frame: frame)
        glass.isUserInteractionEnabled = false
        glass.translatesAutoresizingMaskIntoConstraints = false
        addSubview(glass)
        label.font = Fonts.ui(.sans, 13)
        label.textColor = Palette.secondary
        label.numberOfLines = 3
        label.setContentHuggingPriority(UILayoutPriority(1), for: .horizontal)
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        glyph.setContentHuggingPriority(.required, for: .horizontal)
        button.isHidden = true
        discard.isHidden = true
        for v in [glyph, label, button, discard] as [UIView] { row.addArrangedSubview(v) }
        row.spacing = 9
        row.alignment = .center
        row.isLayoutMarginsRelativeArrangement = true
        row.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 9, leading: 13, bottom: 9, trailing: 13)
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            glass.topAnchor.constraint(equalTo: topAnchor),
            glass.bottomAnchor.constraint(equalTo: bottomAnchor),
            glass.leadingAnchor.constraint(equalTo: leadingAnchor),
            glass.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.topAnchor.constraint(equalTo: topAnchor),
            row.bottomAnchor.constraint(equalTo: bottomAnchor),
            row.leadingAnchor.constraint(equalTo: leadingAnchor),
            row.trailingAnchor.constraint(equalTo: trailingAnchor),
            glyph.widthAnchor.constraint(equalToConstant: 12),
            glyph.heightAnchor.constraint(equalToConstant: 12),
            heightAnchor.constraint(greaterThanOrEqualToConstant: 36),
        ])
        isAccessibilityElement = true
        accessibilityIdentifier = "session-notice"
        addAction(UIAction { [weak self] _ in self?.onTap?() }, for: .touchUpInside)
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ banner: SessionChrome.Banner, credits: Bool) {
        guard banner != self.banner || credits != self.credits else { return }
        self.banner = banner
        self.credits = credits
        update()
    }

    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        guard !isHidden, alpha > 0.01, isUserInteractionEnabled, self.point(inside: point, with: event) else { return nil }
        if !button.isHidden, let hit = button.hitTest(convert(point, to: button), with: event) { return hit }
        if !discard.isHidden, let hit = discard.hitTest(convert(point, to: discard), with: event) { return hit }
        return self
    }

    private enum Tone { case busy, idle, danger, warn, input }

    private func update() {
        timer?.invalidate()
        timer = nil
        button.isHidden = !credits
        let discardable: Bool = switch banner {
        case .sending, .notDelivered: !credits
        default: false
        }
        discard.isHidden = !discardable
        accessibilityCustomActions = discardable ? [UIAccessibilityCustomAction(name: "Discard message") { [weak self] _ in
            self?.onDiscard?()
            return true
        }] : nil
        row.directionalLayoutMargins.trailing = credits ? 8 : discardable ? 4 : 13
        isAccessibilityElement = !credits
        let tone: Tone
        if credits {
            tone = .danger
            label.text = "Out of Cloud credits"
        } else {
            switch banner {
            case .none:
                tone = .idle
                label.text = nil
            case let .working(since, word):
                tone = .busy
                let render = { [weak self] in
                    let secs = since.map { Int(Date().timeIntervalSince($0)) } ?? 0
                    self?.label.text = secs > 0 ? "\(word) · \(Self.elapsed(secs))" : "\(word)…"
                    self?.accessibilityLabel = self?.label.text
                }
                render()
                timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { _ in render() }
            case let .sending(progress):
                tone = .busy
                label.text = progress.map { "Sending to host… \(Int(($0 * 100).rounded(.down)))%" } ?? "Sending to host…"
            case .offline:
                tone = .idle
                label.text = "Offline — sends are saved"
            case let .reconnecting(secs):
                tone = .idle
                label.text = "Reconnecting in \(secs)s"
            case .notDelivered:
                tone = .danger
                label.text = "Not delivered · Tap to retry"
            case let .failed(message):
                tone = .danger
                label.text = message
            case .editing:
                tone = .input
                label.text = "Editing queued message · Tap to cancel"
            case let .limit(text):
                tone = .warn
                label.text = text
            case let .notice(message):
                tone = .idle
                label.text = message
            case let .offer(title, body):
                tone = .input
                label.text = "\(title) · \(body)"
            }
        }
        glyph.kind = switch tone {
        case .busy: .trailer
        case .idle: .dot(StatusTone.idle)
        case .danger: .dot(Palette.danger)
        case .warn: .dot(Palette.warning)
        case .input: .dot(StatusTone.input)
        }
        label.textColor = switch tone {
        case .danger: Palette.danger
        case .warn: Palette.warning
        case .busy, .idle, .input: Palette.secondary
        }
        accessibilityLabel = label.text
        accessibilityTraits = switch banner {
        case .notDelivered, .editing, .limit, .offer: .button
        default: .staticText
        }
    }

    func nudge() {
        UINotificationFeedbackGenerator().notificationOccurred(.warning)
        guard !UIAccessibility.isReduceMotionEnabled else { return }
        let shake = CAKeyframeAnimation(keyPath: "transform.translation.x")
        shake.values = [0, -8, 8, -5, 5, -2, 0]
        shake.duration = 0.4
        layer.add(shake, forKey: "nudge")
    }

    static func elapsed(_ s: Int) -> String {
        s < 60 ? "\(s)s" : s < 3600 ? "\(s / 60)m \(s % 60)s" : "\(s / 3600)h \(s / 60 % 60)m"
    }

    override func willMove(toWindow newWindow: UIWindow?) {
        super.willMove(toWindow: newWindow)
        if newWindow == nil { timer?.invalidate() } else { update() }
    }
}

final class SessionTitleView: UIButton {
    private let glass = Glass.surface(interactive: true)
    private let mark = UIImageView()
    private let title = UILabel()
    private let line = UILabel()
    private var detail = NSAttributedString()

    override init(frame: CGRect) {
        super.init(frame: frame)
        glass.isUserInteractionEnabled = false
        glass.translatesAutoresizingMaskIntoConstraints = false
        addSubview(glass)
        mark.contentMode = .scaleAspectFit
        mark.tintColor = Palette.text
        title.font = Fonts.ui(.sansSemibold, 13.5)
        title.textColor = Palette.text
        for l in [title, line] {
            l.lineBreakMode = .byTruncatingTail
            l.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        }
        let text = UIStackView(arrangedSubviews: [title, line])
        text.axis = .vertical
        text.spacing = 1
        let row = UIStackView(arrangedSubviews: [mark, text])
        row.spacing = 8
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            glass.topAnchor.constraint(equalTo: topAnchor),
            glass.bottomAnchor.constraint(equalTo: bottomAnchor),
            glass.leadingAnchor.constraint(equalTo: leadingAnchor),
            glass.trailingAnchor.constraint(equalTo: trailingAnchor),
            mark.widthAnchor.constraint(equalToConstant: 16),
            mark.heightAnchor.constraint(equalToConstant: 16),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -16),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
        translatesAutoresizingMaskIntoConstraints = false
        showsMenuAsPrimaryAction = true
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityIdentifier = "session-title"
        accessibilityHint = "Session menu"
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(mark image: UIImage?, title text: String, line detail: NSAttributedString) {
        guard image !== mark.image || title.text != text || !self.detail.isEqual(to: detail) else { return }
        self.detail = detail
        mark.image = image
        mark.isHidden = image == nil
        title.text = text
        line.attributedText = detail
        line.isHidden = detail.length == 0
        accessibilityLabel = text
        accessibilityValue = detail.string
        invalidateIntrinsicContentSize()
    }

    override var intrinsicContentSize: CGSize {
        let text = max(title.intrinsicContentSize.width, line.isHidden ? 0 : line.intrinsicContentSize.width)
        return CGSize(width: min(236, 12 + (mark.isHidden ? 0 : 24) + ceil(text) + 16), height: 42)
    }

    override func sizeThatFits(_ size: CGSize) -> CGSize { intrinsicContentSize }

    override var isHighlighted: Bool {
        didSet { alpha = isHighlighted ? 0.7 : 1 }
    }
}

enum Drafts {
    private static let key = "drafts"

    /// The demo (and the UI tests on it) keep drafts in memory only: one
    /// run's leftovers must not seed the next.
    static let persists = !ProcessInfo.processInfo.arguments.contains("-demo")
    private static var volatile: [String: String] = [:]
    private static var staged: [String: [StagedImage]] = [:]
    static let didChange = Notification.Name("DraftsDidChange")

    private static var all: [String: String] {
        get { persists ? (UserDefaults.standard.dictionary(forKey: key) as? [String: String]) ?? [:] : volatile }
        set { if persists { UserDefaults.standard.set(newValue, forKey: key) } else { volatile = newValue } }
    }

    static func load(_ chatId: String) -> String {
        all[chatId] ?? ""
    }

    static func images(_ chatId: String) -> [StagedImage] {
        staged[chatId] ?? []
    }

    static func has(_ chatId: String) -> Bool {
        all[chatId] != nil || staged[chatId] != nil
    }

    static func save(_ chatId: String, _ text: String, images: [StagedImage]? = nil) {
        let had = has(chatId)
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let kept = trimmed.isEmpty ? nil : text
        if all[chatId] != kept { all[chatId] = kept }
        if let images { staged[chatId] = images.isEmpty ? nil : images }
        if had != has(chatId) { NotificationCenter.default.post(name: didChange, object: nil) }
    }
}
