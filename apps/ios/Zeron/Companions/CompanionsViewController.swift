import UIKit

final class CompanionsViewController: UIViewController, UICollectionViewDelegate {
    enum Action {
        case newThread, fork, newTerminal
    }

    enum Item: Hashable {
        case run(String)
        case agent(String)
        case shell(String)
        case thread(String)
        case terminal(ObjectIdentifier)
        case review
        case summary, calm, yoursCard, search, noMatch, room
        case ask(String)
        case heading(String)
        case fold(Fold)
        case group(String)
        case more(String)
    }

    let app: AppModel
    let chatId: String
    var open: ((UIViewController) -> Void)?
    var openSideChat: ((String) -> Void)?
    var close: (() -> Void)?
    private(set) var collectionView: UICollectionView!
    private(set) var dataSource: UICollectionViewDiffableDataSource<Int, Item>!
    private(set) var threads = ThreadList(groups: [], archived: 0)
    /// The list's threads by key, a batch and its own ones alike.
    private(set) var lines: [String: ThreadLine] = [:]
    /// The same threads by chat.
    private(set) var chatLines: [String: ThreadLine] = [:]
    private(set) var transcripts: [String: SubagentRow] = [:]
    private(set) var earlier: [String] = []
    private(set) var runs: [String: AgentRunRow] = [:]
    private(set) var runOrder: [String] = []
    private(set) var shells: [String: ShellRow] = [:]
    private(set) var shellOrder: [String] = []
    private var background = SessionChrome.Background()
    private(set) var review: ReviewChipView?
    private var reviewers: Set<String> = []
    private(set) var askers: [String: Asker] = [:]
    private(set) var held: [String: (requestId: String, at: Date)] = [:]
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
        view.backgroundColor = inPane ? .clear : Palette.background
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
        collectionView.contentInset = UIEdgeInsets(top: 8, left: 0, bottom: Self.paneFoot, right: 0)
        collectionView.keyboardDismissMode = .onDrag
        followKeyboard()
        dataSource = UICollectionViewDiffableDataSource(collectionView: collectionView, cellProvider: paneCells())
        tokens.append(app.observeSession(chatId) { [weak self] in self?.scheduleReload() })
        tokens.append(app.observe { [weak self] in self?.scheduleReload() })
        tokens.append(app.terminals.observe { [weak self] chat in
            guard let self, chat == self.chatId else { return }
            self.scheduleReload()
        })
        reload(animated: false)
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
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        ticker?.invalidate()
    }

    private func tick() {
        readRoster()
        updateTitle()
        refreshPane(animated: true)
    }

    private var reloadScheduled = false

    private func scheduleReload() {
        guard !reloadScheduled else { return }
        if navigationController?.viewIfLoaded?.window == nil {
            pane.stale = true
            return
        }
        reloadScheduled = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { [weak self] in
            self?.reloadScheduled = false
            self?.reload()
        }
    }

    private func readRoster() {
        let roster = handle?.backgroundRoster(nowMs: nowMs())
        let chip = handle?.composer().review
        let own = roster?.agents.filter { !$0.delegated || ($0.review != nil && chatLines[$0.taskId] == nil) } ?? []
        reviewers = Set((roster?.agents ?? []).filter { $0.delegated && $0.review != nil }.map(\.taskId))
        runOrder = Self.unique(own.map(\.taskId))
        runs = Dictionary(own.map { ($0.taskId, $0) }, uniquingKeysWith: { a, _ in a })
        shellOrder = Self.unique((roster?.shells ?? []).map(\.taskId))
        shells = Dictionary((roster?.shells ?? []).map { ($0.taskId, $0) }, uniquingKeysWith: { a, _ in a })
        background = roster.map { SessionChrome.Background(roster: $0, review: chip) } ?? SessionChrome.Background()
        review = background.review ? chip : nil
    }

    private static func unique(_ ids: [String]) -> [String] {
        var seen = Set<String>()
        return ids.filter { seen.insert($0).inserted }
    }

    private func reload(animated: Bool = true) {
        pane.stale = false
        threads = app.threads(of: chatId)
        let all = threads.groups.flatMap(\.lines).flatMap { [$0] + $0.batch }
        lines = Dictionary(all.map { ($0.key, $0) }, uniquingKeysWith: { a, _ in a })
        chatLines = Dictionary(all.compactMap { line in line.chatId.map { ($0, line) } }, uniquingKeysWith: { a, _ in a })
        syncAskers()
        readRoster()
        let agents = app.sessionSubagents(chatId).filter { $0.chatId == nil }
        transcripts = Dictionary(agents.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        earlier = Self.unique(agents.map(\.id).filter { runs[$0] == nil })
        let tabs = app.terminals.tabs(for: chatId)
        terminalOrder = tabs.map(ObjectIdentifier.init)
        terminals = Dictionary(tabs.map { (ObjectIdentifier($0), $0) }, uniquingKeysWith: { a, _ in a })
        updateTitle()
        refreshPane(animated: animated)
        for case let page as ReviewReloading in navigationController?.viewControllers ?? [] { page.reload() }
    }

    private func updateTitle() {
        guard !inPane else { return }
        let line = ActivitySummary(threads: threads, background: background, terminals: terminals.count).line
        if navigationItem.subtitle != line { navigationItem.subtitle = line }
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
            Toast.show("Stopped", in: self?.view.window)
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

    private func syncAskers() {
        let asking = Set(threads.lines.filter { $0.mark == .asks }.compactMap(\.chatId))
        for id in askers.keys where !asking.contains(id) { release(id) }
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
            asker.ask = DelegatedAsk(asker.handle.composer().openInput)
            if let h = held[id], h.requestId != asker.ask?.requestId { held[id] = nil }
        }
    }

    private func release(_ id: String) {
        guard let asker = askers.removeValue(forKey: id) else { return }
        held[id] = nil
        if asker.opened, SessionViewController.live(id) == nil {
            app.client?.closeSession(chatId: id)
        }
    }

    /// False: it could not be sent.
    func answer(_ id: String, _ answer: DelegatedAsk.Answer) -> Bool {
        if case .openChat = answer {
            openSideChat?(id)
            return true
        }
        guard let asker = askers[id], let ask = asker.ask, held[id] == nil else { return false }
        let label: String = switch answer {
        case .allow: "Yes"
        case .deny: "No"
        case let .option(o): o
        case .openChat: ""
        }
        do {
            try asker.handle.respondInput(requestId: ask.requestId, answers: [UserInputAnswer(questionId: ask.questionId, labels: [label])])
        } catch {
            NSLog("answer thread failed: \(error)")
            Toast.show("Couldn't send. Try again.", in: view.window)
            return false
        }
        held[id] = (ask.requestId, Date())
        pane.answered.insert(id)
        refreshPane(animated: false)
        DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in
            guard let self, let h = self.held[id], h.requestId == ask.requestId else { return }
            self.held[id] = nil
            self.pane.answered.remove(id)
            self.refreshPane(animated: false)
        }
        return true
    }

    /// A thread's own menu, behind its "..." and a long press.
    func threadMenu(_ item: Item) -> [UIMenuElement] {
        let line: ThreadLine? = switch item {
        case let .thread(key): lines[key]
        case let .ask(id): chatLines[id]
        default: nil
        }
        guard let line, line.batch.isEmpty, let id = line.chatId else { return [] }
        let changes = line.changes.map { change in
            UIAction(title: threadChangeWords(change: change), image: UIImage(systemName: Self.symbol(change))) { [weak self] _ in
                guard let self else { return }
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                if !self.app.changeThread(id, change) { Toast.show("Couldn't change this thread", in: self.view.window) }
            }
        }
        let stop = UIAction(title: "Stop", image: UIImage(systemName: "stop.circle")) { [weak self] _ in self?.stopThread(id) }
        let archive = UIAction(title: "Archive", image: UIImage(systemName: "archivebox")) { [weak self] _ in self?.app.archive([id]) }
        return changes + (line.canStop ? [stop] : []) + (line.canArchive ? [archive] : [])
    }

    private static func symbol(_ change: ThreadChange) -> String {
        switch change {
        case .takeOver: "person.crop.circle"
        case .handOver: "list.bullet.indent"
        case .keep, .putBack: "sidebar.left"
        }
    }

    func collectionView(_ collectionView: UICollectionView, contextMenuConfigurationForItemsAt indexPaths: [IndexPath], point: CGPoint) -> UIContextMenuConfiguration? {
        guard indexPaths.count == 1, let item = dataSource.itemIdentifier(for: indexPaths[0]) else { return nil }
        let menu = threadMenu(item)
        guard !menu.isEmpty else { return nil }
        return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { _ in UIMenu(children: menu) }
    }

    func stopThread(_ id: String) {
        guard let client = app.client else { return }
        let handle = askers[id]?.handle ?? client.session(chatId: id) ?? (try? client.openSession(chatId: id))
        do {
            guard let handle else { throw CoreError.Closed }
            try handle.interrupt()
            Toast.show("Stopped", in: view.window)
        } catch {
            NSLog("stop thread failed: \(error)")
            Toast.show("Couldn't stop it", in: view.window)
        }
    }

    deinit {
        MainActor.assumeIsolated {
            for id in askers.keys { release(id) }
        }
    }

    func collectionView(_ collectionView: UICollectionView, willDisplay cell: UICollectionViewCell, forItemAt indexPath: IndexPath) {
        if let item = dataSource.itemIdentifier(for: indexPath) { show(item, in: cell) }
    }

    func collectionView(_ collectionView: UICollectionView, shouldSelectItemAt indexPath: IndexPath) -> Bool {
        switch dataSource.itemIdentifier(for: indexPath) {
        case .summary, .calm, .search, .noMatch, .room, nil: false
        case let .heading(key): folds(.heading(key))
        case let .thread(key): lines[key].map { $0.chatId != nil || !$0.batch.isEmpty } ?? false
        case let .run(id): runs[id].map(opens) ?? false
        case let .agent(id): transcripts[id]?.docId != nil
        default: true
        }
    }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt indexPath: IndexPath) {
        collectionView.deselectItem(at: indexPath, animated: true)
        guard let item = dataSource.itemIdentifier(for: indexPath) else { return }
        UISelectionFeedbackGenerator().selectionChanged()
        if selectInPane(item) { return }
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
        case let .thread(key):
            guard let id = lines[key]?.chatId else { return }
            if reviewers.contains(id), let handle, handle.reviewFindings(taskId: id) != nil {
                push(ReviewFindingsViewController(handle: handle, taskId: id))
            } else {
                openSideChat?(id)
            }
        case let .terminal(id):
            guard let tab = terminals[id] else { return }
            open?(TerminalViewController(app: app, chatId: chatId, tab: tab))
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
        case .newThread:
            guard let id = app.newThread(from: chatId) else {
                return Toast.show("Couldn't start a thread", in: view.window)
            }
            openSideChat?(id)
        case .fork:
            guard !forking else { return }
            forking = true
            refreshPane(animated: false)
            Task { @MainActor in
                defer {
                    forking = false
                    refreshPane(animated: false)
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
        case let .thread(key):
            guard let line = lines[key], line.canArchive else { return nil }
            let archive = UIContextualAction(style: .normal, title: "Archive") { [weak self] _, _, done in
                self?.app.archive(([line] + line.batch).compactMap(\.chatId))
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
