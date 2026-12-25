import UIKit

final class DrawerViewController: UIViewController, DrawerContent, UIGestureRecognizerDelegate {
    private let app: AppModel
    private(set) weak var shell: MainTabController?
    private let transition: DrawerTransition
    private let list: SessionsViewController
    /// What slides in.
    private let deck = UIView()
    private lazy var search = makeSearch()
    private var searching: Bool { search.isOpen }
    private let head = SidebarHead()
    /// Fades the rows out under the status bar and under the foot: the page shows behind them, so nothing can cover them.
    private let veil = CALayer()
    private let veilTop = CAGradientLayer()
    private let veilFoot = CAGradientLayer()
    private let foot = PassthroughView()
    private var footParts: [UIView] = []
    private var duo = UIView()
    private var footShown = true
    private var lastScroll: CGFloat = 0
    private var down: CGFloat = 0
    private var up: CGFloat = 0
    private weak var swiped: SessionCell?
    private let rowTap = UITapGestureRecognizer()
    private lazy var filter = SidebarFilter(options: makeOptions())
    private let chips = UIStackView()
    private var devices: [(id: String, name: String)] = []
    private var token: AnyObject?

    init(app: AppModel, shell: MainTabController, transition: DrawerTransition) {
        self.app = app
        self.shell = shell
        self.transition = transition
        self.list = SessionsViewController(app: app)
        list.treed = true
        super.init(nibName: nil, bundle: nil)
        list.filter = filter
    }

    required init?(coder: NSCoder) { fatalError() }

    var carried: [UIView] { searching ? [search.panel] : [deck] }
    var fixed: [UIView] { searching ? search.glass : [foot] }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        view.accessibilityIdentifier = "drawer"
        navigationItem.largeTitleDisplayMode = .never
        navigationItem.backButtonTitle = "Sessions"
        deck.frame = view.bounds
        deck.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(deck)

        chips.axis = .horizontal
        chips.spacing = 4
        chips.translatesAutoresizingMaskIntoConstraints = false
        filter.scroll.contentInset = UIEdgeInsets(top: 0, left: 14, bottom: 0, right: 16)
        filter.scroll.addSubview(chips)
        addChild(list)
        list.view.translatesAutoresizingMaskIntoConstraints = false
        deck.addSubview(list.view)
        list.didMove(toParent: self)
        list.view.backgroundColor = .clear
        list.collectionView.backgroundView = nil
        list.collectionView.topEdgeEffect.isHidden = true
        list.collectionView.showsVerticalScrollIndicator = false
        // The last row stops above the fade, not under it.
        list.additionalSafeAreaInsets.bottom = 90
        list.follower = self
        setContentScrollView(list.collectionView, for: .top)
        // A drag that starts on the rows over the list still scrolls it.
        view.addGestureRecognizer(list.collectionView.panGestureRecognizer)
        veilFoot.locations = Self.footStops.map { NSNumber(value: $0.0) }
        veilFoot.colors = footColors
        for part in [veilTop, veilFoot] { veil.addSublayer(part) }
        list.view.layer.mask = veil

        makeFoot()
        view.addSubview(foot)
        head.onSelect = { [weak self] id in
            self?.shell?.showTab(id)
            self?.dismiss(animated: true)
        }
        list.collectionView.addSubview(head)
        search.frame = view.bounds
        view.addSubview(search)

        NSLayoutConstraint.activate([
            chips.topAnchor.constraint(equalTo: filter.scroll.contentLayoutGuide.topAnchor),
            chips.bottomAnchor.constraint(equalTo: filter.scroll.contentLayoutGuide.bottomAnchor),
            chips.leadingAnchor.constraint(equalTo: filter.scroll.contentLayoutGuide.leadingAnchor),
            chips.trailingAnchor.constraint(equalTo: filter.scroll.contentLayoutGuide.trailingAnchor),
            chips.heightAnchor.constraint(equalTo: filter.scroll.frameLayoutGuide.heightAnchor),
            list.view.topAnchor.constraint(equalTo: view.topAnchor),
            list.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            list.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            list.view.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            foot.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 20),
            foot.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -20),
            foot.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: 4),
        ])

        let drag = UIPanGestureRecognizer(target: self, action: #selector(dragged(_:)))
        drag.maximumNumberOfTouches = 1
        drag.delegate = self
        view.addGestureRecognizer(drag)
        // With a row open, a touch anywhere else only closes it.
        rowTap.addTarget(self, action: #selector(closeRow))
        rowTap.isEnabled = false
        rowTap.delegate = self
        view.addGestureRecognizer(rowTap)
        list.rowSwipe.openChanged = { [weak self] in self?.rowTap.isEnabled = $0 }
        let edge = UIScreenEdgePanGestureRecognizer(target: self, action: #selector(dragged(_:)))
        edge.edges = .right
        edge.delegate = self
        view.addGestureRecognizer(edge)

        NotificationCenter.default.addObserver(self, selector: #selector(voiceOverChanged), name: UIAccessibility.voiceOverStatusDidChangeNotification, object: nil)
        token = app.observeList { [weak self] change in
            guard let self, view.window != nil else { return }
            if change?.inPlace != true { syncDevices() }
            syncHead()
        }
        syncDevices()
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        navigationController?.setNavigationBarHidden(true, animated: animated)
        list.rowSwipe.close(animated: false)
        syncDevices()
        syncHead()
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        if navigationController?.topViewController !== self { navigationController?.setNavigationBarHidden(false, animated: animated) }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        layoutHead()
        layoutVeil()
    }

    /// (The view's own inset grows by the navigation bar while a page is pushed or popped.)
    private var statusBar: CGFloat { view.window?.safeAreaInsets.top ?? view.safeAreaInsets.top }

    /// Above the list's first row, and scrolled with it.
    private func layoutHead() {
        guard let cv = list.collectionView else { return }
        head.frame = CGRect(x: 0, y: -head.height, width: cv.bounds.width, height: head.height)
        let inset = statusBar + 26 + head.height - view.safeAreaInsets.top
        guard cv.contentInset.top != inset else { return }
        let atTop = cv.contentOffset.y <= -cv.adjustedContentInset.top + 1
        cv.contentInset.top = inset
        if atTop { cv.contentOffset.y = -cv.adjustedContentInset.top }
    }

    private static let footFade: CGFloat = 150
    private static let footStops: [(Double, CGFloat)] = [(0, 0), (0.12, 0.18), (0.24, 0.5), (0.36, 0.82), (0.46, 0.96), (0.55, 1)]

    private var footColors: [CGColor] {
        Self.footStops.map { UIColor(white: 0, alpha: footShown ? 1 - $0.1 : 1).cgColor }
    }

    private func layoutVeil() {
        guard let host = list.viewIfLoaded else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let h = max(1, host.bounds.height - Self.footFade)
        veil.frame = host.bounds
        veilTop.frame = CGRect(x: 0, y: 0, width: host.bounds.width, height: h)
        veilTop.colors = [0, 0.4, 1].map { UIColor(white: 0, alpha: $0).cgColor }
        veilTop.locations = [-15, 7, 38].map { NSNumber(value: Double((statusBar + $0) / h)) }
        veilFoot.frame = CGRect(x: 0, y: h, width: host.bounds.width, height: Self.footFade)
        CATransaction.commit()
    }

    override func viewWillTransition(to size: CGSize, with coordinator: UIViewControllerTransitionCoordinator) {
        super.viewWillTransition(to: size, with: coordinator)
        coordinator.animate(alongsideTransition: nil) { [weak self] _ in
            let split = self?.presentingViewController as? UISplitViewController ?? self?.presentingViewController?.splitViewController
            guard let self, split?.isCollapsed == false else { return }
            self.dismiss(animated: false)
        }
    }

    override func accessibilityPerformEscape() -> Bool {
        dismiss(animated: true)
        return true
    }

    private func makeFoot() {
        var new = UIButton.Configuration.filled()
        new.title = "New"
        new.image = UIImage(systemName: "square.and.pencil", withConfiguration: UIImage.SymbolConfiguration(pointSize: 16, weight: .semibold))
        new.imagePadding = 8
        new.baseBackgroundColor = Palette.text
        new.baseForegroundColor = Palette.background
        new.cornerStyle = .capsule
        new.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 17, bottom: 0, trailing: 20)
        new.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(.sansSemibold, 15.5)
            return a
        }
        let newButton = UIButton(configuration: new, primaryAction: UIAction { [weak self] _ in
            self?.router?.presentNewSession(prompt: nil)
        })
        newButton.accessibilityIdentifier = "new-session"
        newButton.accessibilityLabel = "New session"

        let searchButton = roundButton(symbol: "magnifyingglass", label: "Search", identifier: "drawer-search") { [weak self] in
            self?.setSearching(true, focus: true)
        }
        let settingsButton = roundButton(symbol: "gearshape", label: "Settings", identifier: "drawer-settings") { [weak self] in
            self?.router?.showSettings()
        }
        duo = glass([searchButton, settingsButton], inset: 6)

        foot.translatesAutoresizingMaskIntoConstraints = false
        footParts = [newButton, duo]
        newButton.translatesAutoresizingMaskIntoConstraints = false
        foot.addSubview(newButton)
        foot.addSubview(duo)
        NSLayoutConstraint.activate([
            foot.heightAnchor.constraint(equalToConstant: 48),
            newButton.leadingAnchor.constraint(equalTo: foot.leadingAnchor),
            newButton.topAnchor.constraint(equalTo: foot.topAnchor),
            newButton.bottomAnchor.constraint(equalTo: foot.bottomAnchor),
            duo.trailingAnchor.constraint(equalTo: foot.trailingAnchor),
            duo.topAnchor.constraint(equalTo: foot.topAnchor),
            duo.bottomAnchor.constraint(equalTo: foot.bottomAnchor),
        ])
    }

    private func makeOptions() -> UIButton {
        let options = roundButton(symbol: "ellipsis", label: "Options", identifier: "sessions-options") {}
        options.configuration?.baseForegroundColor = Palette.secondary
        options.configuration?.cornerStyle = .capsule
        options.configuration?.contentInsets = .zero
        options.menu = list.optionsMenu()
        options.showsMenuAsPrimaryAction = true
        return options
    }

    private func glass(_ buttons: [UIButton], inset: CGFloat) -> UIView {
        let glass = Glass.surface()
        let row = UIStackView(arrangedSubviews: buttons)
        glass.translatesAutoresizingMaskIntoConstraints = false
        row.translatesAutoresizingMaskIntoConstraints = false
        glass.contentView.addSubview(row)
        NSLayoutConstraint.activate([
            row.topAnchor.constraint(equalTo: glass.contentView.topAnchor),
            row.bottomAnchor.constraint(equalTo: glass.contentView.bottomAnchor),
            row.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor, constant: inset),
            row.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor, constant: -inset),
        ] + buttons.map { $0.widthAnchor.constraint(equalToConstant: 46) })
        return glass
    }

    private func showFoot(_ on: Bool) {
        let on = on || UIAccessibility.isVoiceOverRunning
        down = 0
        up = 0
        guard on != footShown else { return }
        footShown = on
        let reduce = UIAccessibility.isReduceMotionEnabled
        let away = CGAffineTransform(translationX: 0, y: 96).scaledBy(x: 0.9, y: 0.9)
        for (i, part) in footParts.enumerated() {
            let late = reduce || i == 0 ? 0 : 0.04
            let fading = UIViewPropertyAnimator(duration: reduce ? 0.12 : on ? 0.2 : 0.22, curve: .easeInOut) { part.alpha = on ? 1 : 0 }
            fading.startAnimation(afterDelay: late + (on || reduce ? 0 : 0.06))
            guard !reduce else { continue }
            let curve = on ? UICubicTimingParameters(controlPoint1: CGPoint(x: 0.3, y: 1.25), controlPoint2: CGPoint(x: 0.5, y: 1)) : UICubicTimingParameters(controlPoint1: CGPoint(x: 0.4, y: 0), controlPoint2: CGPoint(x: 0.8, y: 0.4))
            let moving = UIViewPropertyAnimator(duration: on ? 0.42 : 0.3, timingParameters: curve)
            moving.addAnimations { part.transform = on ? .identity : away }
            moving.startAnimation(afterDelay: late)
        }
        let from = veilFoot.presentation()?.colors ?? veilFoot.colors
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        veilFoot.colors = footColors
        CATransaction.commit()
        let fading = CABasicAnimation(keyPath: "colors")
        fading.fromValue = from
        fading.duration = reduce ? 0.12 : 0.3
        fading.timingFunction = CAMediaTimingFunction(controlPoints: 0.2, 0.8, 0.2, 1)
        veilFoot.add(fading, forKey: "colors")
    }

    @objc private func voiceOverChanged() {
        showFoot(true)
    }

    /// The magnifier and the gear grow into the field, and the gear becomes its close button.
    private func makeSearch() -> SearchDeck {
        let results = SearchResults(app: app)
        results.host = self
        results.onOpen = { [weak self] in self?.shell?.open($0) }
        let search = SearchDeck(results: results, rest: { [unowned self] in
            SearchDeck.Rest(view: duo, inset: 29, tail: UIImage(systemName: "gearshape", withConfiguration: UIImage.SymbolConfiguration(pointSize: 17, weight: .medium)), pair: true)
        }, covers: { [unowned self] in [deck, foot] })
        // It takes drags on the whole drawer, and would take the results' own.
        search.onToggle = { [weak self] open in self?.list.collectionView.panGestureRecognizer.isEnabled = !open }
        return search
    }

    private func roundButton(symbol: String, label: String, identifier: String, action: @escaping () -> Void) -> UIButton {
        var config = UIButton.Configuration.plain()
        config.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 17, weight: .medium))
        config.baseForegroundColor = Palette.text
        let button = UIButton(configuration: config, primaryAction: UIAction { _ in action() })
        button.accessibilityLabel = label
        button.accessibilityIdentifier = identifier
        return button
    }

    private func syncHead() {
        guard let shell, isViewLoaded else { return }
        let here = ["sessions": "house.fill", "more": "square.grid.2x2.fill"]
        head.show(shell.tabs.filter { ["sessions", "bots", "more"].contains($0.identifier) }.map { tab in
            let on = shell.selectedTab === tab
            return SidebarHead.Entry(id: tab.identifier, title: tab.title, image: on ? here[tab.identifier].flatMap { UIImage(systemName: $0) } ?? tab.image : tab.image, badge: tab.badgeValue, on: on)
        })
    }

    private func syncDevices() {
        var ids = Set<String>()
        let page = app.frontPage
        for row in page.sessions + page.groups.flatMap(\.sessions) + page.sectionSessions.values.flatMap({ $0 }) + page.settled + page.nested.values.flatMap({ $0 }) where !row.deviceId.isEmpty {
            ids.insert(row.deviceId)
        }
        let next = ids.map { (id: $0, name: app.deviceName($0)) }.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
        if let device = list.device, !ids.contains(device) { list.device = nil }
        guard next.map(\.id) != devices.map(\.id) || next.map(\.name) != devices.map(\.name) else { return }
        devices = next
        rebuildChips()
    }

    private func rebuildChips() {
        chips.arrangedSubviews.forEach { $0.removeFromSuperview() }
        filter.hasChips = devices.count > 1
        if list.isViewLoaded { list.reload(animated: false) }
        guard devices.count > 1 else { return }
        chips.addArrangedSubview(chip(title: "All", device: nil))
        for d in devices { chips.addArrangedSubview(chip(title: d.name, device: d.id)) }
    }

    private func chip(title: String, device: String?) -> UIButton {
        let on = list.device == device
        var config = UIButton.Configuration.filled()
        config.title = title
        config.cornerStyle = .capsule
        config.baseBackgroundColor = on ? Palette.text : Palette.controlFill
        config.baseForegroundColor = on ? Palette.background : Palette.secondary
        config.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 13, bottom: 0, trailing: 13)
        config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(on ? .sansSemibold : .sansMedium, 13.5)
            return a
        }
        let button = UIButton(configuration: config, primaryAction: UIAction { [weak self] _ in
            self?.list.device = device
            self?.rebuildChips()
        })
        let width = (title as NSString).size(withAttributes: [.font: Fonts.ui(on ? .sansSemibold : .sansMedium, 13.5)]).width
        button.widthAnchor.constraint(equalToConstant: ceil(width) + 26).isActive = true
        button.accessibilityIdentifier = "drawer-device-\(device ?? "all")"
        if on { button.accessibilityTraits.insert(.selected) }
        return button
    }

    func setSearching(_ on: Bool, focus: Bool) {
        loadViewIfNeeded()
        let animated = view.window != nil
        guard on else { return search.close(animated: animated) }
        showFoot(true)
        search.open(focus: focus, animated: animated)
    }

    func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
        guard navigationController?.topViewController === self, presentedViewController == nil else { return false }
        if g is UIScreenEdgePanGestureRecognizer || g is UIPanGestureRecognizer && transition.moving {
            swiped = nil
            return true
        }
        guard let pan = g as? UIPanGestureRecognizer else { return true }
        let v = pan.velocity(in: view)
        guard abs(v.x) > abs(v.y) else { return false }
        if !searching, filter.hasChips, filter.scroll.bounds.contains(pan.location(in: filter.scroll)) { return false }
        let path = row(under: pan)
        swiped = path.flatMap { list.collectionView.cellForItem(at: $0) as? SessionCell }
        guard v.x > 0 || list.rowSwipe.holds(swiped) else {
            swiped = nil
            return true
        }
        return path.map { !list.rowActions($0).isEmpty } ?? false
    }

    private func row(under pan: UIPanGestureRecognizer) -> IndexPath? {
        guard view.hitTest(pan.location(in: view), with: nil)?.isDescendant(of: list.view) == true else { return nil }
        return list.collectionView.indexPathForItem(at: pan.location(in: list.collectionView))
    }

    /// To the left the drawer follows the finger out; to the right a row slides aside for its actions.
    @objc private func dragged(_ pan: UIPanGestureRecognizer) {
        if let swiped {
            // The window's space: the row's own moves with the finger.
            let dx = pan.translation(in: view.window).x
            switch pan.state {
            case .began:
                guard let path = list.collectionView.indexPath(for: swiped) else { return }
                pan.setTranslation(.zero, in: view.window)
                list.rowSwipe.begin(swiped, list.rowActions(path))
            case .changed:
                list.rowSwipe.drag(dx)
            case .ended:
                list.rowSwipe.end(dx, velocity: pan.velocity(in: view.window).x)
            case .cancelled, .failed:
                list.rowSwipe.close()
            default:
                break
            }
            return
        }
        if pan.state == .began {
            view.endEditing(true)
            list.rowSwipe.close()
        }
        transition.follow(pan)
    }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        g !== rowTap || !(touch.view is UIButton && touch.view?.superview is RowActionsView)
    }

    @objc private func closeRow() {
        list.rowSwipe.close()
    }
}

extension DrawerViewController: UIScrollViewDelegate {
    private func travelled(_ scroll: UIScrollView) -> CGFloat {
        scroll.contentOffset.y + scroll.adjustedContentInset.top
    }

    private func furthest(_ scroll: UIScrollView) -> CGFloat {
        let inset = scroll.adjustedContentInset
        return max(0, scroll.contentSize.height + inset.top + inset.bottom - scroll.bounds.height)
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        guard !searching, view.window != nil else { return }
        let end = furthest(scrollView)
        let at = min(max(0, travelled(scrollView)), end)
        let moved = at - lastScroll
        lastScroll = at
        if at < 8 || at > end - 6 { return showFoot(true) }
        if moved > 0 {
            down += moved
            up = 0
            if down > 14 { showFoot(false) }
        } else if moved < 0 {
            up -= moved
            down = 0
            if up > 10 { showFoot(true) }
        }
    }

    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        list.rowSwipe.close()
    }
}

private final class PassthroughView: UIView {
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        return hit === self ? nil : hit
    }
}
