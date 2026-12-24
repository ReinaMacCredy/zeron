import SwiftUI
import UIKit

final class LiveActivitySettingsViewController: SettingsListViewController {
    private let model: LiveActivityPreviewModel
    private let preview: UICollectionView.CellRegistration<SettingsCardCell, SettingsRow>
    private var pushObserver: NSObjectProtocol?

    init() {
        let model = LiveActivityPreviewModel()
        self.model = model
        preview = UICollectionView.CellRegistration { cell, _, _ in
            cell.contentConfiguration = UIHostingConfiguration { LiveActivityPreview(model: model) }
                .margins(.all, 0)
        }
        super.init(nibName: nil, bundle: nil)
        title = "Live Activity"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        reload()
        pushObserver = NotificationCenter.default.addObserver(forName: LiveActivityPush.didChange, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.reload() }
        }
    }

    deinit {
        pushObserver.map(NotificationCenter.default.removeObserver)
    }

    override func ownCell(for row: SettingsRow, at path: IndexPath) -> UICollectionViewCell? {
        row.id == "preview" ? list.dequeueConfiguredReusableCell(using: preview, for: path, item: row) : nil
    }

    private func reload() {
        let p = LiveActivityPrefs.current
        model.prefs = p
        let off = !p.enabled
        let pushed = LiveActivityPush.accepted != nil
        let updates = pushed
            ? "Background updates keep the card current while Zeron is closed."
            : LiveActivityPush.entitled
            ? "Background updates turn on with the next Live Activity."
            : "This build can't get background updates: the card turns gray and says when it last heard."
        show([
            SettingsSection(id: "preview", rows: [SettingsRow(id: "preview", title: "Preview", accessory: .none)]),
            SettingsSection(id: "enabled", footer: "Sessions on the Dynamic Island and Lock Screen. \(updates)", rows: [
                SettingsRow(id: "enabled", title: "Live Activity", accessory: .toggle(p.enabled)),
                SettingsRow(id: "push", title: "Background updates", value: pushed ? "On" : "Off", accessory: .none, disabled: off),
            ]),
            SettingsSection(id: "show", header: "Show", footer: "Hidden titles show project and branch instead.", rows: [
                SettingsRow(id: "which", title: "Sessions", accessory: .menu(["All", "Pinned", "Asks"], LiveActivityPrefs.Which.allCases.firstIndex(of: p.which) ?? 0), disabled: off),
                SettingsRow(id: "lockHide", title: "Hide titles when locked", accessory: .toggle(p.lockHide), disabled: off),
            ]),
            SettingsSection(id: "alerts", header: "Alerts, and when done", footer: "iOS ends a Live Activity after 8 hours. Zeron starts a new one the next time you open it.", rows: [
                SettingsRow(id: "alertAsk", title: "Expand when a session needs you", accessory: .toggle(p.alertAsk), disabled: off),
                SettingsRow(id: "endAfter", title: "Keep showing", accessory: .menu(["No", "15 min", "1 hour"], LiveActivityPrefs.EndAfter.allCases.firstIndex(of: p.endAfter) ?? 0), disabled: off),
            ]),
        ])
    }

    override func toggled(_ id: String, _ on: Bool) {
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

    override func picked(_ id: String, _ index: Int) {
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
