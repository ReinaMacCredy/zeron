import UIKit

final class DrawerViewController: UIViewController, DrawerContent, UIGestureRecognizerDelegate, UITextFieldDelegate {
    private let app: AppModel
    private(set) weak var shell: MainTabController?
    private let transition: DrawerTransition
    private let list: SessionsViewController
    /// The list and its search field: what slides in.
    private let deck = UIView()
    private let search = UISearchTextField()
    private var searching = false
    private let nav = DrawerNavView()
    /// Fades the rows out under the pill and under the foot: the page shows behind them, so nothing can cover them.
    private let veil = CALayer()
    private let veilTop = CAGradientLayer()
    private let veilFoot = CAGradientLayer()
    /// Not in the navigation bar: its glass is there or gone, and never in between.
    private lazy var tools = makeTools()
    private let foot = PassthroughView()
    private var footParts: [UIView] = []
    private var footShown = true
    private var lastScroll: CGFloat = 0
    private var down: CGFloat = 0
    private var up: CGFloat = 0
    private var settling = false
    private weak var swiped: SessionCell?
    private let rowTap = UITapGestureRecognizer()
    private let chipScroll = FadingScrollView()
    private let chips = UIStackView()
    private var devices: [(id: String, name: String)] = []
    private var token: AnyObject?

    init(app: AppModel, shell: MainTabController, transition: DrawerTransition) {
        self.app = app
        self.shell = shell
        self.transition = transition
        self.list = SessionsViewController(app: app)
        list.treed = true
        list.deviceChips = chipScroll
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    var carried: [UIView] { [deck] }
    var fixed: [UIView] { [nav, tools, foot] }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        view.accessibilityIdentifier = "drawer"
        navigationItem.largeTitleDisplayMode = .never
        navigationItem.backButtonTitle = "Sessions"
        deck.frame = view.bounds
        deck.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(deck)

        search.placeholder = "Search sessions"
        search.font = Fonts.ui(.sans, 15.5)
        search.textColor = Palette.text
        search.backgroundColor = Palette.controlFill
        search.borderStyle = .none
        search.layer.cornerRadius = 21
        search.leftView = glyph("magnifyingglass", 15, Palette.tertiary, width: 40)
        search.leftViewMode = .always
        search.rightView = closeSearch()
        search.rightViewMode = .always
        search.clearButtonMode = .never
        search.returnKeyType = .search
        search.autocorrectionType = .no
        search.delegate = self
        search.alpha = 0
        search.accessibilityIdentifier = "drawer-search-field"
        search.accessibilityTraits.insert(.searchField)
        search.addAction(UIAction { [weak self] _ in self?.list.query = self?.search.text ?? "" }, for: .editingChanged)
        chips.axis = .horizontal
        chips.spacing = 4
        chips.translatesAutoresizingMaskIntoConstraints = false
        chipScroll.showsHorizontalScrollIndicator = false
        chipScroll.contentInset = UIEdgeInsets(top: 0, left: 16, bottom: 0, right: 16)
        chipScroll.addSubview(chips)
        chipScroll.isHidden = true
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
        listHeight = list.collectionView.observe(\.contentSize) { [weak self] _, _ in
            MainActor.assumeIsolated { self?.layoutTail() }
        }
        setContentScrollView(list.collectionView, for: .top)
        // A drag that starts on the rows over the list still scrolls it.
        view.addGestureRecognizer(list.collectionView.panGestureRecognizer)
        veilFoot.locations = Self.footStops.map { NSNumber(value: $0.0) }
        veilFoot.colors = footColors
        for part in [veilTop, veilFoot] { veil.addSublayer(part) }
        list.view.layer.mask = veil
        search.translatesAutoresizingMaskIntoConstraints = false
        deck.addSubview(search)

        makeFoot()
        view.addSubview(foot)
        nav.frame = view.bounds
        nav.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        nav.onSelect = { [weak self] id in
            self?.shell?.showTab(id)
            self?.dismiss(animated: true)
        }
        nav.onMove = { [weak self] s in self?.moved(s) }
        view.addSubview(nav)
        view.addSubview(tools)

        NSLayoutConstraint.activate([
            searchTop,
            toolsTop,
            tools.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -16),
            tools.heightAnchor.constraint(equalToConstant: 44),
            search.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 16),
            search.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -16),
            search.heightAnchor.constraint(equalToConstant: 42),
            chips.topAnchor.constraint(equalTo: chipScroll.contentLayoutGuide.topAnchor),
            chips.bottomAnchor.constraint(equalTo: chipScroll.contentLayoutGuide.bottomAnchor),
            chips.leadingAnchor.constraint(equalTo: chipScroll.contentLayoutGuide.leadingAnchor),
            chips.trailingAnchor.constraint(equalTo: chipScroll.contentLayoutGuide.trailingAnchor),
            chips.heightAnchor.constraint(equalTo: chipScroll.frameLayoutGuide.heightAnchor),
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
        token = app.observe { [weak self] in
            self?.syncDevices()
            self?.syncNav()
        }
        syncDevices()
    }

    private lazy var searchTop = search.topAnchor.constraint(equalTo: view.topAnchor)
    private lazy var toolsTop = tools.topAnchor.constraint(equalTo: view.topAnchor)

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        navigationController?.setNavigationBarHidden(true, animated: animated)
        list.rowSwipe.close(animated: false)
        syncNav()
        if let cv = list.collectionView { nav.jump(to: searching ? DrawerNavView.travel : travelled(cv), animated: false) }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        if navigationController?.topViewController !== self { navigationController?.setNavigationBarHidden(false, animated: animated) }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        nav.top = pillTop
        toolsTop.constant = pillTop
        searchTop.constant = pillTop + 63
        layoutInset()
        layoutVeil()
    }

    /// Where a page's navigation bar begins. (The view's own inset grows by the bar while a page is pushed or popped.)
    private var pillTop: CGFloat { view.window?.safeAreaInsets.top ?? view.safeAreaInsets.top }

    private var listHeight: NSKeyValueObservation?

    /// A short list still scrolls as far as the rows take to gather into the pill, so it can rest there.
    private func layoutTail() {
        guard let cv = list.collectionView else { return }
        let need = cv.bounds.height + DrawerNavView.travel - pillTop - DrawerNavView.room - list.view.safeAreaInsets.bottom - cv.contentSize.height
        let tail = searching ? 0 : max(0, need.rounded(.up))
        if cv.contentInset.bottom != tail { cv.contentInset.bottom = tail }
    }

    private func layoutInset() {
        layoutTail()
        guard let cv = list.collectionView else { return }
        let inset = pillTop + (searching ? 115 : DrawerNavView.room) - view.safeAreaInsets.top
        guard cv.contentInset.top != inset else { return }
        let atTop = cv.contentOffset.y <= -cv.adjustedContentInset.top + 1
        cv.contentInset.top = inset
        if atTop { cv.contentOffset.y = -cv.adjustedContentInset.top }
    }

    private func moved(_ s: CGFloat) {
        let t = min(1, max(0, (s - 20) / 70))
        veiled = t * t * (3 - 2 * t)
        layoutVeil()
    }

    private var veiled: CGFloat = 0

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
        let from = searching ? pillTop + 63 + 42 : pillTop + 31
        veil.frame = host.bounds
        veilTop.frame = CGRect(x: 0, y: 0, width: host.bounds.width, height: h)
        veilTop.colors = [UIColor(white: 0, alpha: 1 - veiled).cgColor, UIColor.black.cgColor]
        veilTop.locations = [NSNumber(value: Double(from / h)), NSNumber(value: Double((from + (searching ? 14 : 26)) / h))]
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
            let router = self?.router
            self?.dismiss(animated: true) { router?.presentNewSession(prompt: nil) }
        })
        newButton.accessibilityIdentifier = "new-session"
        newButton.accessibilityLabel = "New session"

        let searchButton = roundButton(symbol: "magnifyingglass", label: "Search", identifier: "drawer-search") { [weak self] in
            self?.setSearching(true, focus: true)
        }
        let settingsButton = roundButton(symbol: "gearshape", label: "Settings", identifier: "drawer-settings") { [weak self] in
            let router = self?.router
            self?.dismiss(animated: true) { router?.showSettings() }
        }
        let duo = glass([searchButton, settingsButton], inset: 6)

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

    private func makeTools() -> UIView {
        let pulls = roundButton(symbol: "arrow.triangle.pull", label: "Pull requests", identifier: "sessions-pull-requests") { [weak self] in
            self?.router?.showPullRequests(git: false, history: false)
        }
        let options = roundButton(symbol: "ellipsis", label: "Options", identifier: "sessions-options") {}
        options.menu = list.optionsMenu()
        options.showsMenuAsPrimaryAction = true
        return glass([pulls, options], inset: 2.5)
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
        let on = on || UIAccessibility.isVoiceOverRunning && !searching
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
        if !searching { showFoot(true) }
    }

    private func glyph(_ symbol: String, _ size: CGFloat, _ tint: UIColor, width: CGFloat) -> UIView {
        let image = UIImageView(image: UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: size, weight: .medium)))
        image.tintColor = tint
        image.contentMode = .center
        image.frame = CGRect(x: 0, y: 0, width: width, height: 42)
        return image
    }

    private func closeSearch() -> UIView {
        let button = UIButton(type: .system, primaryAction: UIAction(image: UIImage(systemName: "xmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 13, weight: .semibold))) { [weak self] _ in
            self?.setSearching(false, focus: false)
        })
        button.tintColor = Palette.secondary
        button.frame = CGRect(x: 0, y: 0, width: 42, height: 42)
        button.accessibilityLabel = "Close"
        button.accessibilityIdentifier = "drawer-search-close"
        return button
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

    private func syncNav() {
        guard let shell, isViewLoaded else { return }
        nav.show(shell.tabs.filter { ["sessions", "bots", "more"].contains($0.identifier) }.map { tab in
            DrawerNavView.Entry(id: tab.identifier, title: tab.title, image: tab.image, badge: tab.badgeValue, on: shell.selectedTab === tab)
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
        chipScroll.isHidden = devices.count < 2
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
        if !on {
            search.text = ""
            list.query = ""
            search.resignFirstResponder()
        }
        guard on != searching else {
            if on, focus { search.becomeFirstResponder() }
            return
        }
        guard view.window != nil, let cv = list.collectionView else {
            searching = on
            search.alpha = on ? 1 : 0
            swap(on)
            return
        }
        searching = on
        let reduce = UIAccessibility.isReduceMotionEnabled
        // The list's own offset change does not animate, so it lands at once and a transform carries it there.
        let before = firstRow(cv)
        UIView.performWithoutAnimation {
            swap(on)
            view.layoutIfNeeded()
            cv.layoutIfNeeded()
            if !reduce {
                let jump = min(260, max(-260, before - firstRow(cv)))
                cv.transform = CGAffineTransform(translationX: 0, y: jump)
                search.transform = CGAffineTransform(translationX: 0, y: on ? -12 : 0)
            }
        }
        if reduce { UIView.transition(with: cv, duration: 0.12, options: [.transitionCrossDissolve]) {} }
        UIViewPropertyAnimator(duration: reduce ? 0.12 : 0.34, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            self.search.alpha = on ? 1 : 0
            self.search.transform = on || reduce ? .identity : CGAffineTransform(translationX: 0, y: -12)
            cv.transform = .identity
        }.startAnimation()
        if on, focus { search.becomeFirstResponder() }
    }

    private func swap(_ on: Bool) {
        nav.jump(to: on ? DrawerNavView.travel : 0, animated: true)
        list.bare = on
        list.reload(animated: false)
        layoutInset()
        guard let cv = list.collectionView else { return }
        cv.contentOffset.y = -cv.adjustedContentInset.top
        lastScroll = 0
        showFoot(!on)
    }

    /// Where the rows under Today and the devices begin.
    private func firstRow(_ cv: UICollectionView) -> CGFloat {
        let section = list.dataSource.snapshot().sectionIdentifiers.first == "today" ? 1 : 0
        guard section < cv.numberOfSections, cv.numberOfItems(inSection: section) > 0,
              let row = cv.layoutAttributesForItem(at: IndexPath(item: 0, section: section)) else { return 0 }
        return row.frame.minY - cv.contentOffset.y
    }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        textField.resignFirstResponder()
        return true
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
        if !searching, !chipScroll.isHidden, chipScroll.bounds.contains(pan.location(in: chipScroll)) { return false }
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
        let s = travelled(scrollView)
        nav.follow(s)
        let end = furthest(scrollView)
        let at = min(max(0, s), end)
        let moved = at - lastScroll
        lastScroll = at
        // With a tail there is nothing under the foot to uncover.
        if at < 8 || at > end - 6 || scrollView.contentInset.bottom > 0 { return showFoot(true) }
        guard !settling else { return }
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
        settling = false
        list.rowSwipe.close()
    }

    func scrollViewWillEndDragging(_ scrollView: UIScrollView, withVelocity velocity: CGPoint, targetContentOffset: UnsafeMutablePointer<CGPoint>) {
        guard !searching, let rest = rest(targetContentOffset.pointee.y + scrollView.adjustedContentInset.top, scrollView) else { return }
        settling = velocity.y == 0
        targetContentOffset.pointee.y = rest - scrollView.adjustedContentInset.top
    }

    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) {
        settling = false
    }

    /// The nearer end, for a stop between the large rows and the pill.
    private func rest(_ s: CGFloat, _ scroll: UIScrollView) -> CGFloat? {
        guard s > 0, s < DrawerNavView.travel else { return nil }
        return s < DrawerNavView.travel / 2 || furthest(scroll) < DrawerNavView.travel ? 0 : DrawerNavView.travel
    }
}

private final class PassthroughView: UIView {
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        return hit === self ? nil : hit
    }
}
