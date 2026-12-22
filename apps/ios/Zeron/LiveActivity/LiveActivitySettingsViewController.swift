import SwiftUI
import UIKit

final class LiveActivitySettingsViewController: UIViewController, UICollectionViewDelegate {
    private var collectionView: UICollectionView!
    private var dataSource: UICollectionViewDiffableDataSource<String, SettingsRow>!
    private let preview = LiveActivityPreviewModel()
    private var pushObserver: NSObjectProtocol?
    private static let footer = "iOS ends a Live Activity after 8 hours. Zeron starts a new one the next time you open it."

    init() {
        super.init(nibName: nil, bundle: nil)
        title = "Live Activity"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .never
        var config = UICollectionLayoutListConfiguration(appearance: .insetGrouped)
        config.backgroundColor = .clear
        config.headerMode = .supplementary
        config.footerMode = .supplementary
        collectionView = UICollectionView(frame: view.bounds, collectionViewLayout: UICollectionViewCompositionalLayout.list(using: config))
        collectionView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        collectionView.backgroundColor = .clear
        collectionView.topEdgeEffect.style = .soft
        collectionView.delegate = self
        view.addSubview(collectionView)

        let cell = SettingsRow.registration { [weak self] in
            guard let self else { return nil }
            return SettingsRow.Handlers(toggled: self.toggled, picked: self.picked)
        }
        let model = preview
        let preview = UICollectionView.CellRegistration<UICollectionViewListCell, SettingsRow> { cell, _, _ in
            cell.contentConfiguration = UIHostingConfiguration { LiveActivityPreview(model: model) }
                .margins(.all, 0)
            var bg = UIBackgroundConfiguration.listGroupedCell()
            bg.backgroundColor = Palette.elevated
            cell.backgroundConfiguration = bg
        }
        let header = UICollectionView.SupplementaryRegistration<UICollectionViewListCell>(elementKind: UICollectionView.elementKindSectionHeader) { [weak self] view, _, path in
            var c = UIListContentConfiguration.groupedHeader()
            c.text = path.section < 2 ? nil : self?.dataSource.snapshot().sectionIdentifiers[path.section]
            view.contentConfiguration = c
        }
        let footer = UICollectionView.SupplementaryRegistration<UICollectionViewListCell>(elementKind: UICollectionView.elementKindSectionFooter) { [weak self] view, _, path in
            var c = UIListContentConfiguration.groupedFooter()
            c.text = path.section == (self?.dataSource.snapshot().numberOfSections ?? 0) - 1 ? Self.footer : nil
            view.contentConfiguration = c
        }
        dataSource = UICollectionViewDiffableDataSource(collectionView: collectionView) { cv, path, row in
            row.id == "preview"
                ? cv.dequeueConfiguredReusableCell(using: preview, for: path, item: row)
                : cv.dequeueConfiguredReusableCell(using: cell, for: path, item: row)
        }
        dataSource.supplementaryViewProvider = { cv, kind, path in
            kind == UICollectionView.elementKindSectionFooter
                ? cv.dequeueConfiguredReusableSupplementary(using: footer, for: path)
                : cv.dequeueConfiguredReusableSupplementary(using: header, for: path)
        }
        reload()
        pushObserver = NotificationCenter.default.addObserver(forName: LiveActivityPush.didChange, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.reload() }
        }
    }

    deinit {
        pushObserver.map(NotificationCenter.default.removeObserver)
    }

    func collectionView(_ collectionView: UICollectionView, shouldSelectItemAt indexPath: IndexPath) -> Bool { false }

    private func reload() {
        let p = LiveActivityPrefs.current
        preview.prefs = p
        let off = !p.enabled
        let pushed = LiveActivityPush.accepted != nil
        var s = NSDiffableDataSourceSnapshot<String, SettingsRow>()
        s.appendSections(["Preview", "Live Activity", "Show", "Alerts, and when done"])
        s.appendItems([SettingsRow(id: "preview", title: "Preview", symbol: "")], toSection: "Preview")
        s.appendItems([
            SettingsRow(id: "enabled", title: "Live Activity", subtitle: "Dynamic Island and Lock Screen", symbol: "platter.filled.top.iphone", accessory: .toggle(p.enabled)),
            SettingsRow(id: "push", title: "Background updates", subtitle: pushed
                ? "The card stays current while Zeron is closed"
                : LiveActivityPush.entitled
                ? "Turns on with the next Live Activity"
                : "This build can't get them. The card turns gray and says when it last heard.", symbol: "antenna.radiowaves.left.and.right", accessory: .value(pushed ? "On" : "Off"), disabled: off),
        ], toSection: "Live Activity")
        s.appendItems([
            SettingsRow(id: "which", title: "Sessions", symbol: "line.3.horizontal.decrease", accessory: .segmented(["All", "Pinned", "Asks"], LiveActivityPrefs.Which.allCases.firstIndex(of: p.which) ?? 0), disabled: off),
            SettingsRow(id: "lockHide", title: "Hide titles when locked", subtitle: "Shows project and branch", symbol: "lock", accessory: .toggle(p.lockHide), disabled: off),
        ], toSection: "Show")
        s.appendItems([
            SettingsRow(id: "alertAsk", title: "Expand when a session needs you", symbol: "questionmark.bubble", accessory: .toggle(p.alertAsk), disabled: off),
            SettingsRow(id: "endAfter", title: "Keep showing", symbol: "timer", accessory: .segmented(["No", "15 min", "1 hour"], LiveActivityPrefs.EndAfter.allCases.firstIndex(of: p.endAfter) ?? 0), disabled: off),
        ], toSection: "Alerts, and when done")
        dataSource.apply(s, animatingDifferences: false)
    }

    private func toggled(_ id: String, _ on: Bool) {
        var p = LiveActivityPrefs.current
        switch id {
        case "enabled": p.enabled = on
        case "lockHide": p.lockHide = on
        case "alertAsk": p.alertAsk = on
        default: return
        }
        LiveActivityPrefs.current = p
        reload()
    }

    private func picked(_ id: String, _ index: Int) {
        var p = LiveActivityPrefs.current
        switch id {
        case "which": p.which = LiveActivityPrefs.Which.allCases[index]
        case "endAfter": p.endAfter = LiveActivityPrefs.EndAfter.allCases[index]
        default: return
        }
        LiveActivityPrefs.current = p
        reload()
    }
}
