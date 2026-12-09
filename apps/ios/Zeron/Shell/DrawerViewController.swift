import UIKit

final class DrawerViewController: UIViewController, UIGestureRecognizerDelegate, UISearchBarDelegate {
    private let app: AppModel
    private(set) weak var shell: MainTabController?
    private let transition: DrawerTransition
    private let list: SessionsViewController
    private let wallpaper = WallpaperView()
    private let wash = CAGradientLayer()
    private let head = UIStackView()
    private let search = UISearchBar()
    private var searching = false
    private let navRows = UIStackView()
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
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        view.accessibilityIdentifier = "drawer"
        navigationItem.largeTitleDisplayMode = .never
        navigationItem.backButtonTitle = "Sessions"
        wash.startPoint = CGPoint(x: 0, y: 0.5)
        wash.endPoint = CGPoint(x: 0.62, y: 0.5)
        view.layer.addSublayer(wash)
        restyle()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: DrawerViewController, _) in self.restyle() }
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

        search.searchBarStyle = .minimal
        search.placeholder = "Search"
        search.showsCancelButton = true
        search.delegate = self
        search.isHidden = true
        search.searchTextField.accessibilityIdentifier = "drawer-search-field"
        navRows.axis = .vertical
        navRows.alignment = .leading
        navRows.spacing = 4
        navRows.isLayoutMarginsRelativeArrangement = true
        navRows.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 0, leading: 14, bottom: 0, trailing: 14)
        chips.axis = .horizontal
        chips.spacing = 7
        chips.translatesAutoresizingMaskIntoConstraints = false
        chipScroll.showsHorizontalScrollIndicator = false
        chipScroll.contentInset = UIEdgeInsets(top: 0, left: 26, bottom: 0, right: 26)
        chipScroll.addSubview(chips)
        chipScroll.isHidden = true
        head.axis = .vertical
        head.spacing = 10
        for v in [navRows, chipScroll] as [UIView] { head.addArrangedSubview(v) }

        addChild(list)
        list.view.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(list.view)
        list.didMove(toParent: self)
        list.view.backgroundColor = .clear
        list.collectionView.backgroundView = nil
        list.additionalSafeAreaInsets.bottom = 65
        setContentScrollView(list.collectionView, for: .top)
        list.collectionView.addSubview(head)
        search.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(search)

        fade.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(fade)
        let foot = makeFoot()
        view.addSubview(foot)

        NSLayoutConstraint.activate([
            search.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 4),
            search.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            search.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            chipScroll.heightAnchor.constraint(equalToConstant: 30),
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
            fade.heightAnchor.constraint(equalToConstant: 170),
            foot.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 24),
            foot.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -24),
            foot.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -5),
        ])

        let drag = UIPanGestureRecognizer(target: self, action: #selector(dragClosed(_:)))
        drag.delegate = self
        view.addGestureRecognizer(drag)
        let edge = UIScreenEdgePanGestureRecognizer(target: self, action: #selector(dragClosed(_:)))
        edge.edges = .right
        edge.delegate = self
        view.addGestureRecognizer(edge)

        token = app.observe { [weak self] in self?.syncDevices() }
        syncDevices()
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        rebuildNavRows()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        wash.frame = view.bounds
        wallpaper.frame = CGRect(x: 0, y: 0, width: view.bounds.width, height: view.bounds.height * 0.46)
        layoutHead()
    }

    private func layoutHead() {
        guard let cv = list.collectionView else { return }
        let pinned = searching ? search.frame.height + 8 : 0
        if list.additionalSafeAreaInsets.top != pinned { list.additionalSafeAreaInsets.top = pinned }
        let fitted = head.systemLayoutSizeFitting(
            CGSize(width: cv.bounds.width, height: UIView.layoutFittingCompressedSize.height),
            withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel
        ).height
        let own = ceil(fitted) + 8
        let inset = searching ? 0 : own
        head.frame = CGRect(x: 0, y: -own, width: cv.bounds.width, height: own - 8)
        guard cv.contentInset.top != inset else { return }
        let atTop = cv.contentOffset.y <= -cv.adjustedContentInset.top + 1
        cv.contentInset.top = inset
        if atTop { cv.contentOffset.y = -cv.adjustedContentInset.top }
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

    private func restyle() {
        wash.colors = [Palette.text.withAlphaComponent(0.09), Palette.text.withAlphaComponent(0)].map { $0.resolvedColor(with: traitCollection).cgColor }
    }

    private func makeFoot() -> UIView {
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

        let foot = UIView()
        foot.translatesAutoresizingMaskIntoConstraints = false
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
            pair.leadingAnchor.constraint(equalTo: duo.contentView.leadingAnchor, constant: 5),
            pair.trailingAnchor.constraint(equalTo: duo.contentView.trailingAnchor, constant: -5),
            searchButton.widthAnchor.constraint(equalToConstant: 44),
            settingsButton.widthAnchor.constraint(equalToConstant: 44),
        ])
        return foot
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

    private func rebuildNavRows() {
        navRows.arrangedSubviews.forEach { $0.removeFromSuperview() }
        guard let shell else { return }
        for tab in shell.tabs where ["sessions", "bots", "more"].contains(tab.identifier) {
            let on = shell.selectedTab === tab
            var config = UIButton.Configuration.plain()
            config.title = tab.title
            config.image = tab.image
            config.preferredSymbolConfigurationForImage = UIImage.SymbolConfiguration(pointSize: 17, weight: .regular)
            config.imagePadding = 12
            config.baseForegroundColor = Palette.text
            config.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 14, bottom: 0, trailing: 18)
            config.background.cornerRadius = 16
            config.background.backgroundColor = on ? Palette.controlFill : .clear
            config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
                var a = attrs
                a.font = Fonts.ui(.sansMedium, 17)
                return a
            }
            let identifier = tab.identifier
            let row = UIButton(configuration: config, primaryAction: UIAction { [weak self] _ in
                self?.shell?.showTab(identifier)
                self?.dismiss(animated: true)
            })
            row.accessibilityIdentifier = "drawer-nav-\(identifier)"
            if on { row.accessibilityTraits.insert(.selected) }
            row.heightAnchor.constraint(equalToConstant: 42).isActive = true
            navRows.addArrangedSubview(row)
        }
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
        viewIfLoaded?.setNeedsLayout()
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
        config.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 12, bottom: 0, trailing: 12)
        config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(.sansMedium, 13)
            return a
        }
        let button = UIButton(configuration: config, primaryAction: UIAction { [weak self] _ in
            self?.list.device = device
            self?.rebuildChips()
        })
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
        searching = on
        let reduce = UIAccessibility.isReduceMotionEnabled
        let lifted = reduce ? CGAffineTransform.identity : CGAffineTransform(translationX: 0, y: -12)
        let change = {
            self.search.alpha = on ? 1 : 0
            self.search.transform = on ? .identity : lifted
            self.head.alpha = on ? 0 : 1
            self.list.collectionView.transform = .identity
        }
        let settle = {
            self.search.isHidden = !self.searching
            self.head.isHidden = self.searching
        }
        guard view.window != nil, let cv = list.collectionView else {
            change()
            settle()
            view.setNeedsLayout()
            return
        }
        // The list's own offset change does not animate, so it lands at once and a transform carries it there.
        let before = cv.contentOffset.y
        UIView.performWithoutAnimation {
            if on {
                search.isHidden = false
                search.alpha = 0
                search.transform = lifted
            } else {
                head.isHidden = false
                head.alpha = 0
            }
            layoutHead()
            view.layoutIfNeeded()
            cv.layoutIfNeeded()
            if !reduce { cv.transform = CGAffineTransform(translationX: 0, y: cv.contentOffset.y - before) }
        }
        UIView.animate(withDuration: reduce ? 0.12 : 0.38, delay: 0, usingSpringWithDamping: 0.9, initialSpringVelocity: 0, options: [.allowUserInteraction, .beginFromCurrentState], animations: change) { done in if done { settle() } }
        if on, focus { search.becomeFirstResponder() }
    }

    func searchBar(_ searchBar: UISearchBar, textDidChange searchText: String) {
        list.query = searchText
    }

    func searchBarSearchButtonClicked(_ searchBar: UISearchBar) {
        searchBar.resignFirstResponder()
    }

    func searchBarCancelButtonClicked(_ searchBar: UISearchBar) {
        setSearching(false, focus: false)
    }

    func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
        guard navigationController?.topViewController === self, presentedViewController == nil else { return false }
        if g is UIScreenEdgePanGestureRecognizer { return true }
        guard let pan = g as? UIPanGestureRecognizer else { return true }
        let v = pan.velocity(in: view)
        guard v.x < 0, abs(v.x) > abs(v.y) else { return false }
        if !searching, !chipScroll.isHidden, chipScroll.bounds.contains(pan.location(in: chipScroll)) { return false }
        return list.collectionView.indexPathForItem(at: pan.location(in: list.collectionView)) == nil
    }

    @objc private func dragClosed(_ pan: UIPanGestureRecognizer) {
        let progress = min(max(-pan.translation(in: view).x / max(view.bounds.width * 0.6, 1), 0), 1)
        switch pan.state {
        case .began:
            view.endEditing(true)
            transition.interaction = UIPercentDrivenInteractiveTransition()
            dismiss(animated: true)
        case .changed:
            transition.interaction?.update(progress)
        case .ended, .cancelled, .failed:
            transition.settle(finish: pan.state == .ended && (progress > 0.4 || pan.velocity(in: view).x < -500))
        default:
            break
        }
    }
}

final class DrawerTransition: NSObject, UIViewControllerTransitioningDelegate {
    var interaction: UIPercentDrivenInteractiveTransition?

    func settle(finish: Bool) {
        guard let interaction else { return }
        self.interaction = nil
        if finish { interaction.finish() } else { interaction.cancel() }
    }

    func presentationController(forPresented presented: UIViewController, presenting: UIViewController?, source: UIViewController) -> UIPresentationController? {
        DrawerPresentation(presentedViewController: presented, presenting: presenting)
    }

    func animationController(forPresented presented: UIViewController, presenting: UIViewController, source: UIViewController) -> UIViewControllerAnimatedTransitioning? {
        DrawerAnimator(presenting: true)
    }

    func animationController(forDismissed dismissed: UIViewController) -> UIViewControllerAnimatedTransitioning? {
        DrawerAnimator(presenting: false)
    }

    func interactionControllerForPresentation(using animator: UIViewControllerAnimatedTransitioning) -> UIViewControllerInteractiveTransitioning? {
        interaction
    }

    func interactionControllerForDismissal(using animator: UIViewControllerAnimatedTransitioning) -> UIViewControllerInteractiveTransitioning? {
        interaction
    }
}

private final class DrawerPresentation: UIPresentationController {
    let blur = UIVisualEffectView(effect: nil)
    let shade = UIView()

    override var shouldRemovePresentersView: Bool { false }

    override func presentationTransitionWillBegin() {
        super.presentationTransitionWillBegin()
        guard let containerView else { return }
        shade.backgroundColor = Palette.background
        shade.alpha = 0
        for v in [blur, shade] {
            v.frame = containerView.bounds
            v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            v.isUserInteractionEnabled = false
        }
        containerView.insertSubview(blur, at: 0)
        containerView.insertSubview(shade, aboveSubview: blur)
        presentedView?.accessibilityViewIsModal = true
    }

    override func presentationTransitionDidEnd(_ completed: Bool) {
        super.presentationTransitionDidEnd(completed)
        presentingViewController.view.transform = .identity
        presentingViewController.view.accessibilityElementsHidden = completed
    }

    override func dismissalTransitionWillBegin() {
        super.dismissalTransitionWillBegin()
        presentingViewController.view.accessibilityElementsHidden = false
    }

    override func dismissalTransitionDidEnd(_ completed: Bool) {
        super.dismissalTransitionDidEnd(completed)
        presentingViewController.view.transform = .identity
        presentingViewController.view.accessibilityElementsHidden = !completed
    }

    override func containerViewWillLayoutSubviews() {
        super.containerViewWillLayoutSubviews()
        presentedView?.frame = frameOfPresentedViewInContainerView
    }
}

private final class DrawerAnimator: NSObject, UIViewControllerAnimatedTransitioning {
    private let presenting: Bool
    private var animator: UIViewPropertyAnimator?

    init(presenting: Bool) {
        self.presenting = presenting
    }

    func transitionDuration(using transitionContext: UIViewControllerContextTransitioning?) -> TimeInterval {
        UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.36
    }

    func animateTransition(using transitionContext: UIViewControllerContextTransitioning) {
        interruptibleAnimator(using: transitionContext).startAnimation()
    }

    func interruptibleAnimator(using ctx: UIViewControllerContextTransitioning) -> UIViewImplicitlyAnimating {
        if let animator { return animator }
        let reduce = UIAccessibility.isReduceMotionEnabled
        let duration = transitionDuration(using: ctx)
        let drawerVC = ctx.viewController(forKey: presenting ? .to : .from)
        let drawer = ctx.view(forKey: presenting ? .to : .from)
        let page = ctx.viewController(forKey: presenting ? .from : .to)?.view
        let presentation = drawerVC?.presentationController as? DrawerPresentation
        let slid = CGAffineTransform(translationX: -44, y: 0)
        let pushed = CGAffineTransform(translationX: 36, y: 0)
        let opening = presenting
        if opening, let drawer, let drawerVC {
            drawer.frame = ctx.finalFrame(for: drawerVC)
            ctx.containerView.addSubview(drawer)
            drawer.alpha = 0
            drawer.transform = reduce ? .identity : slid
        } else if !reduce {
            page?.transform = pushed
        }
        let animator = UIViewPropertyAnimator(duration: duration, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            drawer?.alpha = opening ? 1 : 0
            if !reduce {
                drawer?.transform = opening ? .identity : slid
                page?.transform = opening ? pushed : .identity
            }
            presentation?.blur.effect = opening && !reduce ? UIBlurEffect(style: .regular) : nil
            UIView.animateKeyframes(withDuration: duration, delay: 0) {
                UIView.addKeyframe(withRelativeStartTime: 0, relativeDuration: reduce ? 1 : 0.28 / 0.36) {
                    presentation?.shade.alpha = opening ? 1 : 0
                }
            }
        }
        animator.addCompletion { _ in
            let done = !ctx.transitionWasCancelled
            if !opening, done { drawer?.removeFromSuperview() }
            ctx.completeTransition(done)
        }
        self.animator = animator
        return animator
    }

    func animationEnded(_ transitionCompleted: Bool) {
        animator = nil
    }
}
