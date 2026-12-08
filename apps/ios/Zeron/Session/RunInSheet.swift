import UIKit

final class RunInSheet: UITableViewController {
    struct Row {
        var id: String
        var title: String
        var subtitle: String? = nil
        var image: UIImage? = nil
        var checked = false
        var note: String? = nil
        var enabled = true
        var pick: () -> Void = {}
    }

    struct Segment {
        var items: [String]
        var selected: Int
        var pick: (Int) -> Void
    }

    struct Group {
        var title: String
        var segment: Segment? = nil
        var rows: [Row]
    }

    private let content: () -> [Group]
    private var groups: [Group] = []

    init(content: @escaping () -> [Group]) {
        self.content = content
        super.init(style: .insetGrouped)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    var wrapped: UINavigationController {
        let nav = UINavigationController(rootViewController: self)
        nav.modalPresentationStyle = .pageSheet
        if let s = nav.sheetPresentationController {
            s.detents = [.medium(), .large()]
            s.prefersGrabberVisible = true
        }
        return nav
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        title = "Run in"
        navigationItem.subtitle = "Where a new session starts"
        navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .close, primaryAction: UIAction { [weak self] _ in
            self?.dismiss(animated: true)
        })
        tableView.accessibilityIdentifier = "run-in-sheet"
        tableView.register(UITableViewCell.self, forCellReuseIdentifier: "row")
        tableView.register(SegmentCell.self, forCellReuseIdentifier: "segment")
        groups = content()
    }

    func reload() {
        guard isViewLoaded else { return }
        groups = content()
        tableView.reloadData()
    }

    private func offset(_ section: Int) -> Int { groups[section].segment == nil ? 0 : 1 }

    override func numberOfSections(in tableView: UITableView) -> Int { groups.count }

    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        groups[section].rows.count + offset(section)
    }

    override func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
        groups[section].title
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let group = groups[indexPath.section]
        if let segment = group.segment, indexPath.row == 0 {
            let cell = tableView.dequeueReusableCell(withIdentifier: "segment", for: indexPath) as! SegmentCell
            cell.configure(segment)
            return cell
        }
        let row = group.rows[indexPath.row - offset(indexPath.section)]
        let cell = tableView.dequeueReusableCell(withIdentifier: "row", for: indexPath)
        var c = UIListContentConfiguration.subtitleCell()
        c.text = row.title
        c.textProperties.color = row.enabled ? Palette.text : Palette.tertiary
        c.secondaryText = row.subtitle
        c.secondaryTextProperties.color = Palette.secondary
        c.image = row.image
        c.imageProperties.tintColor = Palette.text
        cell.contentConfiguration = c
        cell.selectionStyle = row.enabled ? .default : .none
        cell.accessoryView = row.checked ? accessory(note: row.note) : nil
        cell.accessibilityIdentifier = row.id
        cell.accessibilityLabel = [row.title, row.subtitle].compactMap { $0 }.joined(separator: ", ")
        cell.accessibilityTraits = row.checked ? [.button, .selected] : .button
        cell.accessibilityValue = row.note
        return cell
    }

    override func tableView(_ tableView: UITableView, shouldHighlightRowAt indexPath: IndexPath) -> Bool {
        guard groups[indexPath.section].segment == nil || indexPath.row > 0 else { return false }
        return groups[indexPath.section].rows[indexPath.row - offset(indexPath.section)].enabled
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        guard groups[indexPath.section].segment == nil || indexPath.row > 0 else { return }
        let row = groups[indexPath.section].rows[indexPath.row - offset(indexPath.section)]
        guard row.enabled else { return }
        UISelectionFeedbackGenerator().selectionChanged()
        row.pick()
    }

    private func accessory(note: String?) -> UIView {
        let check = UIImageView(image: UIImage(systemName: "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .semibold)))
        check.tintColor = Palette.accent
        let stack = UIStackView(arrangedSubviews: [check])
        stack.spacing = 8
        stack.alignment = .center
        if let note {
            let label = UILabel()
            label.text = note
            label.font = Fonts.ui(.sans, 12.5)
            label.textColor = Palette.tertiary
            stack.insertArrangedSubview(label, at: 0)
        }
        stack.frame = CGRect(origin: .zero, size: stack.systemLayoutSizeFitting(UIView.layoutFittingCompressedSize))
        return stack
    }

    private final class SegmentCell: UITableViewCell {
        private let control = UISegmentedControl()
        private var pick: (Int) -> Void = { _ in }

        override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
            super.init(style: style, reuseIdentifier: reuseIdentifier)
            selectionStyle = .none
            control.accessibilityIdentifier = "run-in-start"
            control.translatesAutoresizingMaskIntoConstraints = false
            control.addAction(UIAction { [weak self] _ in
                guard let self else { return }
                self.pick(self.control.selectedSegmentIndex)
            }, for: .valueChanged)
            contentView.addSubview(control)
            NSLayoutConstraint.activate([
                control.leadingAnchor.constraint(equalTo: contentView.layoutMarginsGuide.leadingAnchor),
                control.trailingAnchor.constraint(equalTo: contentView.layoutMarginsGuide.trailingAnchor),
                control.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 10),
                control.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -10),
            ])
        }

        required init?(coder: NSCoder) { fatalError() }

        func configure(_ segment: Segment) {
            pick = segment.pick
            if control.numberOfSegments != segment.items.count || (0..<control.numberOfSegments).map({ control.titleForSegment(at: $0) }) != segment.items {
                control.removeAllSegments()
                for (i, item) in segment.items.enumerated() { control.insertSegment(withTitle: item, at: i, animated: false) }
            }
            control.selectedSegmentIndex = segment.selected
        }
    }
}

final class RunInPill: UIControl {
    private let glass = Glass.surface(interactive: true)
    private let icon = UIImageView()
    private let label = UILabel()

    override init(frame: CGRect) {
        super.init(frame: frame)
        glass.isUserInteractionEnabled = false
        glass.translatesAutoresizingMaskIntoConstraints = false
        addSubview(glass)
        icon.contentMode = .scaleAspectFit
        icon.tintColor = Palette.secondary
        label.font = Fonts.ui(.sansMedium, 13.5)
        label.textColor = Palette.secondary
        label.lineBreakMode = .byTruncatingTail
        let chevron = UIImageView(image: UIImage(systemName: "chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10, weight: .semibold)))
        chevron.tintColor = Palette.tertiary
        chevron.setContentCompressionResistancePriority(.required, for: .horizontal)
        let row = UIStackView(arrangedSubviews: [icon, label, chevron])
        row.spacing = 6
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            glass.topAnchor.constraint(equalTo: topAnchor),
            glass.bottomAnchor.constraint(equalTo: bottomAnchor),
            glass.leadingAnchor.constraint(equalTo: leadingAnchor),
            glass.trailingAnchor.constraint(equalTo: trailingAnchor),
            icon.widthAnchor.constraint(equalToConstant: 16),
            icon.heightAnchor.constraint(equalToConstant: 16),
            heightAnchor.constraint(equalToConstant: 32),
            widthAnchor.constraint(lessThanOrEqualToConstant: 300),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 9),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityLabel = "Run in"
        accessibilityIdentifier = "home-run-in"
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(icon image: UIImage?, text: String) {
        icon.image = image
        label.text = text
        accessibilityValue = text
    }

    override var isHighlighted: Bool {
        didSet { alpha = isHighlighted ? 0.7 : 1 }
    }
}
