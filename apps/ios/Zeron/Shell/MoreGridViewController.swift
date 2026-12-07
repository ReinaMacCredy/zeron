import UIKit

final class MoreGridViewController: UIViewController {
    private let app: AppModel
    private let scroll = UIScrollView()
    private lazy var tasksTile = MoreTile(name: "Tasks", symbol: "checklist", tone: Palette.projectDots[2], identifier: "more-tile-tasks")
    private var token: AnyObject?

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .never
        navigationItem.backButtonTitle = "More"
        let gear = UIBarButtonItem(image: UIImage(systemName: "gearshape"), primaryAction: UIAction { [weak self] _ in
            self?.mainShell?.presentSettings()
        })
        gear.accessibilityLabel = "Settings"
        gear.accessibilityIdentifier = "more-settings"
        navigationItem.rightBarButtonItem = gear

        tasksTile.addAction(UIAction { [weak self] _ in self?.pushTasks(animated: true) }, for: .touchUpInside)
        let hold = UILongPressGestureRecognizer(target: self, action: #selector(held(_:)))
        hold.minimumPressDuration = 0.52
        tasksTile.addGestureRecognizer(hold)
        tasksTile.accessibilityCustomActions = [UIAccessibilityCustomAction(name: "Pin to Tab Bar") { [weak self] _ in
            self?.togglePin()
            return true
        }]
        let tiles = [
            tasksTile,
            tile("Pull requests", "arrow.triangle.pull", 5, "more-tile-pull-requests") { [weak self] in
                guard let self else { return }
                self.navigationController?.pushViewController(PullRequestsViewController(app: self.app), animated: true)
            },
            tile("Devices", "desktopcomputer", 0, "more-tile-devices") { [weak self] in
                guard let self else { return }
                self.navigationController?.pushViewController(DevicesViewController(app: self.app), animated: true)
            },
            tile("Usage", "gauge.with.dots.needle.67percent", 4, "more-tile-usage") { [weak self] in self?.openUsage() },
            tile("Docs", "book", 7, "more-tile-docs") { [weak self] in
                self?.navigationController?.pushViewController(DocsViewController(), animated: true)
            },
        ]
        let column = UIStackView()
        column.axis = .vertical
        column.spacing = 16
        column.translatesAutoresizingMaskIntoConstraints = false
        for start in stride(from: 0, to: tiles.count, by: 2) {
            let pair: [UIView] = start + 1 < tiles.count ? [tiles[start], tiles[start + 1]] : [tiles[start], UIView()]
            let row = UIStackView(arrangedSubviews: pair)
            row.distribution = .fillEqually
            row.spacing = 16
            row.heightAnchor.constraint(equalToConstant: 112).isActive = true
            column.addArrangedSubview(row)
        }
        let hint = UILabel()
        hint.text = "Tap and hold Tasks to pin it to the tab bar"
        hint.font = Fonts.ui(.sans, 12.5)
        hint.textColor = Palette.tertiary
        hint.textAlignment = .center
        hint.numberOfLines = 0
        column.addArrangedSubview(hint)
        if let last = column.arrangedSubviews.dropLast().last { column.setCustomSpacing(22, after: last) }

        scroll.frame = view.bounds
        scroll.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        scroll.alwaysBounceVertical = true
        scroll.accessibilityIdentifier = "more-grid"
        scroll.addSubview(column)
        view.addSubview(scroll)
        NSLayoutConstraint.activate([
            column.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 12),
            column.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -24),
            column.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor, constant: 22),
            column.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor, constant: -22),
        ])
        token = app.observe { [weak self] in self?.syncTasks(animated: false) }
        syncTasks(animated: false)
    }

    private func tile(_ name: String, _ symbol: String, _ tone: Int, _ identifier: String, open: @escaping () -> Void) -> MoreTile {
        let tile = MoreTile(name: name, symbol: symbol, tone: Palette.projectDots[tone], identifier: identifier)
        tile.addAction(UIAction { _ in open() }, for: .touchUpInside)
        return tile
    }

    private func syncTasks(animated: Bool) {
        let pinned = MainTabController.tasksPinned
        tasksTile.update(count: pinned ? 0 : Int(app.tasks.needsYouCount), pinned: pinned, animated: animated)
        tasksTile.accessibilityCustomActions?.first?.name = pinned ? "Remove from Tab Bar" : "Pin to Tab Bar"
    }

    @objc private func held(_ press: UILongPressGestureRecognizer) {
        guard press.state == .began else { return }
        togglePin()
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
    }

    private func togglePin() {
        mainShell?.setTasksPinned(!MainTabController.tasksPinned)
        syncTasks(animated: true)
    }

    @discardableResult
    func pushTasks(animated: Bool) -> TasksViewController {
        let tasks = TasksViewController(app: app)
        tasks.navigationItem.leftItemsSupplementBackButton = true
        navigationController?.pushViewController(tasks, animated: animated)
        return tasks
    }

    private func openUsage() {
        guard let host = app.hostOptions.first(where: \.online) ?? app.hostOptions.first else {
            return Toast.show("No device in this workspace.", in: view.window)
        }
        navigationController?.pushViewController(HostPageViewController(app: app, deviceId: host.id, page: "usage", title: "Usage"), animated: true)
    }
}

final class MoreTile: UIControl {
    private let name = UILabel()
    private let icon = UIImageView()
    private let pin = UIStackView()
    private let count = UILabel()
    private var countText: String?
    private var pinned = false

    init(name: String, symbol: String, tone: UIColor, identifier: String) {
        super.init(frame: .zero)
        backgroundColor = Palette.elevated
        layer.cornerRadius = 28
        layer.cornerCurve = .continuous
        layer.shadowColor = UIColor.black.cgColor
        layer.shadowOpacity = 0.08
        layer.shadowRadius = 10
        layer.shadowOffset = CGSize(width: 0, height: 6)
        self.name.text = name
        self.name.font = Fonts.ui(.sansSemibold, 15.5)
        self.name.textColor = Palette.text
        icon.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 21, weight: .medium))
        icon.tintColor = tone
        let check = UIImageView(image: UIImage(systemName: "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .bold)))
        let label = UILabel()
        label.text = "In tab bar"
        label.font = Fonts.ui(.sansMedium, 12)
        for v in [check, label] as [UIView] { v.tintColor = Palette.accent }
        label.textColor = Palette.accent
        pin.addArrangedSubview(check)
        pin.addArrangedSubview(label)
        pin.spacing = 4
        pin.alignment = .center
        pin.alpha = 0
        pin.transform = CGAffineTransform(translationX: 0, y: 4)
        count.font = Fonts.ui(.sansSemibold, 12)
        count.textColor = Palette.background
        count.backgroundColor = Palette.ask
        count.textAlignment = .center
        count.layer.cornerRadius = 10
        count.layer.masksToBounds = true
        count.isHidden = true
        for v in [self.name, icon, pin, count] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            v.isUserInteractionEnabled = false
            addSubview(v)
        }
        NSLayoutConstraint.activate([
            self.name.topAnchor.constraint(equalTo: topAnchor, constant: 17),
            self.name.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 18),
            self.name.trailingAnchor.constraint(lessThanOrEqualTo: count.leadingAnchor, constant: -8),
            icon.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 18),
            icon.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -17),
            pin.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -16),
            pin.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -19),
            count.topAnchor.constraint(equalTo: topAnchor, constant: 15),
            count.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -15),
            count.heightAnchor.constraint(equalToConstant: 20),
            count.widthAnchor.constraint(greaterThanOrEqualToConstant: 20),
        ])
        isAccessibilityElement = true
        accessibilityLabel = name
        accessibilityTraits = .button
        accessibilityIdentifier = identifier
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        layer.shadowPath = UIBezierPath(roundedRect: bounds, cornerRadius: layer.cornerRadius).cgPath
    }

    override var isHighlighted: Bool {
        didSet {
            guard isHighlighted != oldValue else { return }
            if UIAccessibility.isReduceMotionEnabled {
                UIView.animate(withDuration: 0.12) { self.alpha = self.isHighlighted ? 0.6 : 1 }
                return
            }
            let animator = UIViewPropertyAnimator(duration: 0.28, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1))
            animator.addAnimations { self.transform = self.isHighlighted ? CGAffineTransform(scaleX: 0.93, y: 0.93) : .identity }
            animator.startAnimation()
        }
    }

    func update(count: Int, pinned: Bool, animated: Bool) {
        let text = count > 0 ? "\(count)" : nil
        if text != countText {
            countText = text
            self.count.text = text.map { " \($0) " }
            self.count.isHidden = text == nil
        }
        accessibilityValue = [pinned ? "In tab bar" : nil, text.map { "\($0) need\(count == 1 ? "s" : "") you" }].compactMap { $0 }.joined(separator: ", ").nonEmpty
        guard pinned != self.pinned else { return }
        self.pinned = pinned
        let apply = {
            self.pin.alpha = pinned ? 1 : 0
            self.pin.transform = pinned ? .identity : CGAffineTransform(translationX: 0, y: 4)
        }
        guard animated else { return apply() }
        if UIAccessibility.isReduceMotionEnabled {
            self.pin.transform = pinned ? .identity : CGAffineTransform(translationX: 0, y: 4)
            UIView.animate(withDuration: 0.12) { self.pin.alpha = pinned ? 1 : 0 }
            return
        }
        UIViewPropertyAnimator(duration: 0.3, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1), animations: apply).startAnimation()
    }
}

final class DevicesViewController: UIViewController, UICollectionViewDelegate {
    private let app: AppModel
    private var collectionView: UICollectionView!
    private var dataSource: UICollectionViewDiffableDataSource<Int, SettingsRow>!
    private var token: AnyObject?

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
        title = "Devices"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .always
        var config = UICollectionLayoutListConfiguration(appearance: .insetGrouped)
        config.backgroundColor = .clear
        collectionView = UICollectionView(frame: view.bounds, collectionViewLayout: UICollectionViewCompositionalLayout.list(using: config))
        collectionView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        collectionView.backgroundColor = .clear
        collectionView.delegate = self
        collectionView.accessibilityIdentifier = "devices-list"
        view.addSubview(collectionView)
        let cell = SettingsRow.registration { nil }
        dataSource = UICollectionViewDiffableDataSource(collectionView: collectionView) { cv, path, row in
            cv.dequeueConfiguredReusableCell(using: cell, for: path, item: row)
        }
        token = app.observe { [weak self] in self?.reload() }
        reload()
    }

    private func reload() {
        var s = NSDiffableDataSourceSnapshot<Int, SettingsRow>()
        s.appendSections([0])
        s.appendItems(app.hostOptions.map { SettingsRow(id: "device:\($0.id)", title: $0.name, subtitle: $0.online ? "Online" : "Offline", symbol: "desktopcomputer", accessory: .dot($0.online)) })
        dataSource.apply(s, animatingDifferences: false)
    }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt path: IndexPath) {
        collectionView.deselectItem(at: path, animated: true)
        guard let row = dataSource.itemIdentifier(for: path) else { return }
        navigationController?.pushViewController(HostPageViewController(app: app, deviceId: String(row.id.dropFirst(7)), page: "mac", title: row.title), animated: true)
    }
}
