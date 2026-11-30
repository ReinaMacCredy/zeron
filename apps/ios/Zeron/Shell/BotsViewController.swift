import UIKit

final class BotsViewController: UITableViewController {
    private let app: AppModel
    private var bots: [BotRow] = []
    private var token: AnyObject?

    init(app: AppModel) {
        self.app = app
        super.init(style: .insetGrouped)
        title = "Bots"
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func viewDidLoad() {
        super.viewDidLoad()
        tableView.register(UITableViewCell.self, forCellReuseIdentifier: "row")
        token = app.observeWorkspace { [weak self] in self?.reload() }
        reload()
    }

    private func reload() {
        bots = (app.client?.bots() ?? []).filter { !$0.archived && !$0.draft }
        tableView.reloadData()
    }

    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        max(1, bots.count)
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "row", for: indexPath)
        var c = cell.defaultContentConfiguration()
        if bots.isEmpty {
            c.text = "No Bots yet. Make one in Zeron on your Mac."
            c.textProperties.color = .secondaryLabel
            cell.accessoryType = .none
        } else {
            let bot = bots[indexPath.row]
            c.text = bot.name
            c.secondaryText = bot.instructions.split(separator: "\n").first.map(String.init)
            c.secondaryTextProperties.color = .secondaryLabel
            c.secondaryTextProperties.numberOfLines = 1
            c.image = BotBlob.image(bot, side: 32)
            cell.accessoryType = .disclosureIndicator
        }
        cell.contentConfiguration = c
        return cell
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        guard bots.indices.contains(indexPath.row) else { return }
        navigationController?.pushViewController(BotViewController(app: app, botId: bots[indexPath.row].id), animated: true)
    }
}

final class BotViewController: UITableViewController {
    private let app: AppModel
    private let botId: String
    private var bot: BotRow?
    private var chats: [SessionRowVM] = []
    private var token: AnyObject?

    init(app: AppModel, botId: String) {
        self.app = app
        self.botId = botId
        super.init(style: .insetGrouped)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func viewDidLoad() {
        super.viewDidLoad()
        navigationItem.largeTitleDisplayMode = .never
        tableView.register(UITableViewCell.self, forCellReuseIdentifier: "row")
        token = app.observeWorkspace { [weak self] in self?.reload() }
        reload()
    }

    private func reload() {
        bot = app.client?.bots().first { $0.id == botId }
        chats = bot?.chatIds.compactMap(app.session) ?? []
        title = bot?.name
        tableView.reloadData()
    }

    private func startChat() {
        guard let bot else { return }
        var draft = app.lastDraft
        draft.adopt(bot.config)
        if let project = bot.projectId {
            draft.projectId = project
            draft.branch = nil
            draft.worktree = false
        }
        let page = NewSessionViewController(app: app, prompt: nil, seed: draft) { [weak self] chatId, _ in
            self?.router?.openSession(chatId)
        }
        let nav = UINavigationController(rootViewController: page)
        nav.modalPresentationStyle = .pageSheet
        nav.sheetPresentationController?.prefersGrabberVisible = true
        (router as? UIViewController ?? self).present(nav, animated: true)
    }

    override func numberOfSections(in tableView: UITableView) -> Int { 2 }

    override func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
        section == 1 ? "Chats" : nil
    }

    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        section == 0 ? 2 : max(1, chats.count)
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "row", for: indexPath)
        var c = cell.defaultContentConfiguration()
        cell.accessoryType = .none
        cell.selectionStyle = .default
        switch (indexPath.section, indexPath.row) {
        case (0, 0):
            c.text = bot?.name
            c.secondaryText = bot?.instructions
            c.secondaryTextProperties.color = .secondaryLabel
            c.secondaryTextProperties.numberOfLines = 4
            c.image = bot.map { BotBlob.image($0, side: 44) }
            cell.selectionStyle = .none
        case (0, _):
            c.text = "New chat"
            c.textProperties.color = Palette.accent
            c.image = UIImage(systemName: "square.and.pencil")
            c.imageProperties.tintColor = Palette.accent
        default:
            if chats.isEmpty {
                c.text = "No chats yet."
                c.textProperties.color = .secondaryLabel
                cell.selectionStyle = .none
            } else {
                c.text = chats[indexPath.row].title
                c.secondaryText = chats[indexPath.row].timeLabel
                c.secondaryTextProperties.color = .secondaryLabel
                cell.accessoryType = .disclosureIndicator
            }
        }
        cell.contentConfiguration = c
        return cell
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        if indexPath.section == 0 {
            if indexPath.row == 1 { startChat() }
        } else if chats.indices.contains(indexPath.row) {
            router?.openSession(chats[indexPath.row].id)
        }
    }
}
