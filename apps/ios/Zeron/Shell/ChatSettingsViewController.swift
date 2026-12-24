import UIKit

final class ChatSettingsViewController: SettingsListViewController {
    private let app: AppModel
    private var token: AnyObject?
    private static let followUps = ["queue", "steer"]

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
        title = "Chats"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        reload()
        token = app.observe { [weak self] in self?.reload() }
    }

    private func reload() {
        let steer = UserDefaults.standard.string(forKey: "followUpBehavior") == "steer"
        let activity = app.activityOn
        show([
            SettingsSection(id: "followUps", footer: steer ? "Steer the current run." : "Queue follow-ups while the agent runs.", rows: [
                SettingsRow(id: "followUp", title: "Follow-ups", accessory: .menu(["Queue", "Steer"], steer ? 1 : 0)),
            ]),
            SettingsSection(id: "list", header: "Sessions list", footer: activity ? "Group by Project is off while Activity is on." : "Sessions outside your groups, under their project.", rows: [
                SettingsRow(id: "activity", title: "Activity", value: activity ? "On" : "Off"),
                SettingsRow(id: "groupByProject", title: "Group by Project", accessory: .toggle(app.groupByProject), disabled: activity),
            ]),
            SettingsSection(id: "archive", rows: [SettingsRow(id: "archived", title: "Archived Sessions")]),
        ])
    }

    override func toggled(_ id: String, _ on: Bool) { app.groupByProject = on }

    override func picked(_ id: String, _ index: Int) {
        UserDefaults.standard.set(Self.followUps[index], forKey: "followUpBehavior")
        reload()
    }

    override func opened(_ row: SettingsRow, from cell: UICollectionViewCell?) {
        let page: UIViewController = row.id == "activity"
            ? ActivitySettingsViewController(app: app)
            : FolderViewController(app: app, folder: FolderRowVM(id: "archived", name: "Archived", count: 0, symbol: "archivebox"))
        navigationController?.pushViewController(page, animated: true)
    }
}
