import UIKit

class SessionListController: UIViewController, UICollectionViewDelegate {
    enum Item: Hashable {
        case folder(String)
        case session(String)
        /// A session under Needs you, where the drawer's groups list it too.
        case ask(String)
        case header(String)
        /// A group's "N settled" row.
        case settled(String)
        case devices
        case today
        case pullRequests
        /// "Show N more" at a section's foot (Activity's Archived).
        case more(String)
    }

    let app: AppModel
    var collectionView: UICollectionView!
    var dataSource: UICollectionViewDiffableDataSource<String, Item>!
    private(set) var sessions: [String: SessionRowVM] = [:]
    private var asks: [String: SessionRowVM] = [:]
    private var folds: [String: SettledFold] = [:]
    private var groups: [String: TreePlace.Group] = [:]
    /// The drawer's groups and rows; the iPad sidebar keeps its own.
    var treed = false
    var filter: SidebarFilter?
    private var greetingHoldsMenu = false
    private(set) var folders: [String: FolderRowVM] = [:]
    private var headers: [String: String] = [:]
    private var token: AnyObject?
    var reorderable = false
    var archivedRows = false
    var swipes = true
    /// The drawer's own row actions: its swipe to the left closes the drawer.
    let rowSwipe = RowSwipe()
    /// The session open beside this list (iPad sidebar): drawn as current.
    var currentChatId: String? {
        didSet {
            guard oldValue != currentChatId, dataSource != nil else { return }
            var s = dataSource.snapshot()
            let ids = Set([oldValue, currentChatId].compactMap { $0 })
            s.reconfigureItems(s.itemIdentifiers.filter { if case let .session(id) = $0 { return ids.contains(id) } else { return false } })
            dataSource.apply(s, animatingDifferences: false)
        }
    }
    var collapsible = false
    var movesAcrossSections = false
    private(set) var collapsed = Set(UserDefaults.standard.stringArray(forKey: "collapsedSections") ?? ["settled"])
    /// Activity's shelves start folded: the ones opened, kept apart.
    private(set) var openShelves = Set(UserDefaults.standard.stringArray(forKey: ActivityList.Keys.openShelves) ?? [])
    private var headerStates: [String: SectionHeaderCell.State] = [:]
    private var shownToday: TodayPage?
    private var shownPulls: TodayPullRequests?

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        var config = UICollectionLayoutListConfiguration(appearance: .plain)
        config.backgroundColor = .clear
        config.showsSeparators = false
        if !treed {
            config.leadingSwipeActionsConfigurationProvider = { [weak self] path in self?.leadingSwipe(path) }
            config.trailingSwipeActionsConfigurationProvider = { [weak self] path in self?.trailingSwipe(path) }
        }
        // The sidebar's rows stand in line with Home and More above them.
        let layout = treed ? UICollectionViewCompositionalLayout { _, environment in
            let section = NSCollectionLayoutSection.list(using: config, layoutEnvironment: environment)
            section.contentInsets.leading += 8
            return section
        } : UICollectionViewCompositionalLayout.list(using: config)
        collectionView = UICollectionView(frame: view.bounds, collectionViewLayout: layout)
        collectionView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        collectionView.backgroundColor = .clear
        collectionView.delegate = self
        if movesAcrossSections {
            collectionView.dragDelegate = self
            collectionView.dropDelegate = self
            collectionView.dragInteractionEnabled = true
        }
        view.addSubview(collectionView)

        let sessionReg = UICollectionView.CellRegistration<SessionCell, Item> { [weak self] cell, path, item in
            guard let self, let (id, vm) = self.row(item) else { return }
            cell.configure(vm, instanceIcon: InstanceIcons.shared.icon(deviceId: vm.deviceId, instanceId: vm.instanceId, client: self.app.client), draft: id != self.currentChatId && Drafts.has(id))
            cell.isCurrent = id == self.currentChatId
            cell.accessories = self.reorderable ? [.reorder(displayed: .whenEditing)] : []
            cell.onToggleChildren = { [weak self] in self?.toggleChildren(id) }
            guard self.treed else { return }
            cell.accessibilityCustomActions = self.rowActions(path).map { action in
                UIAccessibilityCustomAction(name: action.title) { _ in
                    action.run()
                    return true
                }
            }
        }
        let folderReg = UICollectionView.CellRegistration<FolderCell, String> { [weak self] cell, _, id in
            guard let vm = self?.folders[id] else { return }
            cell.configure(vm)
        }
        let settledReg = UICollectionView.CellRegistration<SettledFoldCell, String> { [weak self] cell, _, key in
            guard let fold = self?.folds[key] else { return }
            cell.configure(fold)
        }
        let groupReg = UICollectionView.CellRegistration<GroupHeadCell, String> { [weak self] cell, _, id in
            guard let self, let group = self.groups[id] else { return }
            cell.configure(id: id, title: self.headers[id] ?? "", pinned: self.app.frontPage.folders.contains { $0.id == id && $0.symbol == "pin" }, group: group)
        }
        let lineReg = UICollectionView.CellRegistration<TodayLineCell, Item> { [weak self] cell, _, _ in
            guard let page = self?.shownToday else { return }
            cell.configure(page, options: self?.filter.flatMap { $0.hasChips ? nil : $0.options })
        }
        let devicesReg = UICollectionView.CellRegistration<DeviceChipsCell, Item> { [weak self] cell, _, _ in
            guard let filter = self?.filter else { return }
            filter.holdOptions()
            cell.host(filter)
        }
        let headerReg = UICollectionView.CellRegistration<UICollectionViewListCell, String> { [weak self] cell, _, id in
            var c = UIListContentConfiguration.plainHeader()
            c.text = self?.headers[id]
            c.textProperties.font = Fonts.ui(.sansSemibold, 13)
            c.textProperties.color = Palette.secondary
            c.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 18, leading: 20, bottom: 6, trailing: 20)
            cell.contentConfiguration = c
            var bg = UIBackgroundConfiguration.clear()
            bg.backgroundColor = .clear
            cell.backgroundConfiguration = bg
        }
        let sectionReg = UICollectionView.CellRegistration<SectionHeaderCell, String> { [weak self] cell, _, id in
            guard let state = self?.headerStates[id] else { return }
            cell.onClear = { [weak self] in self?.clearShelf(id) }
            cell.configure(state)
        }
        let todayReg = UICollectionView.CellRegistration<TodayCardCell, Item> { [weak self] cell, _, _ in
            guard let page = self?.shownToday else { return }
            cell.configure(page)
        }
        let pullsReg = UICollectionView.CellRegistration<UICollectionViewListCell, Item> { [weak self] cell, _, _ in
            guard let pulls = self?.shownPulls else { return }
            var c = UIListContentConfiguration.subtitleCell()
            c.image = UIImage(systemName: "arrow.triangle.pull")
            c.imageProperties.tintColor = StatusTone.input
            c.text = pulls.title
            c.textProperties.font = Fonts.ui(.sansMedium, TypeScale.size(16.5))
            c.textProperties.color = Palette.text
            c.secondaryText = pulls.meta
            c.secondaryTextProperties.font = Fonts.ui(.sans, TypeScale.size(13.5))
            c.secondaryTextProperties.color = Palette.secondary
            c.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 10, leading: 20, bottom: 10, trailing: 20)
            cell.contentConfiguration = c
            cell.accessories = [.disclosureIndicator()]
            cell.backgroundConfiguration = .clear()
            cell.accessibilityIdentifier = "needs-you-prs"
        }
        let moreReg = UICollectionView.CellRegistration<UICollectionViewListCell, String> { cell, _, id in
            var c = UIListContentConfiguration.cell()
            c.text = "Show more"
            c.textProperties.font = Fonts.ui(.sansMedium, 14)
            c.textProperties.color = Palette.accent
            c.textProperties.alignment = .center
            cell.contentConfiguration = c
            var bg = UIBackgroundConfiguration.clear()
            bg.backgroundColor = .clear
            cell.backgroundConfiguration = bg
            cell.accessibilityIdentifier = "show-more-\(id)"
            cell.accessibilityTraits = .button
        }
        dataSource = UICollectionViewDiffableDataSource(collectionView: collectionView) { [weak self] cv, path, item in
            switch item {
            case .today where self?.treed == true: cv.dequeueConfiguredReusableCell(using: lineReg, for: path, item: item)
            case .today: cv.dequeueConfiguredReusableCell(using: todayReg, for: path, item: item)
            case .devices: cv.dequeueConfiguredReusableCell(using: devicesReg, for: path, item: item)
            case let .settled(key): cv.dequeueConfiguredReusableCell(using: settledReg, for: path, item: key)
            case .pullRequests: cv.dequeueConfiguredReusableCell(using: pullsReg, for: path, item: item)
            case let .more(id): cv.dequeueConfiguredReusableCell(using: moreReg, for: path, item: id)
            case .session, .ask: cv.dequeueConfiguredReusableCell(using: sessionReg, for: path, item: item)
            case let .folder(id): cv.dequeueConfiguredReusableCell(using: folderReg, for: path, item: id)
            case let .header(id) where self?.groups[id] != nil: cv.dequeueConfiguredReusableCell(using: groupReg, for: path, item: id)
            case let .header(id) where self?.collapsible == true: cv.dequeueConfiguredReusableCell(using: sectionReg, for: path, item: id)
            case let .header(id): cv.dequeueConfiguredReusableCell(using: headerReg, for: path, item: id)
            }
        }
        token = app.observeList { [weak self] in self?.listChanged($0) }
        for name in [InstanceIcons.didChange, Drafts.didChange] {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    var s = self.dataSource.snapshot()
                    s.reconfigureItems(s.itemIdentifiers)
                    self.dataSource.apply(s, animatingDifferences: false)
                }
            }
        }
        reload(animated: false)
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (self: SessionListController, _) in
            var s = self.dataSource.snapshot()
            s.reconfigureItems(s.itemIdentifiers)
            self.dataSource.apply(s, animatingDifferences: false)
            self.collectionView.collectionViewLayout.invalidateLayout()
        }
        let refresh = UIRefreshControl()
        refresh.addAction(UIAction { [weak self, weak refresh] _ in
            guard let self else { return refresh?.endRefreshing() ?? () }
            self.app.refresh { [weak self] in
                guard let self, let cv = collectionView else { return refresh?.endRefreshing() ?? () }
                // UIKit's animated end collides with its deferred top pin on the first pull after launch and settles ~17pt past the top.
                let from = cv.contentOffset
                let shell = navigationController?.view
                UIView.performWithoutAnimation {
                    refresh?.endRefreshing()
                    shell?.layoutIfNeeded()
                }
                let top = CGPoint(x: from.x, y: -cv.adjustedContentInset.top)
                guard from.y < top.y, !cv.isTracking else { return }
                cv.contentOffset = from
                UIView.animate(withDuration: 0.3, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) { cv.contentOffset = top }
            }
        }, for: .valueChanged)
        refresh.accessibilityIdentifier = "pull-to-refresh"
        collectionView.refreshControl = refresh
    }

    /// Changes came while nobody saw the list: it takes them in when it is back.
    private var behind = false

    /// Its rows go by their words (a search), or draw other words than the list's (Activity).
    var goesByWords: Bool { false }

    func listChanged(_ change: AppModel.ListChange?) {
        guard view.window != nil else { return behind = true }
        guard let change, change.inPlace, !change.today, !behind, !goesByWords else { return reload(animated: true) }
        redraw(change.rows)
    }

    /// Rows that say something else where they stand. One without a cell is drawn when it gets one.
    private func redraw(_ ids: Set<String>) {
        var redrawn: [Item] = []
        for id in ids {
            guard let now = app.list.rows[id]?.vm else { continue }
            func say(_ item: Item, _ shown: inout SessionRowVM?) {
                guard let old = shown else { return }
                let new = old.worded(like: now)
                guard new != old else { return }
                shown = new
                if let path = dataSource.indexPath(for: item), collectionView.cellForItem(at: path) != nil { redrawn.append(item) }
            }
            say(.session(id), &sessions[id])
            say(.ask(id), &asks[id])
        }
        guard !redrawn.isEmpty else { return }
        var snapshot = dataSource.snapshot()
        snapshot.reconfigureItems(redrawn)
        dataSource.apply(snapshot, animatingDifferences: live)
    }

    /// While the page slides in or out, a row's own move would play on top of it.
    private var live: Bool { view.window != nil && transitionCoordinator == nil && !UIAccessibility.isReduceMotionEnabled }

    private func catchUp() {
        if behind { reload(animated: false) }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        catchUp()
    }

    override func viewIsAppearing(_ animated: Bool) {
        super.viewIsAppearing(animated)
        catchUp()
    }

    func buildSections() -> [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] { [] }

    func todayPage() -> TodayPage? { nil }

    func openToday() {}

    /// The Needs-you section's pull request row (front page).
    func pullRequestAttention() -> TodayPullRequests? { nil }

    func openPullRequestAttention(_ pulls: TodayPullRequests) {}

    func hiddenRows(_ id: String) -> Int { 0 }

    /// The rows a header counts and reads its live dot from.
    func headerRows(_ id: String, shown: [SessionRowVM]) -> [SessionRowVM] { shown }

    /// What a shelf holds, a group counted once; nil where its header counts rows.
    func shelfCount(_ id: String) -> Int? { nil }

    /// Everything on the shelf put away, its rows not shown yet too.
    func clearShelf(_ id: String) {}

    func showMore(_ id: String) {}

    /// A section's rows as the drawer's groups draw them, and its header where a person made the group.
    func treeLines(_ id: String, _ rows: [SessionRowVM]) -> (lines: [SidebarTree.Line], group: TreePlace.Group?, headless: Bool)? { nil }

    func shelvesDevices() -> Bool { false }

    private func row(_ item: Item) -> (String, SessionRowVM)? {
        switch item {
        case let .session(id): sessions[id].map { (id, $0) }
        case let .ask(id): asks[id].map { (id, $0) }
        default: nil
        }
    }

    func reload(animated: Bool) {
        behind = false
        let sections = buildSections()
        var snapshot = NSDiffableDataSourceSnapshot<String, Item>()
        var nextSessions: [String: SessionRowVM] = [:]
        var nextFolders: [String: FolderRowVM] = [:]
        var nextAsks: [String: SessionRowVM] = [:]
        var nextFolds: [String: SettledFold] = [:]
        var nextGroups: [String: TreePlace.Group] = [:]
        var changed: [Item] = []
        let today = todayPage()
        let holdsMenu = filter?.hasChips == false
        if let today {
            snapshot.appendSections(["today"])
            snapshot.appendItems([.today], toSection: "today")
            if shownToday != nil, shownToday != today || holdsMenu != greetingHoldsMenu { changed.append(.today) }
        }
        greetingHoldsMenu = holdsMenu
        shownToday = today
        if shelvesDevices() {
            if today == nil { snapshot.appendSections(["today"]) }
            snapshot.appendItems([.devices], toSection: "today")
        }
        let pulls = pullRequestAttention()
        if shownPulls != nil, shownPulls != pulls { changed.append(.pullRequests) }
        shownPulls = pulls
        for s in sections {
            let attention = s.id == "needs-you" ? pulls : nil
            snapshot.appendSections([s.id])
            var items: [Item] = []
            let tree = treeLines(s.id, s.sessions)
            if let header = s.header, tree?.headless != true {
                if let group = tree?.group {
                    if let old = groups[s.id], old != group || headers[s.id] != header { changed.append(.header(s.id)) }
                    nextGroups[s.id] = group
                }
                headers[s.id] = header
                items.append(.header(s.id))
                if tree?.group?.open == false {
                    snapshot.appendItems(items, toSection: s.id)
                    continue
                }
                if collapsible, tree?.group == nil {
                    let held = shelfCount(s.id)
                    let counted = held == nil ? headerRows(s.id, shown: s.sessions) : []
                    let state = SectionHeaderCell.State(
                        id: s.id,
                        title: header,
                        count: held ?? counted.count + Int(attention?.count ?? 0) + hiddenRows(s.id),
                        collapsed: isCollapsed(s.id),
                        live: counted.contains { $0.status == .working } ? .spinner : counted.contains { $0.status == .awaiting } ? .dot(treed ? Palette.ask : StatusTone.input) : nil,
                        clears: held != nil && s.id == "settled"
                    )
                    if let old = headerStates[s.id], old != state { changed.append(.header(s.id)) }
                    headerStates[s.id] = state
                    if state.collapsed {
                        snapshot.appendItems(items, toSection: s.id)
                        continue
                    }
                }
            }
            for f in s.folders {
                if folders[f.id] != nil, folders[f.id] != f { changed.append(.folder(f.id)) }
                nextFolders[f.id] = f
                items.append(.folder(f.id))
            }
            for line in tree?.lines ?? s.sessions.map(SidebarTree.Line.row) {
                switch line {
                case let .row(r) where treed && s.id == "needs-you":
                    if let old = asks[r.id], old != r, !old.draws(like: r) { changed.append(.ask(r.id)) }
                    nextAsks[r.id] = r
                    items.append(.ask(r.id))
                case let .row(r):
                    guard nextSessions[r.id] == nil else { continue }
                    if let old = sessions[r.id], old != r, !old.draws(like: r) { changed.append(.session(r.id)) }
                    nextSessions[r.id] = r
                    items.append(.session(r.id))
                case let .settled(fold):
                    if let old = folds[fold.key], old != fold { changed.append(.settled(fold.key)) }
                    nextFolds[fold.key] = fold
                    items.append(.settled(fold.key))
                }
            }
            if attention != nil { items.append(.pullRequests) }
            if hiddenRows(s.id) > 0 {
                items.append(.more(s.id))
                changed.append(.more(s.id))
            }
            snapshot.appendItems(items, toSection: s.id)
        }
        sessions = nextSessions
        asks = nextAsks
        folds = nextFolds
        groups = nextGroups
        folders = nextFolders
        let present = Set(snapshot.itemIdentifiers)
        let redrawn = changed.filter { present.contains($0) }
        if redrawn.isEmpty, holds(snapshot) { return }
        snapshot.reconfigureItems(redrawn)
        let live = animated && live
        guard live, let move = ListMove(collectionView, dataSource, to: snapshot.itemIdentifiers) else {
            return dataSource.apply(snapshot, animatingDifferences: live)
        }
        motion?.finish()
        dataSource.apply(snapshot, animatingDifferences: false)
        collectionView.layoutIfNeeded()
        motion = move
        move.play()
    }

    private func holds(_ next: NSDiffableDataSourceSnapshot<String, Item>) -> Bool {
        let now = dataSource.snapshot()
        return now.sectionIdentifiers == next.sectionIdentifiers && now.itemIdentifiers == next.itemIdentifiers
            && now.sectionIdentifiers.allSatisfy { now.numberOfItems(inSection: $0) == next.numberOfItems(inSection: $0) }
    }

    /// Alive as long as it moves.
    private weak var motion: ListMotion<String, Item>?

    /// Reloads for a fold the person tapped, moving from the row that holds it; a crossfade without one.
    fileprivate func refold(_ head: Item?) {
        UISelectionFeedbackGenerator().selectionChanged()
        motion?.finish()
        let next = UIAccessibility.isReduceMotionEnabled ? nil : head.flatMap { ListFold(collectionView, dataSource, head: $0) }
        reload(animated: false)
        collectionView.layoutIfNeeded()
        guard let next else { return UIView.transition(with: collectionView, duration: 0.12, options: [.transitionCrossDissolve, .allowUserInteraction]) {} }
        motion = next
        next.play()
    }

    func listDidScroll(_ scrollView: UIScrollView) {}

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        listDidScroll(scrollView)
    }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt indexPath: IndexPath) {
        collectionView.deselectItem(at: indexPath, animated: true)
        switch dataSource.itemIdentifier(for: indexPath) {
        case let .session(id), let .ask(id):
            openSession(id)
        case let .settled(key):
            toggleSettled(key)
        case let .folder(id):
            openFolder(id)
        case .today:
            openToday()
        case .pullRequests:
            if let shownPulls { openPullRequestAttention(shownPulls) }
        case let .more(id):
            showMore(id)
        case let .header(id) where collapsible:
            toggleSection(id)
        default:
            break
        }
    }

    func collectionView(_ collectionView: UICollectionView, shouldSelectItemAt indexPath: IndexPath) -> Bool {
        switch dataSource.itemIdentifier(for: indexPath) {
        case .header: collapsible
        case .devices: false
        default: true
        }
    }

    func toggleSection(_ id: String) {
        let header = Item.header(id)
        setCollapsed(id, !isCollapsed(id))
        refold(dataSource.indexPath(for: header) == nil ? SidebarTree.lead(id).map(Item.session) : header)
    }

    func isCollapsed(_ id: String) -> Bool {
        ActivityList.Section.shelves.contains(id) ? !openShelves.contains(id) : collapsed.contains(id)
    }

    func setCollapsed(_ id: String, _ folded: Bool) {
        if ActivityList.Section.shelves.contains(id) {
            if folded { openShelves.remove(id) } else { openShelves.insert(id) }
            UserDefaults.standard.set(Array(openShelves), forKey: ActivityList.Keys.openShelves)
        } else {
            if folded { collapsed.insert(id) } else { collapsed.remove(id) }
            UserDefaults.standard.set(Array(collapsed), forKey: "collapsedSections")
        }
    }

    /// Leads whose step threads are hidden. Local to this phone; open by default.
    private(set) var closedLeads = Set(UserDefaults.standard.stringArray(forKey: "closedLeads") ?? [])

    func toggleChildren(_ id: String) {
        if closedLeads.remove(id) == nil { closedLeads.insert(id) }
        UserDefaults.standard.set(Array(closedLeads), forKey: "closedLeads")
        refold(.session(id))
    }

    /// Groups whose settled sessions show. Local to this phone; folded by default.
    private(set) var openSettled = Set(UserDefaults.standard.stringArray(forKey: "openSettled") ?? [])

    private func toggleSettled(_ key: String) {
        if openSettled.remove(key) == nil { openSettled.insert(key) }
        UserDefaults.standard.set(Array(openSettled), forKey: "openSettled")
        refold(.settled(key))
    }

    /// Each lead followed by its step threads and opened chats, one level in.
    func withChildren(_ rows: [SessionRowVM]) -> [SessionRowVM] {
        treed ? rows : rows.flatMap { row -> [SessionRowVM] in
            guard let children = app.frontPage.nested[row.id], !children.isEmpty else { return [row] }
            var lead = row
            lead.childCount = children.count
            lead.childrenOpen = !closedLeads.contains(row.id)
            guard lead.childrenOpen else { return [lead] }
            return [lead] + children.map { var c = $0; c.depth = 1; c.railed = row.railed; return c }
        }
    }

    func headerMenu(_ id: String) -> UIMenu? { nil }

    /// The menu of the group a session heads, which draws no header to hold it.
    func groupMenu(_ id: String) -> UIMenu? { nil }

    func dropTarget(_ id: String) -> SessionDropTarget? { nil }

    func openSession(_ id: String) {
        if let split = splitViewController as? SplitRootController, !split.isCollapsed {
            split.openSession(id)
            return
        }
        let host = navigationController?.viewControllers.first
        if host is DrawerViewController || (host is MoreViewController && (router as? SplitRootController)?.isCollapsed == true) {
            router?.openSession(id)
            return
        }
        navigationController?.pushViewController(SessionViewController(app: app, chatId: id), animated: true)
    }

    /// Archives a group's threads but its main one, and the group with them.
    func clearAction(_ id: String, then: @escaping () -> Void = {}) -> UIAction? {
        guard let out = app.clearGroup(id), out.all.threads > 0 else { return nil }
        let n = out.all.threads
        return UIAction(
            title: out.main == nil ? "Archive All Threads" : "Archive All but Main",
            subtitle: "\(n) thread\(n == 1 ? "" : "s"), then the group goes",
            image: UIImage(systemName: "archivebox")
        ) { [weak self] _ in self?.clearGroup(id, then: then) }
    }

    /// Asks first while a thread still works: archiving it stops its work.
    private func clearGroup(_ id: String, then: @escaping () -> Void) {
        guard let out = app.clearGroup(id) else { return }
        let left = out.all.threads - out.idle.threads
        guard left > 0 else {
            app.putAway(out.all)
            return then()
        }
        let sheet = UIAlertController(
            title: "\(left) thread\(left == 1 ? " is" : "s are") still working",
            message: "Archiving \(left == 1 ? "it stops its" : "them stops their") work." + (out.main == nil ? "" : " The main thread stays either way."),
            preferredStyle: .actionSheet
        )
        if out.idle.threads > 0 {
            sheet.addAction(UIAlertAction(title: "Archive \(out.idle.threads), Keep \(left) Working", style: .default) { [weak self] _ in
                guard let self, let now = app.clearGroup(id) else { return }
                app.putAway(now.idle, leaving: now.all.threads - now.idle.threads)
            })
        }
        sheet.addAction(UIAlertAction(title: "Stop \(left) and Archive All \(out.all.threads)", style: .destructive) { [weak self] _ in
            guard let self, let now = app.clearGroup(id) else { return }
            app.putAway(now.all, stopping: now.stop)
            then()
        })
        sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        if let path = dataSource.indexPath(for: .header(id)) ?? SidebarTree.lead(id).flatMap({ dataSource.indexPath(for: .session($0)) }) {
            anchor(sheet, at: path)
        } else {
            sheet.popoverPresentationController?.barButtonItem = navigationItem.rightBarButtonItem
        }
        present(sheet, animated: true)
    }

    func openFolder(_ id: String) {
        guard let f = folders[id] ?? app.frontPage.folders.first(where: { $0.id == id }) else { return }
        navigationController?.pushViewController(FolderViewController(app: app, folder: f), animated: true)
    }

    private func sessionId(_ path: IndexPath) -> String? {
        dataSource.itemIdentifier(for: path).flatMap(row)?.0
    }

    private func isArchivedRow(_ path: IndexPath) -> Bool {
        if archivedRows { return true }
        let sections = dataSource.snapshot().sectionIdentifiers
        return path.section < sections.count && sections[path.section] == ActivityList.Section.archived
    }

    private func leadingSwipe(_ path: IndexPath) -> UISwipeActionsConfiguration? {
        guard swipes, !isArchivedRow(path), let id = sessionId(path), let vm = sessions[id] ?? asks[id] else { return nil }
        let pin = UIContextualAction(style: .normal, title: vm.pinned ? "Unpin" : "Pin") { [weak self] _, _, done in
            self?.app.setPinned(id, !vm.pinned)
            done(true)
        }
        pin.image = UIImage(systemName: vm.pinned ? "pin.slash.fill" : "pin.fill")
        pin.backgroundColor = Palette.accent
        let settle = UIContextualAction(style: .normal, title: vm.settled ? "Unsettle" : "Settle") { [weak self] _, _, done in
            self?.app.setSettled(id, !vm.settled)
            done(true)
        }
        settle.image = UIImage(systemName: vm.settled ? "tray.and.arrow.up.fill" : "checkmark.circle.fill")
        settle.backgroundColor = StatusTone.done
        return UISwipeActionsConfiguration(actions: app.organization == .inbox ? [pin, settle] : [pin])
    }

    /// The buttons a drawer row slides aside for; the rest of its actions are in the long-press menu.
    func rowActions(_ path: IndexPath) -> [RowAction] {
        guard let id = sessionId(path), let vm = sessions[id] ?? asks[id] else { return [] }
        if isArchivedRow(path) {
            return [RowAction(title: "Unarchive", symbol: "tray.and.arrow.up.fill", color: Palette.accent) { [weak self] in self?.app.unarchive(id) }]
        }
        var out = [RowAction(title: vm.pinned ? "Unpin" : "Pin", symbol: vm.pinned ? "pin.slash.fill" : "pin.fill", color: Palette.accent) { [weak self] in self?.app.setPinned(id, !vm.pinned) }]
        if app.organization == .inbox {
            out.append(RowAction(title: vm.settled ? "Unsettle" : "Settle", symbol: vm.settled ? "arrow.uturn.backward" : "checkmark", color: UIColor(hex: 0x1F9D6B)) { [weak self] in self?.app.setSettled(id, !vm.settled) })
        }
        if !(app.activityOn && vm.status == .working) {
            out.append(RowAction(title: "Archive", symbol: "archivebox.fill", color: UIColor(hex: 0x74747C)) { [weak self] in self?.app.archive(id) })
        }
        return out
    }

    private func trailingSwipe(_ path: IndexPath) -> UISwipeActionsConfiguration? {
        guard swipes, let id = sessionId(path) else { return nil }
        if isArchivedRow(path) {
            let restore = UIContextualAction(style: .normal, title: "Unarchive") { [weak self] _, _, done in
                self?.app.unarchive(id)
                done(true)
            }
            restore.image = UIImage(systemName: "tray.and.arrow.up.fill")
            restore.backgroundColor = Palette.accent
            return UISwipeActionsConfiguration(actions: [restore])
        }
        let archive = UIContextualAction(style: .destructive, title: "Archive") { [weak self] _, _, done in
            self?.app.archive(id)
            done(true)
        }
        archive.image = UIImage(systemName: "archivebox.fill")
        archive.backgroundColor = Palette.secondary
        if app.activityOn, let vm = sessions[id] ?? asks[id] {
            let underWay = vm.status == .working
            if vm.sleepUntil != nil {
                let wake = UIContextualAction(style: .normal, title: "Wake") { [weak self] _, _, done in
                    self?.app.wake(id)
                    done(true)
                }
                wake.image = UIImage(systemName: "sun.max.fill")
                wake.backgroundColor = .systemOrange
                return UISwipeActionsConfiguration(actions: underWay ? [wake] : [archive, wake])
            }
            let sleep = UIContextualAction(style: .normal, title: "Sleep") { [weak self] _, _, done in
                self?.presentSleepSheet(id, at: path)
                done(true)
            }
            sleep.image = UIImage(systemName: "moon.fill")
            sleep.backgroundColor = .systemIndigo
            return UISwipeActionsConfiguration(actions: underWay ? [sleep] : [archive, sleep])
        }
        let move = UIContextualAction(style: .normal, title: "Move") { [weak self] _, _, done in
            self?.presentMoveMenu(id, at: path)
            done(true)
        }
        move.image = UIImage(systemName: "folder.fill")
        move.backgroundColor = UIColor(hex: 0x5E6AD2)
        return UISwipeActionsConfiguration(actions: [archive, move])
    }

    func collectionView(_ collectionView: UICollectionView, contextMenuConfigurationForItemsAt indexPaths: [IndexPath], point: CGPoint) -> UIContextMenuConfiguration? {
        if let path = indexPaths.first, case let .header(id) = dataSource.itemIdentifier(for: path), let menu = headerMenu(id) {
            return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { _ in menu }
        }
        guard swipes, let path = indexPaths.first, let id = sessionId(path), let vm = sessions[id] ?? asks[id] else { return nil }
        rowSwipe.close()
        let archivedRow = isArchivedRow(path)
        let preview: UIContextMenuContentPreviewProvider? = app.row(id).map { row in { SessionPreviewController(row: row, steps: self.app.frontPage.nested[id]?.count ?? 0) } }
        return UIContextMenuConfiguration(identifier: id as NSString, previewProvider: preview) { [weak self] _ in
            guard let self else { return nil }
            if archivedRow {
                return UIMenu(children: [
                    UIAction(title: "Unarchive", image: UIImage(systemName: "tray.and.arrow.up")) { _ in self.app.unarchive(id) },
                    UIAction(title: "Rename…", image: UIImage(systemName: "pencil")) { _ in self.rename(id) },
                    self.deleteAction(id),
                ])
            }
            let settle = UIAction(title: vm.settled ? "Unsettle" : "Settle", image: UIImage(systemName: vm.settled ? "tray.and.arrow.up" : "checkmark.circle")) { _ in self.app.setSettled(id, !vm.settled) }
            if self.app.activityOn {
                var activity: [UIMenuElement] = [self.sleepMenu(vm)]
                if vm.canStopWaiting {
                    activity.append(UIAction(title: "Stop Waiting", image: UIImage(systemName: "xmark.circle")) { _ in self.app.stopWaiting(id) })
                }
                return UIMenu(children: [
                    UIAction(title: vm.pinned ? "Unpin" : "Pin", image: UIImage(systemName: vm.pinned ? "pin.slash" : "pin")) { _ in self.app.setPinned(id, !vm.pinned) },
                    UIAction(title: "Rename…", image: UIImage(systemName: "pencil")) { _ in self.rename(id) },
                    UIMenu(options: .displayInline, children: activity),
                    vm.status == .working
                        ? UIAction(title: "Archive", subtitle: "Stop it first: its agent is still working", image: UIImage(systemName: "archivebox"), attributes: .disabled) { _ in }
                        : UIAction(title: "Archive", image: UIImage(systemName: "archivebox")) { _ in self.app.archive(id) },
                    self.deleteAction(id),
                ] + [self.groupMenu(id)].compactMap { $0 })
            }
            return UIMenu(children: [
                UIAction(title: vm.pinned ? "Unpin" : "Pin", image: UIImage(systemName: vm.pinned ? "pin.slash" : "pin")) { _ in self.app.setPinned(id, !vm.pinned) },
            ] + (self.app.organization == .inbox ? [settle] : []) + [
                self.moveMenu(id),
                UIAction(title: "Rename…", image: UIImage(systemName: "pencil")) { _ in self.rename(id) },
                UIAction(title: "Archive", image: UIImage(systemName: "archivebox")) { _ in self.app.archive(id) },
                self.deleteAction(id),
            ] + [self.groupMenu(id)].compactMap { $0 })
        }
    }

    func sleepMenu(_ vm: SessionRowVM) -> UIMenuElement {
        let id = vm.id
        if vm.sleepUntil != nil {
            return UIAction(title: "Wake", image: UIImage(systemName: "sun.max")) { [weak self] _ in self?.app.wake(id) }
        }
        var times: [UIMenuElement] = ActivityList.presets(now: Date()).map { p in
            UIAction(title: p.title, subtitle: p.detail) { [weak self] _ in self?.app.sleep(id, until: p.until) }
        }
        times.append(UIMenu(options: .displayInline, children: [
            UIAction(title: "Custom…", image: UIImage(systemName: "calendar")) { [weak self] _ in self?.presentCustomSleep(id) },
        ]))
        return UIMenu(title: "Sleep", image: UIImage(systemName: "moon"), children: times)
    }

    /// The swipe's own button slides away as its row closes, so a sheet points at the row's end.
    private func anchor(_ sheet: UIAlertController, at path: IndexPath) {
        guard let row = collectionView.layoutAttributesForItem(at: path)?.frame else { return }
        sheet.popoverPresentationController?.sourceView = collectionView
        sheet.popoverPresentationController?.sourceRect = CGRect(x: collectionView.bounds.maxX - 48, y: row.minY, width: 28, height: row.height)
        sheet.popoverPresentationController?.permittedArrowDirections = [.up, .down]
    }

    private func presentSleepSheet(_ id: String, at path: IndexPath) {
        let sheet = UIAlertController(title: "Sleep Until", message: nil, preferredStyle: .actionSheet)
        for p in ActivityList.presets(now: Date()) {
            sheet.addAction(UIAlertAction(title: "\(p.title) · \(p.detail)", style: .default) { [weak self] _ in self?.app.sleep(id, until: p.until) })
        }
        sheet.addAction(UIAlertAction(title: "Custom…", style: .default) { [weak self] _ in self?.presentCustomSleep(id) })
        sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        anchor(sheet, at: path)
        present(sheet, animated: true)
    }

    func presentCustomSleep(_ id: String) {
        let picker = SleepPickerViewController(title: (sessions[id] ?? asks[id])?.title) { [weak self] until in
            self?.app.sleep(id, until: until)
        }
        present(UINavigationController(rootViewController: picker), animated: true)
    }

    private func deleteAction(_ id: String) -> UIAction {
        UIAction(title: "Delete", image: UIImage(systemName: "trash"), attributes: .destructive) { [weak self] _ in
            self?.confirmDelete(app: self?.app, id) {}
        }
    }

    func moveMenu(_ id: String) -> UIMenu {
        var items: [UIMenuElement] = app.frontPage.folders.filter { $0.id != "pinned" }.map { f in
            UIAction(title: f.name, image: UIImage(systemName: "folder")) { [weak self] _ in self?.app.move(id, toSection: f.id) }
        }
        items.append(UIAction(title: "No Group", image: UIImage(systemName: "tray")) { [weak self] _ in self?.app.move(id, toSection: nil) })
        items.append(UIAction(title: "New Group…", image: UIImage(systemName: "folder.badge.plus")) { [weak self] _ in
            self?.promptForSection { name in self?.app.createSection(name) }
        })
        return UIMenu(title: "Move to Group", image: UIImage(systemName: "folder"), children: items)
    }

    private func presentMoveMenu(_ id: String, at path: IndexPath) {
        let sheet = UIAlertController(title: "Move to Group", message: nil, preferredStyle: .actionSheet)
        for f in app.frontPage.folders where f.id != "pinned" {
            sheet.addAction(UIAlertAction(title: f.name, style: .default) { [weak self] _ in self?.app.move(id, toSection: f.id) })
        }
        sheet.addAction(UIAlertAction(title: "No Group", style: .default) { [weak self] _ in self?.app.move(id, toSection: nil) })
        sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        anchor(sheet, at: path)
        present(sheet, animated: true)
    }

    func promptForSection(_ done: @escaping (String) -> Void) {
        let alert = UIAlertController(title: "New Group", message: nil, preferredStyle: .alert)
        alert.addTextField { $0.placeholder = "Name"; $0.autocapitalizationType = .words }
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: "Create", style: .default) { _ in
            let name = alert.textFields?.first?.text?.trimmingCharacters(in: .whitespaces) ?? ""
            if !name.isEmpty { done(name) }
        })
        present(alert, animated: true)
    }

    private func rename(_ id: String) {
        let alert = UIAlertController(title: "Rename Session", message: nil, preferredStyle: .alert)
        alert.addTextField { [weak self] in $0.text = (self?.sessions[id] ?? self?.asks[id])?.title }
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: "Rename", style: .default) { [weak self] _ in
            let title = alert.textFields?.first?.text?.trimmingCharacters(in: .whitespaces) ?? ""
            if !title.isEmpty { self?.app.rename(id, title) }
        })
        present(alert, animated: true)
    }
}

enum SessionDropTarget: Equatable {
    case pinned
    case section(String)
    case recent
}

extension SessionListController: UICollectionViewDragDelegate, UICollectionViewDropDelegate {
    func collectionView(_ collectionView: UICollectionView, itemsForBeginning session: UIDragSession, at indexPath: IndexPath) -> [UIDragItem] {
        guard let id = sessionId(indexPath), dropTarget(listSection(of: indexPath)) != nil else { return [] }
        let item = UIDragItem(itemProvider: NSItemProvider())
        item.localObject = id
        return [item]
    }

    func collectionView(_ collectionView: UICollectionView, canHandle session: UIDropSession) -> Bool {
        session.localDragSession?.items.first?.localObject is String
    }

    func collectionView(_ collectionView: UICollectionView, dropSessionDidUpdate session: UIDropSession, withDestinationIndexPath destinationIndexPath: IndexPath?) -> UICollectionViewDropProposal {
        guard let id = session.localDragSession?.items.first?.localObject as? String,
              let path = destinationIndexPath,
              let slot = dropSlot(for: id, at: path)
        else { return UICollectionViewDropProposal(operation: .cancel) }
        if slot.target == .recent, currentTarget(of: id) == .recent {
            return UICollectionViewDropProposal(operation: .cancel)
        }
        return UICollectionViewDropProposal(operation: .move, intent: .insertAtDestinationIndexPath)
    }

    func collectionView(_ collectionView: UICollectionView, performDropWith coordinator: UICollectionViewDropCoordinator) {
        guard let item = coordinator.items.first,
              let id = item.dragItem.localObject as? String,
              let path = coordinator.destinationIndexPath,
              let slot = dropSlot(for: id, at: path)
        else { return }
        let source = currentTarget(of: id)
        if slot.target == .recent, source == .recent { return }
        var snapshot = dataSource.snapshot()
        let section = snapshot.sectionIdentifiers[path.section]
        if isCollapsed(section) { setCollapsed(section, false) }
        snapshot.deleteItems([.session(id)])
        if slot.index > 0 {
            snapshot.insertItems([.session(id)], afterItem: slot.items[slot.index - 1])
        } else if let first = slot.items.first {
            snapshot.insertItems([.session(id)], beforeItem: first)
        } else {
            snapshot.appendItems([.session(id)], toSection: section)
        }
        dataSource.apply(snapshot, animatingDifferences: false)
        coordinator.drop(item.dragItem, toItemAt: IndexPath(item: slot.index, section: path.section))
        UISelectionFeedbackGenerator().selectionChanged()

        switch slot.target {
        case .pinned:
            if source == .pinned {
                app.movePin(id, after: slot.after, before: slot.before)
            } else {
                app.pin(id, after: slot.after, before: slot.before)
            }
        case let .section(sectionId):
            app.place(id, inSection: sectionId, after: slot.after, before: slot.before)
        case .recent:
            if source == .pinned {
                app.setPinned(id, false)
            } else {
                app.move(id, toSection: nil)
            }
        }
    }

    private func listSection(of path: IndexPath) -> String {
        dataSource.snapshot().sectionIdentifiers[path.section]
    }

    private func currentTarget(of id: String) -> SessionDropTarget? {
        dataSource.snapshot().sectionIdentifier(containingItem: .session(id)).flatMap(dropTarget)
    }

    private func dropSlot(for id: String, at path: IndexPath) -> (target: SessionDropTarget, items: [Item], index: Int, after: String?, before: String?)? {
        let snapshot = dataSource.snapshot()
        guard path.section < snapshot.numberOfSections else { return nil }
        let section = snapshot.sectionIdentifiers[path.section]
        guard let target = dropTarget(section) else { return nil }
        let items = snapshot.itemIdentifiers(inSection: section).filter { $0 != .session(id) }
        let headed: Int
        switch items.first {
        case .header: headed = 1
        case let .session(lead) where SidebarTree.lead(section) == lead: headed = 1
        default: headed = 0
        }
        if path.item < headed { return nil }
        let index = min(path.item, items.count)
        func session(_ item: Item?) -> String? {
            if case let .session(id) = item { return id }
            return nil
        }
        let after = index > 0 ? session(items[index - 1]) : nil
        let before = index < items.count ? session(items[index]) : nil
        return (target, items, index, after, before)
    }
}

class SessionsViewController: SessionListController {
    weak var follower: UIScrollViewDelegate?
    private var tree: SidebarTree?
    var query = "" { didSet { if query != oldValue { reload(animated: true) } } }
    var device: String? { didSet { if device != oldValue { reload(animated: true) } } }

    private let wallpaper = WallpaperView()
    private var pendingToken: AnyObject?

    override func viewDidLoad() {
        collapsible = true
        movesAcrossSections = true
        super.viewDidLoad()
        pendingToken = app.observeNeedsYou { [weak self] in self?.listChanged(nil) }
        let backdrop = UIView()
        backdrop.addSubview(wallpaper)
        collectionView.backgroundView = backdrop
        collectionView.topEdgeEffect.style = .soft
        title = "Sessions"
        navigationItem.largeTitleDisplayMode = .always
        WhatsNewCardView.install(on: self)
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        app.refreshToday()
    }

    override func todayPage() -> TodayPage? {
        query.trimmingCharacters(in: .whitespaces).isEmpty ? app.today : nil
    }

    override func openToday() {
        TodaySheetController.present(app: app, from: self)
    }

    override func pullRequestAttention() -> TodayPullRequests? {
        query.trimmingCharacters(in: .whitespaces).isEmpty ? app.today.pullRequests : nil
    }

    override func openPullRequestAttention(_ pulls: TodayPullRequests) {
        UserDefaults.standard.set(pulls.deviceId, forKey: "pr.device")
        UserDefaults.standard.set(pulls.repository, forKey: "pr.repository")
        (view.window?.rootViewController as? AppRouter)?.showPullRequests(git: false, history: false)
    }

    override func buildSections() -> [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] {
        if treed { plantTree() }
        let all = allSections()
        guard device != nil else { return all }
        return all.map { section in
            (section.id, section.header, section.folders, section.sessions.filter(onDevice))
        }
    }

    private func plantTree() {
        var next = SidebarTree(app.frontPage, nests: !app.activityOn)
        next.closedLeads = closedLeads
        next.openSettled = openSettled
        next.folded = { [unowned self] in isCollapsed($0) }
        if !app.activityOn { next.asking = Set(NeedsYou.threads(app).map(\.id)) }
        if let device { next.shows = { [unowned self] in $0.deviceId == device || leads($0.id, on: device) } }
        tree = next
    }

    private func leads(_ id: String, on device: String) -> Bool {
        let page = app.frontPage
        return ((page.nested[id] ?? []) + (page.sectionSessions["opened:\(id)"] ?? [])).contains { $0.deviceId == device }
    }

    override func treeLines(_ id: String, _ rows: [SessionRowVM]) -> (lines: [SidebarTree.Line], group: TreePlace.Group?, headless: Bool)? {
        guard let tree else { return nil }
        if id == "needs-you" { return (rows.map { .row(SidebarTree.solo($0)) }, nil, false) }
        if tree.headed(id) { return (tree.headed(id, rows), nil, true) }
        guard userSection(id) != nil else { return (tree.loose(rows), nil, false) }
        return (tree.grouped(id, rows), tree.group(id, rows), false)
    }

    override func shelvesDevices() -> Bool { treed && filter != nil && (filter?.hasChips == true || app.today == nil) }

    override func groupMenu(_ id: String) -> UIMenu? {
        guard let section = tree?.section(of: id), let menu = headerMenu(section) else { return nil }
        return UIMenu(title: "Group", image: GroupIcon.list, children: menu.children)
    }

    override func toggleChildren(_ id: String) {
        if let section = tree?.section(of: id) { toggleSection(section) } else { super.toggleChildren(id) }
    }

    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        follower?.scrollViewWillBeginDragging?(scrollView)
    }

    func scrollViewWillEndDragging(_ scrollView: UIScrollView, withVelocity velocity: CGPoint, targetContentOffset: UnsafeMutablePointer<CGPoint>) {
        follower?.scrollViewWillEndDragging?(scrollView, withVelocity: velocity, targetContentOffset: targetContentOffset)
    }

    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) {
        follower?.scrollViewDidEndDecelerating?(scrollView)
    }

    private func onDevice(_ row: SessionRowVM) -> Bool {
        guard let device else { return true }
        return row.deviceId == device || (row.depth == 0 && leads(row.id, on: device))
    }

    private func allSections() -> [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] {
        shelves = [:]
        settledFoot = nil
        if !query.trimmingCharacters(in: .whitespaces).isEmpty {
            return [("results", nil, [], app.search(query))]
        }
        if app.activityOn { return activitySections() }
        var out: [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] = []
        let asking = NeedsYou.threads(app)
        if !asking.isEmpty || pullRequestAttention() != nil {
            out.append(("needs-you", "Needs you", [], asking))
        }
        if app.organization == .inbox { return out + shelfSections(asking: Set(asking.map(\.id))) }
        for f in app.frontPage.folders where tree?.elsewhere(f.id) != true {
            out.append((f.id, f.name, [], withChildren(app.sessions(inFolder: f.id))))
        }
        if app.organization == .inOneList {
            out.append(("recent", out.isEmpty ? nil : "Recent", [], withChildren(app.frontPage.sessions)))
        } else {
            for g in app.frontPage.groups {
                out.append((g.id, g.name, [], withChildren(g.sessions)))
            }
        }
        return out
    }

    private enum Shelf: String, CaseIterable {
        case pinned, working, recent, settled

        /// The shelf a section belongs to: its rows between two groups are a section of their own ("recent:2").
        init?(section: String) { self.init(rawValue: String(section.prefix { $0 != ":" })) }

        var title: String {
            switch self {
            case .pinned: "Pinned"
            case .working: "Working"
            case .recent: "Inbox"
            case .settled: "Settled"
            }
        }
    }

    /// A session on a shelf, or a group; `lead` is the session that stands for it.
    private struct Entry {
        var group: FolderRowVM?
        var rows: [SessionRowVM]
        var lead: SessionRowVM?

        var rank: Date { lead?.lastActivity ?? .distantPast }
    }

    /// The Inbox's shelves as the list last had them.
    private var shelves: [Shelf: [Entry]] = [:]
    private var settledShown: UInt32 = 0
    /// The section "Show more" stands at the foot of.
    private var settledFoot: String?

    /// Pinned, Working, Inbox and Settled, as on the desktop. What stands together goes together: in Working while
    /// a session there works and none asks you, on Settled with the session that heads it, else in Inbox.
    private func shelfSections(asking: Set<String>) -> [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] {
        let page = app.frontPage
        func shelf(_ rows: [SessionRowVM], else own: Shelf) -> Shelf {
            let all = rows.flatMap { tree?.family($0) ?? [$0] + (page.nested[$0.id] ?? []) }
            if all.contains(where: { $0.status == .awaiting }) { return .recent }
            return all.contains { $0.status == .working } ? .working : own
        }
        var groups: [Shelf: [Entry]] = [:]
        var heads: [(Shelf, Entry)] = []
        for f in page.folders where f.id != Shelf.pinned.rawValue && tree?.elsewhere(f.id) != true {
            let rows = app.sessions(inFolder: f.id).filter(onDevice)
            if device != nil, rows.isEmpty { continue }
            let lead = tree?.headed(f.id) == true ? rows.first { $0.id == SidebarTree.lead(f.id) } : nil
            let entry = Entry(group: f, rows: rows, lead: lead)
            if f.symbol == "pin" {
                groups[.pinned, default: []].append(entry)
            } else if let lead {
                heads.append((shelf([lead], else: lead.settled ? .settled : .recent), entry))
            } else {
                groups[shelf(rows, else: .recent), default: []].append(entry)
            }
        }
        var loose: [Shelf: [Entry]] = [.pinned: app.sessions(inFolder: Shelf.pinned.rawValue).filter(onDevice).map { Entry(rows: [$0], lead: $0) }]
        for (rows, own) in [(page.sessions, Shelf.recent), (page.settled, .settled)] {
            for row in rows where onDevice(row) && !(tree?.onlyAsks(row) ?? asking.contains(row.id)) {
                loose[shelf([row], else: own), default: []].append(Entry(rows: [row], lead: row))
            }
        }
        for (shelf, entry) in heads {
            let rows = loose[shelf] ?? []
            loose[shelf, default: []].insert(entry, at: rows.firstIndex { $0.rank < entry.rank } ?? rows.count)
        }
        for shelf in Shelf.allCases {
            let (rows, blocks) = (loose[shelf] ?? [], groups[shelf] ?? [])
            shelves[shelf] = shelf == .pinned ? rows + blocks : blocks + rows
        }
        return Shelf.allCases.flatMap(runs)
    }

    /// A shelf as the list's sections: each group its own, and the sessions before, between and after them.
    private func runs(_ shelf: Shelf) -> [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] {
        var held = shelves[shelf] ?? []
        guard !held.isEmpty else { return [] }
        let id = shelf.rawValue
        var out: [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] = [(id, shelf.title, [], [])]
        guard !isCollapsed(id) else { return out }
        if shelf == .settled { held = Array(held.prefix(Int(shelfVisible(shown: settledShown, total: UInt32(held.count))))) }
        var open = true
        for entry in held {
            let rows = withChildren(entry.rows)
            if let group = entry.group {
                out.append((group.id, group.name, [], rows))
            } else if open {
                out[out.count - 1].sessions += rows
            } else {
                out.append(("\(id):\(out.count)", nil, [], rows))
            }
            open = entry.group == nil
        }
        if shelf == .settled { settledFoot = out.last?.id }
        return out
    }

    override func shelfCount(_ id: String) -> Int? { Shelf(rawValue: id).flatMap { shelves[$0]?.count } }

    override func clearShelf(_ id: String) {
        app.clearSettled((shelves[Shelf(rawValue: id) ?? .settled] ?? []).compactMap(\.lead?.id))
    }

    override func hiddenRows(_ id: String) -> Int {
        if id == ActivityList.Section.archived {
            guard app.activityOn, !isCollapsed(id) else { return 0 }
            return max(0, archivedTotal - archivedShown)
        }
        guard id == settledFoot, let total = shelves[.settled]?.count else { return 0 }
        return total - Int(shelfVisible(shown: settledShown, total: UInt32(total)))
    }

    override func showMore(_ id: String) {
        if id == ActivityList.Section.archived {
            archivedShown += 25
        } else if id == settledFoot {
            settledShown = shelfNext(shown: settledShown)
        } else {
            return
        }
        reload(animated: true)
    }

    /// Activity: Pinned above, then one list (every other chat, sections
    /// and all, the one back last first), then its shelves at the foot,
    /// each folded until opened: Working, Asleep, Archived.
    private func activitySections() -> [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] {
        var out: [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] = []
        let now = Date()
        let pinned = app.sessions(inFolder: "pinned")
        if !pinned.isEmpty {
            out.append(("pinned", "Pinned", [], pinned.map { ActivityList.decorate($0, now: now) }))
        }
        var rows = app.frontPage.sessions + app.frontPage.groups.flatMap(\.sessions) + app.frontPage.settled
        var groupOf: [String: String] = [:]
        rows = rows.filter(onDevice)
        for f in app.frontPage.folders where f.id != "pinned" && tree?.elsewhere(f.id) != true {
            let members = app.sessions(inFolder: f.id).filter(onDevice)
            if members.isEmpty { continue }
            if members.first?.pinned == true {
                out.append((f.id, f.name, [], withChildren(members.map { ActivityList.decorate($0, now: now) })))
                continue
            }
            rows += members
            for m in members { groupOf[m.id] = f.id }
        }
        let page = ActivityList.page(rows, groupOf: groupOf, workingShelf: app.activityWorkingShelf, now: now)
        runRows = [ActivityList.Section.list: page.list, ActivityList.Section.working: page.working]
        out += grouped(ActivityList.Section.list, "Activity", page.list, groupOf: groupOf)
        if !page.working.isEmpty { out += grouped(ActivityList.Section.working, "Working", page.working, groupOf: groupOf) }
        if !page.asleep.isEmpty { out.append((ActivityList.Section.asleep, "Asleep", [], page.asleep)) }
        if !app.archived.isEmpty {
            archivedTotal = app.archived.count
            out.append((ActivityList.Section.archived, "Archived", [], Array(app.archived.prefix(archivedShown))))
        }
        return out
    }

    private var archivedShown = 10
    private var archivedTotal = 0
    private var runRows: [String: [SessionRowVM]] = [:]

    override func headerRows(_ id: String, shown: [SessionRowVM]) -> [SessionRowVM] {
        app.activityOn ? runRows[id] ?? shown : shown
    }

    /// A shelf whose groups sit inline, each where its newest chat would:
    /// the shelf's header rides on its first run of loose rows.
    private func grouped(_ key: String, _ title: String, _ rows: [SessionRowVM], groupOf: [String: String]) -> [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] {
        guard !isCollapsed(key) else { return [(key, title, [], rows)] }
        var out: [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] = []
        for run in ActivityList.runs(rows, groupOf: groupOf) {
            switch run {
            case let .loose(list):
                out.append((out.isEmpty ? key : "\(key):\(out.count)", out.isEmpty ? title : nil, [], list))
            case let .group(id, members):
                let name = app.frontPage.folders.first { $0.id == id }?.name ?? ""
                out.append((id, name, [], withChildren(members)))
            }
        }
        return out
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        wallpaper.frame = CGRect(x: 0, y: 0, width: view.bounds.width, height: min(view.bounds.height * 0.72, 760))
    }

    override func listDidScroll(_ scrollView: UIScrollView) {
        follower?.scrollViewDidScroll?(scrollView)
        let travel = scrollView.contentOffset.y + scrollView.adjustedContentInset.top
        wallpaper.scrollFade = 1 - max(0, travel) / max(1, wallpaper.bounds.height * 0.6)
    }

    override func dropTarget(_ id: String) -> SessionDropTarget? {
        guard query.trimmingCharacters(in: .whitespaces).isEmpty else { return nil }
        if app.activityOn { return id == "pinned" ? .pinned : nil }
        switch Shelf(section: id) {
        case .pinned: return .pinned
        case .working, .recent: return .recent
        case .settled: return nil
        case nil: return app.frontPage.folders.contains { $0.id == id } ? .section(id) : nil
        }
    }

    /// A synced fold shows at once; the registry write catches up.
    private var foldOverride: [String: Bool] = [:]

    override var goesByWords: Bool { app.activityOn || !query.trimmingCharacters(in: .whitespaces).isEmpty }

    override func listChanged(_ change: AppModel.ListChange?) {
        // Asked, it lets go of a fold the registry caught up with, also while nobody sees the list.
        for id in foldOverride.keys { _ = isCollapsed(id) }
        super.listChanged(change)
    }

    private func userSection(_ id: String) -> FolderRowVM? {
        id == "pinned" ? nil : app.frontPage.folders.first { $0.id == id }
    }

    override func isCollapsed(_ id: String) -> Bool {
        guard let folder = userSection(id) else { return super.isCollapsed(id) }
        if let pending = foldOverride[id], pending != folder.collapsed { return pending }
        foldOverride[id] = nil
        return folder.collapsed
    }

    override func setCollapsed(_ id: String, _ on: Bool) {
        guard userSection(id) != nil else { return super.setCollapsed(id, on) }
        foldOverride[id] = on
        app.setSectionCollapsed(id, on)
    }

    override func headerMenu(_ id: String) -> UIMenu? {
        if id == "recent" || id == "settled" || id.hasPrefix(ActivityList.Section.list) { return nil }
        guard let folder = app.frontPage.folders.first(where: { $0.id == id }) else { return nil }
        let open = UIAction(title: "Open", image: UIImage(systemName: "arrow.up.right")) { [weak self] _ in self?.openFolder(id) }
        if id == "pinned" {
            return UIMenu(children: [
                open,
                UIAction(title: "Reorder…", image: UIImage(systemName: "arrow.up.arrow.down")) { [weak self] _ in self?.openFolder(id) },
            ])
        }
        let sections = app.frontPage.folders.filter { $0.id != "pinned" }.map(\.id)
        let at = sections.firstIndex(of: id) ?? 0
        return UIMenu(children: [
            open,
            UIAction(title: "Move Up", image: UIImage(systemName: "arrow.up"), attributes: at == 0 ? .disabled : []) { [weak self] _ in self?.app.moveSection(id, by: -1) },
            UIAction(title: "Move Down", image: UIImage(systemName: "arrow.down"), attributes: at == sections.count - 1 ? .disabled : []) { [weak self] _ in self?.app.moveSection(id, by: 1) },
            groupPinAction(id),
            UIAction(title: "Rename Group…", image: UIImage(systemName: "pencil")) { [weak self] _ in self?.renameSection(folder) },
        ] + [clearAction(id)].compactMap { $0 } + [
            UIAction(title: "Delete Group", subtitle: "Its threads move to the list", image: UIImage(systemName: "trash"), attributes: .destructive) { [weak self] _ in self?.app.deleteSection(id) },
        ])
    }

    private func groupPinAction(_ id: String) -> UIAction {
        let members = app.frontPage.sectionSessions[id] ?? []
        let pinned = members.first?.pinned == true
        return UIAction(title: pinned ? "Unpin Group" : "Pin Group", image: UIImage(systemName: pinned ? "pin.slash" : "pin"), attributes: members.isEmpty ? .disabled : []) { [weak self] _ in
            guard let first = members.first else { return }
            self?.app.setPinned(first.id, !pinned)
        }
    }

    func openActivitySettings() {
        let settings = ActivitySettingsViewController(app: app)
        if let shell = (parent as? DrawerViewController)?.shell {
            shell.presentSettings().pushViewController(settings, animated: false)
        } else {
            let sheet = UINavigationController(rootViewController: settings)
            settings.navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak sheet] _ in sheet?.dismiss(animated: true) })
            present(sheet, animated: true)
        }
    }

    private func renameSection(_ folder: FolderRowVM) {
        let alert = UIAlertController(title: "Rename Group", message: nil, preferredStyle: .alert)
        alert.addTextField { $0.text = folder.name }
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: "Rename", style: .default) { [weak self] _ in
            guard let name = alert.textFields?.first?.text?.trimmingCharacters(in: .whitespaces), !name.isEmpty else { return }
            self?.app.renameSection(folder.id, name)
        })
        present(alert, animated: true)
    }

    /// Rebuilt on each open: Settings flips By project too. Sort is inert under Inbox, as on the desktop.
    func optionsMenu() -> UIMenu {
        UIMenu(children: [
            UIDeferredMenuElement.uncached { [weak self] done in
                guard let self else { return done([]) }
                let app = self.app
                done([UIMenu(options: .displayInline, children: [
                    UIAction(title: "Activity", image: UIImage(systemName: "tray.full"), state: app.activityOn ? .on : .off) { _ in
                        app.activityOn.toggle()
                    },
                    UIAction(title: "Activity Settings…", image: UIImage(systemName: "gearshape")) { [weak self] _ in
                        self?.openActivitySettings()
                    },
                ])])
            },
            UIDeferredMenuElement.uncached { [weak self] done in
                guard let app = self?.app else { return done([]) }
                let organize: [(String, String, SidebarOrganization)] = [
                    ("By device", "laptopcomputer", .byDevice),
                    ("By project", "folder", .byProject),
                    ("None", "list.bullet", .inOneList),
                    ("Inbox", "bell", .inbox),
                ]
                let sorts: [(String, String, SidebarSort)] = [
                    ("Last updated", "clock", .lastUpdated),
                    ("Created", "doc", .created),
                ]
                let inert: UIMenuElement.Attributes = app.organization == .inbox ? .disabled : []
                done([
                    UIMenu(title: "Organize", options: .displayInline, children: organize.map { title, symbol, value in
                        UIAction(title: title, image: UIImage(systemName: symbol), state: app.organization == value ? .on : .off) { _ in app.organization = value }
                    }),
                    UIMenu(title: "Sort", options: .displayInline, children: sorts.map { title, symbol, value in
                        UIAction(title: title, image: UIImage(systemName: symbol), attributes: inert, state: app.sort == value ? .on : .off) { _ in app.sort = value }
                    } + [
                        UIAction(title: "Active first", image: UIImage(systemName: "bolt"), attributes: inert, state: app.activeFirst ? .on : .off) { _ in app.activeFirst.toggle() },
                    ]),
                ])
            },
            UIMenu(options: .displayInline, children: [
                UIAction(title: "New Group…", image: UIImage(systemName: "folder.badge.plus")) { [weak self] _ in
                    self?.promptForSection { name in self?.app.createSection(name) }
                },
                UIAction(title: "Collapse All", image: UIImage(systemName: "rectangle.compress.vertical")) { [weak self] _ in
                    guard let self else { return }
                    let ids = self.app.frontPage.folders.map(\.id) + self.app.frontPage.groups.map(\.id)
                    for id in ids where !self.isCollapsed(id) { self.setCollapsed(id, true) }
                    self.refold(nil)
                },
                UIAction(title: "Archived", image: UIImage(systemName: "archivebox")) { [weak self] _ in
                    guard let self else { return }
                    self.navigationController?.pushViewController(FolderViewController(app: self.app, folder: FolderRowVM(id: "archived", name: "Archived", count: 0, symbol: "archivebox")), animated: true)
                },
            ]),
        ])
    }
}

#if DEBUG
extension SessionListController {
    /// The rows the cells on screen draw, for `ListCheck`.
    var drawn: [Item: SessionRowVM] {
        collectionView.indexPathsForVisibleItems.reduce(into: [:]) { out, path in
            guard let item = dataSource.itemIdentifier(for: path) else { return }
            out[item] = (collectionView.cellForItem(at: path) as? SessionCell)?.vm
        }
    }

    func held(_ item: Item) -> SessionRowVM? { row(item)?.1 }

    /// What stands in the list, part by part.
    var standing: [String: String] {
        func said(_ parts: [String: some Any]) -> String { parts.map { "\($0.key): \($0.value)" }.sorted().joined(separator: "\n") }
        let heads = Set(dataSource.snapshot().sectionIdentifiers)
        func rows(_ rows: [String: SessionRowVM]) -> String {
            said(rows.mapValues { row in
                var row = row
                row.lastActivity = .distantPast
                return row
            })
        }
        return [
            "items": "\(dataSource.snapshot().itemIdentifiers)", "rows": rows(sessions), "asks": rows(asks), "folders": said(folders), "folds": said(folds), "groups": said(groups),
            "headers": said(headers.filter { heads.contains($0.key) }), "header states": said(headerStates.filter { heads.contains($0.key) }),
        ]
    }
}
#endif

final class FolderViewController: SessionListController {
    private let folder: FolderRowVM

    init(app: AppModel, folder: FolderRowVM) {
        self.folder = folder
        super.init(app: app)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        archivedRows = folder.id == "archived"
        super.viewDidLoad()
        title = folder.name
        navigationItem.largeTitleDisplayMode = .always
        if folder.id == "pinned" {
            navigationItem.rightBarButtonItem = editButtonItem
            reorderable = true
            reload(animated: false)
            dataSource.reorderingHandlers.canReorderItem = { _ in true }
            dataSource.reorderingHandlers.didReorder = { [weak self] tx in self?.pinsReordered(tx) }
        } else if folder.id != "archived" {
            navigationItem.rightBarButtonItem = UIBarButtonItem(image: UIImage(systemName: "ellipsis"), menu: UIMenu(children: [
                UIAction(title: "Rename Group…", image: UIImage(systemName: "pencil")) { [weak self] _ in self?.renameSection() },
                UIDeferredMenuElement.uncached { [weak self] done in
                    guard let self else { return done([]) }
                    done([clearAction(folder.id) { [weak self] in self?.navigationController?.popViewController(animated: true) }].compactMap { $0 })
                },
                UIAction(title: "Delete Group", image: UIImage(systemName: "trash"), attributes: .destructive) { [weak self] _ in self?.deleteSection() },
            ]))
        }
    }

    override func setEditing(_ editing: Bool, animated: Bool) {
        super.setEditing(editing, animated: animated)
        collectionView.isEditing = editing
    }

    override func buildSections() -> [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] {
        [("sessions", nil, [], app.sessions(inFolder: folder.id))]
    }

    private func pinsReordered(_ tx: NSDiffableDataSourceTransaction<String, Item>) {
        let ids = tx.finalSnapshot.itemIdentifiers.compactMap { item -> String? in
            if case let .session(id) = item { return id }
            return nil
        }
        for change in tx.difference.insertions {
            guard case let .insert(offset, item, _) = change, case let .session(id) = item else { continue }
            let after = offset > 0 ? ids[offset - 1] : nil
            let before = offset + 1 < ids.count ? ids[offset + 1] : nil
            app.movePin(id, after: after, before: before)
        }
    }

    private func renameSection() {
        let alert = UIAlertController(title: "Rename Group", message: nil, preferredStyle: .alert)
        alert.addTextField { [folder] in $0.text = folder.name }
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: "Rename", style: .default) { [weak self] _ in
            guard let self, let name = alert.textFields?.first?.text?.trimmingCharacters(in: .whitespaces), !name.isEmpty else { return }
            self.app.renameSection(self.folder.id, name)
            self.title = name
        })
        present(alert, animated: true)
    }

    private func deleteSection() {
        let alert = UIAlertController(title: "Delete “\(folder.name)”?", message: "Its sessions move back to the main list.", preferredStyle: .actionSheet)
        alert.addAction(UIAlertAction(title: "Delete Group", style: .destructive) { [weak self] _ in
            guard let self else { return }
            self.app.deleteSection(self.folder.id)
            self.navigationController?.popViewController(animated: true)
        })
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.popoverPresentationController?.barButtonItem = navigationItem.rightBarButtonItem
        present(alert, animated: true)
    }
}

/// Long-press preview of a session (desktop row hover card).
final class SessionPreviewController: UIViewController {
    private let row: SessionRow
    private let steps: Int

    init(row: SessionRow, steps: Int) {
        self.row = row
        self.steps = steps
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        let vm = AppModel.vm(row)
        let lines: [(String, UIFont, UIColor)] = [
            (row.title, Fonts.ui(.sansSemibold, TypeScale.size(17)), Palette.text),
            (SessionCell.corner(vm)?.word ?? row.timeLabel, Fonts.ui(.sansMedium, TypeScale.size(13)), SessionCell.corner(vm)?.color ?? StatusTone.time),
            (row.preview ?? "", Fonts.ui(.sans, TypeScale.size(15)), Palette.secondary),
            ([row.project?.name, row.deviceName, row.branch].compactMap { $0 }.joined(separator: " · "), Fonts.ui(.sans, TypeScale.size(13)), Palette.subline),
            ([row.harnessLabel, row.modelLabel].compactMap { $0 }.joined(separator: " · "), Fonts.ui(.sans, TypeScale.size(13)), Palette.subline),
            (steps > 0 ? "\(steps) step thread\(steps == 1 ? "" : "s")" : "", Fonts.ui(.sans, TypeScale.size(13)), Palette.subline),
        ]
        let stack = UIStackView(arrangedSubviews: lines.filter { !$0.0.isEmpty }.map { text, font, color in
            let label = UILabel()
            label.text = text
            label.font = font
            label.textColor = color
            label.numberOfLines = font.pointSize > 14 ? 4 : 1
            return label
        })
        stack.axis = .vertical
        stack.spacing = 6
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -20),
            stack.topAnchor.constraint(equalTo: view.topAnchor, constant: 18),
        ])
        let width: CGFloat = 340
        let height = stack.systemLayoutSizeFitting(CGSize(width: width - 40, height: 0), withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel).height
        preferredContentSize = CGSize(width: width, height: height + 36)
        view.accessibilityIdentifier = "session-preview"
    }
}
