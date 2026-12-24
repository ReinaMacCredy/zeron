import UIKit

final class BotConversationViewController: UIViewController {
    private let app: AppModel
    private var bots: [BotRow] = []
    private var bot: BotRow?
    private var latest: String?
    private var fresh: String?
    private var drafting = false
    private var onScreen = false
    private var resetPending = false
    private var shownBot: String?
    private var current: UIViewController?
    private var session: SessionViewController?
    private var draft: NewSessionViewController?
    private var draftBot: String?
    private let namePill = BotNamePill()
    private let empty = UILabel()
    private var token: AnyObject?

    private static let chosenKey = "botTabBotId"

    static func bots(_ app: AppModel) -> [BotRow] {
        (app.client?.bots() ?? []).filter { !$0.archived && !$0.draft }
    }

    static func chosen(in bots: [BotRow]) -> BotRow? {
        let id = UserDefaults.standard.string(forKey: chosenKey)
        return bots.first { $0.id == id } ?? bots.first
    }

    static func remember(_ id: String) {
        UserDefaults.standard.set(id, forKey: chosenKey)
    }

    init(app: AppModel) {
        self.app = app
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        view.accessibilityIdentifier = "bot-conversation"
        navigationItem.title = "Bots"
        navigationItem.largeTitleDisplayMode = .never
        navigationItem.backButtonDisplayMode = .minimal
        namePill.menu = UIMenu(children: [UIDeferredMenuElement.uncached { [weak self] done in
            done(self?.menuElements() ?? [])
        }])
        empty.text = "No Bots yet. Make one in Zeron on your Mac."
        empty.font = Fonts.ui(.sans, 15)
        empty.textColor = Palette.secondary
        empty.textAlignment = .center
        empty.numberOfLines = 0
        empty.isHidden = true
        empty.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(empty)
        NSLayoutConstraint.activate([
            empty.centerXAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerXAnchor),
            empty.centerYAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerYAnchor),
            empty.leadingAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 32),
        ])
        token = app.observeWorkspace { [weak self] in self?.reload() }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        onScreen = true
        reload()
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        onScreen = false
    }

    func select(_ id: String) {
        Self.remember(id)
        resetPending = true
        drafting = false
        fresh = nil
        reload()
        mainShell?.syncBotTab()
    }

    private func reload() {
        guard isViewLoaded else { return }
        bots = Self.bots(app)
        bot = Self.chosen(in: bots)
        let titleView = bot == nil ? nil : namePill
        if navigationItem.titleView !== titleView { navigationItem.titleView = titleView }
        guard let bot else {
            if onScreen { showEmpty() }
            return
        }
        namePill.configure(bot)
        session?.placeholder = "Message \(bot.name)"
        guard onScreen else { return }
        let newest = bot.chatIds.first
        if let id = fresh, bot.chatIds.contains(id) { fresh = nil }
        if resetPending || shownBot != bot.id || current == nil {
            if shownBot != bot.id {
                drafting = false
                fresh = nil
            }
            resetPending = false
            shownBot = bot.id
            latest = newest
            guard let newest, !drafting else { return showDraft() }
            return show(chat: newest)
        }
        if let session {
            let row = app.row(session.chatId)
            if session.chatId != fresh, row == nil || row?.archived == true {
                latest = newest
                return newest.map { show(chat: $0) } ?? showDraft()
            }
        }
        guard newest != latest, let newest else { return }
        if let session {
            guard !session.isTyping else { return }
            latest = newest
            if fresh == nil, newest != session.chatId { show(chat: newest) }
        } else if let draft {
            guard drafting || !draft.isTyping else { return }
            latest = newest
            if !drafting { show(chat: newest) }
        }
    }

    private func show(chat id: String) {
        guard session?.chatId != id else { return }
        guard let bot else { return showDraft() }
        let next = SessionViewController(app: app, chatId: id, embedded: true)
        next.placeholder = "Message \(bot.name)"
        next.onBarItemsChange = { [weak self, weak next] items in
            guard let self, let next, self.session === next else { return }
            self.navigationItem.setRightBarButtonItems(items, animated: self.view.window != nil)
        }
        session = next
        draft = nil
        swap(to: next)
        setContentScrollView(next.transcript, for: .top)
    }

    private func showDraft() {
        guard let bot, draft == nil || draftBot != bot.id else { return }
        let page = NewSessionViewController(app: app, prompt: nil, embedded: true, seed: app.botDraft(bot), bot: bot) { [weak self] chatId, _ in
            guard let self else { return }
            self.fresh = chatId
            self.drafting = false
            self.show(chat: chatId)
        }
        session = nil
        draft = page
        draftBot = bot.id
        navigationItem.setRightBarButtonItems(nil, animated: view.window != nil)
        swap(to: page)
        setContentScrollView(nil, for: .top)
    }

    private func showEmpty() {
        session = nil
        draft = nil
        navigationItem.setRightBarButtonItems(nil, animated: false)
        setContentScrollView(nil, for: .top)
        if let old = current {
            current = nil
            old.willMove(toParent: nil)
            old.view.removeFromSuperview()
            old.removeFromParent()
        }
        empty.isHidden = false
    }

    private func swap(to next: UIViewController) {
        empty.isHidden = true
        let old = current
        current = next
        addChild(next)
        next.view.frame = view.bounds
        next.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        old?.willMove(toParent: nil)
        guard let old, view.window != nil else {
            old?.view.removeFromSuperview()
            old?.removeFromParent()
            view.insertSubview(next.view, belowSubview: empty)
            next.didMove(toParent: self)
            return
        }
        let duration = UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.24
        transition(from: old, to: next, duration: duration, options: [.transitionCrossDissolve, .allowUserInteraction], animations: nil) { _ in
            old.removeFromParent()
            next.didMove(toParent: self)
        }
    }

    private func newConversation() {
        drafting = true
        fresh = nil
        showDraft()
    }

    private func openDetails() {
        guard let bot else { return }
        navigationController?.pushViewController(BotViewController(app: app, botId: bot.id), animated: true)
    }

    private func menuElements() -> [UIMenuElement] {
        guard let bot else { return [] }
        let picks = bots.map { row in
            let action = UIAction(title: row.name, subtitle: row.instructions.split(separator: "\n").first.map(String.init), image: BotBlob.image(row, side: 30)) { [weak self] _ in
                self?.select(row.id)
            }
            action.state = row.id == bot.id ? .on : .off
            return action
        }
        var items: [UIMenuElement] = [UIMenu(options: .displayInline, children: picks)]
        let earlier = bot.chatIds.filter { $0 != session?.chatId }.compactMap(app.session)
        if !earlier.isEmpty {
            items.append(UIMenu(title: "Earlier chats", image: UIImage(systemName: "clock.arrow.circlepath"), children: earlier.map { chat in
                UIAction(title: chat.title, subtitle: chat.timeLabel) { [weak self] _ in self?.router?.openSession(chat.id) }
            }))
        }
        items.append(UIMenu(options: .displayInline, children: [
            UIAction(title: "New conversation", image: UIImage(systemName: "square.and.pencil")) { [weak self] _ in self?.newConversation() },
            UIAction(title: "Bot details", image: UIImage(systemName: "info.circle")) { [weak self] _ in self?.openDetails() },
        ]))
        if let session {
            items.append(UIMenu(title: "This chat", image: UIImage(systemName: "ellipsis.circle"), children: session.menuElements))
        }
        return items
    }
}

final class BotNamePill: UIButton {
    private let blob = UIImageView()
    private let glass = Glass.surface(interactive: true)
    private let name = UILabel()
    private var key = ""

    override init(frame: CGRect) {
        super.init(frame: frame)
        blob.contentMode = .scaleAspectFit
        blob.isUserInteractionEnabled = false
        glass.isUserInteractionEnabled = false
        name.font = Fonts.ui(.sansSemibold, 13)
        name.textColor = Palette.text
        name.lineBreakMode = .byTruncatingTail
        name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        for v in [blob, glass, name] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
        }
        NSLayoutConstraint.activate([
            blob.leadingAnchor.constraint(equalTo: leadingAnchor),
            blob.centerYAnchor.constraint(equalTo: centerYAnchor),
            blob.widthAnchor.constraint(equalToConstant: 32),
            blob.heightAnchor.constraint(equalToConstant: 32),
            glass.leadingAnchor.constraint(equalTo: blob.trailingAnchor, constant: 4),
            glass.trailingAnchor.constraint(equalTo: trailingAnchor),
            glass.centerYAnchor.constraint(equalTo: centerYAnchor),
            glass.heightAnchor.constraint(equalToConstant: 27),
            name.leadingAnchor.constraint(equalTo: glass.leadingAnchor, constant: 13),
            name.trailingAnchor.constraint(equalTo: glass.trailingAnchor, constant: -13),
            name.centerYAnchor.constraint(equalTo: glass.centerYAnchor),
        ])
        translatesAutoresizingMaskIntoConstraints = false
        showsMenuAsPrimaryAction = true
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityIdentifier = "bot-name-pill"
        accessibilityHint = "Choose a Bot"
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(_ bot: BotRow) {
        let next = [bot.id, bot.name, bot.shape, bot.color, bot.image ?? ""].joined(separator: "\n")
        guard next != key else { return }
        key = next
        blob.image = BotBlob.image(bot, side: 32)
        name.text = bot.name
        accessibilityLabel = bot.name
        invalidateIntrinsicContentSize()
    }

    override var intrinsicContentSize: CGSize {
        CGSize(width: min(236, 32 + 4 + 13 + ceil(name.intrinsicContentSize.width) + 13), height: 36)
    }

    override func sizeThatFits(_ size: CGSize) -> CGSize { intrinsicContentSize }

    override var isHighlighted: Bool {
        didSet { alpha = isHighlighted ? 0.7 : 1 }
    }
}
