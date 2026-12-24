import UIKit

final class ProvidersViewController: SettingsListViewController {
    private let app: AppModel
    private var appToken: AnyObject?
    private var cloudToken: AnyObject?

    private var target: String
    private var harnesses: [String: [HarnessInfo]] = [:]
    private var accounts: [String: [DeviceAccountInfo]] = [:]
    private var failed: [String: String] = [:]
    private var toggling: Set<String> = []
    private let signIn = ProviderSignIn()
    private var signingIn: String?
    var onSummary: ((_ place: String, _ cloud: Bool, _ names: [String]?) -> Void)?

    static let cloud = "cloud"
    private static let lastTargetKey = "providersDevice"

    init(app: AppModel, target: String? = nil) {
        self.app = app
        let computers = app.hostOptions
        let remembered = UserDefaults.standard.string(forKey: Self.lastTargetKey)
        self.target = target
            ?? remembered.flatMap { r in r == Self.cloud || computers.contains { $0.id == r } ? r : nil }
            ?? computers.first(where: \.online)?.id
            ?? computers.first?.id
            ?? Self.cloud
        super.init(nibName: nil, bundle: nil)
        title = "Providers"
    }

    required init?(coder: NSCoder) { fatalError() }

    @MainActor private var cloud: CloudStore { app.cloud }

    @MainActor private var cloudOffered: Bool {
        app.isDemo ? ProcessInfo.processInfo.arguments.contains("-cloud") : cloud.available
    }

    private var onCloud: Bool { target == Self.cloud }

    private var targetName: String {
        onCloud ? "Cloud" : app.hostOptions.first { $0.id == target }?.name ?? app.deviceName(target)
    }

    private var targetOnline: Bool {
        onCloud || app.hostOptions.first { $0.id == target }?.online == true
    }

    override var rowPrefix: String { "providers" }

    override func viewDidLoad() {
        super.viewDidLoad()
        list.refreshControl = UIRefreshControl(frame: .zero, primaryAction: UIAction { [weak self] _ in
            self?.load()
        })
        appToken = app.observe { [weak self] in self?.reload() }
        cloudToken = cloud.observe { [weak self] in self?.reload() }
        reload()
        load()
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        if !onCloud { loadAccounts() }
    }

    private var footerText: String {
        if onCloud {
            return "Cloud agents use the account marked in use. Signing in here stores the login in Cloud, not on this phone."
        }
        if !targetOnline {
            return "\(targetName) is offline — showing what it last reported."
        }
        return "Agents run with the logins on \(targetName). Switch accounts here; to add one, sign in from Zeron on that computer."
    }

    private func load() {
        if onCloud {
            if cloud.info == nil { cloud.refresh() }
            cloud.refreshAccounts()
            list.refreshControl?.endRefreshing()
            return
        }
        let device = target
        Task { @MainActor in
            guard let client = self.app.client else { return }
            let list = await client.listHarnesses(deviceId: device)
            self.harnesses[device] = list
            self.reload()
            self.loadAccounts()
            self.list.refreshControl?.endRefreshing()
        }
    }

    private func loadAccounts() {
        let device = target
        Task { @MainActor in
            guard let client = self.app.client, self.targetOnline else { return }
            do {
                self.accounts[device] = try await client.deviceAgentAccounts(deviceId: device)
                self.failed[device] = nil
            } catch {
                self.failed[device] = CloudStore.message(error)
            }
            self.reload()
        }
    }

    private var targets: [(id: String, option: SettingsRow.Option)] {
        var all = app.hostOptions.map { (id: $0.id, option: SettingsRow.Option($0.name, note: $0.online ? nil : "Offline", symbol: "laptopcomputer")) }
        if cloudOffered { all.append((id: Self.cloud, option: .init("Cloud", symbol: "cloud"))) }
        return all
    }

    override func picked(_ id: String, _ index: Int) { select(targets[index].id) }

    private func select(_ device: String) {
        guard device != target else { return }
        target = device
        UserDefaults.standard.set(device, forKey: Self.lastTargetKey)
        reload()
        load()
    }

    private func reload() {
        if onCloud, !app.isDemo, cloud.info != nil, !cloud.available, let computer = app.hostOptions.first {
            target = computer.id
            load()
        }
        let targets = self.targets
        show([
            SettingsSection(id: "device", rows: [SettingsRow(
                id: "device", title: "Device", value: targetName,
                accessory: targets.isEmpty ? .none : .menu(targets.map(\.option), targets.firstIndex { $0.id == target } ?? -1)
            )]),
            SettingsSection(id: "agents", header: "Agents", footer: footerText, rows: onCloud ? cloudRows() : computerRows()),
        ])
        if onCloud, !cloudOffered {
            onSummary?("a computer", false, [])
            return
        }
        let names: [String]? = onCloud
            ? CloudStore.agents.map(\.name)
            : harnesses[target].map { $0.filter(\.installed).map(\.label) }
        onSummary?(targetName, onCloud, names)
    }

    private static let loading = SettingsRow(id: "loading", title: "Loading…", tint: Palette.secondary, accessory: .none)

    private static func mark(_ harness: String, dimmed: Bool = false) -> UIImage? {
        let mark = BrandMarks.image(for: harness, side: SettingsStyle.rowSize + 5)
        return dimmed ? mark.flatMap { $0.withAlpha(0.45) } : mark
    }

    private func cloudRows() -> [SettingsRow] {
        if !cloudOffered, !app.isDemo {
            if cloud.info == nil { return [Self.loading] }
            return [SettingsRow(id: "no-computers", title: "No computers yet", subtitle: "Install Zeron on a computer to run agents and manage their accounts here.", symbol: "desktopcomputer", accessory: .none)]
        }
        return CloudStore.agents.map { agent in
            let count = (cloud.accounts[agent.login] ?? []).count + (cloud.accounts[agent.key] ?? []).count
            let busy = signingIn == agent.login
            return SettingsRow(
                id: "cloud:\(agent.harness)",
                title: agent.name,
                subtitle: busy ? "Finishing sign-in…" : Self.summary(active: cloud.activeAccount(agent).map { [$0.email ?? (($0.kind == "key") ? agent.keyName : nil), $0.plan].compactMap { $0 }.joined(separator: " · ") }, count: count),
                image: Self.mark(agent.harness),
                accessory: busy ? .busy : count == 0 ? .button("Sign in") : .none,
                disclosure: true
            )
        }
    }

    private func computerRows() -> [SettingsRow] {
        guard let list = harnesses[target] else { return [Self.loading] }
        let online = targetOnline
        let enabledCount = list.filter(\.offered).count
        let logins = accounts[target] ?? []
        return list.sorted { ($0.installed ? 0 : 1, $0.label) < ($1.installed ? 0 : 1, $1.label) }.map { h in
            let mine = logins.filter { $0.harness == h.id }
            let subtitle: String?
            if !h.installed {
                subtitle = "Not installed"
            } else if accounts[target] == nil {
                subtitle = failed[target] ?? (online ? "Installed" : "Offline")
            } else {
                subtitle = Self.summary(active: mine.first(where: \.active).map(Self.accountTitle), count: mine.count, showsNone: agentLoginRules(harness: h.id).signsIn)
            }
            return SettingsRow(
                id: "\(target):\(h.id)",
                title: h.label,
                subtitle: subtitle,
                image: Self.mark(h.id, dimmed: !h.installed),
                accessory: toggling.contains(h.id) ? .busy : .toggle(h.installed && h.offered),
                disclosure: h.installed && (agentLoginRules(harness: h.id).signsIn || !mine.isEmpty),
                disabled: !h.installed,
                locked: !online || (h.offered && enabledCount <= 1)
            )
        }
    }

    private func harness(_ id: String) -> String { String(id.dropFirst(target.count + 1)) }

    override func toggled(_ id: String, _ on: Bool) { setEnabled(harness(id), on) }

    override func pressed(_ id: String) {
        guard let agent = CloudStore.agents.first(where: { $0.harness == harness(id) }) else { return }
        startSignIn(agent)
    }

    static func accountTitle(_ a: DeviceAccountInfo) -> String {
        a.email ?? a.displayName ?? (a.apiKey ? "API key" : "Account")
    }

    private static func summary(active: String?, count: Int, showsNone: Bool = true) -> String? {
        switch (active, count) {
        case let (active?, n) where n > 1: return "\(active) · \(n) accounts"
        case let (active?, _): return active
        case (nil, 0): return showsNone ? "No account" : nil
        case (nil, 1): return "1 account"
        case let (nil, n): return "\(n) accounts"
        }
    }

    private func setEnabled(_ harness: String, _ on: Bool) {
        let device = target
        toggling.insert(harness)
        reload()
        Task { @MainActor in
            defer {
                self.toggling.remove(harness)
                self.reload()
            }
            guard let client = self.app.client else { return }
            do {
                self.harnesses[device] = try await client.setHarnessEnabled(deviceId: device, harness: harness, enabled: on)
                UISelectionFeedbackGenerator().selectionChanged()
            } catch {
                let a = UIAlertController(title: on ? "Couldn't turn it on" : "Couldn't turn it off", message: CloudStore.message(error), preferredStyle: .alert)
                a.addAction(UIAlertAction(title: "OK", style: .default))
                self.present(a, animated: true)
            }
        }
    }

    private func startSignIn(_ agent: CloudStore.Agent) {
        guard let client = app.client, signingIn == nil else { return }
        signingIn = agent.login
        reload()
        Task { @MainActor in
            do {
                try await self.signIn.run(agent, client: client, from: self.view)
                UINotificationFeedbackGenerator().notificationOccurred(.success)
            } catch is CancellationError {
            } catch {
                let a = UIAlertController(title: "Couldn't sign in", message: CloudStore.message(error), preferredStyle: .alert)
                a.addAction(UIAlertAction(title: "OK", style: .default))
                self.present(a, animated: true)
            }
            self.signingIn = nil
            self.cloud.refreshAccounts()
            self.reload()
        }
    }

    private func show(_ vc: UIViewController) {
        if let nav = navigationController {
            return nav.pushViewController(vc, animated: true)
        }
        vc.navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak vc] _ in
            vc?.dismiss(animated: true)
        })
        present(UINavigationController(rootViewController: vc), animated: true)
    }

    override func opened(_ row: SettingsRow, from cell: UICollectionViewCell?) {
        let harness = harness(row.id)
        if onCloud {
            guard let agent = CloudStore.agents.first(where: { $0.harness == harness }) else { return }
            show(AgentAccountsViewController(app: app, target: .cloud(agent)))
        } else {
            let device = target
            let vc = AgentAccountsViewController(
                app: app,
                target: .device(id: device, name: targetName, harness: harness, label: row.title),
                accounts: accounts[device]
            )
            vc.onChange = { [weak self] list in
                guard let self else { return }
                self.accounts[device] = list
                self.reload()
            }
            show(vc)
        }
    }
}
