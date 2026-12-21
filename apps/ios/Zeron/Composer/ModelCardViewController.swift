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

final class ModelCardViewController: ComposerCard, UISearchTextFieldDelegate {
    struct Access: Equatable {
        var title: String
        var symbol: String
        var warning: Bool
    }

    struct State: Equatable {
        var harness = "claude-code"
        var model = ""
        var efforts: [String] = []
        var effort: String?
        var fast: Bool?
        var access: Access?
        var extend: ContextExtend?
    }

    struct Row {
        enum Action {
            case pick(() -> Void)
            case retry(@MainActor () async -> Void)
            case menu(UIMenu)
            case none
        }

        var id: String
        var agent: String?
        var title: String
        var detail: String?
        var image: UIImage?
        var current = false
        var action: Action

        var star: String? { agent.map { "\($0)|\(id)" } }
    }

    struct Group {
        var title: String?
        var rows: [Row]
    }

    static func profiles(_ rows: [ProfileRow], apply: @escaping (String) -> Void, save: @escaping (String) -> Void, detach: @escaping () -> Void) -> Group {
        let labels = profileMenuLabels()
        let image = UIImage(systemName: "person.crop.circle")
        var out: [Row] = rows.map { p in
            guard p.active, let drift = p.drift else {
                return Row(id: "profile-\(p.id)", title: p.name, detail: p.line, image: image, current: p.active, action: .pick { apply(p.id) })
            }
            var actions = [UIAction(title: labels.revert, image: UIImage(systemName: "arrow.uturn.backward")) { _ in apply(p.id) }]
            if p.savable {
                actions.append(UIAction(title: labels.save, image: UIImage(systemName: "square.and.arrow.down")) { _ in save(p.id) })
            }
            return Row(id: "profile-\(p.id)", title: "\(p.name) · \(labels.edited)", detail: drift, image: image, current: true, action: .menu(UIMenu(children: actions)))
        }
        let none = !rows.contains(where: \.active)
        out.append(Row(id: "profile-none", title: labels.none, detail: labels.noneNote, image: UIImage(systemName: "person.crop.circle.badge.xmark"), current: none, action: .pick {
            if !none { detach() }
        }))
        return Group(title: labels.title, rows: out)
    }

    private enum Filter: Equatable {
        case starred
        case agent(String)
    }

    private let state: () -> State
    private let setEffort: (String) -> Void
    private let toggleFast: () -> Void
    private let setExtend: (Int) -> Void
    private let accessMenu: () -> UIMenu?
    private let groups: @MainActor () async -> [Group]

    private var shown = State()
    private var loaded: [Group]?
    private var filter: Filter?
    private var onList = false

    private let panel = UIStackView()
    private let current = PressButton()
    private let effortLabel = UILabel()
    private let mark = UIImageView()
    private let modelLabel = UILabel()
    private let fastButton = UIButton(type: .system)
    private let slider = StopSlider()
    private let accessRow = UIStackView()
    private let accessButton = UIButton(type: .system)

    private let page = UIView()
    private let filters = UIStackView()
    private let search = UISearchTextField()
    private let scroll = UIScrollView()
    private let rows = UIStackView()

    init(state: @escaping () -> State, setEffort: @escaping (String) -> Void, toggleFast: @escaping () -> Void, setExtend: @escaping (Int) -> Void = { _ in }, accessMenu: @escaping () -> UIMenu?, groups: @escaping @MainActor () async -> [Group]) {
        self.state = state
        self.setEffort = setEffort
        self.toggleFast = toggleFast
        self.setExtend = setExtend
        self.accessMenu = accessMenu
        self.groups = groups
        super.init()
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.accessibilityIdentifier = "model-card"
        buildPanel()
        buildPage()
        page.isHidden = true
        shown = state()
        render()
    }

    override var fittingHeight: CGFloat {
        let width = contentWidth
        if !onList {
            return panel.systemLayoutSizeFitting(CGSize(width: width, height: 0), withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel).height
        }
        let list = rows.systemLayoutSizeFitting(CGSize(width: width, height: 0), withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel).height
        return 50 + 48 + list
    }

    func reload() {
        guard isViewLoaded else { return }
        let next = state()
        guard next != shown else { return }
        shown = next
        render()
        fit()
    }

    private func buildPanel() {
        panel.axis = .vertical
        panel.isLayoutMarginsRelativeArrangement = true
        panel.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 13, leading: 14, bottom: 14, trailing: 14)
        panel.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(panel)

        effortLabel.font = Fonts.ui(.sansSemibold, 17)
        effortLabel.textColor = Palette.text
        mark.contentMode = .center
        mark.tintColor = Palette.secondary
        modelLabel.font = Fonts.ui(.sans, 13.5)
        modelLabel.textColor = Palette.secondary
        modelLabel.lineBreakMode = .byTruncatingTail
        let chevron = UIImageView(image: UIImage(systemName: "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold)))
        chevron.tintColor = Palette.tertiary
        let line = UIStackView(arrangedSubviews: [mark, modelLabel, chevron])
        line.spacing = 5
        line.alignment = .center
        let id = UIStackView(arrangedSubviews: [effortLabel, line])
        id.axis = .vertical
        id.alignment = .leading
        id.spacing = 1
        id.isUserInteractionEnabled = false
        id.translatesAutoresizingMaskIntoConstraints = false
        current.addSubview(id)
        current.layer.cornerRadius = 12
        current.layer.cornerCurve = .continuous
        current.accessibilityIdentifier = "model-current"
        current.accessibilityHint = "Shows the models"
        current.addAction(UIAction { [weak self] _ in self?.showList(true) }, for: .touchUpInside)

        var fast = UIButton.Configuration.filled()
        fast.baseBackgroundColor = Palette.controlFill
        fast.background.cornerRadius = 12
        fast.cornerStyle = .fixed
        fast.contentInsets = .zero
        fastButton.configuration = fast
        fastButton.accessibilityIdentifier = "model-fast"
        fastButton.accessibilityLabel = "Fast mode"
        fastButton.addAction(UIAction { [weak self] _ in
            UISelectionFeedbackGenerator().selectionChanged()
            self?.toggleFast()
        }, for: .touchUpInside)

        let header = UIStackView(arrangedSubviews: [current, fastButton])
        header.alignment = .center
        header.spacing = 8

        slider.accessibilityIdentifier = "model-effort"
        slider.accessibilityLabel = "Effort"
        slider.onChange = { [weak self] i in
            guard let self, self.shown.efforts.indices.contains(i) else { return }
            self.setEffort(self.shown.efforts[i])
        }

        let accessTitle = UILabel()
        accessTitle.text = "Access"
        accessTitle.font = Fonts.ui(.sans, 13.5)
        accessTitle.textColor = Palette.secondary
        var access = UIButton.Configuration.plain()
        access.imagePadding = 6
        access.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 8, bottom: 0, trailing: 4)
        access.indicator = .popup
        accessButton.configuration = access
        accessButton.showsMenuAsPrimaryAction = true
        accessButton.accessibilityIdentifier = "model-access"
        accessRow.addArrangedSubview(accessTitle)
        accessRow.addArrangedSubview(UIView())
        accessRow.addArrangedSubview(accessButton)
        accessRow.alignment = .center
        accessRow.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 0, leading: 4, bottom: 0, trailing: 0)
        accessRow.isLayoutMarginsRelativeArrangement = true

        panel.addArrangedSubview(header)
        panel.addArrangedSubview(slider)
        panel.addArrangedSubview(accessRow)
        panel.setCustomSpacing(11, after: header)
        panel.setCustomSpacing(10, after: slider)

        NSLayoutConstraint.activate([
            panel.topAnchor.constraint(equalTo: view.topAnchor),
            panel.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            panel.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            id.topAnchor.constraint(equalTo: current.topAnchor, constant: 2),
            id.bottomAnchor.constraint(equalTo: current.bottomAnchor, constant: -2),
            id.leadingAnchor.constraint(equalTo: current.leadingAnchor, constant: 4),
            id.trailingAnchor.constraint(lessThanOrEqualTo: current.trailingAnchor, constant: -4),
            mark.widthAnchor.constraint(equalToConstant: 13),
            mark.heightAnchor.constraint(equalToConstant: 13),
            fastButton.widthAnchor.constraint(equalToConstant: 38),
            fastButton.heightAnchor.constraint(equalToConstant: 38),
            accessRow.heightAnchor.constraint(equalToConstant: 40),
        ])
    }

    private func buildPage() {
        page.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(page)

        var back = UIButton.Configuration.plain()
        back.image = UIImage(systemName: "chevron.left", withConfiguration: UIImage.SymbolConfiguration(pointSize: 16, weight: .semibold))
        back.baseForegroundColor = Palette.secondary
        back.contentInsets = .zero
        let backButton = UIButton(configuration: back, primaryAction: UIAction { [weak self] _ in self?.showList(false) })
        backButton.accessibilityLabel = "Back"
        backButton.accessibilityIdentifier = "models-back"
        let title = UILabel()
        title.text = "Models"
        title.font = Fonts.ui(.sansSemibold, 15.5)
        title.textColor = Palette.text
        title.accessibilityTraits = .header
        filters.spacing = 2
        let head = UIStackView(arrangedSubviews: [backButton, title, UIView(), filters])
        head.alignment = .center
        head.spacing = 6
        head.translatesAutoresizingMaskIntoConstraints = false
        page.addSubview(head)

        search.placeholder = "Search models…"
        search.font = Fonts.ui(.sans, 15)
        search.returnKeyType = .done
        search.delegate = self
        search.accessibilityIdentifier = "models-search"
        search.translatesAutoresizingMaskIntoConstraints = false
        search.addAction(UIAction { [weak self] _ in self?.rebuildList() }, for: .editingChanged)
        page.addSubview(search)

        let rule = UIView()
        rule.backgroundColor = Palette.hairline
        rule.translatesAutoresizingMaskIntoConstraints = false
        page.addSubview(rule)

        scroll.alwaysBounceVertical = false
        scroll.translatesAutoresizingMaskIntoConstraints = false
        page.addSubview(scroll)
        rows.axis = .vertical
        rows.isLayoutMarginsRelativeArrangement = true
        rows.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 4, leading: 6, bottom: 6, trailing: 6)
        rows.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(rows)

        let fill = scroll.bottomAnchor.constraint(equalTo: page.bottomAnchor)
        fill.priority = .defaultHigh
        NSLayoutConstraint.activate([
            page.topAnchor.constraint(equalTo: view.topAnchor),
            page.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            page.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            page.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            head.topAnchor.constraint(equalTo: page.topAnchor),
            head.leadingAnchor.constraint(equalTo: page.leadingAnchor, constant: 10),
            head.trailingAnchor.constraint(equalTo: page.trailingAnchor, constant: -10),
            head.heightAnchor.constraint(equalToConstant: 50),
            backButton.widthAnchor.constraint(equalToConstant: 32),
            backButton.heightAnchor.constraint(equalToConstant: 32),
            search.topAnchor.constraint(equalTo: head.bottomAnchor),
            search.leadingAnchor.constraint(equalTo: page.leadingAnchor, constant: 12),
            search.trailingAnchor.constraint(equalTo: page.trailingAnchor, constant: -12),
            search.heightAnchor.constraint(equalToConstant: 36),
            rule.topAnchor.constraint(equalTo: search.bottomAnchor, constant: 11.5),
            rule.leadingAnchor.constraint(equalTo: page.leadingAnchor),
            rule.trailingAnchor.constraint(equalTo: page.trailingAnchor),
            rule.heightAnchor.constraint(equalToConstant: 0.5),
            scroll.topAnchor.constraint(equalTo: rule.bottomAnchor),
            scroll.leadingAnchor.constraint(equalTo: page.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: page.trailingAnchor),
            fill,
            rows.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            rows.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            rows.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
            rows.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
            rows.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor),
        ])
    }

    private func render() {
        let s = shown
        let effort = s.effort.map { reasoningLabel(level: $0) }
        effortLabel.text = effort
        effortLabel.isHidden = effort == nil
        mark.image = BrandMarks.image(for: s.harness, side: 13)
        modelLabel.text = s.model
        current.accessibilityLabel = [s.model, effort].compactMap { $0 }.joined(separator: ", ")

        fastButton.isHidden = s.fast == nil
        let fast = s.fast == true
        fastButton.configuration?.image = UIImage(systemName: fast ? "bolt.fill" : "bolt", withConfiguration: UIImage.SymbolConfiguration(pointSize: 16, weight: .medium))
        fastButton.configuration?.baseForegroundColor = fast ? Palette.accent : Palette.tertiary
        fastButton.accessibilityValue = fast ? "On" : "Off"

        slider.isHidden = s.efforts.isEmpty
        slider.names = s.efforts.map { reasoningLabel(level: $0) }
        slider.configure(count: s.efforts.count, current: s.effort.flatMap { s.efforts.firstIndex(of: $0) })

        accessRow.isHidden = s.access == nil
        if let access = s.access {
            let ink = access.warning ? Palette.warning : Palette.text
            var title = AttributedString(access.title)
            title.font = Fonts.ui(.sansMedium, 13.5)
            title.foregroundColor = ink
            accessButton.configuration?.attributedTitle = title
            accessButton.configuration?.image = UIImage(systemName: access.symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .medium))
            accessButton.configuration?.baseForegroundColor = ink
            accessButton.accessibilityLabel = "Access: \(access.title)"
        }
        accessButton.menu = accessMenu()
    }

    private func showList(_ on: Bool) {
        guard on != onList else { return }
        onList = on
        if on { load() } else { endSearch() }
        crossfade(view) {
            self.panel.isHidden = on
            self.page.isHidden = !on
        }
        fit()
    }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        endSearch()
        return false
    }

    private func endSearch() {
        guard search.isFirstResponder else { return }
        if let returnFocus { returnFocus() } else { search.resignFirstResponder() }
    }

    private func load() {
        rebuildList()
        Task { @MainActor [weak self] in
            guard let self else { return }
            let found = await self.groups()
            self.loaded = found
            self.rebuildFilters()
            self.rebuildList()
        }
    }

    private var agents: [String] {
        var out: [String] = []
        for row in (loaded ?? []).flatMap(\.rows) {
            if let agent = row.agent, !out.contains(agent) { out.append(agent) }
        }
        return out
    }

    private func rebuildFilters() {
        if case let .agent(a)? = filter, !agents.contains(a) { filter = nil }
        filters.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let star = UIImage(systemName: "star", withConfiguration: UIImage.SymbolConfiguration(pointSize: 14, weight: .medium))
        var items: [(Filter, UIImage?, String)] = [(.starred, star, "Starred")]
        items += agents.map { (.agent($0), BrandMarks.image(for: $0, side: 15), HarnessNames.label($0)) }
        for (f, image, label) in items {
            var c = UIButton.Configuration.filled()
            c.image = image
            c.baseForegroundColor = Palette.secondary
            c.baseBackgroundColor = f == filter ? Palette.controlFill : .clear
            c.background.cornerRadius = 10
            c.cornerStyle = .fixed
            c.contentInsets = .zero
            let b = UIButton(configuration: c, primaryAction: UIAction { [weak self] _ in
                guard let self else { return }
                self.filter = self.filter == f ? nil : f
                self.rebuildFilters()
                self.rebuildList()
            })
            b.accessibilityLabel = label
            b.accessibilityTraits = f == filter ? [.button, .selected] : .button
            if case let .agent(a) = f { b.accessibilityIdentifier = "models-filter-\(a)" } else { b.accessibilityIdentifier = "models-filter-starred" }
            b.widthAnchor.constraint(equalToConstant: 34).isActive = true
            b.heightAnchor.constraint(equalToConstant: 32).isActive = true
            filters.addArrangedSubview(b)
        }
    }

    private func keep(_ row: Row, stars: Set<String>, query: String) -> Bool {
        switch filter {
        case .starred?: guard let key = row.star, stars.contains(key) else { return false }
        case let .agent(a)?: guard row.agent == a else { return false }
        case nil: break
        }
        guard !query.isEmpty else { return true }
        return row.title.localizedCaseInsensitiveContains(query) || row.detail?.localizedCaseInsensitiveContains(query) == true
    }

    private func rebuildList() {
        rows.arrangedSubviews.forEach { $0.removeFromSuperview() }
        guard let loaded else {
            rows.addArrangedSubview(message("Loading models…"))
            return fit()
        }
        let stars = ModelStars.all
        let query = (search.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        for group in loaded {
            let kept = group.rows.enumerated()
                .filter { keep($0.element, stars: stars, query: query) }
                .sorted { a, b in
                    let sa = a.element.star.map(stars.contains) ?? false
                    let sb = b.element.star.map(stars.contains) ?? false
                    return sa != sb ? sa : a.offset < b.offset
                }
                .map(\.element)
            guard !kept.isEmpty else { continue }
            if let title = group.title { rows.addArrangedSubview(heading(title)) }
            for row in kept { rows.addArrangedSubview(view(for: row, starred: row.star.map(stars.contains) ?? false)) }
        }
        if rows.arrangedSubviews.isEmpty {
            rows.addArrangedSubview(message(filter == .starred && query.isEmpty ? "No starred models" : "No models found"))
        }
        fit()
    }

    private func heading(_ text: String) -> UIView {
        let label = UILabel()
        label.text = text
        label.font = Fonts.ui(.sansMedium, 12.5)
        label.textColor = Palette.tertiary
        label.accessibilityTraits = .header
        let box = UIView()
        label.translatesAutoresizingMaskIntoConstraints = false
        box.addSubview(label)
        NSLayoutConstraint.activate([
            label.topAnchor.constraint(equalTo: box.topAnchor, constant: 10),
            label.bottomAnchor.constraint(equalTo: box.bottomAnchor, constant: -4),
            label.leadingAnchor.constraint(equalTo: box.leadingAnchor, constant: 10),
            label.trailingAnchor.constraint(lessThanOrEqualTo: box.trailingAnchor, constant: -10),
        ])
        return box
    }

    private func message(_ text: String) -> UIView {
        let label = UILabel()
        label.text = text
        label.font = Fonts.ui(.sans, 14)
        label.textColor = Palette.tertiary
        label.textAlignment = .center
        label.heightAnchor.constraint(equalToConstant: 56).isActive = true
        return label
    }

    private func view(for row: Row, starred: Bool) -> UIView {
        let button = PressButton()
        button.rest = row.current ? Palette.controlFill : .clear
        button.layer.cornerRadius = 13
        button.layer.cornerCurve = .continuous
        button.accessibilityIdentifier = "model-row-\(row.id)"
        button.accessibilityLabel = row.title
        button.accessibilityValue = row.detail
        if row.current { button.accessibilityTraits = [.button, .selected] }

        let icon = UIImageView(image: row.agent.flatMap { BrandMarks.image(for: $0, side: 16) } ?? row.image)
        icon.contentMode = .center
        icon.tintColor = Palette.secondary
        let title = UILabel()
        title.text = row.title
        title.font = Fonts.ui(.sansMedium, 15)
        title.textColor = Palette.text
        title.setContentCompressionResistancePriority(.defaultHigh, for: .horizontal)
        title.setContentHuggingPriority(.required, for: .horizontal)
        let detail = UILabel()
        detail.text = row.detail
        detail.font = Fonts.ui(.sans, 12.5)
        detail.textColor = Palette.tertiary
        detail.lineBreakMode = .byTruncatingTail
        detail.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let tick = UIImageView(image: UIImage(systemName: "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 13, weight: .bold)))
        tick.tintColor = Palette.accent
        tick.isHidden = !row.current
        tick.setContentHuggingPriority(.required, for: .horizontal)
        let line = UIStackView(arrangedSubviews: [icon, title, detail, tick])
        line.spacing = 10
        line.alignment = .center
        line.isUserInteractionEnabled = false
        line.translatesAutoresizingMaskIntoConstraints = false
        button.addSubview(line)

        switch row.action {
        case let .pick(pick):
            button.addAction(UIAction { [weak self] _ in
                pick()
                self?.showList(false)
            }, for: .touchUpInside)
        case let .retry(retry):
            button.addAction(UIAction { [weak self] _ in
                Task { @MainActor in
                    await retry()
                    self?.load()
                }
            }, for: .touchUpInside)
        case let .menu(menu):
            button.menu = menu
            button.showsMenuAsPrimaryAction = true
        case .none:
            button.isEnabled = false
            title.textColor = Palette.tertiary
        }

        let box = UIView()
        button.translatesAutoresizingMaskIntoConstraints = false
        box.addSubview(button)
        var end = line.trailingAnchor.constraint(equalTo: button.trailingAnchor, constant: -10)
        if let key = row.star {
            var c = UIButton.Configuration.plain()
            c.image = UIImage(systemName: starred ? "star.fill" : "star", withConfiguration: UIImage.SymbolConfiguration(pointSize: 14, weight: .medium))
            c.baseForegroundColor = starred ? Palette.warning : Palette.tertiary
            c.contentInsets = .zero
            let star = UIButton(configuration: c, primaryAction: UIAction { [weak self] _ in
                UISelectionFeedbackGenerator().selectionChanged()
                ModelStars.toggle(key)
                self?.rebuildList()
            })
            star.accessibilityLabel = starred ? "Remove \(row.title) from favorites" : "Add \(row.title) to favorites"
            star.accessibilityIdentifier = "model-star-\(row.id)"
            star.translatesAutoresizingMaskIntoConstraints = false
            box.addSubview(star)
            NSLayoutConstraint.activate([
                star.trailingAnchor.constraint(equalTo: box.trailingAnchor, constant: -6),
                star.centerYAnchor.constraint(equalTo: box.centerYAnchor),
                star.widthAnchor.constraint(equalToConstant: 32),
                star.heightAnchor.constraint(equalToConstant: 32),
            ])
            end = line.trailingAnchor.constraint(equalTo: star.leadingAnchor, constant: -4)
        }
        NSLayoutConstraint.activate([
            end,
            box.heightAnchor.constraint(equalToConstant: 44),
            button.trailingAnchor.constraint(equalTo: box.trailingAnchor),
            button.topAnchor.constraint(equalTo: box.topAnchor),
            button.bottomAnchor.constraint(equalTo: box.bottomAnchor),
            button.leadingAnchor.constraint(equalTo: box.leadingAnchor),
            line.leadingAnchor.constraint(equalTo: button.leadingAnchor, constant: 10),
            line.centerYAnchor.constraint(equalTo: button.centerYAnchor),
            icon.widthAnchor.constraint(equalToConstant: 16),
        ])
        return box
    }
}

final class PressButton: UIButton {
    var rest: UIColor = .clear { didSet { backgroundColor = rest } }

    override var isHighlighted: Bool {
        didSet { backgroundColor = isHighlighted ? Palette.chip : rest }
    }
}
