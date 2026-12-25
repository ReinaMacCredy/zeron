import UIKit

/// The picture of a plugin, a server or a skill, on its tile.
struct ManageArt: Equatable {
    enum Source: Equatable {
        case symbol(String)
        case asset(String)
        case svg(String)
    }

    var source: Source
    var tint = Palette.text
    /// A dot at the corner: something is wanted of the person, or wrong.
    var badge: UIColor?

    private static var drawn: [String: UIImage] = [:]

    func image(side: CGFloat) -> UIImage? {
        switch source {
        case let .symbol(name):
            return UIImage(systemName: name, withConfiguration: UIImage.SymbolConfiguration(pointSize: side * 0.86, weight: .medium))
        case let .asset(name):
            return UIImage(named: name)
        case let .svg(svg):
            let key = "\(side)" + svg
            if let hit = Self.drawn[key] { return hit }
            guard let png = svgIconPng(svg: Data(svg.utf8), side: UInt32(side * 3)), let image = UIImage(data: png, scale: 3) else { return nil }
            // Without a colour of its own it takes the text's, or it would be black on black.
            let own = svg.range(of: "#(?!000(000)?\\b)[0-9a-fA-F]{3,8}\\b|rgb\\(|<image|Gradient", options: .regularExpression) != nil
            let shown = image.withRenderingMode(own ? .alwaysOriginal : .alwaysTemplate)
            Self.drawn[key] = shown
            return shown
        }
    }
}

final class ManageTile: UIView {
    private let side: CGFloat
    /// (A view of its own: a layer's border is drawn over all that stands in it, the dot too.)
    private let well = UIView()
    private let picture = UIImageView()
    private let ring = UIView()
    private let dot = UIView()

    /// `ground` is what it stands on, and shows round its dot.
    init(side: CGFloat, on ground: UIColor = Palette.background) {
        self.side = side
        super.init(frame: CGRect(x: 0, y: 0, width: side, height: side))
        isUserInteractionEnabled = false
        well.backgroundColor = Palette.elevated
        well.layer.cornerRadius = (side * 0.31).rounded()
        well.layer.cornerCurve = .continuous
        well.layer.borderWidth = 1
        ring.backgroundColor = ground
        ring.layer.cornerRadius = 6.5
        dot.layer.cornerRadius = 4
        for v in [well, picture, ring, dot] { addSubview(v) }
        translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([widthAnchor.constraint(equalToConstant: side), heightAnchor.constraint(equalToConstant: side)])
        paint()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (tile: ManageTile, _) in tile.paint() }
    }

    required init?(coder: NSCoder) { fatalError() }

    private func paint() { well.layer.borderColor = Palette.hairline.resolvedColor(with: traitCollection).cgColor }

    func show(_ art: ManageArt, faded: Bool = false) {
        picture.image = art.image(side: (side / 2).rounded())
        picture.contentMode = if case .symbol = art.source { .center } else { .scaleAspectFit }
        picture.tintColor = art.tint
        picture.alpha = faded ? 0.35 : 1
        for v in [ring, dot] { v.isHidden = art.badge == nil }
        dot.backgroundColor = art.badge
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let inner = (side / 2).rounded()
        well.frame = bounds
        picture.frame = CGRect(x: (side - inner) / 2, y: (side - inner) / 2, width: inner, height: inner)
        ring.frame = CGRect(x: side - 10, y: -3, width: 13, height: 13)
        dot.frame = ring.frame.insetBy(dx: 2.5, dy: 2.5)
    }
}

/// One line about a plugin, a server, a service to add or a skill.
struct ManageRow: Equatable {
    enum Trailing: Equatable {
        case none
        case toggle(Bool)
        case chip(String)
        case add
        case busy
        case marks([String])
    }

    let id: String
    var art: ManageArt
    var title: String
    var detail: String
    var detailColor = Palette.secondary
    var faded = false
    var trailing = Trailing.none
}

enum ManageStyle {
    static var title: UIFont { Fonts.ui(.sansMedium, TypeScale.size(17)) }
    static var detail: UIFont { PaneFont.ui(.sans, 14.5) }
    static let inset: CGFloat = 20
    static let tile: CGFloat = 42
    static let lead = inset + tile + 13

    static func chip(_ text: String, height: CGFloat = 30, press: (() -> Void)? = nil) -> UIButton {
        var c = UIButton.Configuration.plain()
        c.contentInsets = .init(top: 0, leading: 12, bottom: 0, trailing: 12)
        c.background.backgroundColor = Palette.controlFillStrong
        c.background.cornerRadius = height / 2
        c.attributedTitle = AttributedString(text, attributes: AttributeContainer([.font: PaneFont.ui(.sansMedium, 15), .foregroundColor: Palette.text]))
        let button = UIButton(configuration: c, primaryAction: press.map { press in UIAction { _ in press() } })
        button.heightAnchor.constraint(equalToConstant: height).isActive = true
        button.setContentHuggingPriority(.required, for: .horizontal)
        button.setContentCompressionResistancePriority(.required, for: .horizontal)
        return button
    }
}

/// The rows of the Plugins page and of its search, with the page's own views between them.
final class ManageList: UICollectionView, UICollectionViewDelegate {
    enum Line: Equatable {
        case own(String)
        case head(String, Int?)
        case row(ManageRow)
        case wait(Int)

        var id: String {
            switch self {
            case let .own(name): "own:" + name
            case let .head(text, _): "head:" + text
            case let .row(row): "row:" + row.id
            case let .wait(index): "wait:\(index)"
            }
        }
    }

    /// The page's own views, by name.
    var own: [String: UIView] = [:]
    var onOpen: ((ManageRow) -> Void)?
    var onToggle: ((ManageRow, Bool) -> Void)?
    var onChip: ((ManageRow) -> Void)?
    private var lines: [String: Line] = [:]
    /// The headings that follow rows, and stand off from them.
    private var apart: Set<String> = []
    private var source: UICollectionViewDiffableDataSource<Int, String>!

    init() {
        var config = UICollectionLayoutListConfiguration(appearance: .plain)
        config.backgroundColor = .clear
        config.showsSeparators = false
        super.init(frame: .zero, collectionViewLayout: UICollectionViewCompositionalLayout.list(using: config))
        backgroundColor = .clear
        alwaysBounceVertical = true
        showsVerticalScrollIndicator = false
        selfSizingInvalidation = .enabledIncludingConstraints
        delegate = self
        let row = UICollectionView.CellRegistration<ManageRowCell, ManageRow> { [weak self] cell, _, row in
            cell.onToggle = { self?.onToggle?(row, $0) }
            cell.onChip = { self?.onChip?(row) }
            cell.show(row)
        }
        let head = UICollectionView.CellRegistration<ManageHeadCell, Line> { [weak self] cell, _, line in
            if case let .head(text, count) = line { cell.show(text, count, apart: self?.apart.contains(line.id) == true) }
        }
        let wait = UICollectionView.CellRegistration<ManageWaitCell, Int> { cell, _, index in cell.show(index) }
        let host = UICollectionView.CellRegistration<ManageHostCell, String> { [weak self] cell, _, name in
            if let view = self?.own[name] { cell.host(view) }
        }
        source = UICollectionViewDiffableDataSource(collectionView: self) { [weak self] list, path, id in
            switch self?.lines[id] {
            case let .row(item): list.dequeueConfiguredReusableCell(using: row, for: path, item: item)
            case let .wait(index): list.dequeueConfiguredReusableCell(using: wait, for: path, item: index)
            case let .own(name): list.dequeueConfiguredReusableCell(using: host, for: path, item: name)
            case let line?: list.dequeueConfiguredReusableCell(using: head, for: path, item: line)
            case nil: nil
            }
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ next: [Line], animated: Bool) {
        var seen = Set<String>()
        let next = next.filter { seen.insert($0.id).inserted }
        let before = lines, stood = apart
        lines = Dictionary(uniqueKeysWithValues: next.map { ($0.id, $0) })
        apart = Set(zip(next, next.dropFirst()).compactMap { above, line in
            if case .row = above, case .head = line { line.id } else { nil }
        })
        let order = next.map(\.id)
        var snapshot = NSDiffableDataSourceSnapshot<Int, String>()
        snapshot.appendSections([0])
        snapshot.appendItems(order)
        let old = Set(source.snapshot().itemIdentifiers)
        snapshot.reconfigureItems(order.filter { old.contains($0) && (before[$0] != lines[$0] || stood.contains($0) != apart.contains($0)) })
        source.apply(snapshot, animatingDifferences: animated && window != nil && !UIAccessibility.isReduceMotionEnabled)
    }

    /// Draws a row again as it was: a switch the computer refused has moved under the finger.
    func putBack(_ id: String) {
        var snapshot = source.snapshot()
        guard snapshot.itemIdentifiers.contains("row:" + id) else { return }
        snapshot.reconfigureItems(["row:" + id])
        source.apply(snapshot, animatingDifferences: false)
    }

    /// The rows under the tabs come in anew; the tabs stay as they are.
    func fadeIn(under name: String) {
        layoutIfNeeded()
        for path in indexPathsForVisibleItems where source.itemIdentifier(for: path) != "own:" + name {
            guard let cell = cellForItem(at: path) else { continue }
            cell.alpha = 0
            UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.16, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) { cell.alpha = 1 }
        }
    }

    private func row(at path: IndexPath) -> ManageRow? {
        guard let id = source.itemIdentifier(for: path), case let .row(row) = lines[id] else { return nil }
        return row
    }

    func collectionView(_ collectionView: UICollectionView, shouldHighlightItemAt path: IndexPath) -> Bool { row(at: path) != nil }

    func collectionView(_ collectionView: UICollectionView, shouldSelectItemAt path: IndexPath) -> Bool { row(at: path) != nil }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt path: IndexPath) {
        deselectItem(at: path, animated: true)
        if let row = row(at: path) { onOpen?(row) }
    }
}

final class ManageRowCell: UICollectionViewListCell {
    var onToggle: ((Bool) -> Void)?
    var onChip: (() -> Void)?
    private let tile = ManageTile(side: ManageStyle.tile)
    private let title = UILabel()
    private let detail = UILabel()
    private let end = UIStackView()
    private lazy var toggle: UISwitch = {
        let toggle = UISwitch()
        toggle.onTintColor = Palette.accent
        toggle.addAction(UIAction { [weak self, weak toggle] _ in
            if let toggle { self?.onToggle?(toggle.isOn) }
        }, for: .valueChanged)
        return toggle
    }()
    private var shown: ManageRow?

    override init(frame: CGRect) {
        super.init(frame: frame)
        title.textColor = Palette.text
        let words = UIStackView(arrangedSubviews: [title, detail])
        words.axis = .vertical
        words.spacing = 3
        words.setContentHuggingPriority(.defaultLow, for: .horizontal)
        end.alignment = .center
        end.spacing = 4
        end.setContentHuggingPriority(.required, for: .horizontal)
        end.setContentCompressionResistancePriority(.required, for: .horizontal)
        let row = UIStackView(arrangedSubviews: [tile, words, end])
        row.alignment = .center
        row.spacing = 13
        row.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(row)
        let height = contentView.heightAnchor.constraint(greaterThanOrEqualToConstant: 58)
        height.priority = UILayoutPriority(999)
        NSLayoutConstraint.activate([
            height,
            row.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 8),
            row.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -8),
            row.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: ManageStyle.inset),
            row.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -ManageStyle.inset),
        ])
        accessibilityTraits = .button
    }

    required init?(coder: NSCoder) { fatalError() }

    override func updateConfiguration(using state: UICellConfigurationState) {
        var background = UIBackgroundConfiguration.clear()
        background.backgroundColor = state.isHighlighted ? Palette.controlFill : .clear
        backgroundConfiguration = background
    }

    func show(_ row: ManageRow) {
        let live = shown?.id == row.id && window != nil
        tile.show(row.art, faded: row.faded)
        title.font = ManageStyle.title
        title.text = row.title
        detail.font = ManageStyle.detail
        detail.text = row.detail
        detail.textColor = row.detailColor
        detail.isHidden = row.detail.isEmpty
        detail.numberOfLines = traitCollection.preferredContentSizeCategory.isAccessibilityCategory ? 2 : 1
        if case let .toggle(on) = row.trailing, toggle.isOn != on { toggle.setOn(on, animated: live) }
        if shown?.trailing != row.trailing || !live { fill(row) }
        shown = row
        accessibilityIdentifier = "plugins-row-\(row.id)"
        accessibilityLabel = [row.title, row.detail].filter { !$0.isEmpty }.joined(separator: ", ")
    }

    private func fill(_ row: ManageRow) {
        if case .toggle = row.trailing, toggle.superview === end {
            toggle.accessibilityIdentifier = "toggle-\(row.id)"
            toggle.accessibilityLabel = row.title
            return
        }
        end.arrangedSubviews.forEach { $0.removeFromSuperview() }
        switch row.trailing {
        case .none:
            break
        case .toggle:
            toggle.accessibilityIdentifier = "toggle-\(row.id)"
            toggle.accessibilityLabel = row.title
            end.addArrangedSubview(toggle)
        case let .chip(text):
            let chip = ManageStyle.chip(text) { [weak self] in self?.onChip?() }
            chip.accessibilityIdentifier = "chip-\(row.id)"
            end.addArrangedSubview(chip)
        case .add:
            end.addArrangedSubview(mark(UIImage(systemName: "plus", withConfiguration: UIImage.SymbolConfiguration(pointSize: 16, weight: .medium)), side: 26))
        case .busy:
            let spinner = UIActivityIndicatorView(style: .medium)
            spinner.startAnimating()
            end.addArrangedSubview(spinner)
        case let .marks(agents):
            for agent in agents { end.addArrangedSubview(mark(BrandMarks.image(for: agent, side: 15), side: 15)) }
        }
        end.isHidden = end.arrangedSubviews.isEmpty
    }

    private func mark(_ image: UIImage?, side: CGFloat) -> UIImageView {
        let view = UIImageView(image: image)
        view.tintColor = Palette.secondary
        view.contentMode = .center
        NSLayoutConstraint.activate([view.widthAnchor.constraint(equalToConstant: side), view.heightAnchor.constraint(equalToConstant: side)])
        return view
    }
}

private final class ManageHeadCell: UICollectionViewListCell {
    private let label = UILabel()
    private var top: NSLayoutConstraint!

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundConfiguration = .clear()
        label.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(label)
        top = label.topAnchor.constraint(equalTo: contentView.topAnchor)
        let bottom = label.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -8)
        bottom.priority = UILayoutPriority(999)
        NSLayoutConstraint.activate([
            top, bottom,
            label.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: ManageStyle.inset),
            label.trailingAnchor.constraint(lessThanOrEqualTo: contentView.trailingAnchor, constant: -ManageStyle.inset),
        ])
        accessibilityTraits = .header
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ text: String, _ count: Int?, apart: Bool) {
        let words = NSMutableAttributedString(string: text, attributes: [.font: SettingsStyle.headerFont, .foregroundColor: Palette.secondary])
        if let count {
            words.append(NSAttributedString(string: "  \(count)", attributes: [.font: Fonts.ui(.sansMedium, SettingsStyle.rowSize), .foregroundColor: Palette.tertiary]))
        }
        label.attributedText = words
        top.constant = apart ? 22 : 6
    }
}

private final class ManageWaitCell: UICollectionViewListCell {
    private let bars = [UIView(), UIView(), UIView()]
    private var widths: (CGFloat, CGFloat) = (0, 0)

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundConfiguration = .clear()
        for bar in bars {
            bar.backgroundColor = Palette.controlFill
            bar.layer.cornerCurve = .continuous
            contentView.addSubview(bar)
        }
        accessibilityIdentifier = "plugins-waiting"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = 60
        return attrs
    }

    func show(_ index: Int) {
        widths = [(96, 200), (120, 176), (84, 214), (140, 190), (110, 220), (128, 168), (100, 204)][index % 7]
        setNeedsLayout()
        contentView.breathe()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let middle = contentView.bounds.midY
        bars[0].frame = CGRect(x: ManageStyle.inset, y: middle - ManageStyle.tile / 2, width: ManageStyle.tile, height: ManageStyle.tile)
        bars[1].frame = CGRect(x: ManageStyle.lead, y: middle - 14, width: widths.0, height: 11)
        bars[2].frame = CGRect(x: ManageStyle.lead, y: middle + 7, width: widths.1, height: 9)
        bars[0].layer.cornerRadius = 13
        bars[1].layer.cornerRadius = 5.5
        bars[2].layer.cornerRadius = 4.5
    }
}

private final class ManageHostCell: UICollectionViewListCell {
    private weak var held: UIView?

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundConfiguration = .clear()
    }

    required init?(coder: NSCoder) { fatalError() }

    func host(_ view: UIView) {
        guard held !== view || view.superview !== contentView else { return }
        if held?.superview === contentView { held?.removeFromSuperview() }
        held = view
        view.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(view)
        let bottom = view.bottomAnchor.constraint(equalTo: contentView.bottomAnchor)
        bottom.priority = UILayoutPriority(999)
        NSLayoutConstraint.activate([
            view.topAnchor.constraint(equalTo: contentView.topAnchor),
            view.leadingAnchor.constraint(equalTo: contentView.leadingAnchor),
            view.trailingAnchor.constraint(equalTo: contentView.trailingAnchor),
            bottom,
        ])
    }
}

/// A solid card with a hairline round it.
class ManageCard: UIView {
    init(radius: CGFloat) {
        super.init(frame: .zero)
        backgroundColor = Palette.elevated
        layer.cornerRadius = radius
        layer.cornerCurve = .continuous
        layer.borderWidth = 1
        edge()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (card: ManageCard, _) in card.edge() }
    }

    required init?(coder: NSCoder) { fatalError() }

    private func edge() { layer.borderColor = Palette.hairline.resolvedColor(with: traitCollection).cgColor }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        edge()
    }
}

/// What a part of the page says when it has no rows, in a card.
final class ManageMessage: UIView {
    private let title = UILabel()
    private let detail = UILabel()
    private let stack = UIStackView()
    private var button: UIButton?

    init() {
        super.init(frame: .zero)
        let card = ManageCard(radius: 22)
        title.textColor = Palette.text
        detail.textColor = Palette.secondary
        for label in [title, detail] {
            label.numberOfLines = 0
            stack.addArrangedSubview(label)
        }
        stack.axis = .vertical
        stack.alignment = .leading
        stack.spacing = 4
        for v in [card, stack] as [UIView] { v.translatesAutoresizingMaskIntoConstraints = false }
        addSubview(card)
        card.addSubview(stack)
        NSLayoutConstraint.activate([
            card.topAnchor.constraint(equalTo: topAnchor, constant: 6),
            card.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -8),
            card.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 16),
            card.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -16),
            stack.topAnchor.constraint(equalTo: card.topAnchor, constant: 16),
            stack.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -16),
            stack.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 18),
            stack.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -18),
        ])
        accessibilityIdentifier = "plugins-message"
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ text: String, _ more: String, action: String? = nil, press: (() -> Void)? = nil) {
        title.font = Fonts.ui(.sansMedium, TypeScale.size(16.5))
        title.text = text
        detail.font = ManageStyle.detail
        detail.text = more
        button?.removeFromSuperview()
        button = nil
        guard let action, let press else { return }
        let next = ManageStyle.chip(action, height: 34, press: press)
        next.accessibilityIdentifier = "plugins-message-action"
        stack.addArrangedSubview(next)
        stack.setCustomSpacing(12, after: detail)
        button = next
    }
}

/// The agents whose skills are shown, one of them or all.
final class AgentChips: UIView {
    struct Chip: Equatable {
        let id: String?
        let name: String
        let count: Int
    }

    var onPick: ((String?) -> Void)?
    private let scroll = FadingScrollView()
    private let row = UIStackView()
    private var shown: (chips: [Chip], on: String?)?

    init() {
        super.init(frame: .zero)
        scroll.showsHorizontalScrollIndicator = false
        scroll.contentInset = UIEdgeInsets(top: 0, left: ManageStyle.inset, bottom: 0, right: ManageStyle.inset)
        row.spacing = 7
        for v in [scroll, row] as [UIView] { v.translatesAutoresizingMaskIntoConstraints = false }
        addSubview(scroll)
        scroll.addSubview(row)
        NSLayoutConstraint.activate([
            scroll.topAnchor.constraint(equalTo: topAnchor),
            scroll.leadingAnchor.constraint(equalTo: leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: trailingAnchor),
            scroll.heightAnchor.constraint(equalToConstant: 32),
            scroll.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -8),
            row.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            row.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            row.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
            row.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
            row.heightAnchor.constraint(equalToConstant: 32),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ chips: [Chip], on: String?) {
        guard shown?.chips != chips || shown?.on != on else { return }
        shown = (chips, on)
        row.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for chip in chips { row.addArrangedSubview(button(chip, on: chip.id == on)) }
    }

    private func button(_ chip: Chip, on: Bool) -> UIButton {
        var c = UIButton.Configuration.plain()
        c.contentInsets = .init(top: 0, leading: 12, bottom: 0, trailing: 12)
        c.background.backgroundColor = on ? Palette.controlFillStrong : .clear
        c.background.cornerRadius = 16
        c.imagePadding = 7
        c.image = chip.id.flatMap { BrandMarks.image(for: $0, side: 14) }
        c.baseForegroundColor = on ? Palette.text : Palette.secondary
        c.titleLineBreakMode = .byClipping
        var name = AttributedString(chip.name + " ", attributes: AttributeContainer([.font: PaneFont.ui(.sansMedium, 15), .foregroundColor: on ? Palette.text : Palette.secondary]))
        name += AttributedString(" \(chip.count)", attributes: AttributeContainer([.font: PaneFont.ui(.sansMedium, 14), .foregroundColor: Palette.tertiary]))
        c.attributedTitle = name
        let button = UIButton(configuration: c, primaryAction: UIAction { [weak self] _ in self?.onPick?(chip.id) })
        button.accessibilityIdentifier = "plugins-agent-\(chip.id ?? "all")"
        button.accessibilityLabel = "\(chip.name), \(chip.count)"
        button.accessibilityTraits = on ? [.button, .selected] : .button
        return button
    }
}
