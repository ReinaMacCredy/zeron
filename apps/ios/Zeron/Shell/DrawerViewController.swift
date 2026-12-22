import UIKit

final class DrawerViewController: UIViewController, UIGestureRecognizerDelegate, UITextFieldDelegate {
    private let app: AppModel
    private(set) weak var shell: MainTabController?
    private let transition: DrawerTransition
    private let list: SessionsViewController
    private let wallpaper = WallpaperView()
    private let search = UISearchTextField()
    private var searching = false
    private let nav = DrawerNavView()
    private let reach = HitForwarder()
    /// Hides the rows passing under the pill.
    private let veil = CAGradientLayer()
    private let foot = PassthroughView()
    private var footParts: [UIView] = []
    private var footShown = true
    private var lastScroll: CGFloat = 0
    private var down: CGFloat = 0
    private var up: CGFloat = 0
    private var settling = false
    private weak var swiped: SessionCell?
    private var grabbed: CGFloat = 0
    private let rowTap = UITapGestureRecognizer()
    private let chipScroll = FadingScrollView()
    private let chips = UIStackView()
    private let fade = EdgeFadeOverlay()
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

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        view.accessibilityIdentifier = "drawer"
        navigationItem.largeTitleDisplayMode = .never
        navigationItem.backButtonTitle = "Sessions"
        view.addSubview(wallpaper)

        let pulls = UIBarButtonItem(image: UIImage(systemName: "arrow.triangle.pull"), primaryAction: UIAction { [weak self] _ in
            self?.router?.showPullRequests(git: false, history: false)
        })
        pulls.accessibilityIdentifier = "sessions-pull-requests"
        pulls.accessibilityLabel = "Pull requests"
        let options = UIBarButtonItem(image: UIImage(systemName: "ellipsis"), menu: list.optionsMenu())
        options.accessibilityIdentifier = "sessions-options"
        options.accessibilityLabel = "Options"
        navigationItem.rightBarButtonItems = [options, pulls]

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
        view.addSubview(list.view)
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
        veil.startPoint = CGPoint(x: 0.5, y: 0)
        veil.endPoint = CGPoint(x: 0.5, y: 1)
        search.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(search)

        fade.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(fade)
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
        reach.target = nav

        NSLayoutConstraint.activate([
            searchTop,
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
            fade.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            fade.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            fade.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            fade.heightAnchor.constraint(equalToConstant: 150),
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

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        list.rowSwipe.close(animated: false)
        syncNav()
        if let cv = list.collectionView { nav.jump(to: searching ? DrawerNavView.travel : travelled(cv), animated: false) }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        if let page = navigationController?.view {
            reach.frame = page.bounds
            page.addSubview(reach)
        }
        wallpaper.bounds = CGRect(x: 0, y: 0, width: view.bounds.width, height: view.bounds.height * 0.46)
        wallpaper.center = CGPoint(x: view.bounds.midX, y: wallpaper.bounds.midY)
        nav.top = pillTop
        searchTop.constant = pillTop + 63
        layoutInset()
        layoutVeil()
    }

    /// The pill shares the navigation buttons' line.
    private var pillTop: CGFloat {
        guard let bar = navigationController?.navigationBar, bar.frame.height > 0 else { return view.safeAreaInsets.top }
        return bar.convert(CGPoint.zero, to: view).y
    }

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
        let ease = { (t: CGFloat) -> CGFloat in
            let t = min(1, max(0, t))
            return t * t * (3 - 2 * t)
        }
        wallpaper.alpha = 1 - 0.34 * ease(s / DrawerNavView.travel)
        veiled = ease((s - 20) / 70)
        layoutVeil()
    }

    private var veiled: CGFloat = 0

    private func layoutVeil() {
        guard let host = list.viewIfLoaded else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        guard veiled > 0 else {
            host.layer.mask = nil
            return
        }
        let h = max(1, host.bounds.height)
        let from = searching ? pillTop + 63 + 42 : pillTop + 31
        veil.frame = host.bounds
        veil.colors = [UIColor(white: 0, alpha: 1 - veiled).cgColor, UIColor.black.cgColor]
        veil.locations = [NSNumber(value: Double(from / h)), NSNumber(value: Double((from + (searching ? 14 : 26)) / h))]
        if host.layer.mask !== veil { host.layer.mask = veil }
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
        let duo = Glass.surface()
        let pair = UIStackView(arrangedSubviews: [searchButton, settingsButton])
        pair.translatesAutoresizingMaskIntoConstraints = false
        duo.contentView.addSubview(pair)
        duo.translatesAutoresizingMaskIntoConstraints = false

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
            pair.topAnchor.constraint(equalTo: duo.contentView.topAnchor),
            pair.bottomAnchor.constraint(equalTo: duo.contentView.bottomAnchor),
            pair.leadingAnchor.constraint(equalTo: duo.contentView.leadingAnchor, constant: 6),
            pair.trailingAnchor.constraint(equalTo: duo.contentView.trailingAnchor, constant: -6),
            searchButton.widthAnchor.constraint(equalToConstant: 46),
            settingsButton.widthAnchor.constraint(equalToConstant: 46),
        ])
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
        UIViewPropertyAnimator(duration: reduce ? 0.12 : 0.3, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            self.fade.alpha = on ? 1 : 0
            if !reduce { self.fade.transform = on ? .identity : CGAffineTransform(translationX: 0, y: 70) }
        }.startAnimation()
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
        if viewIfLoaded?.window != nil { list.reload(animated: false) }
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
        if g is UIScreenEdgePanGestureRecognizer {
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
        // The window's space: the drawer's own moves with the finger.
        let dx = pan.translation(in: view.window).x
        let v = pan.velocity(in: view.window).x
        if let swiped {
            switch pan.state {
            case .began:
                guard let path = list.collectionView.indexPath(for: swiped) else { return }
                pan.setTranslation(.zero, in: view.window)
                list.rowSwipe.begin(swiped, list.rowActions(path))
            case .changed:
                list.rowSwipe.drag(dx)
            case .ended:
                list.rowSwipe.end(dx, velocity: v)
            case .cancelled, .failed:
                list.rowSwipe.close()
            default:
                break
            }
            return
        }
        switch pan.state {
        case .began:
            view.endEditing(true)
            list.rowSwipe.close()
            grabbed = transition.grab()
            pan.setTranslation(.zero, in: view.window)
        case .changed:
            transition.slide(to: min(0, grabbed + dx))
        case .ended, .cancelled, .failed:
            transition.release(close: pan.state == .ended && DrawerTransition.passes(-(grabbed + dx), -v, width: view.bounds.width))
        default:
            break
        }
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

/// Over the navigation bar, which would keep the touches meant for the pill on its line.
private final class HitForwarder: UIView {
    weak var target: UIView?

    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        guard let target, target.window != nil else { return nil }
        return target.hitTest(convert(point, to: target), with: event)
    }
}
