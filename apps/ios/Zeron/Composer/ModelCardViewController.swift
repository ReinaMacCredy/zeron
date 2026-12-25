import UIKit

enum ModelStars {
    private static let key = "starredModels"

    static var all: Set<String> { Set(UserDefaults.standard.stringArray(forKey: key) ?? []) }

    static func toggle(_ id: String) {
        var stars = all
        if stars.remove(id) == nil { stars.insert(id) }
        UserDefaults.standard.set(stars.sorted(), forKey: key)
    }
}

final class ModelMenuRelay: ModelMenuListener, @unchecked Sendable {
    private let changed: () -> Void

    init(_ changed: @escaping () -> Void) { self.changed = changed }

    func onChange() {
        DispatchQueue.main.async { self.changed() }
    }
}

final class ModelCardViewController: ComposerCard, UITextFieldDelegate, UITableViewDataSource, UITableViewDelegate {
    struct Access: Equatable {
        var title: String
        var short: String
        var warning: Bool
    }

    struct State: Equatable {
        var harness = "claude-code"
        var instance: String?
        var modelId: String?
        var model = ""
        var efforts: [String] = []
        var effort: String?
        var fast: Bool?
        var access: Access?
        var extend: ContextExtend?
        var profiles: [ProfileRow] = []
    }

    struct Profiles {
        var apply: (String) -> Void
        var save: (String) -> Void
        var detach: () -> Void
    }

    struct Row {
        enum Action {
            case pick(() -> Void)
            case retry(() -> Void)
            case menu(UIMenu)
            case none
        }

        var id: String
        var agent: String?
        var title: String
        var detail: String?
        var image: UIImage?
        var current = false
        var group = ""
        var action: Action

        var star: String? { agent.map { "\($0)|\(id)" } }
    }

    struct Group {
        var title: String
        var harness: String
        var instance: String?
        var loading = false
        var rows: [Row]
    }

    static func groups(of menu: ModelMenu, pick: @escaping (ModelMenuGroup, ModelInfo) -> Void) -> [Group] {
        menu.groups().map { group in
            let harness = group.provider.harness
            let title = group.account ?? vendor(harness)
            let rows: [Row]
            if group.loading {
                rows = [.init(id: "loading", title: loadingText, action: .none)]
            } else if let error = group.error {
                rows = [
                    .init(id: "failed", title: title, detail: error, image: UIImage(systemName: "exclamationmark.triangle"), action: .none),
                    .init(id: "retry", title: profileMenuLabels().retry, image: UIImage(systemName: "arrow.clockwise"), action: .retry { menu.retry(provider: group.provider) }),
                ]
            } else {
                rows = group.models.map { m in
                    .init(id: m.id, agent: harness, title: m.label, detail: m.description, action: .pick { pick(group, m) })
                }
            }
            return Group(title: title, harness: harness, instance: group.provider.instanceId, loading: group.loading, rows: rows)
        }
    }

    private static let loadingText = "Loading models…"

    static func vendor(_ harness: String) -> String {
        harness == "claude-code" ? "Claude" : HarnessNames.label(harness)
    }

    private enum Filter: Equatable {
        case starred
        case all
        case harness(String)
        case profiles
    }

    private enum Item {
        case head(String)
        case row(Row)
        case message(String)

        var key: String {
            switch self {
            case let .head(text), let .message(text): text
            case let .row(row): "\(row.group)|\(row.id)"
            }
        }
    }

    private let state: () -> State
    private let setEffort: (String) -> Void
    private let toggleFast: () -> Void
    private let setExtend: (Int) -> Void
    private let accessMenu: () -> UIMenu?
    private let profiles: Profiles?
    private let quota: ModelQuota?
    private let groups: () -> [Group]

    private var shown = State()
    private var listing: [Group] = []
    private var filter = Filter.all
    private var items: [Item] = []

    private let titleLabel = UILabel()
    private let quotaLine = QuotaLine()
    private lazy var back = Glass.circleButton(symbol: "chevron.left", size: 40, pointSize: 15, action: UIAction { [weak self] _ in self?.showAccounts(false) })
    /// Everything under the title, which slides aside for the accounts.
    private let models = UIView()
    private let accounts = AccountsPage()
    private var onAccounts = false
    private let search = UITextField()
    private let tabs = FadingScrollView()
    private let tabRow = UIStackView()
    private var chips: [(filter: Filter, button: PillButton)] = []
    private let table = UITableView(frame: .zero, style: .plain)
    private let foot = UIView()
    private let fold = UIView()
    private let effortLabel = UILabel()
    private let slider = StopSlider()
    private let extendSlot = UIView()
    private let extendButton = PillButton()
    private let fastButton = PillButton()
    private let accessButton = PillButton()
    private var foldHeight: NSLayoutConstraint!
    private var foldGap: NSLayoutConstraint!
    private var extendGone: NSLayoutConstraint!

    private static let surface = Palette.dynamic(0xFAFAFC, 0x1B1B1E)
    private static let selectedFill = Palette.dynamic(0x27272C, 0xE8E8EA, alpha: 0.13)
    private static let foldOpen: (height: CGFloat, gap: CGFloat) = (83, 1)
    private static let foldShut: (height: CGFloat, gap: CGFloat) = (0, 9)

    init(state: @escaping () -> State, setEffort: @escaping (String) -> Void, toggleFast: @escaping () -> Void, setExtend: @escaping (Int) -> Void = { _ in }, accessMenu: @escaping () -> UIMenu?, profiles: Profiles? = nil, quota: (app: AppModel, place: () -> ModelQuota.Place?)? = nil, groups: @escaping () -> [Group]) {
        self.state = state
        self.setEffort = setEffort
        self.toggleFast = toggleFast
        self.setExtend = setExtend
        self.accessMenu = accessMenu
        self.profiles = profiles
        self.quota = quota.map { ModelQuota(app: $0.app, place: $0.place) }
        self.groups = groups
        super.init()
    }

    override var sheetHeight: CGFloat? { 690 }
    private lazy var clearsKeyboard = table.bottomAnchor.constraint(lessThanOrEqualTo: view.keyboardLayoutGuide.topAnchor)
    private lazy var held = table.heightAnchor.constraint(equalToConstant: 0)

    override func viewDidLoad() {
        super.viewDidLoad()
        view.accessibilityIdentifier = "model-card"
        view.backgroundColor = Self.surface
        buildHead()
        buildFoot()
        buildList()
        buildAccounts()
        shown = state()
        render(from: nil)
        load()
        quota?.onChange = { [weak self] in self?.renderQuota() }
        quota?.refresh()
    }

    override func viewWillLayoutSubviews() {
        super.viewWillLayoutSubviews()
        let inset: CGFloat = view.safeAreaLayoutGuide.layoutFrame.width < 370 ? 10 : 13
        for button in [extendButton, fastButton, accessButton] { button.inset = inset }
    }

    func reload() {
        guard isViewLoaded else { return }
        let old = shown
        let next = state()
        guard next != old else { return }
        shown = next
        render(from: old)
        quota?.refresh()
        load()
    }

    func modelsChanged() {
        if isViewLoaded { load() }
    }

    // MARK: Head

    private func buildHead() {
        let grab = UIView()
        grab.backgroundColor = Palette.tertiary.withAlphaComponent(0.6)
        grab.layer.cornerRadius = 2.5

        titleLabel.font = Fonts.ui(.sansSemibold, TypeScale.size(17))
        titleLabel.textColor = Palette.text
        titleLabel.textAlignment = .center
        titleLabel.lineBreakMode = .byTruncatingTail
        titleLabel.accessibilityTraits = .header
        titleLabel.accessibilityIdentifier = "model-title"
        let close = Glass.circleButton(symbol: "xmark", size: 40, pointSize: 15, action: UIAction { [weak self] _ in self?.close() })
        close.accessibilityLabel = "Close"
        close.accessibilityIdentifier = "model-close"

        let title = UIStackView(arrangedSubviews: [titleLabel, quotaLine])
        title.axis = .vertical
        back.accessibilityLabel = "Back"
        back.accessibilityIdentifier = "model-back"
        back.alpha = 0
        back.isHidden = true

        let field = UIView()
        field.backgroundColor = Palette.controlFill
        field.layer.cornerRadius = 21
        let glass = UIImageView(image: UIImage(systemName: "magnifyingglass", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .medium)))
        glass.tintColor = Palette.tertiary
        glass.contentMode = .center
        search.font = Fonts.ui(.sans, TypeScale.size(15.5))
        search.textColor = Palette.text
        search.tintColor = Palette.accent
        search.attributedPlaceholder = NSAttributedString(string: "Search models", attributes: [.foregroundColor: Palette.tertiary])
        search.clearButtonMode = .whileEditing
        search.returnKeyType = .done
        search.autocorrectionType = .no
        search.autocapitalizationType = .none
        search.delegate = self
        search.accessibilityIdentifier = "models-search"
        search.accessibilityLabel = "Search models"
        search.addAction(UIAction { [weak self] _ in
            self?.relist()
            self?.table.contentOffset = .zero
        }, for: .editingChanged)

        tabs.showsHorizontalScrollIndicator = false
        tabs.alwaysBounceHorizontal = false
        tabs.fadeWidth = 34
        tabs.contentInsetAdjustmentBehavior = .never
        tabRow.spacing = 4
        tabRow.alignment = .center

        for v in [glass, search] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            field.addSubview(v)
        }
        tabRow.translatesAutoresizingMaskIntoConstraints = false
        tabs.addSubview(tabRow)
        for v in [field, tabs] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            models.addSubview(v)
        }
        for v in [models, grab, title, back, close] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(v)
        }
        let side = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            models.topAnchor.constraint(equalTo: view.topAnchor),
            models.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            models.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            models.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            grab.topAnchor.constraint(equalTo: view.topAnchor, constant: 8),
            grab.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            grab.widthAnchor.constraint(equalToConstant: 46),
            grab.heightAnchor.constraint(equalToConstant: 5),
            close.centerYAnchor.constraint(equalTo: view.topAnchor, constant: 40),
            close.trailingAnchor.constraint(equalTo: side.trailingAnchor, constant: -14),
            back.centerYAnchor.constraint(equalTo: close.centerYAnchor),
            back.leadingAnchor.constraint(equalTo: side.leadingAnchor, constant: 14),
            title.centerYAnchor.constraint(equalTo: close.centerYAnchor),
            title.leadingAnchor.constraint(equalTo: side.leadingAnchor, constant: 66),
            title.trailingAnchor.constraint(equalTo: side.trailingAnchor, constant: -66),
            field.topAnchor.constraint(equalTo: view.topAnchor, constant: 69),
            field.leadingAnchor.constraint(equalTo: side.leadingAnchor, constant: 16),
            field.trailingAnchor.constraint(equalTo: side.trailingAnchor, constant: -16),
            field.heightAnchor.constraint(equalToConstant: 42),
            glass.leadingAnchor.constraint(equalTo: field.leadingAnchor, constant: 14),
            glass.centerYAnchor.constraint(equalTo: field.centerYAnchor),
            glass.widthAnchor.constraint(equalToConstant: 18),
            search.leadingAnchor.constraint(equalTo: glass.trailingAnchor, constant: 9),
            search.trailingAnchor.constraint(equalTo: field.trailingAnchor, constant: -10),
            search.topAnchor.constraint(equalTo: field.topAnchor),
            search.bottomAnchor.constraint(equalTo: field.bottomAnchor),
            tabs.topAnchor.constraint(equalTo: field.bottomAnchor, constant: 6),
            tabs.leadingAnchor.constraint(equalTo: side.leadingAnchor),
            tabs.trailingAnchor.constraint(equalTo: side.trailingAnchor),
            tabs.heightAnchor.constraint(equalToConstant: 44),
            tabRow.topAnchor.constraint(equalTo: tabs.contentLayoutGuide.topAnchor),
            tabRow.bottomAnchor.constraint(equalTo: tabs.contentLayoutGuide.bottomAnchor),
            tabRow.leadingAnchor.constraint(equalTo: tabs.contentLayoutGuide.leadingAnchor, constant: 16),
            tabRow.trailingAnchor.constraint(equalTo: tabs.contentLayoutGuide.trailingAnchor, constant: -16),
            tabRow.heightAnchor.constraint(equalTo: tabs.frameLayoutGuide.heightAnchor),
        ])
    }

    private func syncTabs() {
        var wanted: [Filter] = [.starred, .all]
        for group in listing where !group.rows.isEmpty && !wanted.contains(.harness(group.harness)) { wanted.append(.harness(group.harness)) }
        if profiles != nil, !shown.profiles.isEmpty { wanted.append(.profiles) }
        if !wanted.contains(filter) { filter = .all }
        if wanted != chips.map(\.filter) {
            chips.forEach { $0.button.removeFromSuperview() }
            chips = wanted.map { f in
                let button = PillButton()
                button.addAction(UIAction { [weak self] _ in self?.show(f) }, for: .touchUpInside)
                button.accessibilityIdentifier = switch f {
                case .starred: "models-filter-starred"
                case .all: "models-filter-all"
                case let .harness(h): "models-filter-\(h)"
                case .profiles: "models-filter-profiles"
                }
                tabRow.addArrangedSubview(button)
                return (f, button)
            }
        }
        for (f, button) in chips { style(button, f) }
    }

    private func style(_ button: PillButton, _ f: Filter) {
        let on = f == filter
        let (image, label): (UIImage?, String) = switch f {
        case .starred: (Self.symbol("star", 11.5), "Starred")
        case .all: (nil, "All")
        case let .harness(h): (BrandMarks.image(for: h, side: 16), Self.vendor(h))
        case .profiles: (Self.symbol("person", 14), profileMenuLabels().title)
        }
        button.show(image: image, title: f == .starred ? nil : label, face: on ? .sansSemibold : .sansMedium, size: 14.5, ink: on ? Palette.text : Palette.secondary, fill: on ? Self.selectedFill : .clear)
        button.accessibilityLabel = label
        button.accessibilityTraits = on ? [.button, .selected] : .button
    }

    private func show(_ f: Filter) {
        guard f != filter else { return }
        UISelectionFeedbackGenerator().selectionChanged()
        filter = f
        UIView.transition(with: tabRow, duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.16, options: [.transitionCrossDissolve, .allowUserInteraction]) {
            self.relist()
        }
        table.contentOffset = .zero
        view.layoutIfNeeded()
        if let button = chips.first(where: { $0.filter == f })?.button {
            tabs.scrollRectToVisible(button.convert(button.bounds, to: tabs).insetBy(dx: -40, dy: 0), animated: !UIAccessibility.isReduceMotionEnabled)
        }
    }

    // MARK: Accounts

    private func buildAccounts() {
        accounts.isHidden = true
        accounts.alpha = 0
        accounts.onPick = { [weak self] in self?.use($0) }
        accounts.onManage = { [weak self] in
            guard let page = self?.quota?.managePage() else { return }
            self?.present(over: page)
        }
        quotaLine.addAction(UIAction { [weak self] _ in self?.openQuota() }, for: .touchUpInside)
        accounts.translatesAutoresizingMaskIntoConstraints = false
        view.insertSubview(accounts, aboveSubview: models)
        NSLayoutConstraint.activate([
            accounts.topAnchor.constraint(equalTo: view.topAnchor, constant: 65),
            accounts.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            accounts.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            accounts.trailingAnchor.constraint(equalTo: view.trailingAnchor),
        ])
    }

    private func renderQuota() {
        let now = quota?.shown(harness: shown.harness, model: shown.modelId ?? "")
        quotaLine.isHidden = now == nil
        guard let now else {
            titleLabel.text = shown.model
            return showAccounts(false)
        }
        accounts.show(now)
        if onAccounts {
            titleLabel.text = "\(now.provider) accounts"
            return quotaLine.show(.place("on \(now.place)"))
        }
        titleLabel.text = shown.model
        let offline = now.offline ? "\(now.place) is offline" : nil
        let line: QuotaLine.Content = switch now.accounts {
        case .ready where !now.needsSignIn: .account(plan: now.current?.plan ?? "No account in use", limit: now.current?.tightest, offline: offline)
        case _ where now.offline: .place("\(now.place) is offline")
        case .loading: .loading
        case .failed: .ask("Couldn't load limits, try again")
        case .ready: .ask("Sign in to \(now.provider)")
        }
        quotaLine.show(line)
    }

    private func openQuota() {
        guard let quota, let now = quota.shown(harness: shown.harness, model: shown.modelId ?? "") else { return }
        switch now.accounts {
        case .loading: break
        case .failed: quota.refresh(again: true)
        case .ready where !now.needsSignIn: showAccounts(true)
        case .ready: quota.signInPage(harness: shown.harness).map(present(over:))
        }
    }

    private func showAccounts(_ on: Bool) {
        guard on != onAccounts else { return }
        onAccounts = on
        view.endEditing(true)
        let still = UIAccessibility.isReduceMotionEnabled
        let away = CGAffineTransform(translationX: still ? 0 : view.bounds.width, y: 0)
        let aside = CGAffineTransform(translationX: still ? 0 : view.bounds.width * -0.3, y: 0)
        if accounts.isHidden { accounts.transform = away }
        if models.isHidden { models.transform = aside }
        for v in [models, accounts, back] { v.isHidden = false }
        UIViewPropertyAnimator(duration: 0.3, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            self.models.transform = on ? aside : .identity
            self.accounts.transform = on ? .identity : away
        }.startAnimation()
        UIView.transition(with: titleLabel, duration: still ? 0.12 : 0.2, options: [.transitionCrossDissolve, .allowUserInteraction]) { self.renderQuota() }
        UIView.animate(withDuration: still ? 0.12 : 0.2, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) {
            self.models.alpha = on ? 0 : 1
            self.accounts.alpha = on ? 1 : 0
            self.back.alpha = on ? 1 : 0
        } completion: { _ in
            guard self.onAccounts == on else { return }
            self.models.isHidden = on
            self.accounts.isHidden = !on
            self.back.isHidden = !on
            UIAccessibility.post(notification: .screenChanged, argument: self.titleLabel)
        }
    }

    override func accessibilityPerformEscape() -> Bool {
        guard onAccounts else { return super.accessibilityPerformEscape() }
        showAccounts(false)
        return true
    }

    private func use(_ account: ModelQuota.Account) {
        let harness = shown.harness
        Task { @MainActor [weak self] in
            do {
                try await self?.quota?.activate(account, harness: harness)
                UISelectionFeedbackGenerator().selectionChanged()
            } catch {
                let alert = UIAlertController(title: "Couldn't switch the account", message: CloudStore.message(error), preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: "OK", style: .default))
                self?.present(alert, animated: true)
            }
        }
    }

    /// A settings page on top of the sheet, which asks for the accounts again when it goes.
    private func present(over page: UIViewController) {
        page.navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak page] _ in page?.dismiss(animated: true) })
        let nav = OverSheet(rootViewController: page)
        nav.onGone = { [weak self] in self?.quota?.refresh(again: true) }
        present(nav, animated: true)
    }

    // MARK: Foot

    private func buildFoot() {
        let rule = UIView()
        rule.backgroundColor = Palette.color(.tableBorder)

        effortLabel.font = Fonts.ui(.sansSemibold, 19)
        effortLabel.textColor = Palette.text
        let word = UILabel()
        word.text = "effort"
        word.font = Fonts.ui(.sans, 14)
        word.textColor = Palette.secondary
        let line = UIStackView(arrangedSubviews: [effortLabel, word])
        line.spacing = 8
        line.alignment = .center
        line.isAccessibilityElement = false
        line.accessibilityElementsHidden = true
        slider.rail = Self.selectedFill
        slider.accessibilityIdentifier = "model-effort"
        slider.accessibilityLabel = "Effort"
        slider.onChange = { [weak self] i in
            guard let self, self.shown.efforts.indices.contains(i) else { return }
            self.setEffort(self.shown.efforts[i])
        }
        fold.clipsToBounds = true

        extendSlot.clipsToBounds = true
        extendButton.accessibilityIdentifier = "model-extend"
        extendButton.showsMenuAsPrimaryAction = true
        extendSlot.addSubview(extendButton)
        fastButton.accessibilityIdentifier = "model-fast"
        fastButton.accessibilityLabel = "Fast mode"
        fastButton.addAction(UIAction { [weak self] _ in
            UISelectionFeedbackGenerator().selectionChanged()
            self?.toggleFast()
        }, for: .touchUpInside)
        accessButton.accessibilityIdentifier = "model-access"
        accessButton.showsMenuAsPrimaryAction = true
        let gap = UIView()
        gap.setContentHuggingPriority(.init(1), for: .horizontal)
        let controls = UIStackView(arrangedSubviews: [extendSlot, gap, fastButton, accessButton])
        controls.alignment = .center
        controls.spacing = 7
        controls.setCustomSpacing(0, after: gap)

        for v in [line, slider] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            fold.addSubview(v)
        }
        for v in [rule, fold, controls] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            foot.addSubview(v)
        }
        extendButton.translatesAutoresizingMaskIntoConstraints = false
        foot.translatesAutoresizingMaskIntoConstraints = false
        // The menu buttons' arrows would grow with the text size while the 36 pt controls stay.
        foot.maximumContentSizeCategory = .large
        models.addSubview(foot)

        foldHeight = fold.heightAnchor.constraint(equalToConstant: Self.foldOpen.height)
        foldGap = controls.topAnchor.constraint(equalTo: fold.bottomAnchor, constant: Self.foldOpen.gap)
        extendGone = extendSlot.widthAnchor.constraint(equalToConstant: 0)
        let extendFits = extendSlot.trailingAnchor.constraint(equalTo: extendButton.trailingAnchor)
        extendFits.priority = .defaultHigh
        let side = foot.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            foot.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            foot.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            foot.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            rule.topAnchor.constraint(equalTo: foot.topAnchor),
            rule.leadingAnchor.constraint(equalTo: foot.leadingAnchor),
            rule.trailingAnchor.constraint(equalTo: foot.trailingAnchor),
            rule.heightAnchor.constraint(equalToConstant: 0.75),
            fold.topAnchor.constraint(equalTo: foot.topAnchor, constant: 12),
            fold.leadingAnchor.constraint(equalTo: side.leadingAnchor),
            fold.trailingAnchor.constraint(equalTo: side.trailingAnchor),
            foldHeight,
            line.topAnchor.constraint(equalTo: fold.topAnchor),
            line.leadingAnchor.constraint(equalTo: fold.leadingAnchor, constant: 18),
            line.heightAnchor.constraint(equalToConstant: 30),
            slider.topAnchor.constraint(equalTo: line.bottomAnchor, constant: 9),
            slider.leadingAnchor.constraint(equalTo: fold.leadingAnchor, constant: 18),
            slider.trailingAnchor.constraint(equalTo: fold.trailingAnchor, constant: -18),
            foldGap,
            controls.leadingAnchor.constraint(equalTo: side.leadingAnchor, constant: 18),
            controls.trailingAnchor.constraint(equalTo: side.trailingAnchor, constant: -18),
            controls.heightAnchor.constraint(equalToConstant: 44),
            controls.bottomAnchor.constraint(equalTo: foot.bottomAnchor, constant: -16),
            extendSlot.heightAnchor.constraint(equalToConstant: 44),
            extendButton.leadingAnchor.constraint(equalTo: extendSlot.leadingAnchor),
            extendButton.centerYAnchor.constraint(equalTo: extendSlot.centerYAnchor),
            extendFits,
        ])
    }

    private func render(from old: State?) {
        let s = shown
        renderQuota()

        if !s.efforts.isEmpty {
            let effort = s.effort.map { reasoningLabel(level: $0) }
            if effortLabel.text != effort {
                effortLabel.text = effort
                if old != nil { swapEffort() }
            }
            slider.names = s.efforts.map { reasoningLabel(level: $0) }
            slider.configure(count: s.efforts.count, current: s.effort.flatMap { s.efforts.firstIndex(of: $0) })
        }
        if let extend = s.extend { showExtend(extend) }
        fastButton.isHidden = s.fast == nil
        let fast = s.fast == true
        fastButton.show(image: Self.symbol(fast ? "bolt.fill" : "bolt", 13), title: "Fast", ink: fast ? Palette.accent : Palette.text, fill: fast ? Palette.accentSoft : Palette.controlFill)
        fastButton.accessibilityValue = fast ? "On" : "Off"
        accessButton.isHidden = s.access == nil
        if let access = s.access {
            accessButton.show(image: Self.symbol("shield", 13), title: access.short, ink: access.warning ? Palette.warning : Palette.text, fill: Palette.controlFill, menu: true)
            accessButton.accessibilityLabel = "Access: \(access.title)"
        }
        accessButton.menu = accessMenu()

        let resize = {
            let open = s.efforts.isEmpty ? Self.foldShut : Self.foldOpen
            self.foldHeight.constant = open.height
            self.foldGap.constant = open.gap
            self.extendGone.isActive = s.extend == nil
        }
        let fade = {
            self.fold.alpha = s.efforts.isEmpty ? 0 : 1
            self.extendSlot.alpha = s.extend == nil ? 0 : 1
        }
        slider.accessibilityElementsHidden = s.efforts.isEmpty
        guard let old, view.window != nil else {
            resize()
            return fade()
        }
        guard old.efforts.isEmpty != s.efforts.isEmpty || (old.extend == nil) != (s.extend == nil) else { return }
        if UIAccessibility.isReduceMotionEnabled {
            return UIView.transition(with: view, duration: 0.12, options: [.transitionCrossDissolve, .allowUserInteraction], animations: {
                UIView.performWithoutAnimation {
                    resize()
                    fade()
                    self.view.layoutIfNeeded()
                }
            })
        }
        view.layoutIfNeeded()
        resize()
        UIViewPropertyAnimator(duration: 0.28, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            self.view.layoutIfNeeded()
        }.startAnimation()
        UIView.animate(withDuration: 0.2, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction], animations: fade)
    }

    private func swapEffort() {
        effortLabel.alpha = 0
        if UIAccessibility.isReduceMotionEnabled {
            return UIView.animate(withDuration: 0.12) { self.effortLabel.alpha = 1 }
        }
        effortLabel.transform = CGAffineTransform(translationX: 0, y: 5)
        UIViewPropertyAnimator(duration: 0.2, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            self.effortLabel.alpha = 1
            self.effortLabel.transform = .identity
        }.startAnimation()
    }

    private func showExtend(_ extend: ContextExtend) {
        let names = ["Off"] + extend.levels
        let on = extend.level > 0
        let value = names.indices.contains(extend.level) ? names[extend.level] : names[0]
        extendButton.show(image: Self.symbol("arrow.left.and.right", 12), title: "Extend", value: value, ink: on ? Palette.accent : Palette.text, fill: on ? Palette.accentSoft : Palette.controlFill, menu: true)
        extendButton.accessibilityLabel = "Agent may extend to"
        extendButton.accessibilityValue = value
        let children: [UIMenuElement] = extend.levels.isEmpty
            ? [UIAction(title: "At the largest size", attributes: .disabled) { _ in }]
            : names.enumerated().map { i, name in
                let note = i == 0 ? "Stays at its own size, then compacts" : i == names.count - 1 ? "The whole window" : nil
                return UIAction(title: name, subtitle: note, state: i == extend.level ? .on : .off) { [weak self] _ in self?.setExtend(i) }
            }
        extendButton.menu = UIMenu(title: "Agent may extend to", children: children)
    }

    private static func symbol(_ name: String, _ size: CGFloat) -> UIImage? {
        UIImage(systemName: name, withConfiguration: UIImage.SymbolConfiguration(pointSize: size, weight: .medium))
    }

    // MARK: List

    private func buildList() {
        table.backgroundColor = .clear
        table.separatorStyle = .none
        table.showsVerticalScrollIndicator = false
        table.dataSource = self
        table.delegate = self
        table.allowsSelection = false
        table.sectionHeaderTopPadding = 0
        table.contentInsetAdjustmentBehavior = .never
        table.accessibilityIdentifier = "models-list"
        table.register(RowCell.self, forCellReuseIdentifier: "row")
        table.register(TextCell.self, forCellReuseIdentifier: "text")
        table.translatesAutoresizingMaskIntoConstraints = false
        models.insertSubview(table, at: 0)
        view.keyboardLayoutGuide.usesBottomSafeArea = false
        let rest = table.bottomAnchor.constraint(equalTo: foot.topAnchor)
        rest.priority = .defaultHigh
        NSLayoutConstraint.activate([
            table.topAnchor.constraint(equalTo: tabs.bottomAnchor, constant: 4),
            table.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            table.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            rest,
        ])
    }

    // (Only for its own search: the composer's keyboard comes back under the sheet as that starts to leave.)
    func textFieldDidBeginEditing(_ textField: UITextField) { clearsKeyboard.isActive = true }

    func textFieldDidEndEditing(_ textField: UITextField) { clearsKeyboard.isActive = false }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        held.isActive = false
        clearsKeyboard.isActive = search.isFirstResponder
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        // (The guide runs up the sheet as it leaves the screen, and the sheet grows with the keyboard: the list keeps its size.)
        clearsKeyboard.isActive = false
        held.constant = table.bounds.height
        held.isActive = true
    }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        search.resignFirstResponder()
        return false
    }

    private func load() {
        listing = groups()
        relist()
    }

    private func relist() {
        syncTabs()
        let top = table.contentOffset.y
        let anchor = top > 0 ? table.indexPathsForVisibleRows?.first : nil
        let held = anchor.map { (key: items[$0.row].key, at: table.rectForRow(at: $0).minY) }
        items = listed()
        table.reloadData()
        guard let held, let row = items.firstIndex(where: { $0.key == held.key }) else { return }
        table.layoutIfNeeded()
        let end = max(0, table.contentSize.height + table.adjustedContentInset.bottom - table.bounds.height)
        table.contentOffset.y = min(end, top + table.rectForRow(at: IndexPath(row: row, section: 0)).minY - held.at)
    }

    private func listed() -> [Item] {
        let query = (search.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        func matches(_ texts: [String?]) -> Bool {
            query.isEmpty || texts.contains { $0?.localizedCaseInsensitiveContains(query) == true }
        }
        let none = Item.message("No models match “\(query)”")
        if filter == .profiles {
            let rows = profileRows().filter { matches([$0.title, $0.detail]) }
            return rows.isEmpty ? [.message("No profiles match “\(query)”")] : rows.map { .row($0) }
        }
        let stars = ModelStars.all
        let wanted = listing.filter { group in
            if case let .harness(h) = filter { group.harness == h } else { true }
        }
        let kept: [Group] = wanted.compactMap { group in
            var out = group
            out.rows = group.rows.filter { row in
                if filter == .starred, row.star.map(stars.contains) != true { return false }
                return matches([row.title, row.detail, group.title, Self.vendor(group.harness)])
            }
            for i in out.rows.indices {
                out.rows[i].group = "\(group.harness)|\(group.instance ?? "")"
                out.rows[i].current = out.rows[i].agent != nil && group.harness == shown.harness && group.instance == shown.instance && out.rows[i].id == shown.modelId
            }
            return out.rows.isEmpty ? nil : out
        }
        if kept.allSatisfy(\.loading), wanted.contains(where: \.loading) { return [.message(Self.loadingText)] }
        guard !kept.isEmpty else {
            return [filter == .starred && query.isEmpty ? .message("No starred models yet.\nTap a star to keep one here.") : query.isEmpty ? .message("No models found") : none]
        }
        let headed = filter == .all && query.isEmpty || Set(kept.map(\.harness)).count < kept.count
        return kept.flatMap { (headed ? [.head($0.title)] : []) + $0.rows.map { .row($0) } }
    }

    private func profileRows() -> [Row] {
        guard let profiles else { return [] }
        let labels = profileMenuLabels()
        let image = Self.symbol("person", 16)
        var out: [Row] = shown.profiles.map { p in
            guard p.active, let drift = p.drift else {
                return Row(id: "profile-\(p.id)", title: p.name, detail: p.line, image: image, current: p.active, action: .pick { profiles.apply(p.id) })
            }
            var actions = [UIAction(title: labels.revert, image: UIImage(systemName: "arrow.uturn.backward")) { _ in profiles.apply(p.id) }]
            if p.savable {
                actions.append(UIAction(title: labels.save, image: UIImage(systemName: "square.and.arrow.down")) { _ in profiles.save(p.id) })
            }
            return Row(id: "profile-\(p.id)", title: "\(p.name) · \(labels.edited)", detail: drift, image: image, current: true, action: .menu(UIMenu(children: actions)))
        }
        let none = !shown.profiles.contains(where: \.active)
        out.insert(Row(id: "profile-none", title: labels.none, detail: labels.noneNote, image: image, current: none, action: .pick {
            if !none { profiles.detach() }
        }), at: 0)
        return out
    }

    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { items.count }

    func tableView(_ tableView: UITableView, heightForRowAt indexPath: IndexPath) -> CGFloat {
        switch items[indexPath.row] {
        case .head: (35 * TypeScale.factor).rounded()
        case .row: (48 * TypeScale.factor).rounded()
        case .message: (120 * TypeScale.factor).rounded()
        }
    }

    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        switch items[indexPath.row] {
        case let .head(text), let .message(text):
            let cell = tableView.dequeueReusableCell(withIdentifier: "text", for: indexPath) as! TextCell
            if case .head = items[indexPath.row] { cell.show(head: text) } else { cell.show(message: text) }
            return cell
        case let .row(row):
            let cell = tableView.dequeueReusableCell(withIdentifier: "row", for: indexPath) as! RowCell
            cell.show(row, starred: row.star.map(ModelStars.all.contains) ?? false)
            cell.onTap = { [weak self] in
                switch row.action {
                case let .pick(pick):
                    UISelectionFeedbackGenerator().selectionChanged()
                    pick()
                case let .retry(retry): retry()
                case .menu, .none: break
                }
            }
            cell.onStar = { [weak self] in
                guard let key = row.star else { return }
                UISelectionFeedbackGenerator().selectionChanged()
                ModelStars.toggle(key)
                self?.relist()
            }
            return cell
        }
    }

    private final class TextCell: UITableViewCell {
        private let label = UILabel()
        private var insets: [NSLayoutConstraint] = []
        private var headed: NSLayoutConstraint!
        private var centered: NSLayoutConstraint!

        override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
            super.init(style: style, reuseIdentifier: reuseIdentifier)
            backgroundColor = .clear
            label.textColor = Palette.secondary
            label.numberOfLines = 0
            label.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(label)
            insets = [
                label.leadingAnchor.constraint(equalTo: contentView.leadingAnchor),
                contentView.trailingAnchor.constraint(equalTo: label.trailingAnchor),
            ]
            NSLayoutConstraint.activate(insets)
            headed = label.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -4)
            centered = label.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 38)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError() }

        func show(head text: String) {
            label.text = text
            label.font = Fonts.ui(.sansSemibold, TypeScale.size(13))
            label.textAlignment = .natural
            label.accessibilityTraits = .header
            insets.forEach { $0.constant = 20 }
            centered.isActive = false
            headed.isActive = true
        }

        func show(message text: String) {
            label.text = text
            label.font = Fonts.ui(.sans, TypeScale.size(15))
            label.textAlignment = .center
            label.accessibilityTraits = .staticText
            insets.forEach { $0.constant = 30 }
            headed.isActive = false
            centered.isActive = true
        }
    }

    private final class RowCell: UITableViewCell {
        var onTap: () -> Void = {}
        var onStar: () -> Void = {}
        private let button = PressButton()
        private let star = UIButton(type: .system)
        private let icon = UIImageView()
        private let title = UILabel()
        private let detail = UILabel()
        private let tick = UIImageView()
        private var end: NSLayoutConstraint!

        override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
            super.init(style: style, reuseIdentifier: reuseIdentifier)
            backgroundColor = .clear
            button.layer.cornerRadius = 16
            button.layer.cornerCurve = .continuous
            button.addAction(UIAction { [weak self] _ in self?.onTap() }, for: .touchUpInside)
            star.addAction(UIAction { [weak self] _ in self?.onStar() }, for: .touchUpInside)
            icon.contentMode = .center
            icon.tintColor = Palette.text
            title.lineBreakMode = .byTruncatingTail
            title.setContentCompressionResistancePriority(.defaultHigh, for: .horizontal)
            title.setContentHuggingPriority(.required, for: .horizontal)
            detail.textColor = Palette.tertiary
            detail.lineBreakMode = .byTruncatingTail
            detail.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            tick.image = UIImage(systemName: "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 14, weight: .semibold))
            tick.tintColor = Palette.accent
            tick.setContentHuggingPriority(.required, for: .horizontal)
            tick.setContentCompressionResistancePriority(.required, for: .horizontal)
            let line = UIStackView(arrangedSubviews: [icon, title, detail, tick])
            line.spacing = 13
            line.alignment = .center
            line.isUserInteractionEnabled = false
            line.translatesAutoresizingMaskIntoConstraints = false
            button.addSubview(line)
            for v in [button, star] {
                v.translatesAutoresizingMaskIntoConstraints = false
                contentView.addSubview(v)
            }
            end = button.trailingAnchor.constraint(equalTo: line.trailingAnchor)
            NSLayoutConstraint.activate([
                button.topAnchor.constraint(equalTo: contentView.topAnchor),
                button.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
                button.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 8),
                button.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -8),
                line.leadingAnchor.constraint(equalTo: button.leadingAnchor, constant: 12),
                line.centerYAnchor.constraint(equalTo: button.centerYAnchor),
                end,
                icon.widthAnchor.constraint(equalToConstant: 18),
                star.trailingAnchor.constraint(equalTo: button.trailingAnchor, constant: -4),
                star.centerYAnchor.constraint(equalTo: button.centerYAnchor),
                star.widthAnchor.constraint(equalToConstant: 40),
                star.heightAnchor.constraint(equalToConstant: 44),
            ])
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError() }

        func show(_ row: Row, starred: Bool) {
            icon.image = row.agent.flatMap { BrandMarks.image(for: $0, side: 18) } ?? row.image
            icon.tintColor = row.agent == nil ? Palette.secondary : Palette.text
            title.text = row.title
            title.font = Fonts.ui(row.current ? .sansSemibold : .sansMedium, TypeScale.size(16))
            detail.text = row.detail
            detail.font = Fonts.ui(.sans, TypeScale.size(13))
            tick.isHidden = !row.current
            end.constant = row.star == nil ? 16 : 57

            var dead = false
            var menu: UIMenu?
            switch row.action {
            case .none: dead = true
            case let .menu(m): menu = m
            case .pick, .retry: break
            }
            button.isEnabled = !dead
            title.textColor = dead ? Palette.tertiary : Palette.text
            button.menu = menu
            button.showsMenuAsPrimaryAction = menu != nil
            button.accessibilityIdentifier = "model-row-\(row.id)"
            button.accessibilityLabel = row.title
            button.accessibilityValue = row.detail
            button.accessibilityTraits = row.current ? [.button, .selected] : .button

            star.isHidden = row.star == nil
            star.setImage(UIImage(systemName: starred ? "star.fill" : "star", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12.5, weight: .regular)), for: .normal)
            star.tintColor = starred ? Palette.warning : Palette.tertiary
            star.accessibilityLabel = starred ? "Remove \(row.title) from favorites" : "Add \(row.title) to favorites"
            star.accessibilityIdentifier = "model-star-\(row.id)"
        }
    }
}

private final class OverSheet: UINavigationController {
    var onGone: (() -> Void)?

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if isBeingDismissed { onGone?() }
    }
}

private final class PressButton: UIButton {
    override var isHighlighted: Bool {
        didSet {
            UIView.animate(withDuration: 0.16, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) {
                self.backgroundColor = self.isHighlighted ? Palette.controlFill : .clear
            }
        }
    }
}

private final class PillButton: UIButton {
    var inset: CGFloat = 13 {
        didSet {
            guard inset != oldValue else { return }
            configuration?.contentInsets.leading = inset
            configuration?.contentInsets.trailing = inset
        }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        var c = UIButton.Configuration.filled()
        c.cornerStyle = .capsule
        c.imagePadding = 7
        c.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 13, bottom: 0, trailing: 13)
        c.titleLineBreakMode = .byClipping
        c.indicatorColorTransformer = UIConfigurationColorTransformer { _ in Palette.tertiary }
        configuration = c
        preferredMenuElementOrder = .fixed
        setContentHuggingPriority(.required, for: .horizontal)
        setContentCompressionResistancePriority(.required, for: .horizontal)
        widthAnchor.constraint(greaterThanOrEqualToConstant: 43).isActive = true
        heightAnchor.constraint(equalToConstant: 36).isActive = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    func show(image: UIImage?, title: String?, value: String? = nil, face: FaceRole = .sansMedium, size: CGFloat = 14, ink: UIColor, fill: UIColor, menu: Bool = false) {
        guard var c = configuration else { return }
        var text = title.map { AttributedString($0) }
        text?.foregroundColor = ink
        if let value {
            var gap = AttributedString(" ")
            gap.uiKit.kern = 3
            text?.append(gap)
            var tail = AttributedString(value)
            tail.foregroundColor = ink == Palette.text ? Palette.secondary : ink
            text?.append(tail)
        }
        text?.font = Fonts.ui(face, size)
        c.attributedTitle = text
        c.image = image
        c.baseForegroundColor = ink
        c.baseBackgroundColor = fill
        c.indicator = menu ? .popup : .none
        configuration = c
    }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.insetBy(dx: min(0, (bounds.width - 44) / 2), dy: min(0, (bounds.height - 44) / 2)).contains(point)
    }
}
