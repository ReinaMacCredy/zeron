import UIKit
import UserNotifications

final class NotificationSettingsViewController: SettingsListViewController {
    private var status: UNAuthorizationStatus
    private var observers: [NSObjectProtocol] = []

    init(status: UNAuthorizationStatus) {
        self.status = status
        super.init(nibName: nil, bundle: nil)
        title = "Notifications"
    }

    required init?(coder: NSCoder) { fatalError() }

    static func isOn(_ status: UNAuthorizationStatus) -> Bool {
        PushNotifications.shared.enabled && (status == .authorized || status == .provisional || status == .ephemeral)
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        observers = [
            NotificationCenter.default.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in self?.refresh() },
            NotificationCenter.default.addObserver(forName: LiveActivityPrefs.didChange, object: nil, queue: .main) { [weak self] _ in self?.reload() },
        ]
        reload()
        refresh()
    }

    private func refresh() {
        Task { @MainActor in
            self.status = await PushNotifications.shared.authorizationStatus()
            self.reload()
        }
    }

    private func reload() {
        let on = Self.isOn(status)
        var rows = [SettingsRow(id: "notify:enabled", title: "Notifications", accessory: .toggle(on))]
        if on {
            rows += PushNotifications.Kind.allCases.map { kind in
                SettingsRow(id: "notify:\(kind.rawValue)", title: kind.title, accessory: .toggle(PushNotifications.shared.isOn(kind)))
            }
        }
        show([
            SettingsSection(id: "push", footer: status == .denied ? "Turned off in iOS Settings." : "When a session finishes, needs you or fails.", rows: rows),
            SettingsSection(id: "live", footer: "Running sessions on the Dynamic Island and Lock Screen.", rows: [
                SettingsRow(id: "liveActivity", title: "Live Activity", value: LiveActivityPrefs.current.enabled ? "On" : "Off"),
            ]),
        ])
    }

    override func opened(_ row: SettingsRow, from cell: UICollectionViewCell?) {
        navigationController?.pushViewController(LiveActivitySettingsViewController(), animated: true)
    }

    override func toggled(_ id: String, _ on: Bool) {
        let push = PushNotifications.shared
        if let kind = PushNotifications.Kind(rawValue: String(id.dropFirst("notify:".count))) {
            push.set(kind, on)
            return reload()
        }
        guard on else {
            push.enabled = false
            return reload()
        }
        if status == .denied { return askForSettings() }
        push.enabled = true
        Task { @MainActor in
            await push.requestPermission()
            self.status = await push.authorizationStatus()
            self.reload()
            self.settleSwitch()
        }
    }

    private func askForSettings() {
        let alert = UIAlertController(title: "Notifications are off", message: "Allow notifications for Zeron in iOS Settings.", preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "Not Now", style: .cancel) { [weak self] _ in self?.settleSwitch() })
        alert.addAction(UIAlertAction(title: "Open Settings", style: .default) { [weak self] _ in
            if let url = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(url) }
            self?.settleSwitch()
        })
        present(alert, animated: true)
    }

    /// The switch moved under the finger while the setting stayed off, so no row changed to move it back.
    private func settleSwitch() { redraw() }
}
