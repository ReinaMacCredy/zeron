import UIKit
import UserNotifications

final class MoreViewController: UIViewController, UICollectionViewDelegate {
    private let app: AppModel
    private var collectionView: UICollectionView!
    private var dataSource: UICollectionViewDiffableDataSource<String, Row>!

    typealias Row = SettingsRow

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
        title = "Settings"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .always
        navigationItem.largeTitle = title
        navigationItem.title = nil
        navigationItem.backButtonTitle = title
        let about = UIBarButtonItem(image: UIImage(systemName: "info.circle"), menu: aboutMenu())
        about.accessibilityLabel = "About Zeron"
        about.accessibilityIdentifier = "settings-info"
        navigationItem.rightBarButtonItems = (navigationItem.rightBarButtonItems ?? []) + [about]
        var config = UICollectionLayoutListConfiguration(appearance: .insetGrouped)
        config.backgroundColor = .clear
        collectionView = UICollectionView(frame: view.bounds, collectionViewLayout: UICollectionViewCompositionalLayout.list(using: config))
        collectionView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        collectionView.backgroundColor = .clear
        collectionView.topEdgeEffect.style = .soft
        collectionView.delegate = self
        view.addSubview(collectionView)

        let cell = SettingsRow.registration { [weak self] in
            guard let self else { return nil }
            return SettingsRow.Handlers(toggled: self.toggled)
        }
        dataSource = UICollectionViewDiffableDataSource(collectionView: collectionView) { cv, path, row in
            cv.dequeueConfiguredReusableCell(using: cell, for: path, item: row)
        }
        reload()
        // Devices go on/offline and the org name backfills after opening.
        appToken = app.observe { [weak self] in self?.reload() }
        cloudToken = app.cloud.observe { [weak self] in self?.reload() }
        app.cloud.refresh()
        foregroundObserver = NotificationCenter.default.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in
            self?.refreshNotificationStatus()
        }
    }

    private var foregroundObserver: NSObjectProtocol?

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        if dataSource != nil { reload() }
        refreshNotificationStatus()
    }

    private func aboutMenu() -> UIMenu {
        let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0"
        return UIMenu(children: [
            UIAction(title: "What's New", subtitle: whatsNew().map { "v\($0.version) · \($0.date)" }, image: UIImage(systemName: "sparkles")) { [weak self] _ in
                guard let self else { return }
                WhatsNewViewController.present(from: self)
            },
            UIAction(title: "Docs", subtitle: "How Zeron works, by topic", image: UIImage(systemName: "book")) { [weak self] _ in
                self?.navigationController?.pushViewController(DocsViewController(), animated: true)
            },
            UIMenu(options: .displayInline, children: [UIAction(title: "Zeron \(version)", attributes: .disabled) { _ in }]),
        ])
    }

    private var notificationStatus: UNAuthorizationStatus = .notDetermined

    private func refreshNotificationStatus() {
        Task { @MainActor in
            let status = await PushNotifications.shared.authorizationStatus()
            guard status != self.notificationStatus else { return }
            self.notificationStatus = status
            self.reload()
        }
    }

    private var notificationsOn: Bool {
        PushNotifications.shared.enabled && (notificationStatus == .authorized || notificationStatus == .provisional || notificationStatus == .ephemeral)
    }

    private func notificationRows() -> [Row] {
        var rows = [Row(id: "notify:enabled", title: "Notifications", subtitle: notificationStatus == .denied ? "Turned off in iOS Settings" : "When a session finishes, needs you or fails", symbol: "bell", accessory: .toggle(notificationsOn))]
        if notificationsOn {
            rows += PushNotifications.Kind.allCases.map { kind in
                let symbol: String = switch kind {
                case .done: "checkmark.circle"
                case .input: "questionmark.bubble"
                case .failed: "exclamationmark.triangle"
                }
                return Row(id: "notify:\(kind.rawValue)", title: kind.title, symbol: symbol, accessory: .toggle(PushNotifications.shared.isOn(kind)))
            }
        }
        return rows
    }

    private func toggled(_ id: String, _ on: Bool) {
        if id == "groupByProject" {
            app.groupByProject = on
            return
        }
        if id == "math:render" {
            MathSettings.render = on
            return reload()
        }
        let push = PushNotifications.shared
        if id == "notify:enabled" {
            guard on else {
                push.enabled = false
                return reload()
            }
            if notificationStatus == .denied {
                let alert = UIAlertController(title: "Notifications are off", message: "Allow notifications for Zeron in iOS Settings.", preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: "Not Now", style: .cancel) { [weak self] _ in self?.reload() })
                alert.addAction(UIAlertAction(title: "Open Settings", style: .default) { [weak self] _ in
                    if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
                    self?.reload()
                })
                return present(alert, animated: true)
            }
            push.enabled = true
            Task { @MainActor in
                await push.requestPermission()
                self.notificationStatus = await push.authorizationStatus()
                self.reload()
            }
            return
        }
        if let kind = PushNotifications.Kind(rawValue: String(id.dropFirst("notify:".count))) {
            push.set(kind, on)
        }
    }

    private var appToken: AnyObject?
    private var cloudToken: AnyObject?

    private func reload() {
        var s = NSDiffableDataSourceSnapshot<String, Row>()
        var account = [Row(id: "account", title: app.accountName, subtitle: app.accountDetail, symbol: "person.crop.circle", accessory: .none)]
        let demoCloud = app.isDemo && ProcessInfo.processInfo.arguments.contains("-cloud")
        let cloudShown = (!app.isDemo && app.cloud.available) || demoCloud
        let cloud = app.cloud
        if cloudShown {
            let credits = cloud.credits.map { "\(CloudUI.credits($0)) credits" }
            let plan = cloud.billing?.plan.map { "\($0.name) plan" }
            account.append(Row(id: "billing", title: "Billing", subtitle: [plan, credits].compactMap { $0 }.joined(separator: " · ").nonEmpty ?? "Plans and credits", symbol: "creditcard"))
        }
        s.appendSections(["account"])
        s.appendItems(account)
        let devices = app.hostOptions.map { Row(id: "device:\($0.id)", title: $0.name, subtitle: $0.online ? "Online" : "Offline", symbol: "desktopcomputer", accessory: .dot($0.online)) }
        if !devices.isEmpty {
            s.appendSections(["devices"])
            s.appendItems(devices)
        }
        let style = UserDefaults.standard.integer(forKey: "appearance")
        var rows = [
            Row(id: "appearance", title: "Appearance", subtitle: style == 1 ? "Light" : style == 2 ? "Dark" : "System", symbol: "paintpalette"),
            Row(id: "providers", title: "Providers", subtitle: "Agents and their accounts on each device", symbol: "cpu"),
        ]
        if cloudShown {
            let github = cloud.githubAccount.map { "GitHub @\($0)" } ?? "Connect GitHub"
            rows.append(Row(id: "cloud", title: "Cloud", subtitle: cloud.problem?.title ?? github, symbol: "cloud"))
        }
        if app.voice.available {
            rows.append(Row(id: "voice", title: "Voice", subtitle: app.voice.selectedStyle.map { "Codex voice · \($0.capitalized)" } ?? "Codex voice device and style", symbol: "waveform"))
        }
        rows += notificationRows()
        let live = LiveActivityPrefs.current
        rows.append(Row(id: "liveActivity", title: "Live Activity", subtitle: live.enabled ? "Running sessions on the Dynamic Island and Lock Screen" : "Off", symbol: "platter.filled.top.iphone"))
        rows.append(Row(id: "math:render", title: "Render Math", subtitle: "Off shows LaTeX as its source", symbol: "function", accessory: .toggle(MathSettings.render)))
        if MathSettings.render {
            let face = MathSettings.face
            rows.append(Row(id: "math:font", title: "Math Font", subtitle: "\(MathSettings.label(face)) — \(MathSettings.detail(face))", symbol: "textformat"))
            rows.append(Row(id: "math:size", title: "Math Size", subtitle: "\(MathSettings.size)% of the text around it", symbol: "textformat.size"))
        }
        rows += [
            Row(id: "activity", title: "Activity", subtitle: app.activityOn ? "On — the chats that need you, in one list" : "Off", symbol: "tray.full"),
            Row(id: "groupByProject", title: "Group by Project", subtitle: app.activityOn ? "Not while Activity is on" : "Sessions outside your sections, under their project", symbol: "square.stack.3d.up", accessory: .toggle(app.groupByProject), disabled: app.activityOn),
            Row(id: "archived", title: "Archived Sessions", symbol: "archivebox"),
        ]
        let steer = UserDefaults.standard.string(forKey: "followUpBehavior") == "steer"
        rows += [
            Row(id: "followUp:queue", title: "Queue", subtitle: "Queue follow-ups while the agent runs", symbol: "text.line.last.and.arrowtriangle.forward", accessory: .check(!steer)),
            Row(id: "followUp:steer", title: "Steer", subtitle: "Steer the current run", symbol: "arrow.triangle.turn.up.right.diamond", accessory: .check(steer)),
        ]
        s.appendSections(["general"])
        s.appendItems(rows)
        s.appendSections(["signout"])
        s.appendItems([Row(id: "signout", title: "Sign Out", symbol: "rectangle.portrait.and.arrow.right", accessory: .none, destructive: true)])
        dataSource.apply(s, animatingDifferences: false)
    }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt path: IndexPath) {
        collectionView.deselectItem(at: path, animated: true)
        guard let row = dataSource.itemIdentifier(for: path), !row.disabled else { return }
        switch row.id {
        case "appearance": navigationController?.pushViewController(AppearanceViewController(app: app), animated: true)
        case "voice": navigationController?.pushViewController(VoiceViewController(app: app), animated: true)
        case "liveActivity": navigationController?.pushViewController(LiveActivitySettingsViewController(), animated: true)
        case "activity": navigationController?.pushViewController(ActivitySettingsViewController(app: app), animated: true)
        case "providers":
            navigationController?.pushViewController(ProvidersViewController(app: app), animated: true)
        case "cloud":
            navigationController?.pushViewController(CloudSettingsViewController(app: app), animated: true)
        case "billing":
            navigationController?.pushViewController(BillingViewController(app: app), animated: true)
        case let id where id.hasPrefix("device:"):
            navigationController?.pushViewController(HostPageViewController(app: app, deviceId: String(id.dropFirst(7)), page: "mac", title: row.title), animated: true)
        case let id where id.hasPrefix("followUp:"):
            UserDefaults.standard.set(String(id.dropFirst(9)), forKey: "followUpBehavior")
            reload()
        case "math:font":
            let sheet = UIAlertController(title: "Math Font", message: nil, preferredStyle: .actionSheet)
            for f in MathSettings.allFaces {
                let action = UIAlertAction(title: MathSettings.label(f), style: .default) { [weak self] _ in
                    MathSettings.face = f
                    self?.reload()
                }
                action.setValue(f == MathSettings.face, forKey: "checked")
                sheet.addAction(action)
            }
            sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
            sheet.popoverPresentationController?.sourceView = collectionView.cellForItem(at: path)
            present(sheet, animated: true)
        case "math:size":
            let sheet = UIAlertController(title: "Math Size", message: nil, preferredStyle: .actionSheet)
            for size in MathSettings.allSizes {
                let action = UIAlertAction(title: "\(size)%", style: .default) { [weak self] _ in
                    MathSettings.size = size
                    self?.reload()
                }
                action.setValue(size == MathSettings.size, forKey: "checked")
                sheet.addAction(action)
            }
            sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
            sheet.popoverPresentationController?.sourceView = collectionView.cellForItem(at: path)
            present(sheet, animated: true)
        case "archived":
            navigationController?.pushViewController(FolderViewController(app: app, folder: FolderRowVM(id: "archived", name: "Archived", count: 0, symbol: "archivebox")), animated: true)
        case "signout":
            let alert = UIAlertController(title: "Sign out?", message: "Messages still waiting to send and the New session draft are deleted. Text left in a session's composer stays on this device.", preferredStyle: .actionSheet)
            alert.addAction(UIAlertAction(title: "Sign Out", style: .destructive) { [weak self] _ in self?.app.signOut() })
            alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
            alert.popoverPresentationController?.sourceView = collectionView.cellForItem(at: path)
            present(alert, animated: true)
        default:
            break
        }
    }
}
