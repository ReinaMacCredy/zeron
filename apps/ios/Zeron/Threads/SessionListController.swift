import UIKit

class SessionListController: UIViewController, UICollectionViewDelegate {
    enum Item: Hashable {
        case folder(String)
        case session(String)
        case header(String)
        case today
        case pullRequests
        /// "Show N more" at a section's foot (Activity's Archived).
        case more(String)
    }

    let app: AppModel
    var collectionView: UICollectionView!
    var dataSource: UICollectionViewDiffableDataSource<String, Item>!
    private(set) var sessions: [String: SessionRowVM] = [:]
    private(set) var folders: [String: FolderRowVM] = [:]
    private var headers: [String: String] = [:]
    private var token: AnyObject?
    var reorderable = false
    var archivedRows = false
    var swipes = true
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
        config.leadingSwipeActionsConfigurationProvider = { [weak self] path in self?.leadingSwipe(path) }
        config.trailingSwipeActionsConfigurationProvider = { [weak self] path in self?.trailingSwipe(path) }
        let layout = UICollectionViewCompositionalLayout.list(using: config)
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

        let sessionReg = UICollectionView.CellRegistration<SessionCell, String> { [weak self] cell, path, id in
            guard let self, let vm = self.sessions[id] else { return }
            cell.configure(vm, instanceIcon: InstanceIcons.shared.icon(deviceId: vm.deviceId, instanceId: vm.instanceId, client: self.app.client), draft: id != self.currentChatId && Drafts.has(id))
            cell.isCurrent = id == self.currentChatId
            cell.accessories = self.reorderable ? [.reorder(displayed: .whenEditing)] : []
            cell.onToggleChildren = { [weak self] in self?.toggleChildren(id) }
        }
        let folderReg = UICollectionView.CellRegistration<FolderCell, String> { [weak self] cell, _, id in
            guard let vm = self?.folders[id] else { return }
            cell.configure(vm)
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
            case .today: cv.dequeueConfiguredReusableCell(using: todayReg, for: path, item: item)
            case .pullRequests: cv.dequeueConfiguredReusableCell(using: pullsReg, for: path, item: item)
            case let .more(id): cv.dequeueConfiguredReusableCell(using: moreReg, for: path, item: id)
            case let .session(id): cv.dequeueConfiguredReusableCell(using: sessionReg, for: path, item: id)
            case let .folder(id): cv.dequeueConfiguredReusableCell(using: folderReg, for: path, item: id)
            case let .header(id) where self?.collapsible == true: cv.dequeueConfiguredReusableCell(using: sectionReg, for: path, item: id)
            case let .header(id): cv.dequeueConfiguredReusableCell(using: headerReg, for: path, item: id)
            }
        }
        token = app.observe { [weak self] in self?.reload(animated: true) }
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

    func buildSections() -> [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] { [] }

    func todayPage() -> TodayPage? { nil }

    func openToday() {}

    /// The Needs-you section's pull request row (front page).
    func pullRequestAttention() -> TodayPullRequests? { nil }

    func openPullRequestAttention(_ pulls: TodayPullRequests) {}

    func hiddenRows(_ id: String) -> Int { 0 }

    /// The rows a header counts and reads its live dot from.
    func headerRows(_ id: String, shown: [SessionRowVM]) -> [SessionRowVM] { shown }

    func showMore(_ id: String) {}

    func reload(animated: Bool) {
        let sections = buildSections()
        var snapshot = NSDiffableDataSourceSnapshot<String, Item>()
        var nextSessions: [String: SessionRowVM] = [:]
        var nextFolders: [String: FolderRowVM] = [:]
        var changed: [Item] = []
        let today = todayPage()
        if let today {
            snapshot.appendSections(["today"])
            snapshot.appendItems([.today], toSection: "today")
            if shownToday != nil, shownToday != today { changed.append(.today) }
        }
        shownToday = today
        let pulls = pullRequestAttention()
        if shownPulls != nil, shownPulls != pulls { changed.append(.pullRequests) }
        shownPulls = pulls
        for s in sections {
            let attention = s.id == "needs-you" ? pulls : nil
            snapshot.appendSections([s.id])
            var items: [Item] = []
            if let header = s.header {
                headers[s.id] = header
                items.append(.header(s.id))
                if collapsible {
                    let counted = headerRows(s.id, shown: s.sessions)
                    let state = SectionHeaderCell.State(
                        id: s.id,
                        title: header,
                        count: counted.count + Int(attention?.count ?? 0) + hiddenRows(s.id),
                        collapsed: isCollapsed(s.id),
                        live: counted.contains { $0.status == .working } ? .spinner : counted.contains { $0.status == .awaiting } ? .dot(StatusTone.input) : nil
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
            for r in s.sessions where nextSessions[r.id] == nil {
                if let old = sessions[r.id], old != r { changed.append(.session(r.id)) }
                nextSessions[r.id] = r
                items.append(.session(r.id))
            }
            if attention != nil { items.append(.pullRequests) }
            if hiddenRows(s.id) > 0 {
                items.append(.more(s.id))
                changed.append(.more(s.id))
            }
            snapshot.appendItems(items, toSection: s.id)
        }
        sessions = nextSessions
        folders = nextFolders
        let present = Set(snapshot.itemIdentifiers)
        snapshot.reconfigureItems(changed.filter { present.contains($0) })
        dataSource.apply(snapshot, animatingDifferences: animated && view.window != nil)
    }

    func listDidScroll(_ scrollView: UIScrollView) {}

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        listDidScroll(scrollView)
    }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt indexPath: IndexPath) {
        collectionView.deselectItem(at: indexPath, animated: true)
        switch dataSource.itemIdentifier(for: indexPath) {
        case let .session(id):
            openSession(id)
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
        if case .header = dataSource.itemIdentifier(for: indexPath) { return collapsible }
        return true
    }

    func toggleSection(_ id: String) {
        setCollapsed(id, !isCollapsed(id))
        UISelectionFeedbackGenerator().selectionChanged()
        reload(animated: true)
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
        UISelectionFeedbackGenerator().selectionChanged()
        reload(animated: true)
    }

    /// Each lead followed by its step threads and opened chats, one level in.
    func withChildren(_ rows: [SessionRowVM]) -> [SessionRowVM] {
        rows.flatMap { row -> [SessionRowVM] in
            guard let children = app.frontPage.nested[row.id], !children.isEmpty else { return [row] }
            var lead = row
            lead.childCount = children.count
            lead.childrenOpen = !closedLeads.contains(row.id)
            guard lead.childrenOpen else { return [lead] }
            return [lead] + children.map { var c = $0; c.depth = 1; c.railed = row.railed; return c }
        }
    }

    func headerMenu(_ id: String) -> UIMenu? { nil }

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
        guard let session = SessionViewController(app: app, chatId: id) else {
            mainShell?.showSessionOpenError()
            return
        }
        navigationController?.pushViewController(session, animated: true)
    }

    func openFolder(_ id: String) {
        guard let f = folders[id] ?? app.frontPage.folders.first(where: { $0.id == id }) else { return }
        navigationController?.pushViewController(FolderViewController(app: app, folder: f), animated: true)
    }

    private func sessionId(_ path: IndexPath) -> String? {
        if case let .session(id) = dataSource.itemIdentifier(for: path) { return id }
        return nil
    }

    private func isArchivedRow(_ path: IndexPath) -> Bool {
        if archivedRows { return true }
        let sections = dataSource.snapshot().sectionIdentifiers
        return path.section < sections.count && sections[path.section] == ActivityList.Section.archived
    }

    private func leadingSwipe(_ path: IndexPath) -> UISwipeActionsConfiguration? {
        guard swipes, !isArchivedRow(path), let id = sessionId(path), let vm = sessions[id] else { return nil }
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
        if app.activityOn, let vm = sessions[id] {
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
            let sleep = UIContextualAction(style: .normal, title: "Sleep") { [weak self] _, view, done in
                self?.presentSleepSheet(id, from: view)
                done(true)
            }
            sleep.image = UIImage(systemName: "moon.fill")
            sleep.backgroundColor = .systemIndigo
            return UISwipeActionsConfiguration(actions: underWay ? [sleep] : [archive, sleep])
        }
        let move = UIContextualAction(style: .normal, title: "Move") { [weak self] _, view, done in
            self?.presentMoveMenu(id, from: view)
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
        guard swipes, let path = indexPaths.first, let id = sessionId(path), let vm = sessions[id] else { return nil }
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
                ])
            }
            return UIMenu(children: [
                UIAction(title: vm.pinned ? "Unpin" : "Pin", image: UIImage(systemName: vm.pinned ? "pin.slash" : "pin")) { _ in self.app.setPinned(id, !vm.pinned) },
            ] + (self.app.organization == .inbox ? [settle] : []) + [
                self.moveMenu(id),
                UIAction(title: "Rename…", image: UIImage(systemName: "pencil")) { _ in self.rename(id) },
                UIAction(title: "Archive", image: UIImage(systemName: "archivebox")) { _ in self.app.archive(id) },
                self.deleteAction(id),
            ])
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

    func presentSleepSheet(_ id: String, from view: UIView) {
        let sheet = UIAlertController(title: "Sleep Until", message: nil, preferredStyle: .actionSheet)
        for p in ActivityList.presets(now: Date()) {
            sheet.addAction(UIAlertAction(title: "\(p.title) · \(p.detail)", style: .default) { [weak self] _ in self?.app.sleep(id, until: p.until) })
        }
        sheet.addAction(UIAlertAction(title: "Custom…", style: .default) { [weak self] _ in self?.presentCustomSleep(id) })
        sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        sheet.popoverPresentationController?.sourceView = view
        present(sheet, animated: true)
    }

    func presentCustomSleep(_ id: String) {
        let picker = SleepPickerViewController(title: sessions[id]?.title) { [weak self] until in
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

    private func presentMoveMenu(_ id: String, from view: UIView) {
        let sheet = UIAlertController(title: "Move to Group", message: nil, preferredStyle: .actionSheet)
        for f in app.frontPage.folders where f.id != "pinned" {
            sheet.addAction(UIAlertAction(title: f.name, style: .default) { [weak self] _ in self?.app.move(id, toSection: f.id) })
        }
        sheet.addAction(UIAlertAction(title: "No Group", style: .default) { [weak self] _ in self?.app.move(id, toSection: nil) })
        sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        sheet.popoverPresentationController?.sourceView = view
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
        alert.addTextField { [weak self] in $0.text = self?.sessions[id]?.title }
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
        if case .header = items.first { headed = 1 } else { headed = 0 }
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
    var query = "" { didSet { if query != oldValue { reload(animated: true) } } }
    var device: String? { didSet { if device != oldValue { reload(animated: true) } } }

    private let wallpaper = WallpaperView()
    private var pendingToken: AnyObject?

    override func viewDidLoad() {
        collapsible = true
        movesAcrossSections = true
        super.viewDidLoad()
        pendingToken = app.observeNeedsYou { [weak self] in self?.reload(animated: true) }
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
        guard device != nil else { return allSections() }
        return allSections().map { section in
            (section.id, section.header, section.folders, section.sessions.filter(onDevice))
        }
    }

    private func onDevice(_ row: SessionRowVM) -> Bool {
        guard let device else { return true }
        return row.deviceId == device || (row.depth == 0 && app.frontPage.nested[row.id]?.contains { $0.deviceId == device } == true)
    }

    private func allSections() -> [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] {
        if !query.trimmingCharacters(in: .whitespaces).isEmpty {
            return [("results", nil, [], app.search(query))]
        }
        if app.activityOn { return activitySections() }
        var out: [(id: String, header: String?, folders: [FolderRowVM], sessions: [SessionRowVM])] = []
        let asking = NeedsYou.threads(app)
        if !asking.isEmpty || pullRequestAttention() != nil {
            out.append(("needs-you", "Needs you", [], asking))
        }
        for f in app.frontPage.folders {
            out.append((f.id, f.name, [], withChildren(app.sessions(inFolder: f.id))))
        }
        switch app.organization {
        case .byProject, .byDevice:
            for g in app.frontPage.groups {
                out.append((g.id, g.name, [], withChildren(g.sessions)))
            }
        case .inOneList, .inbox:
            out.append(("recent", out.isEmpty ? nil : "Recent", [], withChildren(app.frontPage.sessions)))
        }
        let settled = app.frontPage.settled
        if !settled.isEmpty {
            let shown = Int(shelfVisible(shown: settledShown, total: UInt32(settled.count)))
            out.append(("settled", "Settled", [], withChildren(Array(settled.prefix(shown)))))
        }
        return out
    }

    private var settledShown: UInt32 = 0

    override func hiddenRows(_ id: String) -> Int {
        if id == ActivityList.Section.archived {
            guard app.activityOn, !isCollapsed(id) else { return 0 }
            return max(0, archivedTotal - archivedShown)
        }
        guard id == "settled" else { return 0 }
        let total = app.frontPage.settled.count
        return total - Int(shelfVisible(shown: settledShown, total: UInt32(total)))
    }

    override func showMore(_ id: String) {
        if id == ActivityList.Section.archived {
            archivedShown += 25
        } else if id == "settled" {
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
        var rows = app.frontPage.sessions + app.frontPage.groups.flatMap(\.sessions)
        var groupOf: [String: String] = [:]
        rows = rows.filter(onDevice)
        for f in app.frontPage.folders where f.id != "pinned" {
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
        let travel = scrollView.contentOffset.y + scrollView.adjustedContentInset.top
        wallpaper.scrollFade = 1 - max(0, travel) / max(1, wallpaper.bounds.height * 0.6)
    }

    override func dropTarget(_ id: String) -> SessionDropTarget? {
        guard query.trimmingCharacters(in: .whitespaces).isEmpty else { return nil }
        if app.activityOn { return id == "pinned" ? .pinned : nil }
        switch id {
        case "pinned": return .pinned
        case "recent": return .recent
        default: return app.frontPage.folders.contains { $0.id == id } ? .section(id) : nil
        }
    }

    /// A synced fold shows at once; the registry write catches up.
    private var foldOverride: [String: Bool] = [:]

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
            UIAction(title: "Delete Group", image: UIImage(systemName: "trash"), attributes: .destructive) { [weak self] _ in self?.app.deleteSection(id) },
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
            shell.dismiss(animated: true) { shell.presentSettings().pushViewController(settings, animated: false) }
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
                    for id in ids where !self.collapsed.contains(id) { self.toggleSection(id) }
                },
                UIAction(title: "Archived", image: UIImage(systemName: "archivebox")) { [weak self] _ in
                    guard let self else { return }
                    self.navigationController?.pushViewController(FolderViewController(app: self.app, folder: FolderRowVM(id: "archived", name: "Archived", count: 0, symbol: "archivebox")), animated: true)
                },
            ]),
        ])
    }
}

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
