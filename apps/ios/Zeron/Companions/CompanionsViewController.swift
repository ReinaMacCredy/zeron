import UIKit

final class CompanionsViewController: UIViewController, UICollectionViewDelegate {
    enum Section: Int, CaseIterable {
        case needsYou, agents, chats, terminals, sideChats, review, earlier

        var title: String {
            switch self {
            case .needsYou: "Needs you"
            case .agents: "Agents in this turn"
            case .chats: "Chats it started"
            case .terminals: "Terminals"
            case .sideChats: "Side chats"
            case .review: "Review"
            case .earlier: "Earlier agents"
            }
        }
    }

    enum Action: Hashable {
        case newSideChat, fork, newTerminal
    }

    enum Item: Hashable {
        case header(Section)
        case run(String)
        case agent(String)
        case shell(String)
        case delegated(String)
        case sideChat(String)
        case terminal(ObjectIdentifier)
        case review
        case action(Action)
        case empty(Section)
        case summary, calm, sideCard, search, noMatch, room
        case ask(String)
        case heading(Section)
        case fold(Fold)
        case group(String)
        case more(Fold)
    }

    let app: AppModel
    let chatId: String
    var open: ((UIViewController) -> Void)?
    var openSideChat: ((String) -> Void)?
    var initialSection: Section?
    var close: (() -> Void)?
    private(set) var collectionView: UICollectionView!
    private(set) var dataSource: UICollectionViewDiffableDataSource<Section, Item>!
    private var subagents: [SubagentRow] = []
    private(set) var transcripts: [String: SubagentRow] = [:]
    private(set) var earlier: [String] = []
    private(set) var delegated: [String: SubagentRow] = [:]
    private(set) var kidOrder: [String] = []
    private(set) var runs: [String: AgentRunRow] = [:]
    private(set) var runOrder: [String] = []
    private(set) var shells: [String: ShellRow] = [:]
    private(set) var shellOrder: [String] = []
    private var background = SessionChrome.Background()
    private(set) var review: ReviewChipView?
    private var reviewers: Set<String> = []
    private(set) var askers: [String: Asker] = [:]
    private(set) var held: [String: (requestId: String, at: Date)] = [:]
    private(set) var sides: [String: SessionRowVM] = [:]
    private(set) var sideOrder: [String] = []
    private(set) var terminals: [ObjectIdentifier: TerminalTab] = [:]
    private(set) var terminalOrder: [ObjectIdentifier] = []
    private var tokens: [AnyObject] = []
    private var ticker: Timer?
    private(set) var forking = false
    /// The first tab of a chat's pane on iPhone; the iPad inspector otherwise.
    private let inPane: Bool
    var pane = PaneState()
    var harness: String? { app.row(chatId)?.harness }
    private lazy var handle: SessionHandle? = app.client.flatMap { client in
        client.session(chatId: chatId) ?? (try? client.openSession(chatId: chatId))
    }

    init(app: AppModel, chatId: String, inPane: Bool) {
        self.app = app
        self.chatId = chatId
        self.inPane = inPane
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        view.accessibilityIdentifier = "activity-sheet"
        navigationItem.title = "Activity"
        navigationItem.largeTitleDisplayMode = .never
        syncClose()
        var config = UICollectionLayoutListConfiguration(appearance: .plain)
        config.backgroundColor = .clear
        config.showsSeparators = false
        config.trailingSwipeActionsConfigurationProvider = { [weak self] path in self?.trailingSwipe(path) }
        collectionView = UICollectionView(frame: view.bounds, collectionViewLayout: UICollectionViewCompositionalLayout.list(using: config))
        collectionView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        collectionView.backgroundColor = .clear
        collectionView.delegate = self
        collectionView.accessibilityIdentifier = "companions"
        view.addSubview(collectionView)
        if inPane {
            collectionView.contentInset = UIEdgeInsets(top: 8, left: 0, bottom: Self.paneFoot, right: 0)
            collectionView.keyboardDismissMode = .onDrag
            followKeyboard()
        }
        dataSource = UICollectionViewDiffableDataSource(collectionView: collectionView, cellProvider: inPane ? paneCells() : inspectorCells())
        tokens.append(app.observeSession(chatId) { [weak self] in self?.scheduleReload() })
        tokens.append(app.observe { [weak self] in self?.scheduleReload() })
        tokens.append(app.terminals.observe { [weak self] chat in
            guard let self, chat == self.chatId else { return }
            self.scheduleReload()
        })
        reload(animated: false)
    }

    private func inspectorCells() -> (UICollectionView, IndexPath, Item) -> UICollectionViewCell? {
        let header = UICollectionView.CellRegistration<CompanionHeaderCell, Section> { [weak self] cell, _, section in
            cell.configure(title: section.title, button: self?.headerButton(section))
        }
        let run = UICollectionView.CellRegistration<RunCell, String> { [weak self] cell, _, id in
            guard let self, let row = self.runs[id] else { return }
            cell.configure(run: row, id: "activity-run-\(self.runOrder.firstIndex(of: id) ?? 0)", opens: self.opens(row), stoppable: row.canStop)
            cell.onStop = { [weak self] in self?.stopRun(id) }
        }
        let agent = UICollectionView.CellRegistration<CompanionCell, String> { [weak self] cell, _, id in
            guard let row = self?.transcripts[id] else { return }
            cell.configure(agent: row)
        }
        let shell = UICollectionView.CellRegistration<RunCell, String> { [weak self] cell, _, id in
            guard let self, let row = self.shells[id] else { return }
            cell.configure(shell: row, id: "activity-shell-\(self.shellOrder.firstIndex(of: id) ?? 0)")
            cell.onStop = { [weak self] in self?.stopRun(id) }
        }
        let reviewCell = UICollectionView.CellRegistration<RunCell, Item> { [weak self] cell, _, _ in
            guard let review = self?.review else { return }
            cell.configure(review: review)
            cell.onStop = { [weak self] in self?.stopReview() }
        }
        let delegatedCell = UICollectionView.CellRegistration<DelegatedAgentCell, String> { [weak self] cell, _, id in
            guard let self, let row = self.delegated[id] else { return }
            let ask = self.askers[id]?.ask
            cell.configure(row, ask: ask, held: ask != nil && self.held[id]?.requestId == ask?.requestId)
            cell.onAnswer = { [weak self] answer in self?.answer(id, answer) }
            cell.onStop = { [weak self] in self?.stopDelegated(id) }
        }
        let side = UICollectionView.CellRegistration<SessionCell, String> { [weak self] cell, _, id in
            guard let vm = self?.sides[id] else { return }
            cell.configure(vm)
            cell.accessibilityIdentifier = "companion-side-chat"
        }
        let terminal = UICollectionView.CellRegistration<CompanionCell, ObjectIdentifier> { [weak self] cell, _, id in
            guard let self, let tab = self.terminals[id] else { return }
            cell.configure(terminal: tab, host: self.app.deviceName(tab.ref.deviceId))
        }
        let action = UICollectionView.CellRegistration<CompanionCell, Action> { [weak self] cell, _, action in
            cell.configure(action: action, busy: action == .fork && self?.forking == true)
        }
        let empty = UICollectionView.CellRegistration<UICollectionViewListCell, Section> { cell, _, section in
            var c = UIListContentConfiguration.cell()
            c.text = switch section {
            case .sideChats: "Ask something on the side without derailing the main thread."
            case .terminals: "A shell on this session's computer, in its folder."
            case .needsYou, .agents, .chats, .review, .earlier: nil
            }
            c.textProperties.font = Fonts.ui(.sans, 14)
            c.textProperties.color = Palette.tertiary
            c.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 2, leading: 20, bottom: 8, trailing: 20)
            cell.contentConfiguration = c
            var bg = UIBackgroundConfiguration.clear()
            bg.backgroundColor = .clear
            cell.backgroundConfiguration = bg
        }
        return { cv, path, item in
            switch item {
            case let .header(s): cv.dequeueConfiguredReusableCell(using: header, for: path, item: s)
            case let .run(id): cv.dequeueConfiguredReusableCell(using: run, for: path, item: id)
            case let .agent(id): cv.dequeueConfiguredReusableCell(using: agent, for: path, item: id)
            case let .shell(id): cv.dequeueConfiguredReusableCell(using: shell, for: path, item: id)
            case .review: cv.dequeueConfiguredReusableCell(using: reviewCell, for: path, item: item)
            case let .delegated(id): cv.dequeueConfiguredReusableCell(using: delegatedCell, for: path, item: id)
            case let .sideChat(id): cv.dequeueConfiguredReusableCell(using: side, for: path, item: id)
            case let .terminal(id): cv.dequeueConfiguredReusableCell(using: terminal, for: path, item: id)
            case let .action(a): cv.dequeueConfiguredReusableCell(using: action, for: path, item: a)
            case let .empty(s): cv.dequeueConfiguredReusableCell(using: empty, for: path, item: s)
            case .summary, .calm, .sideCard, .search, .noMatch, .room, .ask, .heading, .fold, .group, .more: nil
            }
        }
    }

    var showsClose = false { didSet { if showsClose != oldValue, isViewLoaded { syncClose() } } }

    private func syncClose() {
        navigationItem.rightBarButtonItem = showsClose ? UIBarButtonItem(systemItem: .close, primaryAction: UIAction { [weak self] _ in
            self?.close?()
        }) : nil
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        if pane.stale { reload(animated: false) }
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        app.client?.warmDirect(chatId: chatId)
        ticker?.invalidate()
        ticker = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
        if let section = initialSection {
            initialSection = nil
            if let path = (inPane ? paneAnchor(section) : .header(section)).flatMap(dataSource.indexPath) {
                collectionView.scrollToItem(at: path, at: .top, animated: true)
            }
        }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        ticker?.invalidate()
    }

    private func tick() {
        if inPane {
            _ = readRoster()
            return refreshPane(animated: true)
        }
        let shape = (runOrder, shellOrder, review == nil)
        let changed = readRoster()
        guard shape == (runOrder, shellOrder, review == nil) else { return reload() }
        var s = dataSource.snapshot()
        let live = changed + delegated.filter { $0.value.state == .running }.map { Item.delegated($0.key) }
            + transcripts.filter { $0.value.state == .running }.map { Item.agent($0.key) }
        let shown = live.filter { s.indexOfItem($0) != nil }
        updateTitle()
        guard !shown.isEmpty else { return }
        s.reconfigureItems(shown)
        dataSource.apply(s, animatingDifferences: false)
    }

    private func headerButton(_ section: Section) -> UIButton? {
        guard section == .sideChats || section == .terminals else { return nil }
        let button = UIButton(configuration: {
            var c = UIButton.Configuration.glass()
            c.image = UIImage(systemName: "plus", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .bold))
            c.baseForegroundColor = Palette.text
            c.cornerStyle = .capsule
            c.contentInsets = NSDirectionalEdgeInsets(top: 6, leading: 6, bottom: 6, trailing: 6)
            return c
        }())
        if section == .sideChats {
            button.menu = UIMenu(children: [
                UIAction(title: "New Side Chat", image: UIImage(systemName: "bubble.left.and.text.bubble.right")) { [weak self] _ in self?.perform(.newSideChat) },
                UIAction(title: "Fork This Chat", image: UIImage(systemName: "arrow.triangle.branch")) { [weak self] _ in self?.perform(.fork) },
            ])
            button.showsMenuAsPrimaryAction = true
            button.accessibilityLabel = "Add side chat"
        } else {
            button.addAction(UIAction { [weak self] _ in self?.perform(.newTerminal) }, for: .touchUpInside)
            button.accessibilityLabel = "New terminal"
        }
        button.accessibilityIdentifier = "companions-add-\(section)"
        return button
    }

    private var reloadScheduled = false

    private func scheduleReload() {
        guard !reloadScheduled else { return }
        if inPane, navigationController?.viewIfLoaded?.window == nil {
            pane.stale = true
            return
        }
        reloadScheduled = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { [weak self] in
            self?.reloadScheduled = false
            self?.reload()
        }
    }

    private func readRoster() -> [Item] {
        let roster = handle?.backgroundRoster(nowMs: nowMs())
        let chip = handle?.composer().review
        let own = roster?.agents.filter { !$0.delegated || delegated[$0.taskId] == nil } ?? []
        reviewers = Set((roster?.agents ?? []).filter { $0.delegated && $0.review != nil }.map(\.taskId))
        let oldRuns = runs
        let oldShells = shells
        let oldReview = review
        runOrder = Self.unique(own.map(\.taskId))
        runs = Dictionary(own.map { ($0.taskId, $0) }, uniquingKeysWith: { a, _ in a })
        shellOrder = Self.unique((roster?.shells ?? []).map(\.taskId))
        shells = Dictionary((roster?.shells ?? []).map { ($0.taskId, $0) }, uniquingKeysWith: { a, _ in a })
        background = roster.map { SessionChrome.Background(roster: $0, review: chip) } ?? SessionChrome.Background()
        review = background.review ? chip : nil
        return runs.filter { oldRuns[$0.key] != $0.value }.map { .run($0.key) }
            + shells.filter { oldShells[$0.key] != $0.value }.map { .shell($0.key) }
            + (oldReview != review ? [.review] : [])
    }

    private static func unique(_ ids: [String]) -> [String] {
        var seen = Set<String>()
        return ids.filter { seen.insert($0).inserted }
    }

    private func reload(animated: Bool = true) {
        subagents = app.sessionSubagents(chatId)
        let kids = subagents.filter { $0.chatId != nil }
        let oldTranscripts = transcripts
        transcripts = Dictionary(subagents.filter { $0.chatId == nil }.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let sideRows: [SessionRowVM]
        if inPane {
            let children = app.client?.childSessions(parentId: chatId) ?? []
            pane.stale = false
            pane.lastActive = Dictionary(children.map { ($0.id, $0.lastActivityMs) }, uniquingKeysWith: { a, _ in a })
            sideRows = children.filter { !$0.archived && !$0.delegated }.map(AppModel.vm)
        } else {
            sideRows = app.sideChats(of: chatId)
        }
        sideOrder = Self.unique(sideRows.map(\.id))
        let tabs = app.terminals.tabs(for: chatId)
        terminalOrder = tabs.map(ObjectIdentifier.init)
        let oldDelegated = delegated
        delegated = Dictionary(kids.compactMap { r in r.chatId.map { ($0, r) } }, uniquingKeysWith: { a, _ in a })
        var changed = readRoster()
        changed += syncAskers().map { .delegated($0) }
        changed += delegated.filter { oldDelegated[$0.key] != $0.value }.map { .delegated($0.key) }
        let oldSides = sides
        sides = Dictionary(sideRows.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        changed += sides.filter { oldSides[$0.key] != $0.value }.map { .sideChat($0.key) }
        terminals = Dictionary(tabs.map { (ObjectIdentifier($0), $0) }, uniquingKeysWith: { a, _ in a })
        changed += tabs.map { .terminal(ObjectIdentifier($0)) }
        changed += transcripts.filter { oldTranscripts[$0.key] != $0.value }.map { .agent($0.key) }
        earlier = Self.unique(subagents.enumerated().filter { $0.element.chatId == nil && runs[$0.element.id] == nil }.sorted { a, b in
            let (ra, rb) = (a.element.state == .running, b.element.state == .running)
            return ra != rb ? ra : a.offset > b.offset
        }.map(\.element.id))

        kidOrder = Self.unique(kids.compactMap(\.chatId))
        if inPane { refreshPane(animated: animated) } else { applyInspector(changed, tabs, sideRows, animated: animated) }
        for case let page as ReviewReloading in navigationController?.viewControllers ?? [] { page.reload() }
    }

    private func applyInspector(_ touched: [Item], _ tabs: [TerminalTab], _ sideRows: [SessionRowVM], animated: Bool) {
        let asking = kidOrder.filter { id in delegated[id].map { $0.asks && $0.state == .running } ?? false }
        let others = kidOrder.filter { !asking.contains($0) }
        var s = NSDiffableDataSourceSnapshot<Section, Item>()
        func add(_ section: Section, _ items: [Item]) {
            guard !items.isEmpty else { return }
            s.appendSections([section])
            s.appendItems([.header(section)] + items, toSection: section)
        }
        add(.needsYou, asking.map(Item.delegated))
        let started = runOrder.filter { runs[$0]?.delegated == true }
        add(.agents, runOrder.filter { !started.contains($0) }.map(Item.run) + shellOrder.map(Item.shell))
        add(.chats, others.map(Item.delegated) + started.map(Item.run))
        add(.terminals, tabs.isEmpty ? [.empty(.terminals), .action(.newTerminal)] : tabs.map { .terminal(ObjectIdentifier($0)) })
        add(.sideChats, sideRows.isEmpty ? [.empty(.sideChats), .action(.newSideChat), .action(.fork)] : sideRows.map { .sideChat($0.id) })
        add(.review, review == nil ? [] : [.review])
        add(.earlier, earlier.map(Item.agent))
        let existing = Set(s.itemIdentifiers)
        s.reconfigureItems(Array(Set(touched)).filter { existing.contains($0) && dataSource.snapshot().indexOfItem($0) != nil })
        dataSource.apply(s, animatingDifferences: animated && view.window != nil)
        updateTitle()
    }

    private func updateTitle() {
        let summary = ActivitySummary(children: subagents, background: background, terminals: terminals.count, sideChats: sides.count)
        if navigationItem.subtitle != summary.line { navigationItem.subtitle = summary.line }
    }

    func opens(_ run: AgentRunRow) -> Bool {
        run.review != nil || run.delegated || transcripts[run.taskId]?.docId != nil
    }

    private func push(_ vc: UIViewController) {
        navigationController?.pushViewController(vc, animated: true)
    }

    func stopReview() {
        guard let handle else { return }
        Task { @MainActor [weak self] in
            do { try await handle.stopReview() } catch { ReviewUI.failure(error, in: self) }
            self?.reload()
        }
    }

    func stopRun(_ taskId: String) {
        guard let handle else { return }
        BackgroundRuns.stop(handle, taskId: taskId, delegated: runs[taskId]?.delegated ?? false, present: { [weak self] in self?.present($0, animated: true) }) { [weak self] in
            self?.reload()
            if self?.inPane == true { Toast.show("Stopped", in: self?.view.window) }
        }
    }

    final class Asker {
        let handle: SessionHandle
        let opened: Bool
        var ask: DelegatedAsk?
        var token: AnyObject?
        init(handle: SessionHandle, opened: Bool) {
            self.handle = handle
            self.opened = opened
        }
    }

    private func syncAskers() -> [String] {
        var changed: [String] = []
        let asking = Set(delegated.filter { $0.value.asks && $0.value.state == .running }.keys)
        for id in askers.keys where !asking.contains(id) {
            release(id)
            changed.append(id)
        }
        for id in asking {
            if askers[id] == nil {
                guard let client = app.client else { continue }
                let existing = client.session(chatId: id)
                guard let handle = existing ?? (try? client.openSession(chatId: id)) else { continue }
                let asker = Asker(handle: handle, opened: existing == nil)
                asker.token = app.observeSession(id) { [weak self] in self?.scheduleReload() }
                askers[id] = asker
            }
            guard let asker = askers[id] else { continue }
            let ask = DelegatedAsk(asker.handle.composer().openInput)
            if ask != asker.ask {
                asker.ask = ask
                changed.append(id)
            }
            if let h = held[id], h.requestId != ask?.requestId { held[id] = nil }
        }
        return changed
    }

    private func release(_ id: String) {
        guard let asker = askers.removeValue(forKey: id) else { return }
        held[id] = nil
        if asker.opened, SessionViewController.live(id) == nil {
            app.client?.closeSession(chatId: id)
        }
    }

    func answer(_ id: String, _ answer: DelegatedAgentCell.Answer) {
        if case .openChat = answer { return openSideChat?(id) ?? () }
        guard let asker = askers[id], let ask = asker.ask, held[id] == nil else { return }
        let label: String = switch answer {
        case .allow: "Yes"
        case .deny: "No"
        case let .option(o): o
        case .openChat: ""
        }
        do {
            try asker.handle.respondInput(requestId: ask.requestId, answers: [UserInputAnswer(questionId: ask.questionId, labels: [label])])
        } catch {
            NSLog("answer subagent failed: \(error)")
            return Toast.show("Couldn't answer it", in: view.window)
        }
        held[id] = (ask.requestId, Date())
        if inPane { pane.answered.insert(id) }
        reconfigure(.delegated(id))
        DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in
            guard let self, let h = self.held[id], h.requestId == ask.requestId else { return }
            self.held[id] = nil
            self.pane.answered.remove(id)
            self.reconfigure(.delegated(id))
        }
    }

    func stopDelegated(_ id: String) {
        guard let client = app.client else { return }
        let handle = askers[id]?.handle ?? client.session(chatId: id) ?? (try? client.openSession(chatId: id))
        do {
            guard let handle else { throw CoreError.Closed }
            try handle.interrupt()
            if inPane { Toast.show("Stopped", in: view.window) }
        } catch {
            NSLog("stop subagent failed: \(error)")
            Toast.show("Couldn't stop it", in: view.window)
        }
    }

    deinit {
        MainActor.assumeIsolated {
            for id in askers.keys { release(id) }
        }
    }

    func collectionView(_ collectionView: UICollectionView, willDisplay cell: UICollectionViewCell, forItemAt indexPath: IndexPath) {
        if inPane, let item = dataSource.itemIdentifier(for: indexPath) { show(item, in: cell) }
    }

    func collectionView(_ collectionView: UICollectionView, shouldSelectItemAt indexPath: IndexPath) -> Bool {
        switch dataSource.itemIdentifier(for: indexPath) {
        case .header, .empty, .summary, .calm, .search, .noMatch, .room, .heading, nil: false
        case let .run(id): runs[id].map(opens) ?? false
        case let .agent(id): transcripts[id]?.docId != nil
        default: true
        }
    }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt indexPath: IndexPath) {
        collectionView.deselectItem(at: indexPath, animated: true)
        guard let item = dataSource.itemIdentifier(for: indexPath) else { return }
        UISelectionFeedbackGenerator().selectionChanged()
        if inPane, selectInPane(item) { return }
        switch item {
        case let .run(id):
            guard let row = runs[id] else { return }
            if row.review != nil, let handle, handle.reviewFindings(taskId: id) != nil {
                push(ReviewFindingsViewController(handle: handle, taskId: id))
            } else if row.delegated {
                openSideChat?(id)
            } else {
                openTranscript(id)
            }
        case let .agent(id):
            openTranscript(id)
        case let .shell(id):
            guard let handle, let row = shells[id] else { return }
            push(ShellOutputViewController(handle: handle, shell: row) { [weak self] in self?.stopRun(id) })
        case .review:
            guard let handle, let review else { return }
            if review.action == .openFindings, handle.reviewFindings(taskId: nil) != nil {
                push(ReviewFindingsViewController(handle: handle, taskId: nil))
            } else {
                push(ReviewOptionsViewController(handle: handle))
            }
        case let .delegated(id):
            if reviewers.contains(id), let handle, handle.reviewFindings(taskId: id) != nil {
                push(ReviewFindingsViewController(handle: handle, taskId: id))
            } else {
                openSideChat?(id)
            }
        case let .sideChat(id):
            openSideChat?(id)
        case let .terminal(id):
            guard let tab = terminals[id] else { return }
            open?(TerminalViewController(app: app, chatId: chatId, tab: tab))
        case let .action(a):
            perform(a)
        default:
            break
        }
    }

    private func openTranscript(_ id: String) {
        guard let agent = transcripts[id], let doc = agent.docId else { return }
        open?(SubagentViewController(app: app, parentId: chatId, docId: doc, title: agent.title, running: agent.state == .running))
    }

    func perform(_ action: Action) {
        switch action {
        case .newSideChat:
            guard let id = app.createSideChat(parentId: chatId) else {
                return Toast.show("Couldn't start a side chat", in: view.window)
            }
            openSideChat?(id)
        case .fork:
            guard !forking else { return }
            forking = true
            reconfigure(.action(.fork))
            Task { @MainActor in
                defer {
                    forking = false
                    reconfigure(.action(.fork))
                }
                do {
                    let id = try await app.forkSideChat(sourceId: chatId)
                    UINotificationFeedbackGenerator().notificationOccurred(.success)
                    openSideChat?(id)
                } catch {
                    Toast.show(Self.forkError(error), in: view.window)
                }
            }
        case .newTerminal:
            open?(TerminalViewController(app: app, chatId: chatId, tab: nil))
        }
    }

    static func forkError(_ error: Error) -> String {
        if case CoreError.HostUnavailable = error { return "Its computer isn't reachable right now" }
        if case CoreError.Unsupported = error { return "Its computer needs a newer Zeron to fork" }
        return "Couldn't fork this chat"
    }

    private func reconfigure(_ item: Item) {
        if inPane { return refreshPane(animated: false) }
        var s = dataSource.snapshot()
        guard s.indexOfItem(item) != nil else { return }
        s.reconfigureItems([item])
        dataSource.apply(s, animatingDifferences: false)
    }

    private func trailingSwipe(_ path: IndexPath) -> UISwipeActionsConfiguration? {
        switch dataSource.itemIdentifier(for: path) {
        case let .terminal(id):
            guard let tab = terminals[id] else { return nil }
            let close = UIContextualAction(style: .destructive, title: "Close") { [weak self] _, _, done in
                self?.app.terminals.close(tab)
                done(true)
            }
            close.image = UIImage(systemName: "xmark")
            return UISwipeActionsConfiguration(actions: [close])
        case let .sideChat(id):
            let archive = UIContextualAction(style: .normal, title: "Archive") { [weak self] _, _, done in
                self?.app.archive(id)
                done(true)
            }
            archive.image = UIImage(systemName: "archivebox")
            archive.backgroundColor = Palette.secondary
            return UISwipeActionsConfiguration(actions: [archive])
        case let .ask(id):
            return stopSwipe(.ask(id))
        default:
            return nil
        }
    }
}

final class CompanionCell: UICollectionViewListCell {
    static var height: CGFloat { (62 * TypeScale.factor).rounded() }

    private let tile = UIView()
    private let glyph = StatusGlyph()
    private let icon = UIImageView()
    private let title = FadingLabel()
    private let detail = FadingLabel()
    private let trailing = UILabel()
    private let chevron = UIImageView(image: UIImage(systemName: "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .semibold)))
    private var accent = false

    override init(frame: CGRect) {
        super.init(frame: frame)
        tile.layer.cornerRadius = 8
        tile.layer.cornerCurve = .continuous
        icon.contentMode = .center
        chevron.tintColor = Palette.tertiary
        chevron.contentMode = .center
        trailing.textAlignment = .right
        for v in [tile, title, detail, trailing, chevron] as [UIView] { contentView.addSubview(v) }
        tile.addSubview(icon)
        tile.addSubview(glyph)
        var bg = UIBackgroundConfiguration.listCell()
        bg.backgroundColor = .clear
        backgroundConfiguration = bg
    }

    required init?(coder: NSCoder) { fatalError() }

    override func updateConfiguration(using state: UICellConfigurationState) {
        var bg = UIBackgroundConfiguration.listCell().updated(for: state)
        bg.backgroundColor = state.isHighlighted || state.isSelected ? Palette.controlFill : .clear
        bg.cornerRadius = 16
        bg.backgroundInsets = NSDirectionalEdgeInsets(top: 1, leading: 8, bottom: 1, trailing: 8)
        backgroundConfiguration = bg
    }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = accent ? (48 * TypeScale.factor).rounded() : Self.height
        return attrs
    }

    private func styleText(titleColor: UIColor = Palette.text) {
        title.font = Fonts.ui(.sansMedium, TypeScale.size(16))
        title.textColor = titleColor
        detail.font = Fonts.ui(.sans, TypeScale.size(13.5))
        detail.textColor = Palette.secondary
        trailing.font = Fonts.ui(.sansMedium, TypeScale.size(13))
    }

    func configure(agent row: SubagentRow) {
        accent = false
        styleText()
        let symbol = row.state == .failed ? "xmark" : "checkmark"
        icon.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .bold))
        icon.tintColor = row.state == .failed ? Palette.danger : StatusTone.done
        tile.backgroundColor = row.state == .running ? Palette.accentSoft : row.state == .failed ? Palette.color(.dangerWash) : Palette.chip
        icon.isHidden = row.state == .running
        glyph.isHidden = row.state != .running
        glyph.kind = .spinner
        title.text = row.title
        let model = [row.model.map(SubagentFormat.model), row.kind].compactMap { $0 }.joined(separator: " · ")
        switch row.state {
        case .running:
            let since = Date(timeIntervalSince1970: Double(row.startedAtMs) / 1000)
            trailing.text = SubagentFormat.elapsed(since: since)
            trailing.textColor = StatusTone.working
            detail.text = row.tail ?? (model.isEmpty ? "Working" : model)
        case .done:
            trailing.text = nil
            detail.text = model.isEmpty ? "Finished" : model
        case .failed:
            trailing.text = nil
            detail.text = model.isEmpty ? "Didn't finish" : "Failed · \(model)"
        }
        chevron.isHidden = row.docId == nil
        accessibilityIdentifier = "companion-agent"
        accessibilityLabel = "\(row.title), \(row.state == .running ? "working" : row.state == .failed ? "failed" : "done")"
        setNeedsLayout()
    }

    func configure(terminal tab: TerminalTab, host: String) {
        accent = false
        styleText()
        tile.backgroundColor = Palette.chip
        icon.image = UIImage(systemName: "apple.terminal", withConfiguration: UIImage.SymbolConfiguration(pointSize: 13, weight: .semibold))
        icon.tintColor = Palette.secondary
        icon.isHidden = false
        glyph.isHidden = true
        title.text = tab.name
        detail.text = "\(tab.folder) · \(host)"
        switch tab.phase {
        case .live, .connecting:
            trailing.text = "Live"
            trailing.textColor = StatusTone.done
        case .reconnecting:
            trailing.text = "Reconnecting"
            trailing.textColor = Palette.secondary
        case .exited, .gone:
            trailing.text = "Ended"
            trailing.textColor = Palette.tertiary
        }
        chevron.isHidden = false
        accessibilityIdentifier = "companion-terminal"
        accessibilityLabel = "\(tab.name), \(trailing.text ?? "")"
        setNeedsLayout()
    }

    func configure(action: CompanionsViewController.Action, busy: Bool) {
        accent = true
        styleText(titleColor: Palette.accent)
        tile.backgroundColor = Palette.accentSoft
        let (symbol, text) = switch action {
        case .newSideChat: ("plus", "New side chat")
        case .fork: ("arrow.triangle.branch", busy ? "Forking…" : "Fork this chat")
        case .newTerminal: ("plus", "New terminal")
        }
        icon.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 13, weight: .bold))
        icon.tintColor = Palette.accent
        icon.isHidden = busy
        glyph.isHidden = !busy
        glyph.kind = .spinner
        title.text = text
        detail.text = nil
        trailing.text = nil
        chevron.isHidden = true
        accessibilityIdentifier = "companion-action-\(action)"
        accessibilityLabel = text
        accessibilityTraits = .button
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let b = contentView.bounds
        let left: CGFloat = 20
        let side: CGFloat = accent ? 26 : 30
        tile.frame = CGRect(x: left, y: (b.height - side) / 2, width: side, height: side)
        icon.frame = tile.bounds
        glyph.frame = CGRect(x: (side - 12) / 2, y: (side - 12) / 2, width: 12, height: 12)
        let textX = left + side + 12
        let chevronW: CGFloat = chevron.isHidden ? 0 : 18
        let trailingW = ceil(trailing.intrinsicContentSize.width)
        let right = b.width - 20 - chevronW - (trailingW > 0 ? trailingW + 10 : 0)
        chevron.frame = CGRect(x: b.width - 20 - 12, y: (b.height - 16) / 2, width: 12, height: 16)
        trailing.frame = CGRect(x: right + 10, y: 0, width: trailingW, height: b.height)
        if detail.text?.isEmpty ?? true {
            title.frame = CGRect(x: textX, y: 0, width: max(0, right - textX), height: b.height)
            detail.frame = .zero
        } else {
            let th = ceil(title.font.lineHeight)
            let dh = ceil(detail.font.lineHeight)
            let top = (b.height - th - dh - 3) / 2
            title.frame = CGRect(x: textX, y: top, width: max(0, right - textX), height: th)
            detail.frame = CGRect(x: textX, y: top + th + 3, width: max(0, right - textX), height: dh)
            trailing.frame = CGRect(x: right + 10, y: top, width: trailingW, height: th)
        }
    }
}

final class CompanionHeaderCell: UICollectionViewListCell {
    private let title = UILabel()
    private var button: UIButton?

    override init(frame: CGRect) {
        super.init(frame: frame)
        title.font = Fonts.ui(.sansSemibold, 13)
        title.textColor = Palette.secondary
        contentView.addSubview(title)
        var bg = UIBackgroundConfiguration.clear()
        bg.backgroundColor = .clear
        backgroundConfiguration = bg
    }

    required init?(coder: NSCoder) { fatalError() }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = 46
        return attrs
    }

    func configure(title text: String, button: UIButton?) {
        title.text = text
        self.button?.removeFromSuperview()
        self.button = button
        if let button { contentView.addSubview(button) }
        accessibilityTraits = .header
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let b = contentView.bounds
        let side: CGFloat = 28
        button?.frame = CGRect(x: b.width - 18 - side, y: b.height - side - 4, width: side, height: side)
        title.frame = CGRect(x: 20, y: b.height - 22 - 6, width: b.width - 80, height: 22)
    }
}
