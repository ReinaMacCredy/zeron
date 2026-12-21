import UIKit

final class GitViewController: UIViewController, UITableViewDelegate {
    let deviceId: String
    let projectId: String?
    private let app: AppModel
    /// The side pane's chat or project; `nil` on the pull requests page.
    private let place: SidePaneController.Place?
    private var checkoutPath: String?
    private var checkout: GitCheckout?
    private var tree: GitTreeView?
    private var history: GitHistoryView?
    private var showingHistory = false
    private var failure: String?
    private var mainBranch: String?
    private var stashesOpen = false

    private enum Sync { case pull, push }
    private var sync: Sync?
    private var queue: Task<Void, Never>?
    private var queued = 0
    /// Ticks the host has not answered yet.
    private var ticks: [String: Bool] = [:]

    private let table = UITableView(frame: .zero, style: .plain)
    private let head = GitHead()
    private let bar = GitBar()
    private let message = PaneMessage()
    private lazy var rows = UITableViewDiffableDataSource<Int, Row>(tableView: table) { [weak self] table, path, row in
        self?.cell(table, path, row) ?? UITableViewCell()
    }

    init(app: AppModel, deviceId: String, projectId: String?, place: SidePaneController.Place? = nil) {
        self.app = app
        self.deviceId = deviceId
        self.projectId = projectId
        self.place = place
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        head.changes.addAction(UIAction { [weak self] _ in self?.show(history: false) }, for: .touchUpInside)
        head.history.addAction(UIAction { [weak self] _ in self?.show(history: true) }, for: .touchUpInside)
        head.all.addAction(UIAction { [weak self] _ in self?.tickAll() }, for: .touchUpInside)
        bar.pull.addAction(UIAction { [weak self] _ in self?.pull() }, for: .touchUpInside)
        bar.push.addAction(UIAction { [weak self] _ in self?.confirmPush() }, for: .touchUpInside)
        bar.commit.addAction(UIAction { [weak self] _ in self?.openCommit() }, for: .touchUpInside)

        table.tableHeaderView = head
        table.delegate = self
        table.backgroundColor = .clear
        table.separatorStyle = .none
        table.contentInset.bottom = GitBar.height + 20
        table.accessibilityIdentifier = "git-table"
        table.register(GitFileCell.self, forCellReuseIdentifier: GitFileCell.id)
        table.register(GitHistoryCell.self, forCellReuseIdentifier: GitHistoryCell.id)
        table.register(GitNoteCell.self, forCellReuseIdentifier: GitNoteCell.id)
        table.refreshControl = UIRefreshControl(frame: .zero, primaryAction: UIAction { [weak self] _ in self?.reload() })
        table.frame = view.bounds
        table.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        rows.defaultRowAnimation = .fade
        view.addSubview(table)
        message.isHidden = true
        message.frame = view.bounds
        message.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(message)
        bar.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(bar)
        let rest = bar.bottomAnchor.constraint(equalTo: view.bottomAnchor, constant: -28)
        rest.priority = .defaultHigh
        let wide = bar.widthAnchor.constraint(equalTo: view.safeAreaLayoutGuide.widthAnchor, constant: -28)
        wide.priority = .defaultHigh
        NSLayoutConstraint.activate([
            rest,
            wide,
            bar.widthAnchor.constraint(lessThanOrEqualToConstant: 480),
            bar.centerXAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerXAnchor),
            bar.bottomAnchor.constraint(lessThanOrEqualTo: view.safeAreaLayoutGuide.bottomAnchor, constant: place == nil ? -8 : 6),
        ])
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (self: GitViewController, _) in self.paint() }
        openCheckout(place?.checkout(in: options))
    }

    private var appeared = false

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        if appeared { reload() }
        appeared = true
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let size = head.systemLayoutSizeFitting(CGSize(width: table.bounds.width, height: 0), withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel)
        if head.frame.height != size.height {
            head.frame.size = CGSize(width: table.bounds.width, height: size.height)
            table.tableHeaderView = head
        }
    }

    private var options: [GitCheckoutOption] {
        projectId.flatMap { app.client?.gitCheckouts(projectId: $0) } ?? []
    }

    private func openCheckout(_ path: String?) {
        checkoutPath = path
        checkout = nil
        tree = nil
        history = nil
        failure = nil
        sync = nil
        ticks = [:]
        queue = nil
        queued = 0
        guard let projectId, let client = app.client else {
            failure = place == nil ? "No Git project on this Mac. Add a project with a Git checkout first." : "This chat has no project."
            return paint()
        }
        checkout = try? client.gitCheckout(projectId: projectId, checkoutPath: path)
        if checkout == nil { failure = "Couldn't read this checkout. Try again." }
        paint()
        reload()
        if showingHistory { loadHistory() }
    }

    func reload() {
        guard let checkout else { return }
        Task { @MainActor in
            await queue?.value
            do {
                let tree = try await checkout.refresh()
                guard checkout === self.checkout else { return }
                self.tree = tree
                self.failure = nil
                if self.showingHistory || self.history != nil { self.history = try await checkout.history(more: false) }
            } catch {
                guard checkout === self.checkout else { return }
                self.failure = GitText.failure(error, fallback: "Couldn't read this checkout. Try again.", host: self.app.deviceName(self.deviceId))
            }
            self.table.refreshControl?.endRefreshing()
            self.paint()
        }
    }

    func showHistory() {
        loadViewIfNeeded()
        show(history: true)
    }

    private func show(history: Bool) {
        guard history != showingHistory else { return }
        showingHistory = history
        if history, self.history == nil { loadHistory() }
        paint(animated: false)
    }

    private func loadHistory() {
        guard let checkout else { return }
        Task { @MainActor in
            do { self.history = try await checkout.history(more: false) } catch {
                self.failure = GitText.failure(error, fallback: "Couldn't read the history. Try again.", host: self.app.deviceName(self.deviceId))
            }
            self.paint(animated: false)
        }
    }

    private struct Change {
        var path: String
        var staged: GitFileRow?
        var unstaged: GitFileRow?

        var letter: String { (unstaged ?? staged)?.letter ?? "" }
        var additions: UInt32 { (staged?.additions ?? 0) + (unstaged?.additions ?? 0) }
        var deletions: UInt32 { (staged?.deletions ?? 0) + (unstaged?.deletions ?? 0) }
    }

    /// One row a file: the host lists a file that is partly staged twice.
    private var changes: [Change] {
        guard let tree else { return [] }
        var out: [String: Change] = [:]
        for row in tree.staged { out[row.path, default: Change(path: row.path)].staged = row }
        for row in tree.changes { out[row.path, default: Change(path: row.path)].unstaged = row }
        return out.values.sorted { $0.path.localizedStandardCompare($1.path) == .orderedAscending }
    }

    private func tick(_ change: Change) -> GitTick.State {
        if let on = ticks[change.path] { return on ? .on : .off }
        return change.staged == nil ? .off : change.unstaged == nil ? .on : .part
    }

    private var kind: String { checkoutPath == nil ? "main checkout" : "agent worktree" }

    private var placeText: String {
        let device = app.client?.devices().first { $0.id == deviceId }?.name ?? "Mac"
        let project = app.projectOptions.first { $0.id == projectId }?.name ?? ""
        return "\(device) · \(project) · \(kind)"
    }

    private func branchMenu(_ options: [GitCheckoutOption]) -> UIMenu {
        UIMenu(children: options.map { option in
            let main = option.path == nil
            return UIAction(
                title: main ? mainBranch ?? "Main checkout" : option.label,
                subtitle: main ? (mainBranch == nil ? option.detail : "Main checkout") : option.live ? "Agent worktree · working" : "Agent worktree",
                image: main ? BranchIcon.sized(17) : UIImage(systemName: "arrow.triangle.branch"),
                state: option.path == checkoutPath ? .on : .off
            ) { [weak self] _ in
                guard let self, option.path != self.checkoutPath else { return }
                self.openCheckout(option.path)
            }
        })
    }

    private func paint(animated: Bool = true) {
        let options = options
        if checkoutPath == nil, let branch = tree?.branch, !branch.isEmpty { mainBranch = branch }
        let branch = tree?.branch.isEmpty == false ? tree?.branch : options.first { $0.path == checkoutPath }?.label
        let changes = changes
        let ticked = changes.filter { tick($0) != .off }.count
        head.isHidden = projectId == nil
        head.branch.show(branch ?? "Git")
        head.branch.menu = branchMenu(options)
        head.changes.on = !showingHistory
        head.history.on = showingHistory
        head.place.text = placeText
        head.place.isHidden = place != nil
        head.banner.text = tree?.agentBanner
        head.banner.isHidden = tree?.agentBanner == nil
        head.show(
            files: showingHistory ? 0 : changes.count,
            additions: changes.reduce(0) { $0 + $1.additions },
            deletions: changes.reduce(0) { $0 + $1.deletions },
            ahead: tree?.ahead ?? 0,
            behind: tree?.behind ?? 0,
            allStaged: changes.allSatisfy { tick($0) == .on }
        )
        bar.isHidden = tree == nil
        bar.show(
            pull: sync == .pull ? "Pulling…" : "Pull",
            push: sync == .push ? "Pushing…" : (tree?.ahead).map { $0 > 0 ? "Push \($0)" : "Push" } ?? "Push",
            canPull: sync == nil && tree?.pullRefusal == nil,
            canPush: sync == nil && tree?.pushRefusal == nil,
            files: ticked
        )
        if let notice = tree?.notice, let checkout {
            Toast.show(notice.text, in: view.window, above: bar)
            tree = checkout.dismissNotice()
        }
        view.setNeedsLayout()
        let text = tree == nil ? failure ?? "Reading the checkout…" : showingHistory && history == nil ? failure ?? "Reading the history…" : nil
        message.isHidden = text == nil
        if let text {
            let retry = failure != nil && projectId != nil
            message.show(text, action: retry ? "Try again" : nil) { [weak self] in
                guard let self else { return }
                self.failure = nil
                if self.checkout == nil { return self.openCheckout(self.checkoutPath) }
                self.paint()
                self.reload()
            }
        }
        var next = NSDiffableDataSourceSnapshot<Int, Row>()
        next.appendSections([0])
        next.appendItems(text == nil ? items(changes) : [])
        let known = Set(rows.snapshot().itemIdentifiers)
        next.reconfigureItems(next.itemIdentifiers.filter(known.contains))
        rows.apply(next, animatingDifferences: animated && view.window != nil)
    }

    private enum Row: Hashable {
        case clean
        case file(String)
        case stashes
        case stash(Int)
        case uncommitted
        case commit(String)
        case more
    }

    private func items(_ changes: [Change]) -> [Row] {
        guard let tree else { return [] }
        if showingHistory {
            guard let history else { return [] }
            return (changes.isEmpty ? [] : [.uncommitted]) + history.rows.map { .commit($0.sha) } + (history.canLoadMore ? [.more] : [])
        }
        var out: [Row] = tree.clean == nil ? changes.map { .file($0.path) } : [.clean]
        if !tree.stashes.isEmpty {
            out.append(.stashes)
            if stashesOpen { out += tree.stashes.indices.map { .stash($0) } }
        }
        return out
    }

    private func cell(_ table: UITableView, _ path: IndexPath, _ row: Row) -> UITableViewCell {
        if case let .file(file) = row, let change = changes.first(where: { $0.path == file }) {
            let cell = table.dequeueReusableCell(withIdentifier: GitFileCell.id, for: path) as! GitFileCell
            let name = (file as NSString).lastPathComponent
            let state = tick(change)
            cell.show(letter: change.letter, path: file, additions: change.additions, deletions: change.deletions, state: state)
            cell.accessibilityIdentifier = "git-file-\(state == .off ? "changed" : "staged")-\(name)"
            cell.tick.accessibilityIdentifier = "git-\(state == .on ? "unstage" : "stage")-\(name)"
            cell.onTick = { [weak self] in self?.toggle(file) }
            return cell
        }
        if case .uncommitted = row {
            let cell = table.dequeueReusableCell(withIdentifier: GitHistoryCell.id, for: path) as! GitHistoryCell
            cell.show(uncommitted: changes.count)
            cell.accessibilityIdentifier = nil
            return cell
        }
        if case let .commit(sha) = row, let commit = history?.rows.first(where: { $0.sha == sha }) {
            let cell = table.dequeueReusableCell(withIdentifier: GitHistoryCell.id, for: path) as! GitHistoryCell
            cell.show(commit, lanes: Int(history?.laneCount ?? 1))
            cell.accessibilityIdentifier = "git-commit-\(commit.shortSha)"
            return cell
        }
        let cell = table.dequeueReusableCell(withIdentifier: GitNoteCell.id, for: path) as! GitNoteCell
        switch row {
        case .clean:
            let upstream = tree?.upstream.map { " of \($0)" } ?? ""
            let ahead = tree?.ahead ?? 0
            cell.showClean(tree?.clean ?? "", detail: ahead > 0 ? "\(ahead) commit\(ahead == 1 ? "" : "s") ahead\(upstream)" : nil)
            cell.accessibilityIdentifier = "git-notice"
        case .stashes:
            let count = tree?.stashes.count ?? 0
            cell.showStashes("\(count) stash\(count == 1 ? "" : "es")", open: stashesOpen)
            cell.accessibilityIdentifier = "git-stashes"
        case let .stash(i):
            cell.showStash(tree?.stashes.indices.contains(i) == true ? tree!.stashes[i] : "")
            cell.accessibilityIdentifier = nil
        default:
            cell.showMore("Load more")
            cell.accessibilityIdentifier = "git-history-more"
        }
        return cell
    }

    func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        guard let checkout, let row = rows.itemIdentifier(for: indexPath) else { return }
        switch row {
        case let .file(path):
            guard let change = changes.first(where: { $0.path == path }) else { return }
            openDiff(change, in: checkout)
        case .stashes:
            stashesOpen.toggle()
            paint()
        case let .commit(sha):
            guard let commit = history?.rows.first(where: { $0.sha == sha }) else { return }
            parent?.navigationController?.pushViewController(GitCommitViewController(checkout: checkout, sha: sha, title: commit.shortSha), animated: true)
        case .more:
            Task { @MainActor in
                self.history = try? await checkout.history(more: true)
                self.paint()
            }
        default:
            break
        }
    }

    private func openDiff(_ change: Change, in checkout: GitCheckout) {
        let name = (change.path as NSString).lastPathComponent
        let folder = (change.path as NSString).deletingLastPathComponent
        let sides = [(change.staged, "Staged"), (change.unstaged, "Not staged")].compactMap { row, title in
            row.map { row in (title: title, load: { try await checkout.fileDiff(path: row.path, staged: row.staged) }) }
        }
        guard place != nil else {
            DiffSheetViewController.present(from: self, title: name, subtitle: folder + " · " + sides.map(\.title).joined(separator: " and ")) {
                var files: [DiffFileView] = []
                for side in sides { files += try await side.load() }
                return files
            }
            return
        }
        parent?.navigationController?.pushViewController(FileDiffViewController(name: name, folder: folder, sides: sides), animated: true)
    }

    private func enqueue(syncing: Bool = false, _ work: @escaping (GitCheckout) async throws -> GitTreeView) {
        guard let checkout else { return }
        let before = queue
        queued += 1
        queue = Task { @MainActor in
            await before?.value
            guard checkout === self.checkout else { return }
            var next: GitTreeView?
            do { next = try await work(checkout) } catch {
                Toast.show(GitText.failure(error, fallback: "Git refused the change. Try again.", host: self.app.deviceName(self.deviceId)), in: self.view.window, above: self.bar)
            }
            if self.history != nil, let history = try? await checkout.history(more: false) { self.history = history }
            guard checkout === self.checkout else { return }
            if let next { self.tree = next }
            self.queued -= 1
            if self.queued == 0 { self.ticks = [:] }
            if syncing { self.sync = nil }
            self.paint()
        }
    }

    private func toggle(_ path: String) {
        guard let change = changes.first(where: { $0.path == path }) else { return }
        let stage = tick(change) != .on
        UISelectionFeedbackGenerator().selectionChanged()
        ticks[path] = stage
        paint()
        enqueue { stage ? try await $0.stage(paths: [path]) : try await $0.unstage(paths: [path]) }
    }

    private func tickAll() {
        let changes = changes
        let stage = changes.contains { tick($0) != .on }
        for change in changes { ticks[change.path] = stage }
        paint()
        enqueue { stage ? try await $0.stageAll() : try await $0.unstageAll() }
    }

    private func pull() {
        guard sync == nil else { return }
        if let refusal = tree?.pullRefusal { return Toast.show(refusal, in: view.window, above: bar) }
        sync = .pull
        paint()
        enqueue(syncing: true) { try await $0.pull() }
    }

    private func confirmPush() {
        guard let tree, sync == nil else { return }
        if let refusal = tree.pushRefusal { return Toast.show(refusal, in: view.window, above: bar) }
        let alert = UIAlertController(title: tree.pushPrompt ?? "Push \(tree.branch)?", message: placeText, preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: "Push", style: .default) { [weak self] _ in
            guard let self, self.sync == nil else { return }
            self.sync = .push
            self.paint()
            self.enqueue(syncing: true) { try await $0.push() }
        })
        present(alert, animated: true)
    }

    private func openCommit() {
        guard let checkout else { return }
        Task { @MainActor in
            await queue?.value
            guard checkout === self.checkout, let tree, presentedViewController == nil else { return }
            let sheet = GitCommitSheet(checkout: checkout, tree: tree, where: placeText) { [weak self] next in
                self?.tree = next
                if self?.history != nil {
                    Task { @MainActor in
                        self?.history = try? await checkout.history(more: false)
                        self?.paint()
                    }
                }
                self?.paint()
            }
            let nav = UINavigationController(rootViewController: sheet)
            if let s = nav.sheetPresentationController {
                s.detents = [.medium(), .large()]
                s.prefersGrabberVisible = true
            }
            present(nav, animated: true)
        }
    }
}

final class GitCommitViewController: UITableViewController {
    private let checkout: GitCheckout
    private let sha: String
    private var commit: GitCommitView?
    private var items: [DiffItem] = []
    private var failure: String?

    init(checkout: GitCheckout, sha: String, title: String) {
        self.checkout = checkout
        self.sha = sha
        super.init(style: .plain)
        self.title = "Commit \(title)"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .never
        tableView.separatorStyle = .none
        tableView.accessibilityIdentifier = "git-commit-detail"
        tableView.register(UITableViewCell.self, forCellReuseIdentifier: "info")
        DiffPainter.register(tableView)
        navigationItem.rightBarButtonItem = UIBarButtonItem(title: "Copy SHA", primaryAction: UIAction { [weak self] _ in
            guard let self else { return }
            UIPasteboard.general.string = self.sha
            Toast.show("Copied \(String(self.sha.prefix(8)))", in: self.view.window)
        })
        navigationItem.rightBarButtonItem?.accessibilityIdentifier = "git-copy-sha"
        Task { @MainActor in
            do {
                let commit = try await checkout.commitDetail(sha: sha)
                self.commit = commit
                self.items = DiffItem.rows(commit.files)
            } catch {
                self.failure = GitText.failure(error, fallback: "Couldn't load this commit. Try again.")
            }
            self.tableView.reloadData()
        }
    }

    private var info: [(String, String)] {
        guard let commit else { return [("", failure ?? "Loading…")] }
        return [("", commit.subject), ("Author", commit.author), ("Date", commit.when), ("SHA", commit.sha), ("Files", "\(commit.files.count)")]
    }

    override func numberOfSections(in tableView: UITableView) -> Int { 2 }

    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        section == 0 ? info.count : items.count
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        guard indexPath.section == 0 else { return DiffPainter.cell(tableView, indexPath, items[indexPath.row]) }
        let (label, value) = info[indexPath.row]
        let cell = tableView.dequeueReusableCell(withIdentifier: "info", for: indexPath)
        cell.selectionStyle = .none
        cell.backgroundColor = .clear
        var c = label.isEmpty ? UIListContentConfiguration.cell() : UIListContentConfiguration.valueCell()
        c.text = label.isEmpty ? value : label
        c.textProperties.font = label.isEmpty ? Fonts.ui(.sansSemibold, 18) : Fonts.ui(.sans, 14)
        c.textProperties.color = label.isEmpty ? Palette.text : Palette.secondary
        if !label.isEmpty {
            c.secondaryText = value
            c.secondaryTextProperties.font = label == "SHA" ? Fonts.ui(.mono, 12) : Fonts.ui(.sans, 14)
            c.secondaryTextProperties.color = Palette.text
        }
        cell.contentConfiguration = c
        return cell
    }
}

final class GitCommitSheet: UIViewController, UITextViewDelegate {
    private let checkout: GitCheckout
    private var tree: GitTreeView
    private let place: String
    private let done: (GitTreeView) -> Void
    private let message = UITextView()
    private let counter = UILabel()
    private let note = UILabel()
    private let ai = UIButton(configuration: .tinted())
    private let go = UIButton(configuration: .filled())
    private let more = UIButton(configuration: .gray())
    private var kind = Kind.commit
    private var busy = false

    enum Kind { case commit, amend, all }

    init(checkout: GitCheckout, tree: GitTreeView, where place: String, done: @escaping (GitTreeView) -> Void) {
        self.checkout = checkout
        self.tree = tree
        self.place = place
        self.done = done
        super.init(nibName: nil, bundle: nil)
        title = "Commit"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .cancel, primaryAction: UIAction { [weak self] _ in self?.dismiss(animated: true) })
        let heading = UILabel()
        heading.text = "\(tree.branch) · \(place)"
        heading.font = Fonts.ui(.sans, 13)
        heading.textColor = Palette.secondary
        heading.numberOfLines = 0
        let label = UILabel()
        label.text = "Commit message"
        label.font = Fonts.ui(.sansSemibold, 14)
        counter.font = Fonts.ui(.mono, 12)
        counter.textColor = Palette.tertiary
        counter.accessibilityIdentifier = "git-commit-count"
        let top = UIStackView(arrangedSubviews: [label, UIView(), counter])
        message.font = Fonts.ui(.sans, 16)
        message.backgroundColor = Palette.elevated
        message.layer.cornerRadius = 12
        message.textContainerInset = .init(top: 10, left: 8, bottom: 10, right: 8)
        message.delegate = self
        message.accessibilityIdentifier = "git-commit-message"
        message.heightAnchor.constraint(equalToConstant: 120).isActive = true
        ai.configuration?.title = "Write with AI"
        ai.configuration?.image = UIImage(systemName: "sparkles")
        ai.configuration?.imagePadding = 6
        ai.configuration?.cornerStyle = .capsule
        ai.accessibilityIdentifier = "git-write-ai"
        ai.addAction(UIAction { [weak self] _ in self?.writeWithAI() }, for: .touchUpInside)
        note.font = Fonts.ui(.sans, 12)
        note.textColor = Palette.secondary
        note.numberOfLines = 0
        note.isHidden = true
        go.configuration?.cornerStyle = .capsule
        go.accessibilityIdentifier = "git-commit-go"
        go.addAction(UIAction { [weak self] _ in self?.commit() }, for: .touchUpInside)
        more.configuration?.image = UIImage(systemName: "chevron.down")
        more.configuration?.cornerStyle = .capsule
        more.showsMenuAsPrimaryAction = true
        more.accessibilityIdentifier = "git-commit-more"
        let actions = UIStackView(arrangedSubviews: [go, more])
        actions.spacing = 8
        let stack = UIStackView(arrangedSubviews: [heading, top, message, ai, note, actions])
        stack.axis = .vertical
        stack.spacing = 10
        stack.alignment = .fill
        ai.setContentHuggingPriority(.required, for: .horizontal)
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 12),
            stack.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -20),
        ])
        update()
    }

    func textViewDidChange(_ textView: UITextView) { update() }

    private func update() {
        let subject = message.text.split(separator: "\n", omittingEmptySubsequences: false).first.map(String.init) ?? ""
        counter.text = "\(subject.count)/\(tree.subjectLimit)"
        counter.textColor = subject.count > Int(tree.subjectLimit) ? Palette.warning : Palette.tertiary
        let files = tree.staged.count
        let empty = message.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let title = switch kind {
        case .commit: "Commit \(files) file\(files == 1 ? "" : "s")"
        case .amend: "Amend"
        case .all: "Commit all"
        }
        go.configuration?.title = busy ? "Committing…" : title
        let blocked = switch kind {
        case .commit: tree.commitRefusal != nil
        case .amend: !tree.canAmend
        case .all: tree.staged.isEmpty && tree.changes.isEmpty
        }
        go.isEnabled = !busy && !empty && !blocked
        ai.isEnabled = !busy && !tree.staged.isEmpty
        more.menu = UIMenu(title: "More commit options", children: [
            UIAction(title: "Commit", subtitle: "Commit the staged files", state: kind == .commit ? .on : .off) { [weak self] _ in self?.kind = .commit; self?.update() },
            UIAction(title: "Amend", subtitle: "Fold into the previous commit (not pushed)", attributes: tree.canAmend ? [] : .disabled, state: kind == .amend ? .on : .off) { [weak self] _ in self?.kind = .amend; self?.update() },
            UIAction(title: "Commit all", subtitle: "Stage everything, then commit", state: kind == .all ? .on : .off) { [weak self] _ in self?.kind = .all; self?.update() },
        ])
    }

    private func writeWithAI() {
        busy = true
        ai.configuration?.title = "Writing…"
        update()
        Task { @MainActor in
            do {
                self.message.text = try await self.checkout.generateMessage()
                self.ai.configuration?.title = "Rewrite"
                self.note.text = "Written from the staged diff by the Mac's commit model. Edit it before you commit."
                self.note.isHidden = false
            } catch {
                self.ai.configuration?.title = "Write with AI"
                Toast.show(GitText.failure(error, fallback: "Couldn't write a message. Try again."), in: self.view.window)
            }
            self.busy = false
            self.update()
        }
    }

    private func commit() {
        let text = message.text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        busy = true
        update()
        let kind = self.kind
        Task { @MainActor in
            do {
                let next = try await self.checkout.commit(message: text, amend: kind == .amend, all: kind == .all)
                self.busy = false
                if next.notice?.error == true {
                    self.tree = self.checkout.dismissNotice()
                    self.update()
                    Toast.show(next.notice?.text ?? "", in: self.view.window)
                    return
                }
                self.done(next)
                self.dismiss(animated: true)
            } catch {
                self.busy = false
                self.update()
                Toast.show(GitText.failure(error, fallback: "Couldn't commit. Try again."), in: self.view.window)
            }
        }
    }
}
