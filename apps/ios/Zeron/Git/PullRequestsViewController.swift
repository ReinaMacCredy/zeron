import UIKit

final class PullRequestsViewController: UIViewController, UITableViewDataSource, UITableViewDelegate, UITextFieldDelegate {
    enum Segment { case pulls, git }

    private let app: AppModel
    private var segment: Segment
    private let table = UITableView(frame: .zero, style: .grouped)
    private let head = PrListHead()
    private let gitHost = UIView()
    private var git: GitViewController?
    private let titlePill = UIButton(configuration: .glass())
    private lazy var searchItem = UIBarButtonItem(image: UIImage(systemName: "magnifyingglass"), primaryAction: UIAction { [weak self] _ in self?.toggleSearch() })
    private var wantsHistory = false

    private var devices: [PrDevice] = []
    private var deviceId: String?
    private var repositories: [PrRepository] = []
    /// `nil` lists every repository.
    private var repository: String?
    /// The device is still being asked which repositories it has.
    private var finding = false
    private var unreachable: PrNotice?
    private var board: PullRequestBoard?
    private var shown: PrBoardView?
    private var filter = PrFilter.all
    private var loadingMore = false

    private static let deviceKey = "pr.device"
    private static let repoKey = "pr.board.repository"

    init(app: AppModel, segment: Segment = .pulls) {
        self.app = app
        self.segment = segment
        super.init(nibName: nil, bundle: nil)
        title = "Pull requests"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .never
        navigationItem.backButtonDisplayMode = .minimal
        titlePill.configuration?.baseForegroundColor = Palette.text
        titlePill.configuration?.cornerStyle = .capsule
        titlePill.configuration?.imagePlacement = .trailing
        titlePill.configuration?.imagePadding = 6
        titlePill.configuration?.contentInsets = .init(top: 0, leading: 16, bottom: 0, trailing: 13)
        titlePill.configuration?.image = UIImage(systemName: "chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10, weight: .bold))
        titlePill.configuration?.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(.sansSemibold, 16)
            return a
        }
        titlePill.showsMenuAsPrimaryAction = true
        titlePill.accessibilityIdentifier = "pr-page"
        titlePill.heightAnchor.constraint(equalToConstant: 44).isActive = true
        navigationItem.titleView = titlePill
        searchItem.accessibilityLabel = "Search"
        searchItem.accessibilityIdentifier = "pr-search"

        head.field.delegate = self
        head.field.addAction(UIAction { [weak self] _ in self?.searched() }, for: .editingChanged)
        table.dataSource = self
        table.delegate = self
        table.backgroundColor = .clear
        table.separatorStyle = .none
        table.sectionHeaderTopPadding = 0
        table.keyboardDismissMode = .onDrag
        table.contentInset.bottom = 60
        table.accessibilityIdentifier = "pr-board"
        table.register(PrListCell.self, forCellReuseIdentifier: PrListCell.id)
        table.register(PrSkeletonCell.self, forCellReuseIdentifier: PrSkeletonCell.id)
        table.register(PrEmptyCell.self, forCellReuseIdentifier: PrEmptyCell.id)
        table.register(UITableViewCell.self, forCellReuseIdentifier: "more")
        table.refreshControl = UIRefreshControl(frame: .zero, primaryAction: UIAction { [weak self] _ in self?.refresh() })
        for v in [table, gitHost] {
            v.frame = view.bounds
            v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            view.addSubview(v)
        }
        setContentScrollView(table, for: .top)
        head.translatesAutoresizingMaskIntoConstraints = true
        loadDevices()
        showSegment()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        layoutHead()
    }

    /// Over the list the controls scroll with it; over Git they stay above.
    private func layoutHead() {
        let size = CGSize(width: view.bounds.width, height: head.height)
        if segment == .pulls {
            guard table.tableHeaderView !== head || head.frame.size != size else { return }
            head.frame = CGRect(origin: .zero, size: size)
            table.tableHeaderView = head
        } else {
            let top = view.safeAreaInsets.top
            head.frame = CGRect(origin: CGPoint(x: 0, y: top), size: size)
            gitHost.frame = CGRect(x: 0, y: top + size.height, width: view.bounds.width, height: max(0, view.bounds.height - top - size.height))
        }
    }

    // MARK: Loading

    private func loadDevices() {
        devices = app.client?.pullRequestDevices() ?? []
        let saved = UserDefaults.standard.string(forKey: Self.deviceKey)
        let online = devices.filter(\.online).sorted { $0.id == saved && $1.id != saved }
        selectDevice((online.first ?? devices.first)?.id, orElse: online.dropFirst().map(\.id))
    }

    /// `rest`: where to look next when this one has no repository, as long as nobody picked it.
    private func selectDevice(_ id: String?, orElse rest: [String] = []) {
        deviceId = id
        repositories = []
        repository = nil
        board = nil
        shown = nil
        unreachable = nil
        finding = id != nil
        paint()
        guard let id, let client = app.client else { return }
        Task { @MainActor in
            let found = await client.pullRequestRepositories(deviceId: id)
            guard self.deviceId == id, self.finding else { return }
            if found.repositories.isEmpty, let next = rest.first { return self.selectDevice(next, orElse: Array(rest.dropFirst())) }
            self.finding = false
            self.repositories = found.repositories
            self.unreachable = found.error
            let saved = UserDefaults.standard.string(forKey: Self.repoKey)
            self.repository = found.repositories.first { $0.repository == saved }?.repository
            self.attachGit()
            guard !found.repositories.isEmpty else { return self.settle() }
            let board = client.pullRequestList(deviceId: id, repositories: found.repositories.map(\.repository), stars: PrStars.all)
            _ = board.setRepository(repository: self.repository)
            self.board = board
            self.load { filter in filter == .all ? await board.load(refresh: false) : await board.setFilter(filter: filter) }
        }
    }

    private func load(_ work: @escaping (PrFilter) async -> PrBoardView) {
        guard let board else { return }
        let filter = filter
        paint()
        Task { @MainActor in
            _ = await work(filter)
            guard self.board === board, self.filter == filter else { return }
            self.shown = board.view()
            self.settle()
        }
    }

    private func settle() {
        loadingMore = false
        table.refreshControl?.endRefreshing()
        guard table.window != nil, table.visibleCells.contains(where: { $0 is PrSkeletonCell }) else { return paint() }
        UIView.transition(with: table, duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.2, options: [.transitionCrossDissolve, .allowUserInteraction]) { self.paint() }
    }

    private func apply(_ change: (PullRequestBoard) -> PrBoardView) {
        guard let board else { return }
        let next = change(board)
        // Until the first page is in, the board has nothing true to say.
        if shown != nil { shown = next }
        paint()
    }

    private func refresh() {
        guard let board, unreachable == nil else { return loadDevices() }
        load { _ in await board.load(refresh: true) }
    }

    private func selectRepository(_ repo: String?) {
        repository = repo
        UserDefaults.standard.set(repo, forKey: Self.repoKey)
        attachGit()
        apply { $0.setRepository(repository: repo) }
    }

    private func selectFilter(_ next: PrFilter) {
        guard next != filter else { return }
        filter = next
        guard let board else { return paint() }
        shown = nil
        load { await board.setFilter(filter: $0) }
    }

    // MARK: Controls

    private func paint() {
        paintTitle()
        paintChips()
        table.reloadData()
    }

    private func paintTitle() {
        titlePill.configuration?.title = segment == .pulls ? "Pull requests" : "Git"
        titlePill.accessibilityLabel = titlePill.configuration?.title
        titlePill.menu = UIMenu(children: [
            UIAction(title: "Pull requests", image: PRIcon.image(side: 18), state: segment == .pulls ? .on : .off) { [weak self] _ in self?.show(.pulls) },
            UIAction(title: "Git", subtitle: "Branches, commits, stash", image: UIImage(systemName: "arrow.triangle.branch"), state: segment == .git ? .on : .off) { [weak self] _ in self?.show(.git) },
        ])
    }

    private var deviceMenu: UIMenu {
        UIMenu(children: devices.map { d in
            UIAction(title: d.name, subtitle: d.online ? nil : "Offline", state: d.id == deviceId ? .on : .off) { [weak self] _ in
                UserDefaults.standard.set(d.id, forKey: Self.deviceKey)
                self?.selectDevice(d.id)
            }
        })
    }

    private var deviceName: String { devices.first { $0.id == deviceId }?.name ?? "this device" }

    private func paintChips() {
        let git = segment == .git
        let field = board?.view().sortField ?? .updated
        let starred = board?.view().view == .starred
        let count = (starred ? 1 : 0) + (field == .updated ? 0 : 1)
        head.filters.isHidden = git
        head.who.isHidden = git
        head.filters.show(count == 0 ? "Filters" : "\(count)", on: count > 0, menu: UIMenu(children: [
            UIMenu(title: "Sort", options: .displayInline, children: [(PrSortField.updated, "Recently updated"), (.opened, "Recently opened"), (.changes, "Most changes")].map { f, label in
                UIAction(title: label, state: f == field ? .on : .off) { [weak self] _ in self?.apply { $0.setSort(field: f, ascending: false) } }
            }),
            UIAction(title: "Starred only", image: UIImage(systemName: "star"), state: starred ? .on : .off) { [weak self] _ in self?.apply { $0.setView(view: starred ? .everything : .starred) } },
            UIAction(title: "Reset filters", image: UIImage(systemName: "arrow.counterclockwise")) { [weak self] _ in self?.reset() },
        ]))
        if count > 0 { head.filters.accessibilityLabel = "Filters, \(count) on" }
        let whose: [(PrFilter, String)] = [(.all, "All PRs"), (.reviewing, "Your review"), (.authored, "By you")]
        head.who.show(whose.first { $0.0 == filter }?.1 ?? "", on: filter != .all, menu: UIMenu(children: whose.map { f, label in
            UIAction(title: label, state: f == filter ? .on : .off) { [weak self] _ in self?.selectFilter(f) }
        }))
        let picked = repository ?? (git ? repositories.first?.repository : nil)
        let every = git ? [] : [UIAction(title: "All repositories", state: repository == nil ? .on : .off) { [weak self] _ in self?.selectRepository(nil) }]
        head.repo.isHidden = git && repositories.isEmpty
        head.repo.show(picked ?? "All repositories", on: !git && repository != nil, menu: UIMenu(children: every + repositories.map { r in
            UIAction(title: r.repository, state: r.repository == picked ? .on : .off) { [weak self] _ in self?.selectRepository(r.repository) }
        }))
        head.device.isHidden = devices.isEmpty
        head.device.show(deviceName, on: false, menu: deviceMenu)
    }

    private func reset() {
        apply { board in
            _ = board.setSort(field: .updated, ascending: false)
            return board.setView(view: .everything)
        }
        selectRepository(nil)
        selectFilter(.all)
    }

    private func toggleSearch() {
        let on = !head.searching
        if !on {
            head.field.text = ""
            head.field.resignFirstResponder()
            apply { $0.setQuery(query: "") }
        }
        head.searching = on
        if on { table.setContentOffset(CGPoint(x: 0, y: -table.adjustedContentInset.top), animated: false) }
        UIViewPropertyAnimator(duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.26, controlPoint1: CGPoint(x: 0.2, y: 0.85), controlPoint2: CGPoint(x: 0.25, y: 1)) {
            self.layoutHead()
            self.head.layoutIfNeeded()
            self.table.layoutIfNeeded()
        }.startAnimation()
        if on { head.field.becomeFirstResponder() }
    }

    private var asked = ""

    private func searched() {
        let text = head.field.text ?? ""
        let pasted = text.count > asked.count + 1
        asked = text
        if pasted, openLink(text) { return }
        apply { $0.setQuery(query: text) }
    }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        if !openLink(textField.text ?? "") { textField.resignFirstResponder() }
        return true
    }

    private func openLink(_ text: String) -> Bool {
        guard let deviceId, let link = pullRequestLink(url: text.trimmingCharacters(in: .whitespacesAndNewlines)) else { return false }
        toggleSearch()
        navigationController?.pushViewController(PullRequestViewController(app: app, deviceId: deviceId, url: link.url), animated: true)
        return true
    }

    private func toggleStar(_ key: String) {
        PrStars.toggle(key)
        apply { $0.setStars(stars: PrStars.all) }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        apply { $0.setStars(stars: PrStars.all) }
    }

    // MARK: List

    private enum Section { case loading, notice, group(PrGroup), more }

    private var sections: [Section] {
        guard segment == .pulls else { return [] }
        if finding || board != nil && shown == nil { return [.loading] }
        guard let shown, shown.error == nil, shown.empty == nil else { return [.notice] }
        return shown.groups.map { .group($0) } + (shown.canLoadMore ? [.more] : [])
    }

    private func paintNotice(_ cell: PrEmptyCell) {
        if devices.isEmpty {
            return cell.show("No device serves pull requests", "Open Zeron on a computer signed in to GitHub with gh.", action: "Try again") { [weak self] in self?.loadDevices() }
        }
        if let error = unreachable ?? shown?.error {
            return cell.show(error.title, error.body, action: "Try again") { [weak self] in self?.refresh() }
        }
        if repositories.isEmpty {
            return cell.show("No repository on \(deviceName)", "Open a project with a GitHub checkout there, or pick another device.", action: "Choose a device", menu: deviceMenu)
        }
        cell.show(shown?.empty ?? "", "Clear a filter to see more.")
    }

    func numberOfSections(in tableView: UITableView) -> Int { sections.count }

    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        switch sections[section] {
        case .loading: 5
        case .notice, .more: 1
        case let .group(g): g.rows.count
        }
    }

    func tableView(_ tableView: UITableView, heightForHeaderInSection section: Int) -> CGFloat {
        if case .group = sections[section] { 36 } else { .leastNonzeroMagnitude }
    }

    func tableView(_ tableView: UITableView, viewForHeaderInSection section: Int) -> UIView? {
        guard case let .group(g) = sections[section] else { return nil }
        let text = NSMutableAttributedString(string: g.label, attributes: [.font: Fonts.ui(.sansSemibold, 13), .foregroundColor: Palette.secondary])
        text.append(NSAttributedString(string: "  \(g.rows.count)", attributes: [.font: Fonts.ui(.sansMedium, 13), .foregroundColor: Palette.tertiary]))
        let label = UILabel()
        label.attributedText = text
        label.accessibilityTraits = .header
        label.accessibilityIdentifier = "pr-group-\(g.key)"
        label.translatesAutoresizingMaskIntoConstraints = false
        let host = UIView()
        host.addSubview(label)
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: host.leadingAnchor, constant: 16),
            label.bottomAnchor.constraint(equalTo: host.bottomAnchor, constant: -4),
        ])
        return host
    }

    func tableView(_ tableView: UITableView, heightForFooterInSection section: Int) -> CGFloat {
        section == sections.count - 1 && shown?.summary.isEmpty == false && shown?.groups.isEmpty == false ? 36 : .leastNonzeroMagnitude
    }

    func tableView(_ tableView: UITableView, viewForFooterInSection section: Int) -> UIView? {
        guard section == sections.count - 1, let shown, !shown.groups.isEmpty else { return nil }
        let label = PrText.label(Fonts.ui(.sans, 12), Palette.tertiary)
        label.text = shown.summary
        label.textAlignment = .center
        return label
    }

    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        switch sections[indexPath.section] {
        case .loading:
            let cell = tableView.dequeueReusableCell(withIdentifier: PrSkeletonCell.id, for: indexPath) as! PrSkeletonCell
            cell.show(indexPath.row)
            return cell
        case .notice:
            let cell = tableView.dequeueReusableCell(withIdentifier: PrEmptyCell.id, for: indexPath) as! PrEmptyCell
            paintNotice(cell)
            return cell
        case .more:
            let cell = tableView.dequeueReusableCell(withIdentifier: "more", for: indexPath)
            var c = UIListContentConfiguration.cell()
            c.text = loadingMore ? "Loading…" : "Load more"
            c.textProperties.font = Fonts.ui(.sansMedium, 14)
            c.textProperties.color = Palette.accent
            c.textProperties.alignment = .center
            cell.contentConfiguration = c
            cell.backgroundColor = .clear
            cell.accessibilityIdentifier = "pr-load-more"
            return cell
        case let .group(g):
            let cell = tableView.dequeueReusableCell(withIdentifier: PrListCell.id, for: indexPath) as! PrListCell
            cell.show(g.rows[indexPath.row], in: g)
            return cell
        }
    }

    func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        switch sections[indexPath.section] {
        case .more:
            guard let board, !loadingMore else { return }
            loadingMore = true
            load { _ in await board.loadMore() }
        case let .group(g):
            guard let deviceId else { return }
            let row = g.rows[indexPath.row]
            navigationController?.pushViewController(PullRequestViewController(app: app, deviceId: deviceId, url: row.url, updated: row.updated), animated: true)
        case .loading, .notice:
            break
        }
    }

    func tableView(_ tableView: UITableView, trailingSwipeActionsConfigurationForRowAt indexPath: IndexPath) -> UISwipeActionsConfiguration? {
        guard case let .group(g) = sections[indexPath.section] else { return nil }
        let row = g.rows[indexPath.row]
        let star = UIContextualAction(style: .normal, title: row.starred ? "Unstar" : "Star") { [weak self] _, _, done in
            self?.toggleStar(row.starKey)
            done(true)
        }
        star.backgroundColor = Palette.warning
        star.image = UIImage(systemName: row.starred ? "star.slash" : "star")
        return UISwipeActionsConfiguration(actions: [star])
    }

    // MARK: Git

    private func show(_ next: Segment) {
        guard next != segment else { return }
        segment = next
        showSegment()
    }

    private func showSegment() {
        let pulls = segment == .pulls
        if head.searching { toggleSearch() }
        navigationItem.rightBarButtonItem = pulls ? searchItem : nil
        table.isHidden = !pulls
        gitHost.isHidden = pulls
        if !pulls {
            table.tableHeaderView = nil
            view.addSubview(head)
            attachGit()
        }
        layoutHead()
        paint()
    }

    private var projectId: String? {
        (repositories.first { $0.repository == repository } ?? repositories.first)?.projectId
            ?? app.projectOptions.first { $0.device == deviceId && $0.git }?.id
    }

    private func attachGit() {
        guard segment == .git else { return }
        let project = projectId
        if let git, git.projectId == project, git.deviceId == deviceId { return }
        git?.willMove(toParent: nil)
        git?.view.removeFromSuperview()
        git?.removeFromParent()
        git = nil
        guard let deviceId else { return }
        let next = GitViewController(app: app, deviceId: deviceId, projectId: project)
        addChild(next)
        next.view.frame = gitHost.bounds
        next.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        gitHost.addSubview(next.view)
        next.didMove(toParent: self)
        git = next
        if wantsHistory { next.showHistory() }
    }

    func showGit(history: Bool) {
        loadViewIfNeeded()
        show(.git)
        wantsHistory = history
        if history { git?.showHistory() }
    }
}

/// The search field, folded away until asked for, over one line of filters.
private final class PrListHead: UIView {
    let field = UISearchTextField()
    let filters = PrFilterChip(identifier: "pr-filters", filters: true)
    let who = PrFilterChip(identifier: "pr-who")
    let repo = PrFilterChip(identifier: "pr-repo")
    let device = PrFilterChip(identifier: "pr-device")
    private let scroll = FadingScrollView()
    private let row = UIStackView()
    var searching = false { didSet { setNeedsLayout() } }

    var height: CGFloat { 44 + (searching ? 52 : 0) }

    override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        field.placeholder = "Search, or paste a PR link"
        field.font = Fonts.ui(.sans, 15.5)
        field.textColor = Palette.text
        field.backgroundColor = Palette.controlFill
        field.borderStyle = .none
        field.layer.cornerRadius = 21
        field.returnKeyType = .search
        field.autocorrectionType = .no
        field.autocapitalizationType = .none
        field.alpha = 0
        field.accessibilityIdentifier = "pr-search-field"
        let glass = PrText.icon("magnifyingglass", 15, tint: Palette.tertiary)
        glass.frame = CGRect(x: 0, y: 0, width: 40, height: 42)
        field.leftView = glass
        addSubview(field)
        row.spacing = 8
        for chip in [filters, who, repo, device] { row.addArrangedSubview(chip) }
        row.translatesAutoresizingMaskIntoConstraints = false
        scroll.showsHorizontalScrollIndicator = false
        scroll.contentInset = UIEdgeInsets(top: 0, left: 16, bottom: 0, right: 16)
        scroll.addSubview(row)
        addSubview(scroll)
        NSLayoutConstraint.activate([
            row.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            row.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            row.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
            row.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        field.alpha = searching ? 1 : 0
        field.frame = CGRect(x: 16, y: searching ? 0 : -42, width: max(0, bounds.width - 32), height: 42)
        scroll.frame = CGRect(x: 0, y: searching ? 54 : 2, width: bounds.width, height: 32)
    }
}
