import SafariServices
import UIKit

final class CloudSettingsViewController: SettingsListViewController {
    private let app: AppModel
    private var token: AnyObject?

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
        title = "Cloud"
    }

    required init?(coder: NSCoder) { fatalError() }

    @MainActor private var cloud: CloudStore { app.cloud }

    override var rowPrefix: String { "cloud" }

    override func viewDidLoad() {
        super.viewDidLoad()
        list.refreshControl = UIRefreshControl(frame: .zero, primaryAction: UIAction { [weak self] _ in
            self?.cloud.refresh()
        })
        token = cloud.observe { [weak self] in self?.reload() }
        reload()
        cloud.refresh()
    }

    private func reload() {
        if !cloud.loading { list.refreshControl?.endRefreshing() }
        guard cloud.info == nil || cloud.available else {
            return show([SettingsSection(id: "status", rows: [
                SettingsRow(id: "unavailable", title: "Cloud isn't available", subtitle: cloud.error ?? "This account can't use Cloud yet.", symbol: "cloud", accessory: .none),
            ])])
        }
        var sections: [SettingsSection] = []
        if let problem = cloud.problem {
            sections.append(SettingsSection(id: "status", rows: [SettingsRow(
                id: problem.billing ? "status:billing" : "status", title: problem.title, subtitle: problem.detail,
                value: problem.billing ? "Add credits" : nil, valueColor: Palette.accent,
                symbol: "exclamationmark.triangle", symbolTint: Palette.warning, accessory: problem.billing ? .disclosure : .none
            )]))
        }
        sections.append(SettingsSection(id: "github", header: "GitHub", footer: "Cloud agents clone and push to the repositories the Zeron GitHub App is installed on.", rows: [SettingsRow(
            id: "github", title: cloud.githubAccount.map { "@\($0)" } ?? "GitHub",
            value: cloud.githubConnected ? "Connected" : "Connect", valueColor: cloud.githubConnected ? Palette.secondary : Palette.accent
        )]))
        if cloud.githubConnected { sections.append(repositories()) }
        show(sections)
    }

    private func repositories() -> SettingsSection {
        let repos = (cloud.repos ?? []).sorted { $0.pushedAtMs > $1.pushedAtMs }
        var rows = repos.prefix(8).map { repo in
            SettingsRow(id: "repo:\(repo.fullName)", title: repo.fullName, value: repo.private ? "Private" : nil, accessory: .none)
        }
        if repos.count > 8 {
            rows.append(SettingsRow(id: "repos:more", title: "\(repos.count - 8) more", tint: Palette.secondary, accessory: .none))
        }
        rows.append(SettingsRow(id: "repos:choose", title: "Choose on GitHub"))
        let summary = switch cloud.repos?.count {
        case nil: "Checking which repositories Cloud can open…"
        case 0?: "None yet: choose the repositories Cloud sessions can open."
        case 1?: "Cloud sessions can open 1 repository."
        case let n?: "Cloud sessions can open \(n) repositories."
        }
        return SettingsSection(id: "repositories", header: "Repositories", footer: summary, rows: rows)
    }

    override func opened(_ row: SettingsRow, from cell: UICollectionViewCell?) {
        switch row.id {
        case "github":
            if cloud.githubConnected {
                githubActions(from: cell)
            } else {
                present(GitHubConnectViewController.sheet(app: app), animated: true)
            }
        case "status:billing":
            navigationController?.pushViewController(BillingViewController(app: app), animated: true)
        case "repos:choose":
            if let url = cloud.vault?.githubInstallUrl.flatMap(URL.init(string:)) {
                present(SFSafariViewController(url: url), animated: true)
            }
        default:
            break
        }
    }

    private func githubActions(from source: UIView?) {
        let sheet = UIAlertController(title: cloud.githubAccount.map { "@\($0)" }, message: "Cloud reaches the repositories the Zeron GitHub App is installed on.", preferredStyle: .actionSheet)
        if let url = cloud.vault?.githubInstallUrl.flatMap(URL.init(string:)) {
            sheet.addAction(UIAlertAction(title: "Choose Repositories on GitHub", style: .default) { [weak self] _ in
                self?.present(SFSafariViewController(url: url), animated: true)
            })
        }
        sheet.addAction(UIAlertAction(title: "Reconnect", style: .default) { [weak self] _ in
            guard let self else { return }
            self.present(GitHubConnectViewController.sheet(app: self.app), animated: true)
        })
        sheet.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        sheet.popoverPresentationController?.sourceView = source
        present(sheet, animated: true)
    }
}
