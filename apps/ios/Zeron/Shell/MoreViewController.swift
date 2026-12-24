import UIKit
import UserNotifications

final class MoreViewController: SettingsListViewController {
    private let app: AppModel
    private var appToken: AnyObject?
    private var cloudToken: AnyObject?
    private var foregroundObserver: NSObjectProtocol?
    private var notificationStatus: UNAuthorizationStatus = .notDetermined

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
        title = "Settings"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        navigationItem.largeTitleDisplayMode = .always
        navigationItem.largeTitle = title
        navigationItem.title = nil
        let about = UIBarButtonItem(image: UIImage(systemName: "info.circle"), menu: aboutMenu())
        about.accessibilityLabel = "About Zeron"
        about.accessibilityIdentifier = "settings-info"
        navigationItem.rightBarButtonItems = (navigationItem.rightBarButtonItems ?? []) + [about]
        reload()
        // Devices go on/offline and the org name backfills after opening.
        appToken = app.observe { [weak self] in self?.reload() }
        cloudToken = app.cloud.observe { [weak self] in self?.reload() }
        app.cloud.refresh()
        foregroundObserver = NotificationCenter.default.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in
            self?.refreshNotifications()
        }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        reload()
        refreshNotifications()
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

    private func refreshNotifications() {
        Task { @MainActor in
            self.notificationStatus = await PushNotifications.shared.authorizationStatus()
            self.reload()
        }
    }

    private func reload() {
        let cloud = app.cloud
        let demoCloud = app.isDemo && ProcessInfo.processInfo.arguments.contains("-cloud")
        let cloudShown = (!app.isDemo && cloud.available) || demoCloud

        var account = [SettingsRow(id: "account", title: app.accountName, subtitle: app.accountDetail, symbol: "person.crop.circle", accessory: .none)]
        if cloudShown {
            let credits = cloud.credits.map { "\(CloudUI.credits($0)) credits" }
            let plan = cloud.billing?.plan.map { "\($0.name) plan" }
            account.append(SettingsRow(id: "billing", title: "Billing", value: [plan, credits].compactMap { $0 }.joined(separator: " · ").nonEmpty, symbol: "creditcard"))
        }

        var agents: [SettingsRow] = []
        let devices = app.hostOptions
        if !devices.isEmpty {
            agents.append(SettingsRow(id: "devices", title: "Devices", value: "\(devices.filter(\.online).count) of \(devices.count) online", symbol: "desktopcomputer"))
        }
        agents.append(SettingsRow(id: "providers", title: "Providers", symbol: "cpu"))
        if cloudShown {
            let problem = cloud.problem?.title
            agents.append(SettingsRow(
                id: "cloud", title: "Cloud", value: problem ?? cloud.githubAccount.map { "@\($0)" } ?? "Connect",
                valueColor: problem != nil ? Palette.warning : cloud.githubAccount == nil ? Palette.accent : Palette.secondary, symbol: "cloud"
            ))
        }

        var phone = [
            SettingsRow(id: "appearance", title: "Appearance", value: AppearanceViewController.themes[AppearanceViewController.theme], symbol: "paintpalette"),
            SettingsRow(id: "notifications", title: "Notifications", value: NotificationSettingsViewController.isOn(notificationStatus) ? "On" : "Off", symbol: "bell"),
            SettingsRow(id: "chats", title: "Chats", symbol: "bubble.left.and.text.bubble.right"),
        ]
        if app.voice.available {
            phone.append(SettingsRow(id: "voice", title: "Voice", value: app.voice.selectedStyle?.capitalized ?? "Codex default", symbol: "waveform"))
        }

        show([
            SettingsSection(id: "account", rows: account),
            SettingsSection(id: "agents", rows: agents),
            SettingsSection(id: "phone", rows: phone),
            SettingsSection(id: "signout", rows: [SettingsRow(id: "signout", title: "Sign Out", symbol: "rectangle.portrait.and.arrow.right", accessory: .action, destructive: true)]),
        ])
    }

    override func opened(_ row: SettingsRow, from cell: UICollectionViewCell?) {
        let page: UIViewController
        switch row.id {
        case "billing": page = BillingViewController(app: app)
        case "devices": page = DevicesViewController(app: app)
        case "providers": page = ProvidersViewController(app: app)
        case "cloud": page = CloudSettingsViewController(app: app)
        case "appearance": page = AppearanceViewController(app: app)
        case "notifications": page = NotificationSettingsViewController(status: notificationStatus)
        case "chats": page = ChatSettingsViewController(app: app)
        case "voice": page = VoiceViewController(app: app)
        case "signout": return confirmSignOut(from: cell)
        default: return
        }
        navigationController?.pushViewController(page, animated: true)
    }

    private func confirmSignOut(from cell: UICollectionViewCell?) {
        let alert = UIAlertController(title: "Sign out?", message: "Messages still waiting to send and the New session draft are deleted. Text left in a session's composer stays on this device.", preferredStyle: .actionSheet)
        alert.addAction(UIAlertAction(title: "Sign Out", style: .destructive) { [weak self] _ in self?.app.signOut() })
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.popoverPresentationController?.sourceView = cell
        present(alert, animated: true)
    }
}
