import AuthenticationServices
import UIKit

final class AgentAccountsViewController: SettingsListViewController {
    enum Target {
        case cloud(CloudStore.Agent)
        case device(id: String, name: String, harness: String, label: String)
    }

    private struct Account: Hashable {
        let id: String
        let title: String
        let detail: String?
        let usage: [UsageWindowInfo]
        let usageNote: String?
        let active: Bool
        let switchable: Bool
        let isKey: Bool
        let cloudProvider: String?
    }

    private struct Shown: Hashable {
        let account: Account
        let state: AccountCell.State
    }

    private let app: AppModel
    private let target: Target
    private let rules: AgentLoginRules
    private var deviceAccounts: [DeviceAccountInfo]?
    private var loadError: String?
    private var busy: String?
    private var signIn: SignInState?
    private let cloudSignIn = ProviderSignIn()
    private let deviceSignIn = DeviceSignIn()
    private var token: AnyObject?
    private let accountCell = UICollectionView.CellRegistration<AccountCell, Shown> { _, _, _ in }
    var onChange: (([DeviceAccountInfo]) -> Void)?

    private struct SignInState {
        let option: String
        var message: String?
    }

    private var signInOnAppear: Bool

    init(app: AppModel, target: Target, accounts: [DeviceAccountInfo]? = nil, signIn: Bool = false) {
        self.app = app
        self.target = target
        self.signInOnAppear = signIn
        switch target {
        case let .cloud(agent):
            rules = agentLoginRules(harness: agent.harness)
        case let .device(_, _, harness, _):
            rules = agentLoginRules(harness: harness)
        }
        deviceAccounts = accounts
        super.init(nibName: nil, bundle: nil)
        switch target {
        case let .cloud(agent): title = agent.name
        case let .device(_, _, _, label): title = rules.name.isEmpty ? label : rules.name
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    @MainActor private var cloud: CloudStore { app.cloud }

    private var harness: String {
        switch target {
        case let .cloud(agent): agent.harness
        case let .device(_, _, harness, _): harness
        }
    }

    private var deviceName: String {
        switch target {
        case .cloud: "Cloud"
        case let .device(_, name, _, _): name
        }
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        if navigationController?.viewControllers.first === self, presentingViewController != nil {
            navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak self] _ in
                self?.dismiss(animated: true)
            })
        }
        list.refreshControl = UIRefreshControl(frame: .zero, primaryAction: UIAction { [weak self] _ in
            self?.load()
        })
        if case .cloud = target {
            token = cloud.observe { [weak self] in self?.reload() }
        }
        reload()
        load()
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if signInOnAppear, signIn == nil, let option = rules.options.first {
            signInOnAppear = false
            startSignIn(option)
        }
    }

    private func load() {
        switch target {
        case .cloud:
            cloud.refreshAccounts()
            list.refreshControl?.endRefreshing()
        case let .device(id, _, _, _):
            Task { @MainActor in
                defer { self.list.refreshControl?.endRefreshing() }
                guard let client = self.app.client else { return }
                do {
                    self.apply(try await client.deviceAgentAccounts(deviceId: id))
                    self.loadError = nil
                } catch {
                    self.loadError = CloudStore.message(error)
                }
                self.reload()
            }
        }
    }

    private func apply(_ list: [DeviceAccountInfo]) {
        deviceAccounts = list
        onChange?(list)
    }

    private var accounts: [Account] {
        switch target {
        case let .cloud(agent):
            let logins = (cloud.accounts[agent.login] ?? []).map { a in
                let key = "\(agent.login):\(a.slot)"
                let usage = cloud.usage[key]
                return Account(id: key, title: a.email ?? a.displayName ?? "\(agent.name) account",
                               detail: [usage?.plan ?? a.plan, a.organization].compactMap { $0 }.joined(separator: " · ").nonEmpty,
                               usage: usage?.windows ?? [],
                               usageNote: a.needsReconnect ? "Sign in again" : usage?.windows.isEmpty == false ? nil : cloud.usageErrors[key],
                               active: a.active, switchable: true, isKey: false, cloudProvider: agent.login)
            }
            let keys = (cloud.accounts[agent.key] ?? []).map { a in
                Account(id: "\(agent.key):\(a.slot)", title: agent.keyName, detail: nil, usage: [], usageNote: nil,
                        active: a.active, switchable: true, isKey: true, cloudProvider: agent.key)
            }
            return logins + keys
        case .device:
            return (deviceAccounts ?? []).filter { $0.harness == harness }.map { a in
                Account(id: a.id, title: a.email ?? a.displayName ?? (a.apiKey ? "API key" : "Account"),
                        detail: [a.planLabel, a.organization, a.provider.flatMap(optionLabel)].compactMap { $0 }.joined(separator: " · ").nonEmpty,
                        usage: rules.reportsUsage ? a.usage : [], usageNote: a.usageError,
                        active: a.active, switchable: a.switchable && rules.switches, isKey: a.apiKey, cloudProvider: nil)
            }
        }
    }

    private func optionLabel(_ provider: String) -> String? {
        rules.options.count > 1 ? rules.options.first { $0.provider == provider }?.label : nil
    }

    private struct AddRow {
        let id: String
        let title: String
        let option: LoginOptionInfo?
    }

    private var addRows: [AddRow] {
        let empty = accounts.isEmpty
        var rows: [AddRow] = []
        if empty || !rules.keepsOneLogin {
            rows += rules.options.map { option in
                AddRow(id: "add:\(option.provider ?? "")", title: empty ? option.firstTitle : option.moreTitle, option: option)
            }
        }
        if case let .cloud(agent) = target {
            rows.append(AddRow(id: "add-key", title: "Add \(agent.keyName)", option: nil))
        }
        return rows
    }

    private var shown: [Shown] {
        accounts.map { Shown(account: $0, state: busy == $0.id ? .busy : $0.active ? .inUse : $0.switchable ? .switchable : .fixed) }
    }

    private func reload() {
        var rows: [SettingsRow] = []
        if case .device = target, deviceAccounts == nil {
            rows.append(Self.placeholder(loadError == nil ? "Loading accounts…" : "Couldn't load accounts", loadError))
        } else if let loadError, accounts.isEmpty {
            rows.append(Self.placeholder("Couldn't load accounts", loadError))
        } else {
            rows += shown.map { SettingsRow(id: "account-\($0.account.id)", title: $0.account.title, accessory: .none, payload: $0) }
        }
        rows += addRows.map { SettingsRow(id: $0.id, title: $0.title, symbol: "plus", accessory: .action, disabled: signIn != nil || busy != nil) }
        if signIn != nil {
            var parts = [signIn?.message]
            if case .device = target { parts.append("Tap to cancel") }
            rows.append(SettingsRow(id: "sign-in-waiting", title: "Finish signing in in the browser…", subtitle: parts.compactMap { $0 }.joined(separator: " · ").nonEmpty, accessory: .busy))
        }
        let where_: String = switch target {
        case .cloud:
            "Cloud sessions use the account in use. Sign-ins and keys are kept in Cloud, never on this phone."
        case let .device(_, name, _, _):
            "Account changes affect new sessions on \(name). Signing in runs on \(name); you finish in the browser here."
        }
        show([SettingsSection(id: "accounts", header: "Accounts on \(deviceName)", footer: [rules.note, where_].compactMap { $0 }.joined(separator: "\n\n"), rows: rows)])
    }

    private static func placeholder(_ text: String, _ detail: String?) -> SettingsRow {
        SettingsRow(id: "placeholder", title: text, subtitle: detail, symbol: detail == nil ? nil : "exclamationmark.triangle", symbolTint: Palette.secondary, accessory: .none)
    }

    override func ownCell(for row: SettingsRow, at path: IndexPath) -> UICollectionViewCell? {
        guard let shown = row.payload as? Shown else { return nil }
        let cell = list.dequeueConfiguredReusableCell(using: accountCell, for: path, item: shown)
        let account = shown.account
        cell.configure(
            icon: account.isKey ? CloudUI.symbol("key.fill", SettingsStyle.rowSize) : BrandMarks.image(for: harness, side: SettingsStyle.rowSize + 5),
            title: account.title,
            detail: account.detail,
            usage: account.usage,
            note: account.usageNote,
            state: shown.state
        ) { [weak self] in self?.activate(account) }
        cell.accessibilityIdentifier = row.id
        return cell
    }

    override func opened(_ row: SettingsRow, from cell: UICollectionViewCell?) {
        if row.id == "sign-in-waiting" { return cancelSignIn() }
        if row.id == "add-key" { return askForKey() }
        if let option = addRows.first(where: { $0.id == row.id })?.option { startSignIn(option) }
    }

    private func cancelSignIn() {
        deviceSignIn.cancel()
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        if isMovingFromParent || isBeingDismissed { cancelSignIn() }
    }

    private func changeable(_ row: SettingsRow) -> Account? {
        guard busy == nil, let account = (row.payload as? Shown)?.account, account.switchable else { return nil }
        return account
    }

    override func swipeActions(for row: SettingsRow, from cell: UICollectionViewCell?) -> UISwipeActionsConfiguration? {
        guard let account = changeable(row) else { return nil }
        let remove = UIContextualAction(style: .destructive, title: "Remove") { [weak self] _, _, done in
            self?.remove(account)
            done(true)
        }
        return UISwipeActionsConfiguration(actions: [remove])
    }

    override func contextMenu(for row: SettingsRow) -> UIContextMenuConfiguration? {
        guard let account = changeable(row) else { return nil }
        return UIContextMenuConfiguration(actionProvider: { [weak self] _ in
            var actions: [UIMenuElement] = []
            if !account.active {
                actions.append(UIAction(title: "Switch to This Account", image: UIImage(systemName: "arrow.left.arrow.right")) { _ in self?.activate(account) })
            }
            actions.append(UIAction(title: "Remove Account", image: UIImage(systemName: "trash"), attributes: .destructive) { _ in self?.remove(account) })
            return UIMenu(children: actions)
        })
    }

    private func activate(_ account: Account) {
        guard !account.active, account.switchable, busy == nil else { return }
        run(account.id) { [self] client in
            switch target {
            case .cloud:
                guard let provider = account.cloudProvider, let info = cloudAccount(account) else { return }
                try await cloud.activate(info, provider: provider)
            case let .device(id, _, harness, _):
                apply(try await client.deviceActivateAccount(deviceId: id, harness: harness, accountId: account.id))
            }
        }
    }

    private func remove(_ account: Account) {
        guard busy == nil else { return }
        run(account.id) { [self] client in
            switch target {
            case .cloud:
                guard let provider = account.cloudProvider, let info = cloudAccount(account) else { return }
                try await cloud.remove(info, provider: provider)
            case let .device(id, _, harness, _):
                apply(try await client.deviceForgetAccount(deviceId: id, harness: harness, accountId: account.id))
            }
        }
    }

    private func cloudAccount(_ account: Account) -> CloudAccountInfo? {
        guard let provider = account.cloudProvider else { return nil }
        let slot = String(account.id.dropFirst(provider.count + 1))
        return cloud.accounts[provider]?.first { $0.slot == slot }
    }

    private func run(_ key: String, _ work: @escaping (CoreClient) async throws -> Void) {
        guard let client = app.client else { return }
        busy = key
        reload()
        Task { @MainActor in
            do {
                try await work(client)
                UISelectionFeedbackGenerator().selectionChanged()
            } catch {
                self.alert("Couldn't update the account", CloudStore.message(error))
            }
            self.busy = nil
            self.reload()
        }
    }

    private func startSignIn(_ option: LoginOptionInfo) {
        guard let client = app.client else { return }
        signIn = SignInState(option: option.provider ?? "")
        reload()
        Task { @MainActor in
            do {
                switch target {
                case let .cloud(agent):
                    try await self.cloudSignIn.run(agent, client: client, from: self.view)
                    self.cloud.refreshAccounts()
                case let .device(id, _, harness, _):
                    let list = try await self.deviceSignIn.run(
                        client: client, device: id, harness: harness, provider: option.provider, host: self
                    ) { [weak self] message in
                        self?.signIn?.message = message
                        self?.reload()
                    }
                    if let list { self.apply(list) } else { self.load() }
                }
                UINotificationFeedbackGenerator().notificationOccurred(.success)
            } catch is CancellationError {
            } catch {
                self.alert("Couldn't sign in", CloudStore.message(error))
            }
            self.signIn = nil
            self.reload()
        }
    }

    private func askForKey() {
        guard case let .cloud(agent) = target else { return }
        let alert = UIAlertController(title: agent.keyName, message: "Cloud sessions use this key instead of a subscription sign-in.", preferredStyle: .alert)
        alert.addTextField { field in
            field.placeholder = agent.key == "anthropic-key" ? "sk-ant-…" : "sk-…"
            field.isSecureTextEntry = true
            field.autocorrectionType = .no
            field.autocapitalizationType = .none
        }
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: "Save Key", style: .default) { [weak self, weak alert] _ in
            guard let self, let key = alert?.textFields?.first?.text, !key.isEmpty else { return }
            self.run("api-key") { _ in try await self.cloud.saveKey(key, for: agent) }
        })
        present(alert, animated: true)
    }

    private func alert(_ title: String, _ message: String) {
        let a = UIAlertController(title: title, message: message, preferredStyle: .alert)
        a.addAction(UIAlertAction(title: "OK", style: .default))
        present(a, animated: true)
    }
}

@MainActor
final class DeviceSignIn: NSObject, ASWebAuthenticationPresentationContextProviding {
    private var session: ASWebAuthenticationSession?
    private weak var host: UIViewController?
    private var cancelled = false

    func run(
        client: CoreClient,
        device: String,
        harness: String,
        provider: String?,
        host: UIViewController,
        message: @escaping (String?) -> Void
    ) async throws -> [DeviceAccountInfo]? {
        self.host = host
        cancelled = false
        cancelled = false
        let done = ProviderSignIn.doneURL
        let start = try await client.deviceLoginStart(deviceId: device, harness: harness, provider: provider, doneUrl: done)
        if start.pasteCode {
            open(start.url)
            guard let code = await askForCode() else {
                client.deviceLoginCancel(deviceId: device, loginId: start.loginId)
                throw CancellationError()
            }
            return try await client.deviceLoginComplete(deviceId: device, loginId: start.loginId, code: code)
        }
        var opened = false
        if !start.url.isEmpty {
            open(start.url)
            opened = true
        }
        let deadline = Date().addingTimeInterval(10 * 60)
        while Date() < deadline {
            if cancelled {
                client.deviceLoginCancel(deviceId: device, loginId: start.loginId)
                throw CancellationError()
            }
            try await Task.sleep(nanoseconds: 1_500_000_000)
            let poll = try await client.deviceLoginPoll(deviceId: device, loginId: start.loginId, doneUrl: done)
            switch poll.status {
            case "done":
                session?.cancel()
                return nil
            case "error":
                session?.cancel()
                throw CoreError.HostError(message: poll.message ?? "The sign-in failed.")
            default:
                if let url = poll.url, !opened {
                    open(url)
                    opened = true
                }
                if let note = poll.message {
                    message(note)
                    if let code = note.split(separator: " ").first(where: { $0.contains("-") && $0.count >= 7 }) {
                        UIPasteboard.general.string = String(code)
                    }
                }
            }
        }
        client.deviceLoginCancel(deviceId: device, loginId: start.loginId)
        throw CoreError.HostError(message: "The sign-in timed out.")
    }

    private func open(_ urlString: String) {
        guard let url = URL(string: urlString) else { return }
        let s = ASWebAuthenticationSession(url: url, callback: .customScheme("zeron")) { [weak self] _, _ in
            self?.session = nil
        }
        s.presentationContextProvider = self
        s.prefersEphemeralWebBrowserSession = false
        session = s
        s.start()
    }

    private func askForCode() async -> String? {
        guard let host else { return nil }
        return await withCheckedContinuation { cont in
            let alert = UIAlertController(title: "Paste the code", message: "Copy the code the sign-in page shows, then paste it here.", preferredStyle: .alert)
            alert.addTextField { field in
                field.placeholder = "Authorization code"
                field.autocorrectionType = .no
                field.autocapitalizationType = .none
            }
            alert.addAction(UIAlertAction(title: "Cancel", style: .cancel) { _ in cont.resume(returning: nil) })
            alert.addAction(UIAlertAction(title: "Continue", style: .default) { [weak alert] _ in
                let code = alert?.textFields?.first?.text?.trimmingCharacters(in: .whitespacesAndNewlines)
                cont.resume(returning: code?.nonEmpty)
            })
            (host.presentedViewController ?? host).present(alert, animated: true)
        }
    }

    func cancel() {
        cancelled = true
        session?.cancel()
    }

    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        host?.view.window ?? ASPresentationAnchor()
    }
}

final class AccountCell: SettingsCardCell {
    enum State { case inUse, switchable, fixed, busy }

    private let icon = UIImageView()
    private let titleLabel = UILabel()
    private let detailLabel = UILabel()
    private let meters = UIStackView()
    private let trailing = UIView()
    private var iconCenter: NSLayoutConstraint!
    private var textLeading: NSLayoutConstraint!
    private var onSwitch: (() -> Void)?

    override init(frame: CGRect) {
        super.init(frame: frame)
        icon.contentMode = .scaleAspectFit
        icon.tintColor = Palette.text
        titleLabel.textColor = Palette.text
        titleLabel.lineBreakMode = .byTruncatingMiddle
        detailLabel.textColor = Palette.secondary
        detailLabel.numberOfLines = 2
        meters.axis = .vertical
        meters.spacing = 6
        let names = UIStackView(arrangedSubviews: [titleLabel, detailLabel])
        names.axis = .vertical
        names.spacing = 3
        names.setContentHuggingPriority(UILayoutPriority(1), for: .horizontal)
        trailing.setContentHuggingPriority(.required, for: .horizontal)
        trailing.setContentCompressionResistancePriority(.required, for: .horizontal)
        let top = UIStackView(arrangedSubviews: [names, trailing])
        top.alignment = .center
        top.spacing = 10
        let column = UIStackView(arrangedSubviews: [top, meters])
        column.axis = .vertical
        column.spacing = 10
        for v in [icon, column] {
            v.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(v)
        }
        iconCenter = icon.centerXAnchor.constraint(equalTo: contentView.leadingAnchor)
        textLeading = column.leadingAnchor.constraint(equalTo: contentView.leadingAnchor)
        NSLayoutConstraint.activate([
            iconCenter,
            textLeading,
            icon.centerYAnchor.constraint(equalTo: titleLabel.centerYAnchor),
            column.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -SettingsStyle.trailing),
            column.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 17),
            column.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -17),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(icon image: UIImage?, title: String, detail: String?, usage: [UsageWindowInfo], note: String?, state: State, onSwitch: @escaping () -> Void) {
        iconCenter.constant = SettingsStyle.iconCenter
        textLeading.constant = SettingsStyle.iconInset
        lineInset = SettingsStyle.iconInset
        icon.image = image
        titleLabel.font = SettingsStyle.rowFont
        detailLabel.font = SettingsStyle.noteFont
        titleLabel.text = title
        titleLabel.textColor = state == .fixed ? Palette.tertiary : Palette.text
        detailLabel.text = detail
        detailLabel.isHidden = detail == nil
        self.onSwitch = onSwitch
        meters.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for window in usage.prefix(3) {
            meters.addArrangedSubview(UsageWindowMeter(window: window))
        }
        if let note {
            let label = UILabel()
            label.text = note
            label.font = SettingsStyle.noteFont
            label.textColor = Palette.warning
            label.numberOfLines = 0
            meters.addArrangedSubview(label)
        }
        meters.isHidden = meters.arrangedSubviews.isEmpty
        trailing.subviews.forEach { $0.removeFromSuperview() }
        let accessory: UIView?
        switch state {
        case .inUse:
            let badge = PaddedLabel(insets: UIEdgeInsets(top: 3, left: 8, bottom: 3, right: 8))
            badge.text = "In use"
            badge.font = Fonts.ui(.sansMedium, TypeScale.size(14))
            badge.textColor = Palette.success
            badge.backgroundColor = Palette.success.withAlphaComponent(0.12)
            badge.layer.cornerRadius = 8
            badge.layer.cornerCurve = .continuous
            badge.clipsToBounds = true
            badge.accessibilityIdentifier = "account-in-use"
            accessory = badge
        case .switchable:
            var c = UIButton.Configuration.filled()
            c.title = "Switch"
            c.baseBackgroundColor = Palette.controlFill
            c.baseForegroundColor = Palette.text
            c.cornerStyle = .capsule
            c.contentInsets = NSDirectionalEdgeInsets(top: 5, leading: 12, bottom: 5, trailing: 12)
            c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { a in
                var a = a
                a.font = Fonts.ui(.sansMedium, TypeScale.size(15))
                return a
            }
            let button = UIButton(configuration: c, primaryAction: UIAction { [weak self] _ in self?.onSwitch?() })
            button.accessibilityIdentifier = "account-switch"
            accessory = button
        case .busy:
            let spinner = UIActivityIndicatorView(style: .medium)
            spinner.startAnimating()
            accessory = spinner
        case .fixed:
            accessory = nil
        }
        trailing.isHidden = accessory == nil
        if let accessory {
            accessory.setContentHuggingPriority(.required, for: .horizontal)
            accessory.setContentCompressionResistancePriority(.required, for: .horizontal)
            accessory.translatesAutoresizingMaskIntoConstraints = false
            trailing.addSubview(accessory)
            NSLayoutConstraint.activate([
                accessory.topAnchor.constraint(equalTo: trailing.topAnchor),
                accessory.bottomAnchor.constraint(equalTo: trailing.bottomAnchor),
                accessory.leadingAnchor.constraint(equalTo: trailing.leadingAnchor),
                accessory.trailingAnchor.constraint(equalTo: trailing.trailingAnchor),
            ])
        }
    }
}

/// "Session  ▓▓▓░░░  34% · 3h" (time until the window resets).
final class UsageWindowMeter: UIView {
    init(window: UsageWindowInfo) {
        super.init(frame: .zero)
        let label = UILabel()
        label.text = window.label
        label.font = SettingsStyle.noteFont
        label.textColor = Palette.secondary
        let fraction = max(0, min(1, CGFloat(window.usedFraction)))
        let track = UIView()
        track.backgroundColor = Palette.controlFill
        track.layer.cornerRadius = 2
        track.clipsToBounds = true
        let fill = UIView()
        fill.backgroundColor = fraction > 0.9 ? Palette.danger : Palette.text.withAlphaComponent(0.55)
        let value = UILabel()
        var text = "\(Int((fraction * 100).rounded()))%"
        if let resets = window.resetsAtMs {
            let left = max(0, TimeInterval(resets) / 1000 - Date().timeIntervalSince1970)
            let span = left < 3600 ? "\(Int(left / 60))m" : left < 86_400 ? "\(Int(left / 3600))h" : "\(Int(left / 86_400))d"
            text += " · \(span)"
        }
        value.text = text
        value.font = SettingsStyle.noteFont.withMonospacedDigits()
        value.textColor = Palette.secondary
        value.textAlignment = .right
        for v in [label, track, value] {
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
        }
        fill.translatesAutoresizingMaskIntoConstraints = false
        track.addSubview(fill)
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: leadingAnchor),
            label.widthAnchor.constraint(equalToConstant: 4.4 * TypeScale.size(14)),
            label.topAnchor.constraint(equalTo: topAnchor),
            label.bottomAnchor.constraint(equalTo: bottomAnchor),
            track.leadingAnchor.constraint(equalTo: label.trailingAnchor, constant: 6),
            track.centerYAnchor.constraint(equalTo: label.centerYAnchor),
            track.heightAnchor.constraint(equalToConstant: 4),
            value.leadingAnchor.constraint(equalTo: track.trailingAnchor, constant: 10),
            value.trailingAnchor.constraint(equalTo: trailingAnchor),
            value.widthAnchor.constraint(equalToConstant: 6 * TypeScale.size(14)),
            value.firstBaselineAnchor.constraint(equalTo: label.firstBaselineAnchor),
            fill.leadingAnchor.constraint(equalTo: track.leadingAnchor),
            fill.topAnchor.constraint(equalTo: track.topAnchor),
            fill.bottomAnchor.constraint(equalTo: track.bottomAnchor),
            fill.widthAnchor.constraint(equalTo: track.widthAnchor, multiplier: max(fraction, 0.001)),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }
}
