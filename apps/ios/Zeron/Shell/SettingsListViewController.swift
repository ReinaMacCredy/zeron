import UIKit

struct SettingsSection: Hashable {
    let id: String
    var header: String?
    var footer: String?
    var rows: [SettingsRow]
    var card = true
}

/// One page of Settings: cards of rows with a name above and an explanation below.
class SettingsListViewController: UIViewController, UICollectionViewDelegate {
    private(set) var sections: [SettingsSection] = []
    private(set) lazy var list = SettingsListView(frame: .zero, collectionViewLayout: makeLayout())
    private var dataSource: UICollectionViewDiffableDataSource<String, String>!

    var rowPrefix: String { "settings" }

    func opened(_ row: SettingsRow, from cell: UICollectionViewCell?) {}
    func toggled(_ id: String, _ on: Bool) {}
    func picked(_ id: String, _ index: Int) {}
    func slid(_ id: String, _ value: Double) {}
    func pressed(_ id: String) {}
    func swipeActions(for row: SettingsRow, from cell: UICollectionViewCell?) -> UISwipeActionsConfiguration? { nil }
    func contextMenu(for row: SettingsRow) -> UIContextMenuConfiguration? { nil }
    func ownCell(for row: SettingsRow, at path: IndexPath) -> UICollectionViewCell? { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .never
        navigationItem.backButtonDisplayMode = .minimal
        list.frame = view.bounds
        list.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        list.backgroundColor = .clear
        list.topEdgeEffect.style = .soft
        list.delegate = self
        list.hasCard = { [weak self] in self?.section($0)?.card ?? false }
        view.addSubview(list)

        let cell = UICollectionView.CellRegistration<SettingsCell, SettingsRow> { [weak self] cell, _, row in
            if let self { cell.show(row, on: self) }
        }
        dataSource = UICollectionViewDiffableDataSource(collectionView: list) { [weak self] list, path, _ in
            guard let self, let row = self.row(at: path) else { return nil }
            return self.ownCell(for: row, at: path) ?? list.dequeueConfiguredReusableCell(using: cell, for: path, item: row)
        }
        let text = [UICollectionView.elementKindSectionHeader, UICollectionView.elementKindSectionFooter].map { kind in
            UICollectionView.SupplementaryRegistration<UICollectionViewListCell>(elementKind: kind) { [weak self] view, kind, path in
                self?.write(view, kind, path.section)
            }
        }
        dataSource.supplementaryViewProvider = { list, kind, path in
            list.dequeueConfiguredReusableSupplementary(using: text[kind == UICollectionView.elementKindSectionHeader ? 0 : 1], for: path)
        }
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (page: SettingsListViewController, _) in page.redraw() }
    }

    func show(_ next: [SettingsSection]) {
        guard dataSource != nil, next != sections else { return }
        let old = Dictionary(sections.flatMap { s in s.rows.map { (Self.key(s, $0), $0) } }) { first, _ in first }
        let texts = sections.map { [$0.header, $0.footer] }
        sections = next
        var snapshot = NSDiffableDataSourceSnapshot<String, String>()
        var changed: [String] = []
        for section in next {
            snapshot.appendSections([section.id])
            snapshot.appendItems(section.rows.map { Self.key(section, $0) }, toSection: section.id)
            changed += section.rows.compactMap { row in
                let key = Self.key(section, row)
                return old[key].map { $0 != row } == true ? key : nil
            }
        }
        snapshot.reconfigureItems(changed)
        let moved = snapshot.itemIdentifiers != dataSource.snapshot().itemIdentifiers
        dataSource.apply(snapshot, animatingDifferences: moved && view.window != nil)
        if texts != next.map({ [$0.header, $0.footer] }) { rewriteTexts() }
    }

    func row(at path: IndexPath) -> SettingsRow? {
        guard let section = section(path.section), section.rows.indices.contains(path.item) else { return nil }
        return section.rows[path.item]
    }

    private static func key(_ section: SettingsSection, _ row: SettingsRow) -> String { "\(section.id)/\(row.id)" }

    private func section(_ index: Int) -> SettingsSection? { sections.indices.contains(index) ? sections[index] : nil }

    func redraw() {
        var snapshot = dataSource.snapshot()
        snapshot.reconfigureItems(snapshot.itemIdentifiers)
        dataSource.apply(snapshot, animatingDifferences: false)
        rewriteTexts()
    }

    private func rewriteTexts() {
        for kind in [UICollectionView.elementKindSectionHeader, UICollectionView.elementKindSectionFooter] {
            for path in list.indexPathsForVisibleSupplementaryElements(ofKind: kind) {
                guard let view = list.supplementaryView(forElementKind: kind, at: path) as? UICollectionViewListCell else { continue }
                write(view, kind, path.section)
            }
        }
        list.collectionViewLayout.invalidateLayout()
    }

    private func write(_ view: UICollectionViewListCell, _ kind: String, _ index: Int) {
        let header = kind == UICollectionView.elementKindSectionHeader
        var c = header ? UIListContentConfiguration.header() : UIListContentConfiguration.footer()
        c.axesPreservingSuperviewLayoutMargins = []
        if header {
            c.text = section(index)?.header
            c.textProperties.font = SettingsStyle.headerFont
            c.textProperties.color = Palette.secondary
            c.textProperties.transform = .none
        } else {
            c.attributedText = section(index)?.footer.map(SettingsStyle.note)
        }
        c.directionalLayoutMargins = NSDirectionalEdgeInsets(
            top: header ? gap(above: index) : 8, leading: SettingsStyle.inset, bottom: header ? 9 : index == sections.count - 1 ? 32 : 0, trailing: SettingsStyle.inset
        )
        view.contentConfiguration = c
    }

    private func gap(above index: Int) -> CGFloat {
        index == 0 ? 24 : section(index - 1)?.footer == nil ? 32 : 38
    }

    private func makeLayout() -> UICollectionViewLayout {
        UICollectionViewCompositionalLayout { [weak self] index, environment in
            let shown = self?.section(index)
            var config = UICollectionLayoutListConfiguration(appearance: .insetGrouped)
            config.backgroundColor = .clear
            config.headerMode = shown?.header == nil ? .none : .supplementary
            config.footerMode = shown?.footer == nil ? .none : .supplementary
            config.headerTopPadding = 0
            config.showsSeparators = false
            config.trailingSwipeActionsConfigurationProvider = { path in
                guard let self, let row = self.row(at: path) else { return nil }
                return self.swipeActions(for: row, from: self.list.cellForItem(at: path))
            }
            let section = NSCollectionLayoutSection.list(using: config, layoutEnvironment: environment)
            section.contentInsets.top = shown?.header == nil ? self?.gap(above: index) ?? 0 : 0
            section.contentInsets.bottom = shown?.footer == nil && index == (self?.sections.count ?? 0) - 1 ? 32 : 0
            return section
        }
    }

    func collectionView(_ collectionView: UICollectionView, shouldHighlightItemAt path: IndexPath) -> Bool {
        row(at: path)?.opens ?? false
    }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt path: IndexPath) {
        collectionView.deselectItem(at: path, animated: true)
        guard let row = row(at: path), row.opens else { return }
        opened(row, from: collectionView.cellForItem(at: path))
    }

    func collectionView(_ collectionView: UICollectionView, contextMenuConfigurationForItemsAt paths: [IndexPath], point: CGPoint) -> UIContextMenuConfiguration? {
        paths.first.flatMap { row(at: $0) }.flatMap { contextMenu(for: $0) }
    }
}

final class SettingsListView: UICollectionView {
    var hasCard: (Int) -> Bool = { _ in true }
    private var borders: [CardBorder] = []

    override func layoutSubviews() {
        super.layoutSubviews()
        let cards = (0..<numberOfSections).compactMap { section -> CGRect? in
            let rows = numberOfItems(inSection: section)
            guard rows > 0, hasCard(section),
                  let first = layoutAttributesForItem(at: IndexPath(item: 0, section: section)),
                  let last = layoutAttributesForItem(at: IndexPath(item: rows - 1, section: section)) else { return nil }
            return first.frame.union(last.frame)
        }
        while borders.count < cards.count {
            let border = CardBorder()
            borders.append(border)
            addSubview(border)
        }
        for (index, border) in borders.enumerated() {
            border.isHidden = index >= cards.count
            if index < cards.count { border.frame = cards[index] }
        }
        for path in indexPathsForVisibleItems {
            (cellForItem(at: path) as? SettingsCardCell)?.isLast = path.item == numberOfItems(inSection: path.section) - 1
        }
    }
}

/// The hairline round a card. A list cell can only stroke itself, which would double the line between rows.
final class CardBorder: UIView {
    init() {
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        layer.cornerRadius = SettingsStyle.radius
        layer.cornerCurve = .continuous
        layer.borderWidth = 1
        layer.zPosition = 1
        paint()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (border: CardBorder, _) in border.paint() }
    }

    required init?(coder: NSCoder) { fatalError() }

    private func paint() { layer.borderColor = Palette.hairline.resolvedColor(with: traitCollection).cgColor }
}
