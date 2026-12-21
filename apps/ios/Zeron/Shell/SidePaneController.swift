import UIKit

/// The right-hand pane of a chat, or of the project picked on Home.
final class SidePaneController: UIViewController, UIGestureRecognizerDelegate {
    enum Tab: String, CaseIterable {
        case activity, git, files, run, terminal

        var title: String { rawValue.capitalized }
    }

    struct Place: Equatable {
        var deviceId: String
        var projectId: String?
        var chatId: String?
        var cwd: String?

        /// The checkout this place works in: `nil` is the project's main one.
        func checkout(in options: [GitCheckoutOption]) -> String? {
            guard let cwd = cwd.map(Self.trimmed), let main = options.first(where: { $0.path == nil }), cwd != Self.trimmed(main.detail) else { return nil }
            return options.first { $0.path.map(Self.trimmed) == cwd }?.path ?? cwd
        }

        private static func trimmed(_ path: String) -> String {
            path.count > 1 && path.hasSuffix("/") ? String(path.dropLast()) : path
        }
    }

    private static let lastTabKey = "sidePaneTab"
    private static let persists = !ProcessInfo.processInfo.arguments.contains("-demo")
    private static var lastTab = persists ? UserDefaults.standard.string(forKey: lastTabKey).flatMap(Tab.init) : nil {
        didSet { if persists { UserDefaults.standard.set(lastTab?.rawValue, forKey: lastTabKey) } }
    }

    let place: Place
    let transition = DrawerTransition(side: .right)
    var openChat: ((String) -> Void)?
    private(set) var selected: Tab
    private let app: AppModel
    private let source: SessionSource?
    private let tabs: [Tab]
    private var pages: [Tab: UIViewController] = [:]
    private lazy var strip = SidePaneTabs(tabs: tabs) { [weak self] in self?.show($0) }
    private let body = UIView()
    private let closePan = UIPanGestureRecognizer()

    private weak var shownIn: UINavigationController?

    /// What to present. The navigation controller owns the pane, so whoever keeps a pane keeps this.
    var nav: UINavigationController {
        if let shownIn { return shownIn }
        let nav = MainTabController.nav(self)
        nav.navigationBar.prefersLargeTitles = false
        nav.modalPresentationStyle = .custom
        nav.transitioningDelegate = transition
        shownIn = nav
        return nav
    }

    init(app: AppModel, place: Place, source: SessionSource?) {
        self.app = app
        self.place = place
        self.source = source
        tabs = source == nil ? [.git, .files] : Tab.allCases
        selected = Self.lastTab.flatMap { [tabs] in tabs.contains($0) ? $0 : nil } ?? tabs[0]
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        view.accessibilityIdentifier = "side-pane"
        let back = Glass.circleButton(symbol: "chevron.left", action: UIAction { [weak self] _ in self?.dismiss(animated: true) })
        back.accessibilityLabel = "Close"
        back.accessibilityIdentifier = "side-pane-close"
        strip.translatesAutoresizingMaskIntoConstraints = false
        body.translatesAutoresizingMaskIntoConstraints = false
        body.clipsToBounds = true
        let wash = PaneWash(frame: view.bounds)
        wash.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        for v in [wash, body, back, strip] as [UIView] { view.addSubview(v) }
        let guide = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            back.leadingAnchor.constraint(equalTo: guide.leadingAnchor, constant: 14),
            back.topAnchor.constraint(equalTo: guide.topAnchor),
            strip.centerYAnchor.constraint(equalTo: back.centerYAnchor),
            strip.leadingAnchor.constraint(equalTo: back.trailingAnchor, constant: 9),
            strip.trailingAnchor.constraint(equalTo: guide.trailingAnchor, constant: -14),
            strip.heightAnchor.constraint(equalToConstant: 40),
            body.topAnchor.constraint(equalTo: back.bottomAnchor),
            body.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            body.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            body.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
        closePan.addTarget(self, action: #selector(dragClosed(_:)))
        closePan.delegate = self
        closePan.maximumNumberOfTouches = 1
        view.addGestureRecognizer(closePan)
        mount(selected, from: 0)
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        navigationController?.setNavigationBarHidden(true, animated: animated)
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        if navigationController?.topViewController !== self { navigationController?.setNavigationBarHidden(false, animated: animated) }
    }

    func show(_ next: Tab) {
        guard tabs.contains(next) else { return }
        Self.lastTab = next
        guard next != selected else { return }
        let step: CGFloat = tabs.firstIndex(of: next)! > tabs.firstIndex(of: selected)! ? 1 : -1
        let old = pages[selected]
        selected = next
        guard isViewLoaded else { return }
        old?.willMove(toParent: nil)
        old?.view.removeFromSuperview()
        old?.removeFromParent()
        mount(next, from: step * 18)
    }

    private func mount(_ tab: Tab, from offset: CGFloat) {
        strip.select(tab, animated: view.window != nil)
        let page = page(tab)
        addChild(page)
        page.view.frame = body.bounds
        page.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        body.addSubview(page.view)
        page.didMove(toParent: self)
        guard view.window != nil, offset != 0 else { return }
        let reduce = UIAccessibility.isReduceMotionEnabled
        page.view.alpha = 0
        page.view.transform = reduce ? .identity : CGAffineTransform(translationX: offset, y: 0)
        UIViewPropertyAnimator(duration: reduce ? 0.12 : 0.2, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            page.view.alpha = 1
            page.view.transform = .identity
        }.startAnimation()
    }

    private func page(_ tab: Tab) -> UIViewController {
        if let page = pages[tab] { return page }
        let page = makePage(tab)
        pages[tab] = page
        return page
    }

    private func makePage(_ tab: Tab) -> UIViewController {
        switch (tab, place.chatId, source) {
        case let (.activity, chatId?, _):
            let hub = CompanionsViewController(app: app, chatId: chatId, inPane: true)
            hub.open = { [weak self] page in
                guard let terminal = page as? TerminalViewController else {
                    self?.navigationController?.pushViewController(page, animated: true)
                    return
                }
                self?.openTerminal(terminal.current)
            }
            hub.openSideChat = { [weak self] id in
                let open = self?.openChat
                self?.dismiss(animated: true) { open?(id) }
            }
            return hub
        case let (.run, _, source?):
            let actions = ProjectActionsViewController(source: source, inPane: true)
            actions.openTerminal = { [weak self] in self?.openTerminal(run: $0) }
            return actions
        case let (.terminal, chatId?, source?):
            return PaneTerminalViewController(app: app, chatId: chatId, source: source)
        case (.files, _, _):
            return FilesViewController(app: app, place: place)
        default:
            return GitViewController(app: app, deviceId: place.deviceId, projectId: place.projectId, place: place)
        }
    }

    /// Terminal on that output: a project action's run, or one of the agent's shells.
    func openTerminal(run id: String) {
        show(.terminal)
        (page(.terminal) as? PaneTerminalViewController)?.select(run: id)
    }

    /// Terminal on one of the person's own shells; `nil` opens a new one.
    private func openTerminal(_ shell: TerminalTab?) {
        show(.terminal)
        guard let terminals = page(.terminal) as? PaneTerminalViewController else { return }
        if let shell { terminals.select(shell: shell) } else { terminals.openShell() }
    }

    func activity() -> CompanionsViewController? { pages[.activity] as? CompanionsViewController }

    override func accessibilityPerformEscape() -> Bool {
        dismiss(animated: true)
        return true
    }

    func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
        guard g === closePan else { return true }
        guard navigationController?.topViewController === self, navigationController?.presentedViewController == nil else { return false }
        return PaneSwipe.mayBegin(closePan, in: view, toward: .right)
    }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer) -> Bool {
        g === closePan && other is UIPanGestureRecognizer && other.view is UIScrollView
    }

    @objc private func dragClosed(_ pan: UIPanGestureRecognizer) {
        let progress = min(max(pan.translation(in: view).x / max(view.bounds.width * 0.6, 1), 0), 1)
        switch pan.state {
        case .began, .changed:
            transition.drag(closing: progress)
        case .ended, .cancelled, .failed:
            let finish = pan.state == .ended && (progress > 0.4 || pan.velocity(in: view).x > 500)
            if finish { view.endEditing(true) }
            transition.endDrag(close: finish)
        default:
            break
        }
    }
}

final class SidePaneTabs: UIView {
    private let tabs: [SidePaneController.Tab]
    private let onSelect: (SidePaneController.Tab) -> Void
    private let thumb = UIView()
    private let row = UIView()
    private var buttons: [UIButton] = []
    private var selected = 0

    init(tabs: [SidePaneController.Tab], onSelect: @escaping (SidePaneController.Tab) -> Void) {
        self.tabs = tabs
        self.onSelect = onSelect
        super.init(frame: .zero)
        backgroundColor = Palette.controlFill
        layer.cornerRadius = 20
        accessibilityIdentifier = "side-pane-tabs"
        thumb.backgroundColor = Palette.text
        thumb.layer.cornerRadius = 17
        thumb.isUserInteractionEnabled = false
        addSubview(thumb)
        row.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(row)
        for tab in tabs {
            let button = UIButton(type: .custom)
            button.setTitle(tab.title, for: .normal)
            button.accessibilityIdentifier = "side-pane-tab-\(tab.rawValue)"
            button.addAction(UIAction { [weak self] _ in
                guard let self, self.tabs[self.selected] != tab else { return }
                UISelectionFeedbackGenerator().selectionChanged()
                self.onSelect(tab)
            }, for: .touchUpInside)
            buttons.append(button)
            row.addSubview(button)
        }
        paint()
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (self: SidePaneTabs, _) in self.setNeedsLayout() }
    }

    required init?(coder: NSCoder) { fatalError() }

    func select(_ tab: SidePaneController.Tab, animated: Bool) {
        guard let i = tabs.firstIndex(of: tab) else { return }
        selected = i
        guard animated else {
            paint()
            return setNeedsLayout()
        }
        UIView.transition(with: row, duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.2, options: [.transitionCrossDissolve, .allowUserInteraction]) { self.paint() }
        guard !UIAccessibility.isReduceMotionEnabled else { return setNeedsLayout() }
        UIViewPropertyAnimator(duration: 0.26, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) { self.placeThumb() }.startAnimation()
    }

    private func paint() {
        for (i, button) in buttons.enumerated() {
            let on = i == selected
            button.titleLabel?.font = Fonts.ui(on ? .sansSemibold : .sansMedium, size)
            button.setTitleColor(on ? Palette.background : Palette.secondary, for: .normal)
            button.accessibilityTraits = on ? [.button, .selected] : .button
        }
    }

    private var size: CGFloat = 14

    private func widths(at size: CGFloat) -> [CGFloat] {
        let font = Fonts.ui(.sansSemibold, size)
        return tabs.map { ceil(($0.title as NSString).size(withAttributes: [.font: font]).width) }
    }

    private func placeThumb() {
        guard buttons.indices.contains(selected) else { return }
        let slot = buttons[selected].frame
        thumb.frame = CGRect(x: slot.minX, y: 3, width: slot.width, height: bounds.height - 6)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        row.frame = bounds
        let room = bounds.width - 6
        guard room > 0 else { return }
        var fit = max(14, TypeScale.size(14))
        while fit > 10, widths(at: fit).reduce(0, +) + CGFloat(tabs.count) * 12 > room { fit -= 0.5 }
        if fit != size {
            size = fit
            paint()
        }
        let natural = widths(at: size)
        let spare = (room - natural.reduce(0, +)) / CGFloat(tabs.count)
        var x: CGFloat = 3
        for (button, width) in zip(buttons, natural) {
            button.frame = CGRect(x: x, y: 0, width: width + spare, height: bounds.height)
            x += width + spare
        }
        placeThumb()
    }
}
