import UIKit

class PlaceSheet: UIViewController, UICollectionViewDelegate, UITextFieldDelegate {
    enum Section: Hashable { case recent, list }

    enum Item: Hashable {
        case tile(String)
        case row(String)
        case empty(String)
    }

    struct Entry {
        var id: String
        var title: String
        var spoken: String
        var note: String? = nil
        var image: UIImage?
        var tint = Palette.text
        var color = Palette.text
        var devices: [String] = []
        var checked = false
        var closes = true
        var pick: () -> Void
    }

    var onClose: (() -> Void)?
    let search = UITextField()
    let foot = UIStackView()
    private(set) var list: UICollectionView!
    private var source: UICollectionViewDiffableDataSource<Section, Item>!
    private var headers: [Section: String] = [:]
    private var entries: [Item: Entry] = [:]
    private var closing = false
    private let rule = UIView()
    // Active only while typing: the guide rises inside a sheet that slides off screen and would squash the list.
    private var clearsKeyboard: NSLayoutConstraint?

    var query: String { (search.text ?? "").trimmingCharacters(in: .whitespaces) }

    init(title: String, searchFor: String) {
        super.init(nibName: nil, bundle: nil)
        self.title = title
        search.attributedPlaceholder = NSAttributedString(string: searchFor, attributes: [.foregroundColor: Palette.tertiary])
        modalPresentationStyle = .pageSheet
        guard let sheet = sheetPresentationController else { return }
        sheet.detents = [.custom { min($0.maximumDetentValue, 684) }]
        sheet.prefersGrabberVisible = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    func sections() -> [(section: Section, header: String?, items: [(Item, Entry?)])] { [] }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = RunInIcon.sheet
        let name = UILabel()
        name.text = title
        name.font = Fonts.ui(.sansSemibold, 17)
        name.textColor = Palette.text
        name.accessibilityTraits = .header
        name.translatesAutoresizingMaskIntoConstraints = false
        let close = Glass.circleButton(symbol: "xmark", size: 40, pointSize: 15, action: UIAction { [weak self] _ in self?.dismiss(animated: true) })
        close.accessibilityLabel = "Close"

        let field = UIView()
        field.backgroundColor = Palette.controlFill
        field.layer.cornerRadius = 21
        field.translatesAutoresizingMaskIntoConstraints = false
        let glass = UIImageView(image: RunInIcon.symbol("magnifyingglass", 15))
        glass.tintColor = Palette.tertiary
        glass.contentMode = .center
        glass.translatesAutoresizingMaskIntoConstraints = false
        search.font = Fonts.ui(.sans, 15.5)
        search.textColor = Palette.text
        search.tintColor = Palette.accent
        search.clearButtonMode = .whileEditing
        search.autocorrectionType = .no
        search.autocapitalizationType = .none
        search.returnKeyType = .done
        search.delegate = self
        search.translatesAutoresizingMaskIntoConstraints = false
        search.addAction(UIAction { [weak self] _ in
            self?.reload()
            self?.list.setContentOffset(.zero, animated: false)
        }, for: .editingChanged)
        field.addSubview(glass)
        field.addSubview(search)

        list = UICollectionView(frame: .zero, collectionViewLayout: layout())
        list.backgroundColor = .clear
        list.showsVerticalScrollIndicator = false
        list.keyboardDismissMode = .onDrag
        list.contentInset.bottom = 20
        list.delegate = self
        list.translatesAutoresizingMaskIntoConstraints = false
        makeSource()

        rule.backgroundColor = Palette.dynamic(0xE0E0E5, 0x2A2A2E)
        rule.translatesAutoresizingMaskIntoConstraints = false
        rule.isHidden = foot.arrangedSubviews.isEmpty
        foot.axis = .vertical
        foot.isLayoutMarginsRelativeArrangement = true
        foot.directionalLayoutMargins = foot.arrangedSubviews.isEmpty ? .zero : NSDirectionalEdgeInsets(top: 12, leading: 16, bottom: 0, trailing: 16)
        foot.translatesAutoresizingMaskIntoConstraints = false
        for v in [name, close, field, list, foot, rule] as [UIView] { view.addSubview(v) }

        view.keyboardLayoutGuide.usesBottomSafeArea = false
        clearsKeyboard = list.bottomAnchor.constraint(lessThanOrEqualTo: view.keyboardLayoutGuide.topAnchor)
        let rest = list.bottomAnchor.constraint(equalTo: foot.topAnchor)
        rest.priority = .defaultHigh
        NSLayoutConstraint.activate([
            close.topAnchor.constraint(equalTo: view.topAnchor, constant: 19),
            close.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -14),
            name.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            name.centerYAnchor.constraint(equalTo: close.centerYAnchor),
            field.topAnchor.constraint(equalTo: view.topAnchor, constant: 69),
            field.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 16),
            field.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor, constant: -16),
            field.heightAnchor.constraint(equalToConstant: 42),
            glass.leadingAnchor.constraint(equalTo: field.leadingAnchor, constant: 14),
            glass.centerYAnchor.constraint(equalTo: field.centerYAnchor),
            glass.widthAnchor.constraint(equalToConstant: 18),
            search.leadingAnchor.constraint(equalTo: glass.trailingAnchor, constant: 9),
            search.trailingAnchor.constraint(equalTo: field.trailingAnchor, constant: -10),
            search.topAnchor.constraint(equalTo: field.topAnchor),
            search.bottomAnchor.constraint(equalTo: field.bottomAnchor),
            list.topAnchor.constraint(equalTo: field.bottomAnchor, constant: 8),
            list.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            list.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            rest,
            foot.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor),
            foot.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor),
            foot.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor),
            rule.topAnchor.constraint(equalTo: foot.topAnchor),
            rule.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            rule.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            rule.heightAnchor.constraint(equalToConstant: 0.75),
        ])
        reload()
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if isBeingDismissed || presentingViewController == nil { onClose?() }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        clearsKeyboard?.isActive = false
    }

    func textFieldDidBeginEditing(_ textField: UITextField) { clearsKeyboard?.isActive = true }

    func textFieldDidEndEditing(_ textField: UITextField) { clearsKeyboard?.isActive = false }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        textField.resignFirstResponder()
        return true
    }

    func reload() {
        guard isViewLoaded, !closing else { return }
        var snapshot = NSDiffableDataSourceSnapshot<Section, Item>()
        entries = [:]
        headers = [:]
        for part in sections() where !part.items.isEmpty {
            snapshot.appendSections([part.section])
            snapshot.appendItems(part.items.map(\.0), toSection: part.section)
            headers[part.section] = part.header
            for (item, entry) in part.items { entries[item] = entry }
        }
        let old = Set(source.snapshot().itemIdentifiers)
        snapshot.reconfigureItems(snapshot.itemIdentifiers.filter(old.contains))
        source.apply(snapshot, animatingDifferences: false)
    }

    private func makeSource() {
        let tile = UICollectionView.CellRegistration<RunInTile, Item> { [weak self] cell, _, item in
            if let entry = self?.entries[item] { cell.show(entry) }
        }
        let row = UICollectionView.CellRegistration<RunInRow, Item> { [weak self] cell, _, item in
            if let entry = self?.entries[item] { cell.show(entry) }
        }
        let empty = UICollectionView.CellRegistration<RunInEmpty, Item> { cell, _, item in
            if case let .empty(text) = item { cell.label.text = text }
        }
        source = UICollectionViewDiffableDataSource(collectionView: list) { list, path, item in
            switch item {
            case .tile: list.dequeueConfiguredReusableCell(using: tile, for: path, item: item)
            case .row: list.dequeueConfiguredReusableCell(using: row, for: path, item: item)
            case .empty: list.dequeueConfiguredReusableCell(using: empty, for: path, item: item)
            }
        }
        let header = UICollectionView.SupplementaryRegistration<RunInHeader>(elementKind: UICollectionView.elementKindSectionHeader) { [weak self] view, _, path in
            guard let self, let section = self.source.sectionIdentifier(for: path.section) else { return }
            view.show(self.headers[section], first: path.section == 0)
        }
        source.supplementaryViewProvider = { list, _, path in list.dequeueConfiguredReusableSupplementary(using: header, for: path) }
    }

    private func layout() -> UICollectionViewLayout {
        UICollectionViewCompositionalLayout { [weak self] index, _ in
            guard let self, let section = self.source.sectionIdentifier(for: index) else { return nil }
            let recent = section == .recent
            let height = NSCollectionLayoutDimension.absolute(recent ? max(64, TypeScale.size(64)) : max(48, TypeScale.size(48)))
            let item = NSCollectionLayoutItem(layoutSize: .init(widthDimension: .fractionalWidth(recent ? 0.5 : 1), heightDimension: .fractionalHeight(1)))
            let size = NSCollectionLayoutSize(widthDimension: .fractionalWidth(1), heightDimension: height)
            let group: NSCollectionLayoutGroup
            if recent {
                group = .horizontal(layoutSize: size, repeatingSubitem: item, count: 2)
                group.interItemSpacing = .fixed(9)
            } else {
                group = .horizontal(layoutSize: size, subitems: [item])
            }
            let out = NSCollectionLayoutSection(group: group)
            if recent {
                out.interGroupSpacing = 9
                out.contentInsets = .init(top: 2, leading: 16, bottom: 6, trailing: 16)
            }
            if self.headers[section] != nil {
                let head = NSCollectionLayoutBoundarySupplementaryItem(layoutSize: .init(widthDimension: .fractionalWidth(1), heightDimension: .absolute(TypeScale.size(17) + (index == 0 ? 11 : 19))), elementKind: UICollectionView.elementKindSectionHeader, alignment: .top)
                out.boundarySupplementaryItems = [head]
                out.supplementaryContentInsetsReference = .safeArea
            }
            return out
        }
    }

    func collectionView(_ collectionView: UICollectionView, shouldHighlightItemAt indexPath: IndexPath) -> Bool {
        source.itemIdentifier(for: indexPath).flatMap { entries[$0] } != nil
    }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt indexPath: IndexPath) {
        collectionView.deselectItem(at: indexPath, animated: false)
        guard !closing, let entry = source.itemIdentifier(for: indexPath).flatMap({ entries[$0] }) else { return }
        UISelectionFeedbackGenerator().selectionChanged()
        entry.pick()
        guard entry.closes else { return }
        closing = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.19) { [weak self] in self?.dismiss(animated: true) }
    }
}

final class RunInSheet: PlaceSheet {
    struct Content {
        var recents: [(row: Int, image: UIImage, when: String)]
        var projects: [Entry]
        var actions: [Entry]
        var place: RunInPlace
        var worktree: Bool?
    }

    private let content: () -> Content
    private let device = FootButton(id: "run-in-device", label: "Runs on")
    private let branch = FootButton(id: "run-in-branch", label: "Starts from")
    private let worktree = WorktreeRow()

    init(content: @escaping () -> Content, onDevice: @escaping (UIView) -> Void, onBranch: @escaping (UIView) -> Void, onWorktree: @escaping (Bool) -> Void) {
        self.content = content
        super.init(title: "Run in", searchFor: "Search projects")
        device.addAction(UIAction { [weak device] _ in device.map(onDevice) }, for: .touchUpInside)
        branch.addAction(UIAction { [weak branch] _ in branch.map(onBranch) }, for: .touchUpInside)
        worktree.onChange = onWorktree
        let row = UIStackView(arrangedSubviews: [device, branch])
        row.distribution = .fillEqually
        row.spacing = 8
        foot.addArrangedSubview(row)
        foot.addArrangedSubview(worktree)
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        list.accessibilityIdentifier = "run-in-sheet"
        search.accessibilityIdentifier = "run-in-search"
    }

    override func sections() -> [(section: Section, header: String?, items: [(Item, Entry?)])] {
        let c = content()
        let place = c.place
        device.show(place.device?.text ?? "No device", image: RunInIcon.symbol(place.device?.symbol ?? "display", 14))
        branch.isHidden = place.branch == nil
        if let b = place.branch { branch.show(b.name, image: BranchIcon.sized(17)) }
        showWorktree(c.worktree, from: place.branch?.name)
        if !query.isEmpty {
            let found = c.projects.filter { $0.title.localizedCaseInsensitiveContains(query) }
            return [(.list, nil, found.isEmpty ? [(.empty("No projects match “\(query)”"), nil)] : found.map { (.row($0.id), $0) })]
        }
        let recent = Set(c.recents.map(\.row))
        let tiles = c.recents.map { r -> (Item, Entry?) in
            var entry = c.projects[r.row]
            entry.image = r.image
            entry.note = r.when
            return (.tile(entry.id), entry)
        }
        let others = c.projects.enumerated().filter { !recent.contains($0.offset) }.map(\.element)
        return [
            (.recent, "Recent", tiles),
            (.list, others.isEmpty ? nil : tiles.isEmpty ? "Projects" : "Other projects", (others + c.actions).map { (.row($0.id), $0) }),
        ]
    }

    private func showWorktree(_ on: Bool?, from branch: String?) {
        if let on { worktree.show(on, from: branch) }
        guard worktree.isHidden != (on == nil) else { return }
        guard viewIfLoaded?.window != nil else { return worktree.isHidden = on == nil }
        UIViewPropertyAnimator(duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.28, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            self.worktree.isHidden = on == nil
            self.worktree.alpha = on == nil ? 0 : 1
            self.view.layoutIfNeeded()
        }.startAnimation()
    }
}

final class BranchSheet: PlaceSheet {
    private let content: () -> (branches: [Entry], empty: String)

    init(content: @escaping () -> (branches: [Entry], empty: String)) {
        self.content = content
        super.init(title: "Starts from", searchFor: "Search branches")
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        list.accessibilityIdentifier = "run-in-branches"
        search.accessibilityIdentifier = "run-in-branch-search"
    }

    override func sections() -> [(section: Section, header: String?, items: [(Item, Entry?)])] {
        let c = content()
        let found = query.isEmpty ? c.branches : c.branches.filter { $0.title.localizedCaseInsensitiveContains(query) }
        let none = query.isEmpty ? c.empty : "No branches match “\(query)”"
        return [(.list, nil, found.isEmpty ? [(.empty(none), nil)] : found.map { (.row($0.id), $0) })]
    }
}

private class RunInCell: UICollectionViewCell {
    override var isHighlighted: Bool {
        didSet {
            guard oldValue != isHighlighted else { return }
            let on = isHighlighted
            guard !UIAccessibility.isReduceMotionEnabled else { return contentView.alpha = on ? 0.7 : 1 }
            UIView.animate(withDuration: 0.12, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) {
                self.contentView.transform = on ? CGAffineTransform(scaleX: 0.95, y: 0.95) : .identity
            }
        }
    }

    func speak(_ entry: PlaceSheet.Entry) {
        isAccessibilityElement = true
        accessibilityIdentifier = entry.id
        accessibilityLabel = entry.spoken
        accessibilityValue = entry.note
        accessibilityTraits = entry.checked ? [.button, .selected] : .button
    }
}

private final class RunInTile: RunInCell {
    private let icon = UIImageView()
    private let name = UILabel()
    private let note = UILabel()

    override init(frame: CGRect) {
        super.init(frame: frame)
        contentView.backgroundColor = Palette.controlFill
        contentView.layer.cornerRadius = 20
        contentView.layer.cornerCurve = .continuous
        contentView.layer.borderWidth = 1.75
        contentView.layer.borderColor = UIColor.clear.cgColor
        icon.setContentHuggingPriority(.required, for: .horizontal)
        icon.setContentCompressionResistancePriority(.required, for: .horizontal)
        name.font = Fonts.ui(.sansSemibold, TypeScale.size(15.5))
        name.textColor = Palette.text
        note.font = Fonts.ui(.sans, TypeScale.size(12.5))
        note.textColor = Palette.secondary
        let words = UIStackView(arrangedSubviews: [name, note])
        words.axis = .vertical
        words.spacing = 1
        let row = UIStackView(arrangedSubviews: [icon, words])
        row.alignment = .center
        row.spacing = 11
        row.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 13),
            row.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -13),
            row.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
        ])
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: RunInTile, _) in self.paint() }
    }

    required init?(coder: NSCoder) { fatalError() }

    private var checked = false

    func show(_ entry: PlaceSheet.Entry) {
        icon.image = entry.image
        name.text = entry.title
        note.text = entry.note
        let moved = checked != entry.checked && window != nil
        checked = entry.checked
        speak(entry)
        let from = contentView.layer.borderColor
        paint()
        guard moved else { return }
        let fade = CABasicAnimation(keyPath: "borderColor")
        fade.fromValue = from
        fade.duration = UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.16
        contentView.layer.add(fade, forKey: "ring")
    }

    private func paint() {
        contentView.layer.borderColor = checked ? Palette.accent.resolvedColor(with: traitCollection).cgColor : Palette.accent.resolvedColor(with: traitCollection).withAlphaComponent(0).cgColor
    }
}

private final class RunInRow: RunInCell {
    private let icon = UIImageView()
    private let name = UILabel()
    private let check = UIImageView(image: RunInIcon.symbol("checkmark", 15, .semibold))
    private let devices = UIStackView()

    override init(frame: CGRect) {
        super.init(frame: frame)
        icon.contentMode = .center
        name.font = Fonts.ui(.sansMedium, TypeScale.size(16))
        name.lineBreakMode = .byTruncatingTail
        name.setContentHuggingPriority(.defaultLow, for: .horizontal)
        name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        check.tintColor = Palette.accent
        devices.spacing = 7
        devices.alignment = .center
        for v in [check, devices] as [UIView] {
            v.setContentHuggingPriority(.required, for: .horizontal)
            v.setContentCompressionResistancePriority(.required, for: .horizontal)
        }
        let row = UIStackView(arrangedSubviews: [icon, name, check, devices])
        row.alignment = .center
        row.spacing = 13
        row.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(row)
        NSLayoutConstraint.activate([
            icon.widthAnchor.constraint(equalToConstant: 22),
            row.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 20),
            row.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -20),
            row.topAnchor.constraint(equalTo: contentView.topAnchor),
            row.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ entry: PlaceSheet.Entry) {
        icon.image = entry.image
        icon.tintColor = entry.tint
        name.text = entry.title
        name.textColor = entry.color
        check.isHidden = !entry.checked
        devices.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for symbol in entry.devices {
            let view = UIImageView(image: RunInIcon.symbol(symbol, 14))
            view.tintColor = Palette.tertiary
            devices.addArrangedSubview(view)
        }
        devices.isHidden = entry.devices.isEmpty
        speak(entry)
    }
}

private final class RunInEmpty: UICollectionViewCell {
    let label = UILabel()

    override init(frame: CGRect) {
        super.init(frame: frame)
        label.font = Fonts.ui(.sans, TypeScale.size(15))
        label.textColor = Palette.secondary
        label.textAlignment = .center
        label.numberOfLines = 2
        label.frame = contentView.bounds.insetBy(dx: 20, dy: 0).offsetBy(dx: 0, dy: 24)
        label.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        contentView.addSubview(label)
    }

    required init?(coder: NSCoder) { fatalError() }
}

private final class RunInHeader: UICollectionReusableView {
    private let label = UILabel()

    override init(frame: CGRect) {
        super.init(frame: frame)
        label.font = Fonts.ui(.sansSemibold, TypeScale.size(13))
        label.textColor = Palette.secondary
        label.accessibilityTraits = .header
        addSubview(label)
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ text: String?, first: Bool) {
        label.text = text
        label.frame = CGRect(x: 20, y: first ? 4 : 12, width: bounds.width - 40, height: TypeScale.size(17))
    }
}

private final class FootButton: PressControl {
    private let icon = UIImageView()
    private let label = UILabel()

    init(id: String, label name: String) {
        super.init(frame: .zero)
        backgroundColor = Palette.controlFill
        layer.cornerRadius = 22
        icon.tintColor = Palette.text
        icon.contentMode = .center
        label.font = Fonts.ui(.sansMedium, 14.5)
        label.textColor = Palette.text
        label.setContentHuggingPriority(.defaultLow, for: .horizontal)
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let more = UIImageView(image: RunInIcon.symbol("chevron.up.chevron.down", 11, .medium))
        more.tintColor = Palette.tertiary
        more.setContentCompressionResistancePriority(.required, for: .horizontal)
        more.setContentHuggingPriority(.required, for: .horizontal)
        let row = UIStackView(arrangedSubviews: [icon, label, more])
        row.spacing = 8
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            icon.widthAnchor.constraint(equalToConstant: 20),
            heightAnchor.constraint(equalToConstant: 44),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 13),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -13),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityLabel = name
        accessibilityIdentifier = id
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ text: String, image: UIImage?) {
        icon.image = image
        accessibilityValue = text
        guard label.text != text else { return }
        guard window != nil else { return label.text = text }
        UIView.transition(with: label, duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.2, options: [.transitionCrossDissolve, .allowUserInteraction]) { self.label.text = text }
    }
}

private final class WorktreeRow: UIView {
    var onChange: ((Bool) -> Void)?
    private let note = UILabel()
    private let toggle = UISwitch()

    override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        let title = UILabel()
        title.text = "New worktree"
        title.font = Fonts.ui(.sans, 14.5)
        title.textColor = Palette.text
        note.font = Fonts.ui(.sans, 12.5)
        note.textColor = Palette.secondary
        note.lineBreakMode = .byTruncatingMiddle
        let words = UIStackView(arrangedSubviews: [title, note])
        words.axis = .vertical
        words.spacing = 1
        words.isAccessibilityElement = false
        toggle.onTintColor = Palette.accent
        toggle.accessibilityIdentifier = "run-in-worktree"
        toggle.accessibilityLabel = "New worktree"
        toggle.setContentHuggingPriority(.required, for: .horizontal)
        toggle.setContentCompressionResistancePriority(.required, for: .horizontal)
        toggle.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            self.onChange?(self.toggle.isOn)
        }, for: .valueChanged)
        let row = UIStackView(arrangedSubviews: [words, toggle])
        row.alignment = .center
        row.spacing = 12
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        let bottom = row.bottomAnchor.constraint(equalTo: bottomAnchor)
        bottom.priority = .defaultHigh
        NSLayoutConstraint.activate([
            row.topAnchor.constraint(equalTo: topAnchor, constant: 14),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 6),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4),
            bottom,
        ])
        words.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(flip)))
    }

    required init?(coder: NSCoder) { fatalError() }

    @objc private func flip() {
        toggle.setOn(!toggle.isOn, animated: true)
        onChange?(toggle.isOn)
    }

    func show(_ on: Bool, from branch: String?) {
        if toggle.isOn != on { toggle.setOn(on, animated: window != nil) }
        note.text = on ? "Starts from \(branch ?? "the current branch") in its own folder" : "Off: works in the current checkout"
        toggle.accessibilityValue = [on ? "On" : "Off", note.text].compactMap { $0 }.joined(separator: ", ")
    }
}
