import UIKit

final class AppearanceViewController: UIViewController, UICollectionViewDelegate {
    private let app: AppModel
    private var collectionView: UICollectionView!
    private var dataSource: UICollectionViewDiffableDataSource<String, Row>!
    private let theme = UISegmentedControl(items: ["System", "Light", "Dark"])
    private var wallpaperObserver: NSObjectProtocol?
    private var appToken: AnyObject?

    typealias Row = SettingsRow

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
        title = "Appearance"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .never
        theme.accessibilityIdentifier = "appearance-theme"
        theme.translatesAutoresizingMaskIntoConstraints = false
        theme.addAction(UIAction { [weak self] _ in self?.themePicked() }, for: .valueChanged)
        var config = UICollectionLayoutListConfiguration(appearance: .insetGrouped)
        config.backgroundColor = .clear
        let layout = UICollectionViewCompositionalLayout { section, environment in
            var c = config
            c.headerMode = section == 0 ? .none : .supplementary
            return .list(using: c, layoutEnvironment: environment)
        }
        collectionView = UICollectionView(frame: view.bounds, collectionViewLayout: layout)
        collectionView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        collectionView.backgroundColor = .clear
        collectionView.delegate = self
        view.addSubview(collectionView)

        let cell = SettingsRow.registration { [weak self] in
            guard let self else { return nil }
            return SettingsRow.Handlers(toggled: self.toggled, picked: self.picked, slid: self.slid)
        }
        let themeCell = UICollectionView.CellRegistration<UICollectionViewListCell, Row> { [weak self] cell, _, _ in
            guard let self, self.theme.superview !== cell.contentView else { return }
            cell.backgroundConfiguration = .clear()
            cell.contentView.addSubview(self.theme)
            NSLayoutConstraint.activate([
                self.theme.topAnchor.constraint(equalTo: cell.contentView.topAnchor),
                self.theme.bottomAnchor.constraint(equalTo: cell.contentView.bottomAnchor),
                self.theme.leadingAnchor.constraint(equalTo: cell.contentView.leadingAnchor),
                self.theme.trailingAnchor.constraint(equalTo: cell.contentView.trailingAnchor),
                self.theme.heightAnchor.constraint(equalToConstant: 40),
            ])
        }
        let header = UICollectionView.SupplementaryRegistration<UICollectionViewListCell>(elementKind: UICollectionView.elementKindSectionHeader) { [weak self] view, _, path in
            var c = UIListContentConfiguration.groupedHeader()
            c.text = self?.dataSource.snapshot().sectionIdentifiers[path.section]
            view.contentConfiguration = c
        }
        dataSource = UICollectionViewDiffableDataSource(collectionView: collectionView) { cv, path, row in
            row.id == "appearance:theme"
                ? cv.dequeueConfiguredReusableCell(using: themeCell, for: path, item: row)
                : cv.dequeueConfiguredReusableCell(using: cell, for: path, item: row)
        }
        dataSource.supplementaryViewProvider = { cv, _, path in
            cv.dequeueConfiguredReusableSupplementary(using: header, for: path)
        }
        reload()
        wallpaperObserver = NotificationCenter.default.addObserver(forName: WallpaperStore.didChange, object: nil, queue: .main) { [weak self] _ in
            if self?.sliding == false { self?.reload() }
        }
        appToken = app.observe { [weak self] in self?.reload() }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        if dataSource != nil { reload() }
        WallpaperSync.refresh(app)
    }

    private func themePicked() {
        let style = theme.selectedSegmentIndex
        UserDefaults.standard.set(style, forKey: "appearance")
        view.window?.overrideUserInterfaceStyle = UIUserInterfaceStyle(rawValue: style) ?? .unspecified
    }

    private func toggled(_ id: String, _ on: Bool) {
        if id == "wallpaper:sync" {
            WallpaperStore.syncWithMac = on
            WallpaperSync.refresh(app)
            return
        }
        var chat = WallpaperStore.chatBackground
        if id == "wallpaper:chats" { chat.enabled = on } else if id == "wallpaper:scrim" { chat.scrim = on } else { return }
        WallpaperStore.chatBackground = chat
    }

    private func picked(_ id: String, _ index: Int) {
        guard id == "wallpaper:placement" else { return }
        var chat = WallpaperStore.chatBackground
        chat.placement = WallpaperStore.ChatBackground.Placement.allCases[index]
        WallpaperStore.chatBackground = chat
    }

    // Rebuilding the rows mid-drag would replace the slider under the finger.
    private var sliding = false

    private func slid(_ id: String, _ value: Double) {
        var chat = WallpaperStore.chatBackground
        if id == "wallpaper:opacity" { chat.opacity = CGFloat(value) } else { chat.blur = CGFloat(value) }
        sliding = true
        WallpaperStore.chatBackground = chat
        sliding = false
    }

    private func wallpaperRows() -> [Row] {
        let syncing = WallpaperStore.syncWithMac
        let host = WallpaperSync.host(app)
        let follows = host.map { syncing ? "Follows \($0.name)\($0.online ? "" : " (offline)")" : "Use \($0.name)'s background and chat settings" }
        var rows = [Row(id: "wallpaper:sync", title: "Sync with Mac", subtitle: follows ?? "No Mac in this workspace", symbol: "laptopcomputer.and.iphone", accessory: .toggle(syncing), disabled: host == nil && !syncing)]
        if syncing, (app.client?.wallpaperHosts().count ?? 0) > 1 {
            rows.append(Row(id: "wallpaper:host", title: "Mac", subtitle: host?.name, symbol: "desktopcomputer"))
        }
        let set = WallpaperStore.isSet
        let choose = syncing ? "Wallpaper" : set ? "Change Wallpaper…" : "Choose Wallpaper…"
        rows.append(Row(id: "wallpaper:choose", title: choose, subtitle: set ? WallpaperStore.name : syncing ? "None on the Mac" : "Shown behind new chats and the sessions list", symbol: "photo", accessory: syncing ? .none : .disclosure, disabled: syncing))
        guard set else { return rows }
        let effect = WallpaperStore.effect
        rows.append(Row(id: "wallpaper:effect", title: "Effect", subtitle: "\(WallpaperStore.label(effect)) — \(WallpaperStore.detail(effect))", symbol: "wand.and.stars", accessory: syncing ? .none : .disclosure, disabled: syncing))
        if !syncing {
            rows.append(Row(id: "wallpaper:remove", title: "Remove Wallpaper", symbol: "trash", accessory: .none, destructive: true))
        }
        return rows
    }

    private func chatRows() -> [Row] {
        let syncing = WallpaperStore.syncWithMac
        let chat = WallpaperStore.chatBackground
        var rows = [Row(id: "wallpaper:chats", title: "Chat background", subtitle: "Show the artwork behind open conversations.", symbol: "bubble.left.and.text.bubble.right", accessory: .toggle(chat.enabled), disabled: syncing)]
        guard chat.enabled else { return rows }
        let placements = WallpaperStore.ChatBackground.Placement.allCases
        rows.append(Row(id: "wallpaper:placement", title: "Placement", subtitle: chat.placement.detail, symbol: "rectangle.portrait.topthird.inset.filled", accessory: .segmented(placements.map(\.label), placements.firstIndex(of: chat.placement) ?? 0), disabled: syncing))
        rows.append(Row(id: "wallpaper:opacity", title: "Opacity", symbol: "circle.lefthalf.filled", accessory: .slider(.init(value: Double(chat.opacity), max: 1, step: 0.01, scale: 100, unit: "%")), disabled: syncing))
        rows.append(Row(id: "wallpaper:blur", title: "Blur", symbol: "drop", accessory: .slider(.init(value: Double(chat.blur), max: Double(WallpaperStore.ChatBackground.blurMax), step: Double(WallpaperStore.ChatBackground.blurStep), scale: 1, unit: "px")), disabled: syncing))
        rows.append(Row(id: "wallpaper:scrim", title: "Scrim", subtitle: "Darkens the artwork toward the bottom so text stays readable.", symbol: "square.bottomhalf.filled", accessory: .toggle(chat.scrim), disabled: syncing))
        return rows
    }

    private func reload() {
        theme.selectedSegmentIndex = min(max(UserDefaults.standard.integer(forKey: "appearance"), 0), 2)
        var s = NSDiffableDataSourceSnapshot<String, Row>()
        s.appendSections(["Theme"])
        s.appendItems([Row(id: "appearance:theme", title: "Theme", symbol: "circle.lefthalf.filled", accessory: .none)])
        s.appendSections(["Wallpaper"])
        s.appendItems(wallpaperRows())
        if WallpaperStore.isSet {
            s.appendSections(["Chat background"])
            s.appendItems(chatRows())
        }
        dataSource.apply(s, animatingDifferences: false)
    }

    func collectionView(_ collectionView: UICollectionView, shouldHighlightItemAt path: IndexPath) -> Bool {
        dataSource.itemIdentifier(for: path)?.id != "appearance:theme"
    }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt path: IndexPath) {
        collectionView.deselectItem(at: path, animated: true)
        guard let row = dataSource.itemIdentifier(for: path), !row.disabled else { return }
        switch row.id {
        case "wallpaper:choose":
            WallpaperPicker.present(from: self)
        case "wallpaper:host":
            let sheet = UIAlertController(title: "Sync with Mac", message: nil, preferredStyle: .actionSheet)
            let current = WallpaperSync.host(app)?.id
            for host in app.client?.wallpaperHosts() ?? [] {
                let action = UIAlertAction(title: host.name, style: .default) { [weak self] _ in
                    guard let self else { return }
                    WallpaperStore.syncDeviceId = host.id
                    WallpaperSync.refresh(self.app)
                    self.reload()
                }
                action.setValue(host.id == current, forKey: "checked")
                sheet.addAction(action)
            }
            sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
            sheet.popoverPresentationController?.sourceView = collectionView.cellForItem(at: path)
            present(sheet, animated: true)
        case "wallpaper:effect":
            let sheet = UIAlertController(title: "Wallpaper Effect", message: nil, preferredStyle: .actionSheet)
            for e in WallpaperStore.allEffects {
                let action = UIAlertAction(title: WallpaperStore.label(e), style: .default) { _ in WallpaperStore.effect = e }
                action.setValue(e == WallpaperStore.effect, forKey: "checked")
                sheet.addAction(action)
            }
            sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
            sheet.popoverPresentationController?.sourceView = collectionView.cellForItem(at: path)
            present(sheet, animated: true)
        case "wallpaper:remove":
            WallpaperStore.remove()
        default:
            break
        }
    }
}
