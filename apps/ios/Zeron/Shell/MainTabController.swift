import UIKit

/// Root: native tab bar (Liquid Glass comes from the system, so tab switches
/// and minimize-on-scroll are render-server animations), with
/// the "Ask anything" composer as the tab bar's bottom accessory.
final class MainTabController: UITabBarController, UIGestureRecognizerDelegate, AppRouter {
    private let app: AppModel

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        setTabBarHidden(true, animated: false)

        let home = UITab(title: "Home", image: UIImage(systemName: "house"), identifier: "sessions") { [unowned self] _ in self.page("sessions") }
        let bots = UITab(title: "Bots", image: UIImage(systemName: "person.2"), identifier: "bots") { [unowned self] _ in self.page("bots") }
        let more = UITab(title: "More", image: UIImage(systemName: "square.grid.2x2"), identifier: "more") { [unowned self] _ in self.page("more") }
        tabs = Self.tasksPinned ? [home, bots, tasksTab, more] : [home, bots, more]
        updateTasksBadge()
        syncBotTab()
        workspaceToken = app.observeWorkspace { [weak self] in self?.syncBotTab() }
        selectedTab = home
        let edge = UIScreenEdgePanGestureRecognizer(target: self, action: #selector(edgeOpensDrawer(_:)))
        edge.edges = .left
        edge.delegate = self
        view.addGestureRecognizer(edge)
        drawerPan.addTarget(self, action: #selector(edgeOpensDrawer(_:)))
        drawerPan.delegate = self
        drawerPan.maximumNumberOfTouches = 1
        view.addGestureRecognizer(drawerPan)
        panePan.addTarget(self, action: #selector(dragOpensPane(_:)))
        panePan.delegate = self
        panePan.maximumNumberOfTouches = 1
        view.addGestureRecognizer(panePan)

        accessoryContent.translatesAutoresizingMaskIntoConstraints = false
        capsule.contentView.addSubview(accessoryContent)
        bar.onSelect = { [weak self] tab in self?.pick(tab) }
        for v in [barFade, capsule, bar] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(v)
        }
        search.frame = view.bounds
        view.addSubview(search)
        NSLayoutConstraint.activate([
            bar.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            bar.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor),
            bar.heightAnchor.constraint(equalToConstant: Self.barHeight),
            capsule.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 20),
            capsule.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -20),
            capsule.bottomAnchor.constraint(equalTo: bar.topAnchor, constant: -Self.capsuleGap),
            capsule.heightAnchor.constraint(equalToConstant: Self.capsuleHeight),
            accessoryContent.topAnchor.constraint(equalTo: capsule.contentView.topAnchor),
            accessoryContent.bottomAnchor.constraint(equalTo: capsule.contentView.bottomAnchor),
            accessoryContent.leadingAnchor.constraint(equalTo: capsule.contentView.leadingAnchor),
            accessoryContent.trailingAnchor.constraint(equalTo: capsule.contentView.trailingAnchor),
            barFade.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            barFade.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            barFade.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            barFade.topAnchor.constraint(equalTo: bar.topAnchor, constant: -28),
        ])
        syncBar()
        applyInsets()
        accessoryContent.onNeedsYou = { [weak self] in
            guard let self else { return }
            NeedsYou.present(app: self.app, from: self, excluding: nil, source: self.accessoryContent.needsChip, confirm: { [weak self] word in
                self?.accessoryContent.confirm(word)
            })
        }
        accessoryContent.onWorking = { [weak self] in self?.showWorking() }
        accessoryContent.update(app.live)
        liveToken = app.observeList { [weak self] change in
            guard let self, change?.inPlace != true || change?.tasks == true else { return }
            self.accessoryContent.update(self.app.live)
            // Hosts come and go with the workspace (online, capabilities).
            self.accessoryContent.updateVoice(self.app.voice)
            self.updateTasksBadge()
            self.updateDrawerBadges()
        }
        needsYouToken = app.observeNeedsYou { [weak self] in
            guard let self else { return }
            self.accessoryContent.update(self.app.live)
            self.updateDrawerBadges()
        }
        let voice = accessoryContent.voice
        voice.onStart = { [weak self] source in
            guard let self else { return }
            self.openVoice(app: self.app, source: source)
        }
        voice.onOpen = { [weak self] source in
            guard let self else { return }
            self.presentVoiceStage(app: self.app, source: source)
        }
        voice.onMute = { [weak self] in self?.app.voice.toggleMute() }
        voice.onEnd = { [weak self] in self?.app.voice.stop() }
        voice.startButton.menu = voiceMenu(app: app)
        accessoryContent.updateVoice(app.voice)
        voiceToken = app.voice.observe { [weak self] in
            guard let self else { return }
            self.accessoryContent.updateVoice(self.app.voice)
        }
    }

    override var selectedTab: UITab? {
        didSet {
            if selectedTab !== oldValue { search.close(animated: false) }
            accessoryContent.setSearching(selectedTab?.identifier == "more")
            syncBar()
        }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        for v in [barFade, capsule, bar, search] as [UIView] { view.bringSubviewToFront(v) }
        applyInsets()
    }

    /// More's search: the capsule is its field.
    private lazy var search: SearchDeck = {
        let results = SearchResults(app: app)
        results.host = self
        results.onOpen = { [weak self] in self?.open($0) }
        return SearchDeck(results: results, rest: { [unowned self] in
            SearchDeck.Rest(view: capsule, inset: 24, tail: accessoryContent.idleVoice ? VoiceAccessoryView.wave(true) : nil, worded: !accessoryContent.voice.live)
        }, covers: { [unowned self] in [page("more").view] })
    }()

    /// While a page of More has a list of its own, the field searches that.
    func search(in subject: SearchDeck.Subject?) {
        search.turn(to: subject)
        accessoryContent.setSearchWords(subject?.words ?? "Search")
    }

    func open(_ found: SearchResults.Target) {
        switch found {
        case let .thread(id):
            router?.openSession(id)
        case let .message(id, place):
            router?.openSession(id)
            (sessionsStack?.topViewController as? SessionViewController)?.seek(place)
        case let .project(id):
            home?.pick(project: id)
            showTab("sessions")
            if presentedViewController != nil { dismiss(animated: true) }
        }
    }

    private static let barHeight: CGFloat = 48
    private static let capsuleHeight: CGFloat = 48
    private static let capsuleGap: CGFloat = 6
    let bar = ShellBar()
    private let barFade = EdgeFadeOverlay()
    private let capsule = Glass.field()
    private var accessoryShown = true

    private func syncBar() {
        bar.set(tabs, selected: selectedTab)
    }

    private func pick(_ tab: UITab) {
        search.close(animated: selectedTab === tab)
        if selectedTab === tab {
            (tab.viewController as? UINavigationController)?.popToRootViewController(animated: true)
        } else {
            selectedTab = tab
        }
        syncAccessory(animated: true)
    }

    private func applyInsets() {
        guard isViewLoaded, view.window != nil else { return }
        let chrome = view.bounds.height - (accessoryShown ? capsule.frame.minY : bar.frame.minY)
        for tab in tabs {
            guard let page = tab.viewController, page.viewIfLoaded?.window != nil else { continue }
            let own = page.additionalSafeAreaInsets.bottom
            let need = max(0, chrome - (page.view.safeAreaInsets.bottom - own))
            if abs(own - need) > 0.5 { page.additionalSafeAreaInsets.bottom = need }
        }
    }

    private let drawerPan = UIPanGestureRecognizer()

    private let panePan = UIPanGestureRecognizer()

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        guard gestureRecognizer is UIScreenEdgePanGestureRecognizer || gestureRecognizer === drawerPan || gestureRecognizer === panePan else { return true }
        guard presentedViewController == nil, !search.isOpen, let nav = selectedTab?.viewController as? UINavigationController else { return false }
        if gestureRecognizer === panePan {
            let page = nav.topViewController
            return (page is SessionViewController || page === home && homePlace != nil) && PaneSwipe.mayBegin(panePan, in: view, toward: .left, blocked: Self.keepsSwipe)
        }
        guard nav.viewControllers.count == 1 || (nav.topViewController as? SessionViewController)?.opensDrawer == true else { return false }
        return gestureRecognizer !== drawerPan || PaneSwipe.mayBegin(drawerPan, in: view, toward: .right, blocked: Self.keepsSwipe)
    }

    private static func keepsSwipe(_ view: UIView) -> Bool {
        view is ComposerBar || view is UICollectionViewListCell || view is UITableViewCell || view is ShellBar
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
        (gestureRecognizer === drawerPan || gestureRecognizer === panePan) && other is UIPanGestureRecognizer && other.view is UIScrollView
    }

    @objc private func dragOpensPane(_ pan: UIPanGestureRecognizer) {
        if pan.state == .began {
            let session = (selectedTab?.viewController as? UINavigationController)?.topViewController as? SessionViewController
            pulledPane = session.map { $0.openPane() } ?? openHomePane()
        }
        pulledPane?.follow(pan)
    }

    private weak var pulledPane: DrawerTransition?
    private var homePaneNav: UINavigationController?
    private var homePane: SidePaneController? { homePaneNav?.viewControllers.first as? SidePaneController }

    private var homePlace: SidePaneController.Place? {
        home?.paneProject.map { SidePaneController.Place(deviceId: $0.device, projectId: $0.id) }
    }

    @discardableResult
    private func openHomePane() -> DrawerTransition? {
        guard presentedViewController == nil, let place = homePlace else { return nil }
        let pane = homePane.flatMap { $0.place == place ? $0 : nil } ?? SidePaneController(app: app, place: place, source: nil)
        let nav = pane.nav
        homePaneNav = nav
        view.endEditing(true)
        pane.transition.open(nav, over: self)
        return pane.transition
    }

    private lazy var homePaneItem: UIBarButtonItem = {
        let item = UIBarButtonItem(image: UIImage(systemName: "sidebar.right"), primaryAction: UIAction { [weak self] _ in self?.openHomePane() })
        item.accessibilityLabel = "Git and files"
        item.accessibilityIdentifier = "home-pane"
        return item
    }()

    /// Home's top-right button is there only while its project has a folder on a computer.
    func syncHomePane() {
        guard let page = home?.navigationItem else { return }
        let shown = page.rightBarButtonItems?.contains(homePaneItem) == true
        guard shown != (homePlace != nil) else { return }
        page.setRightBarButton(shown ? nil : homePaneItem, animated: view.window != nil)
    }

    @objc private func edgeOpensDrawer(_ pan: UIPanGestureRecognizer) {
        if pan.state == .began { showDrawer() }
        drawerTransition.follow(pan)
    }

    private let drawerTransition = DrawerTransition()
    private lazy var drawer = DrawerViewController(app: app, shell: self, transition: drawerTransition)
    private lazy var drawerNav: UINavigationController = {
        let nav = Self.nav(drawer)
        nav.modalPresentationStyle = .custom
        nav.transitioningDelegate = drawerTransition
        return nav
    }()

    func showDrawer(searching: Bool = false) {
        if let presented = presentedViewController {
            guard presented === drawerNav else {
                return dismiss(animated: true) { [weak self] in self?.showDrawer(searching: searching) }
            }
            if searching { drawer.setSearching(true, focus: true) }
            return
        }
        view.endEditing(true)
        drawerNav.popToRootViewController(animated: false)
        drawer.setSearching(searching, focus: false)
        drawerTransition.open(drawerNav, over: self) { [weak self] in
            if searching { self?.drawer.setSearching(true, focus: true) }
        }
    }

    private func showWorking() {
        let list = WorkingListController(app: app) { [weak self] id in self?.openSession(id) }
        let nav = UINavigationController(rootViewController: list)
        nav.navigationBar.titleTextAttributes = [.font: Fonts.ui(.sansSemibold, 16), .foregroundColor: Palette.text]
        nav.navigationBar.tintColor = Palette.text
        if let sheet = nav.sheetPresentationController {
            sheet.detents = [.medium(), .large()]
            sheet.prefersGrabberVisible = true
        }
        present(nav, animated: true)
    }

    func showTab(_ identifier: String) {
        guard let tab = tabs.first(where: { $0.identifier == identifier }) else { return }
        restHome()
        selectedTab = tab
        (tab.viewController as? UINavigationController)?.popToRootViewController(animated: false)
        syncAccessory()
    }

    private struct DrawerItem {
        weak var item: UIBarButtonItem?
        let excluding: String?
    }

    private var drawerItems: [DrawerItem] = []

    private var pages: [String: UINavigationController] = [:]
    private var warmed = false

    private func page(_ id: String) -> UINavigationController {
        if let nav = pages[id] { return nav }
        let content: UIViewController = switch id {
        case "bots": BotConversationViewController(app: app)
        case "more": MoreGridViewController(app: app)
        case "tasks": TasksViewController(app: app)
        default:
            NewSessionViewController(app: app, prompt: nil, inTab: true) { [weak self] chatId, handoff in
                self?.openSession(chatId, handoff: handoff)
            }
        }
        let nav = root(content)
        pages[id] = nav
        return nav
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard !warmed else { return }
        warmed = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) { [weak self] in
            guard let self else { return }
            for tab in self.tabs { _ = self.page(tab.identifier) }
            self.drawer.loadViewIfNeeded()
        }
    }

    private func root(_ page: UIViewController) -> UINavigationController {
        let nav = Self.nav(page)
        page.loadViewIfNeeded()
        page.navigationItem.leftBarButtonItems = [drawerButton()] + (page.navigationItem.leftBarButtonItems ?? [])
        if page is NewSessionViewController { DispatchQueue.main.async { [weak self] in self?.syncHomePane() } }
        return nav
    }

    func drawerButton(excluding chatId: String? = nil) -> UIBarButtonItem {
        let item = UIBarButtonItem(image: UIImage(systemName: "line.3.horizontal"), primaryAction: UIAction { [weak self] _ in
            self?.showDrawer()
        })
        item.accessibilityLabel = "Sessions"
        item.accessibilityIdentifier = "drawer-button"
        drawerItems.append(DrawerItem(item: item, excluding: chatId))
        updateDrawerBadges()
        return item
    }

    private func updateDrawerBadges() {
        drawerItems.removeAll { $0.item == nil }
        for entry in drawerItems {
            guard let item = entry.item else { continue }
            let count = entry.excluding.map { NeedsYou.waiting(app, excluding: $0).count } ?? app.needsYou.count
            item.accessibilityValue = count > 0 ? "\(count) need\(count == 1 ? "s" : "") you" : nil
            guard count > 0 else {
                item.badge = nil
                continue
            }
            var badge = UIBarButtonItem.Badge.count(count)
            badge.backgroundColor = Palette.ask
            badge.foregroundColor = Palette.background
            item.badge = badge
        }
    }

    private var home: NewSessionViewController? {
        sessionsStack?.viewControllers.first as? NewSessionViewController
    }

    private func restHome() {
        home?.setComposing(false, animated: false)
    }

    func syncHome(animated: Bool) {
        syncAccessory(animated: animated)
    }

    private static let tasksPinnedKey = "tasksPinned"
    static var tasksPinned: Bool { UserDefaults.standard.bool(forKey: tasksPinnedKey) }

    private lazy var tasksTab = UITab(title: "Tasks", image: UIImage(named: "tab-tasks"), identifier: "tasks") { [unowned self] _ in self.page("tasks") }

    func setTasksPinned(_ pinned: Bool) {
        UserDefaults.standard.set(pinned, forKey: Self.tasksPinnedKey)
        var next = tabs.filter { $0 !== tasksTab }
        if pinned { next.insert(tasksTab, at: max(next.count - 1, 0)) }
        setTabs(next, animated: false)
        updateTasksBadge()
    }

    private func updateTasksBadge() {
        let count = app.tasks.needsYouCount
        let value = count > 0 ? "\(count)" : nil
        let pinned = tabs.contains { $0 === tasksTab }
        tasksTab.badgeValue = pinned ? value : nil
        tabs.first { $0.identifier == "more" }?.badgeValue = pinned ? nil : value
        syncBar()
    }

    private lazy var accessoryContent: AskAnythingAccessory = AskAnythingAccessory { [weak self] in
        guard let self else { return }
        if self.accessoryContent.searching { self.search.open() } else { self.presentNewSession() }
    }
    private var liveToken: AnyObject?
    private var voiceToken: AnyObject?
    private var needsYouToken: AnyObject?
    private var workspaceToken: AnyObject?
    private var botTabKey = ""

    func syncBotTab() {
        guard let tab = tabs.first(where: { $0.identifier == "bots" }) else { return }
        let bot = BotConversationViewController.chosen(in: BotConversationViewController.bots(app))
        let key = bot.map { [$0.id, $0.name, $0.shape, $0.color, $0.image ?? ""].joined(separator: "\n") } ?? "-"
        guard key != botTabKey else { return }
        botTabKey = key
        tab.title = bot?.name ?? "Bots"
        tab.image = bot.map { BotBlob.image($0, side: 26) } ?? UIImage(systemName: "person.2")
        syncBar()
    }

    /// Accessory state from what's on screen: hidden over a session or a PR
    /// page (each has its own composer).
    func syncAccessory(animated: Bool = false) {
        accessoryContent.setSearching(selectedTab?.identifier == "more")
        setAccessoryVisible(accessoryWanted, animated: animated)
    }

    private var accessoryWanted: Bool {
        guard selectedTab?.identifier != "bots" else { return false }
        let top = (selectedTab?.viewController as? UINavigationController)?.topViewController
        return !(top is SessionViewController || top is PullRequestViewController || (top as? NewSessionViewController)?.composing == true)
    }

    /// Pushed sessions carry their own composer; the accessory steps aside.
    /// Swipe-back / pop: put the accessory in place *before* the transition
    /// animation (inside it, its first layout animates from a zero frame — it
    /// flew in from the top of the screen), content transparent so it can
    /// fade in with the gesture.
    func prepareAccessoryForReveal() {
        guard !accessoryShown else { return }
        UIView.performWithoutAnimation {
            setAccessoryVisible(true, animated: false)
            view.layoutIfNeeded()
            accessoryContent.alpha = 0
        }
    }

    /// The accessory's frame when it's on screen (toast placement).
    func accessoryFrame(in window: UIWindow) -> CGRect? {
        guard accessoryShown, capsule.window != nil else { return nil }
        return capsule.convert(capsule.bounds, to: window)
    }

    func barTop(in target: UIView) -> CGFloat {
        bar.convert(bar.bounds, to: target).minY
    }

    func setAccessoryContentAlpha(_ alpha: CGFloat) {
        accessoryContent.alpha = alpha
    }

    /// Swap the accessory *inside* a push/pop animation so it travels with
    /// the tab bar instead of snapping ahead of it (no empty glass pill, no
    /// composer ghosting over the tab bar). `alongside` and `completion`
    /// let the page fade its own bottom glass opposite to it.
    func transitionAccessory(visible: Bool, with coordinator: UIViewControllerTransitionCoordinator?,
                             alongside: @escaping () -> Void = {}, completion: @escaping (_ cancelled: Bool) -> Void = { _ in }) {
        let visible = visible && accessoryWanted
        guard let coordinator else { return setAccessoryVisible(visible, animated: false) }
        if visible { prepareAccessoryForReveal() }
        coordinator.animate(alongsideTransition: { _ in
            if visible {
                self.setAccessoryContentAlpha(1)
            } else {
                self.setAccessoryVisible(false, animated: false)
            }
            alongside()
        }, completion: { context in
            completion(context.isCancelled)
            // A cancelled interactive pop also re-runs viewWillAppear; two
            // flips left "New session" showing over the page, so re-derive.
            self.syncAccessory()
            self.setAccessoryContentAlpha(1)
        })
    }

    func setAccessoryVisible(_ visible: Bool, animated: Bool) {
        guard visible != accessoryShown else { return }
        accessoryShown = visible
        if visible { capsule.isHidden = false }
        applyInsets()
        let fade = { self.capsule.alpha = visible ? 1 : 0 }
        let settle = { if !self.accessoryShown { self.capsule.isHidden = true } }
        guard animated, view.window != nil else {
            fade()
            view.layoutIfNeeded()
            let riding = UIView.inheritedAnimationDuration
            if riding > 0 { DispatchQueue.main.asyncAfter(deadline: .now() + riding, execute: settle) } else { settle() }
            return
        }
        UIView.performWithoutAnimation { view.layoutIfNeeded() }
        UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.2, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction], animations: fade) { _ in settle() }
    }

    static func nav(_ root: UIViewController) -> UINavigationController {
        let nav = UINavigationController(rootViewController: root)
        nav.navigationBar.prefersLargeTitles = true
        nav.navigationBar.largeTitleTextAttributes = [.font: Fonts.ui(.sansSemibold, 30), .foregroundColor: Palette.text]
        nav.navigationBar.titleTextAttributes = [.font: Fonts.ui(.sansSemibold, 17), .foregroundColor: Palette.text]
        nav.navigationBar.tintColor = Palette.text
        return nav
    }

    func presentNewSession(prompt: String? = nil) {
        guard let nav = sessionsStack, let home else { return }
        selectedTab = tabs.first { $0.identifier == "sessions" }
        guard presentedViewController != nil else {
            home.compose(prompt: prompt)
            nav.popToRootViewController(animated: false)
            return
        }
        // Home is there before what covers it goes, so the chat it stood over never shows on the way.
        nav.popToRootViewController(animated: false)
        syncAccessory()
        dismiss(animated: true) { home.compose(prompt: prompt) }
    }

    /// Home's composer with a skill first in it, for an agent and a computer that have that skill.
    func startChat(with skill: String, agent: String, on device: String) {
        guard let nav = sessionsStack, let home else { return }
        selectedTab = tabs.first { $0.identifier == "sessions" }
        nav.popToRootViewController(animated: false)
        syncAccessory()
        home.compose(skill: skill, agent: agent, on: device)
    }

    func showSettings() {
        presentSettings()
    }

    @discardableResult
    func presentSettings(animated: Bool = true, completion: ((UINavigationController) -> Void)? = nil) -> UINavigationController {
        // From the sidebar it stands on the sidebar, and closes back to it.
        let host = presentedViewController === drawerNav && !drawerNav.isBeingDismissed ? drawerNav : self
        if let nav = host.presentedViewController as? UINavigationController, nav.viewControllers.first is MoreViewController {
            nav.popToRootViewController(animated: false)
            completion?(nav)
            return nav
        }
        view.endEditing(true)
        restHome()
        let settings = MoreViewController(app: app)
        let nav = Self.nav(settings)
        settings.loadViewIfNeeded()
        settings.navigationItem.largeTitleDisplayMode = .never
        settings.navigationItem.title = settings.title
        let close = UIBarButtonItem(image: UIImage(systemName: "xmark"), primaryAction: UIAction { [weak nav] _ in
            nav?.dismiss(animated: true)
        })
        close.accessibilityLabel = "Close"
        close.accessibilityIdentifier = "settings-close"
        settings.navigationItem.leftBarButtonItem = close
        nav.sheetPresentationController?.detents = [.large()]
        host.present(nav, animated: animated) { completion?(nav) }
        return nav
    }

    func showSearch() {
        showDrawer(searching: true)
    }

    func showPullRequests(git: Bool, history: Bool) {
        guard let nav = sessionsNav() else { return }
        let board = PullRequestsViewController(app: app, segment: git ? .git : .pulls)
        nav.popToRootViewController(animated: false)
        nav.pushViewController(board, animated: true)
        if history { board.showGit(history: true) }
    }

    func openPullRequest(url: String, deviceId: String?) {
        guard let device = app.pullRequestDevice(deviceId) else { return Toast.show("No Mac serves pull requests.", in: view.window) }
        guard let nav = sessionsNav() else { return }
        let page = PullRequestViewController(app: app, deviceId: device, url: url)
        if nav.topViewController is PullRequestsViewController || nav.topViewController is PullRequestViewController {
            nav.pushViewController(page, animated: true)
        } else {
            nav.setViewControllers([nav.viewControllers[0], PullRequestsViewController(app: app), page], animated: true)
        }
    }

    private func sessionsNav() -> UINavigationController? {
        if presentedViewController != nil { dismiss(animated: true) }
        guard let tab = tabs.first(where: { $0.identifier == "sessions" }) else { return nil }
        restHome()
        selectedTab = tab
        syncAccessory()
        return tab.viewController as? UINavigationController
    }

    func showBots(_ id: String) {
        restHome()
        if !id.isEmpty { BotConversationViewController.remember(id) }
        selectedTab = tabs.first { $0.identifier == "bots" }
        syncAccessory()
        guard let nav = selectedTab?.viewController as? UINavigationController else { return }
        nav.popToRootViewController(animated: false)
        if !id.isEmpty { (nav.viewControllers.first as? BotConversationViewController)?.select(id) }
        syncBotTab()
    }

    func showTasks(_ path: String) {
        if presentedViewController != nil { dismiss(animated: true) }
        restHome()
        let pinned = tabs.contains { $0 === tasksTab }
        selectedTab = pinned ? tasksTab : tabs.first { $0.identifier == "more" }
        guard let nav = selectedTab?.viewController as? UINavigationController else { return }
        nav.popToRootViewController(animated: false)
        let list: TasksViewController
        if let root = nav.viewControllers.first as? TasksViewController {
            list = root
        } else {
            guard let grid = nav.viewControllers.first as? MoreGridViewController else { return }
            list = grid.pushTasks(animated: false)
            nav.view.layoutIfNeeded()
        }
        syncAccessory()
        if path.hasPrefix("task:") {
            list.presentTask(String(path.dropFirst("task:".count)))
        }
    }

    func openSession(_ chatId: String, handoff: DraftHandoff?) {
        guard let handoff, let window = view.window, app.isLoaded(chatId),
              let tab = tabs.first(where: { $0.identifier == "sessions" })
        else { return openSession(chatId) }
        selectedTab = tab
        guard let nav = tab.viewController as? UINavigationController else { return openSession(chatId) }
        let session = SessionViewController(app: app, chatId: chatId)
        UIView.performWithoutAnimation {
            restHome()
            nav.popToRootViewController(animated: false)
            nav.pushViewController(session, animated: false)
            setAccessoryVisible(false, animated: false)
            view.layoutIfNeeded()
            session.prepareArrival()
        }
        DraftHandoffAnimator.run(handoff, into: session, window: window)
    }

    func popToFrontPage() {
        sessionsStack?.popToRootViewController(animated: false)
    }

    private var sessionsStack: UINavigationController? {
        tabs.first(where: { $0.identifier == "sessions" })?.viewController as? UINavigationController
    }

    func adoptSession(_ session: SessionViewController) {
        guard let nav = sessionsStack else { return }
        restHome()
        selectedTab = tabs.first { $0.identifier == "sessions" }
        nav.popToRootViewController(animated: false)
        nav.pushViewController(session, animated: false)
        syncAccessory()
    }

    func releaseSession() -> SessionViewController? {
        // The session itself, not a side chat pushed above it.
        guard let nav = sessionsStack,
              let session = nav.viewControllers.first(where: { ($0 as? SessionViewController)?.isCompanion == false }) as? SessionViewController else {
            return nil
        }
        session.relocating = true
        nav.popToRootViewController(animated: false)
        syncAccessory()
        return session
    }

    /// Push a session on the Sessions tab (from new-session, deep links, search).
    func openSession(_ chatId: String) {
        guard let tab = tabs.first(where: { $0.identifier == "sessions" }) else { return }
        selectedTab = tab
        guard let nav = tab.viewController as? UINavigationController else { return }
        let covered = presentedViewController != nil
        restHome()
        if let shown = nav.topViewController as? SessionViewController, shown.chatId == chatId, !shown.isCompanion {
            shown.showLatest()
            syncAccessory()
            if covered { dismiss(animated: true) }
            return
        }
        let session = SessionViewController(app: app, chatId: chatId)
        // (In one step: Home would show between the two.)
        nav.setViewControllers([nav.viewControllers[0], session], animated: !covered)
        guard covered else { return }
        syncAccessory()
        dismiss(animated: true) { session.uncovered() }
    }
}

/// The capsule above the tab bar: a plus, "New session", and a live
/// summary of what's running ("2 working · 1 needs you"), with voice at its
/// trailing end. Tapping the plus side opens the new-session composer; the
/// waveform calls Codex, and during a call the strip shows it (orb, clock,
/// mute, hang-up) and opens the call stage.
final class AskAnythingAccessory: UIView {
    private let newSession = PressableControl()
    private let label = UILabel()
    private let summary = UILabel()
    private let cells = StatusGlyph()
    private let mark = UIImageView(image: UIImage(systemName: "plus", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .semibold)))
    private let plate = UIView()
    let needsChip = NeedsYouChip()
    private let workingButton = UIControl()
    private var summaryEnd: NSLayoutConstraint!
    private var chipEnd: NSLayoutConstraint!
    var onNeedsYou: (() -> Void)?
    var onWorking: (() -> Void)?
    let voice = VoiceAccessoryView()
    private var voiceShown = false
    private var voiceLive = false
    private var live = AppModel.LiveCounts()
    private(set) var searching = false
    private var searchWords = "Search"
    /// A call can be started from here and none runs.
    var idleVoice: Bool { voiceShown && !voiceLive }
    private var labelLead: NSLayoutConstraint!
    private var labelMiddle: NSLayoutConstraint!
    private var labelEnd: NSLayoutConstraint!
    private var restConstraints: [NSLayoutConstraint] = []
    private var idleVoiceConstraints: [NSLayoutConstraint] = []
    private var liveVoiceConstraints: [NSLayoutConstraint] = []

    init(onTap: @escaping () -> Void) {
        super.init(frame: .zero)
        newSession.accessibilityIdentifier = "new-session"
        newSession.accessibilityTraits = .button
        newSession.isAccessibilityElement = true
        newSession.addAction(UIAction { _ in onTap() }, for: .touchUpInside)

        mark.tintColor = Palette.accent
        mark.contentMode = .center
        plate.backgroundColor = Palette.accentSoft
        // A circle, concentric with the accessory capsule (7pt inset).
        plate.layer.cornerRadius = 17
        plate.layer.cornerCurve = .continuous
        plate.isUserInteractionEnabled = false
        plate.addSubview(mark)
        label.text = "New session"
        label.font = Fonts.ui(.sansMedium, 16)
        label.textColor = Palette.text
        summary.font = Fonts.ui(.sansMedium, 13)
        summary.textColor = Palette.secondary
        summary.textAlignment = .right
        cells.isHidden = true
        for v in [newSession, plate, label, mark, summary, cells, voice] as [UIView] { v.translatesAutoresizingMaskIntoConstraints = false }
        for v in [plate, label, summary, cells] as [UIView] { newSession.addSubview(v) }
        addSubview(newSession)
        needsChip.translatesAutoresizingMaskIntoConstraints = false
        needsChip.isHidden = true
        needsChip.addAction(UIAction { [weak self] _ in self?.onNeedsYou?() }, for: .touchUpInside)
        addSubview(needsChip)
        workingButton.translatesAutoresizingMaskIntoConstraints = false
        workingButton.isHidden = true
        workingButton.isAccessibilityElement = true
        workingButton.accessibilityTraits = .button
        workingButton.accessibilityIdentifier = "accessory-working"
        workingButton.addAction(UIAction { [weak self] _ in self?.onWorking?() }, for: .touchUpInside)
        addSubview(workingButton)
        addSubview(voice)
        summaryEnd = summary.trailingAnchor.constraint(equalTo: newSession.trailingAnchor, constant: -16)
        chipEnd = needsChip.trailingAnchor.constraint(equalTo: newSession.trailingAnchor, constant: -8)
        labelLead = label.leadingAnchor.constraint(equalTo: plate.trailingAnchor, constant: 11)
        labelMiddle = label.centerXAnchor.constraint(equalTo: centerXAnchor)
        voice.isHidden = true
        summary.lineBreakMode = .byTruncatingTail
        // Faded out it still has its width; without this it can keep that and cut the count to "…".
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        NSLayoutConstraint.activate([
            newSession.leadingAnchor.constraint(equalTo: leadingAnchor),
            newSession.topAnchor.constraint(equalTo: topAnchor),
            newSession.bottomAnchor.constraint(equalTo: bottomAnchor),
            plate.leadingAnchor.constraint(equalTo: newSession.leadingAnchor, constant: 7),
            plate.centerYAnchor.constraint(equalTo: newSession.centerYAnchor),
            plate.widthAnchor.constraint(equalToConstant: 34),
            plate.heightAnchor.constraint(equalToConstant: 34),
            mark.centerXAnchor.constraint(equalTo: plate.centerXAnchor),
            mark.centerYAnchor.constraint(equalTo: plate.centerYAnchor),
            labelLead,
            label.centerYAnchor.constraint(equalTo: newSession.centerYAnchor),
            summaryEnd,
            chipEnd,
            needsChip.centerYAnchor.constraint(equalTo: newSession.centerYAnchor),
            summary.centerYAnchor.constraint(equalTo: newSession.centerYAnchor),
            cells.trailingAnchor.constraint(equalTo: summary.leadingAnchor, constant: -7),
            cells.centerYAnchor.constraint(equalTo: newSession.centerYAnchor),
            cells.widthAnchor.constraint(equalToConstant: 12),
            cells.heightAnchor.constraint(equalToConstant: 12),
            workingButton.leadingAnchor.constraint(equalTo: cells.leadingAnchor, constant: -8),
            workingButton.trailingAnchor.constraint(equalTo: summary.trailingAnchor, constant: 6),
            workingButton.topAnchor.constraint(equalTo: topAnchor),
            workingButton.bottomAnchor.constraint(equalTo: bottomAnchor),
            voice.topAnchor.constraint(equalTo: topAnchor),
            voice.bottomAnchor.constraint(equalTo: bottomAnchor),
            voice.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -7),
        ])
        // Yields while the call strip narrows this side to the plus.
        labelEnd = label.trailingAnchor.constraint(lessThanOrEqualTo: cells.leadingAnchor, constant: -10)
        labelEnd.priority = .defaultHigh
        labelEnd.isActive = true
        // Not required: on the narrower inline capsule it outgrew the width and pushed voice past the edge.
        let cellsStart = cells.leadingAnchor.constraint(greaterThanOrEqualTo: plate.trailingAnchor, constant: 11)
        cellsStart.priority = .defaultHigh
        cellsStart.isActive = true
        // No voice: "New session" spans the capsule.
        restConstraints = [newSession.trailingAnchor.constraint(equalTo: trailingAnchor)]
        // Idle voice: a 34pt waveform at the trailing end.
        idleVoiceConstraints = [
            voice.widthAnchor.constraint(equalToConstant: 34),
            newSession.trailingAnchor.constraint(equalTo: voice.leadingAnchor, constant: -2),
        ]
        // Live: the call strip takes everything after the plus.
        liveVoiceConstraints = [
            newSession.trailingAnchor.constraint(equalTo: plate.trailingAnchor, constant: 4),
            voice.leadingAnchor.constraint(equalTo: plate.trailingAnchor, constant: 12),
        ]
        NSLayoutConstraint.activate(restConstraints)
        registerForTraitChanges([UITraitTabAccessoryEnvironment.self]) { (self: AskAnythingAccessory, _) in
            self.voice.setInline(self.traitCollection.tabAccessoryEnvironment == .inline)
            self.setNeedsLayout()
        }
        update(AppModel.LiveCounts())
    }

    required init?(coder: NSCoder) { fatalError() }

    func update(_ live: AppModel.LiveCounts) {
        self.live = live
        let parts = searching ? [] : summaryParts(live)
        summary.isHidden = voiceLive
        newSession.accessibilityLabel = searching ? "Search" : parts.isEmpty ? "New session" : "New session, " + parts.joined(separator: ", ")
        setNeedsLayout()
    }

    func setSearching(_ on: Bool) {
        guard on != searching else { return }
        searching = on
        mark.image = UIImage(systemName: on ? "magnifyingglass" : "plus", withConfiguration: UIImage.SymbolConfiguration(pointSize: on ? 17 : 15, weight: on ? .medium : .semibold))
        mark.tintColor = on ? Palette.text : Palette.accent
        plate.backgroundColor = on ? .clear : Palette.accentSoft
        voice.bare = on
        label.text = on ? searchWords : "New session"
        label.textColor = on ? Palette.tertiary : Palette.text
        // (A search has no count to keep clear of, and its words need that room.)
        NSLayoutConstraint.deactivate(on ? [labelLead, labelEnd] : [labelMiddle])
        NSLayoutConstraint.activate(on ? [labelMiddle] : [labelLead, labelEnd])
        newSession.accessibilityIdentifier = on ? "accessory-search" : "new-session"
        update(live)
    }

    func setSearchWords(_ words: String) {
        guard words != searchWords else { return }
        searchWords = words
        guard searching else { return }
        let change = {
            self.label.text = words
            self.fit()
        }
        guard window != nil else { return change() }
        UIView.transition(with: label, duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.2, options: [.transitionCrossDissolve, .allowUserInteraction], animations: change)
    }

    private func summaryParts(_ live: AppModel.LiveCounts) -> [String] {
        var parts: [String] = []
        if live.working > 0 { parts.append("\(live.working) working") }
        if live.awaiting > 0 { parts.append("\(live.awaiting) need\(live.awaiting == 1 ? "s" : "") you") }
        return parts
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        fit()
    }

    /// What became of the last answer stands on the chip for a moment, then the chip goes or counts on.
    func confirm(_ word: String) {
        needsChip.note = word
        fit()
        layoutIfNeeded()
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { [weak self] in
            guard let self, self.needsChip.note != nil else { return }
            Ease.run(0.16, Ease.soft, { self.needsChip.alpha = 0 }) {
                self.needsChip.note = nil
                self.needsChip.alpha = 1
                Ease.run(UIAccessibility.isReduceMotionEnabled ? 0 : 0.32) {
                    self.fit()
                    self.layoutIfNeeded()
                }
            }
        }
    }

    /// Drops content by priority instead of overlapping: first the
    /// "New session" title, then the working count; "N needs you" is a
    /// chip of its own that opens the question.
    private func fit() {
        let working = live.working > 0 && !searching ? "\(live.working) working" : ""
        let needs = (live.awaiting > 0 || needsChip.note != nil) && !voiceLive && !searching
        if live.awaiting > 0 { needsChip.count = live.awaiting }
        needsChip.isHidden = !needs
        func width(_ s: String, _ f: UIFont) -> CGFloat { ceil((s as NSString).size(withAttributes: [.font: f]).width) }
        let chip = needs ? needsChip.intrinsicContentSize.width + 8 : 0
        let room = newSession.bounds.width - 41 - 16
        let workingRow = working.isEmpty ? 0 : 11 + 12 + 7 + width(working, summary.font)
        let showWorking = !working.isEmpty && workingRow + chip <= max(room, workingRow)
        let row = (showWorking ? workingRow : 0) + chip
        let title = 11 + width(label.text ?? "", label.font) + 10
        let inline = traitCollection.tabAccessoryEnvironment == .inline
        label.alpha = !inline && !voiceLive && (searching || title + row <= room) ? 1 : 0
        let text = showWorking ? working : ""
        if summary.text != text { summary.text = text }
        let cluster = (showWorking ? workingRow - 11 : 0) + (needs ? needsChip.intrinsicContentSize.width + (showWorking ? 8 : 0) : 0)
        let span = newSession.bounds.width - 41 - 11 - (needs ? 8 : 16)
        let shift = label.alpha == 0 ? max(0, (span - cluster) / 2) : 0
        chipEnd.constant = -8 - shift
        summaryEnd.constant = (needs ? -(8 + chip) : -16) - shift
        cells.isHidden = !showWorking || voiceLive
        cells.kind = .spinner
        workingButton.isHidden = cells.isHidden
        workingButton.accessibilityLabel = working
    }

    /// Show voice when a host can run it, and the call strip while one runs.
    func updateVoice(_ controller: RemoteVoiceController) {
        let shown = controller.live || controller.available
        let live = controller.live
        voice.update(controller)
        guard shown != voiceShown || live != voiceLive else { return }
        voiceShown = shown
        voiceLive = live
        NSLayoutConstraint.deactivate(restConstraints + idleVoiceConstraints + liveVoiceConstraints)
        NSLayoutConstraint.activate(!shown ? restConstraints : live ? liveVoiceConstraints : idleVoiceConstraints)
        voice.isHidden = !shown
        let apply = {
            self.summary.isHidden = live
            self.layoutIfNeeded()
            self.fit()
        }
        if window == nil || UIAccessibility.isReduceMotionEnabled {
            apply()
        } else {
            UIView.animate(withDuration: 0.35, delay: 0, usingSpringWithDamping: 0.9, initialSpringVelocity: 0, options: [.beginFromCurrentState, .allowUserInteraction], animations: apply)
        }
    }
}

extension UIViewController {
    var mainShell: MainTabController? {
        var ancestor = parent
        while let current = ancestor {
            if let shell = current as? MainTabController { return shell }
            ancestor = current.parent
        }
        return nil
    }
}
