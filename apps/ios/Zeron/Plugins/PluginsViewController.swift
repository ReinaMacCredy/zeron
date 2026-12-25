import UIKit

/// A computer's plugins, skills and MCP servers, each in its tab, managed as far as that computer's own window can.
final class PluginsViewController: UIViewController {
    private enum Part: Int { case plugins, skills, servers }

    private let app: AppModel
    private var store: PluginsStore { app.plugins }
    private var device: HostOption
    private var part = Part.plugins
    /// The agent whose skills are shown; all of them without one.
    private var agent: String?
    private let list = ManageList()
    private let tabs = PrSegments(["Plugins", "Skills", "MCP"], name: "plugins")
    private let chips = AgentChips()
    private let message = ManageMessage()
    private let titleButton = UIButton(type: .system)
    private let signIn = McpSignInFlow()
    private let thisPhone = WorkOSSignIn()
    private var signingIn: Set<String> = []
    private var token: AnyObject?
    /// The computers its title's menu lists.
    private var hosts: [HostOption] = []
    private var filled = false
    private lazy var found: PluginResults = {
        let found = PluginResults { [weak self] in self?.find($0) ?? [] }
        found.nothing = { [weak self] in "Plugins, skills and MCP servers on \(self?.device.name ?? "the computer")." }
        wire(found.list)
        return found
    }()

    private static let deviceKey = "plugins.device"

    static func page(_ app: AppModel) -> PluginsViewController? {
        let hosts = app.hostOptions
        let saved = UserDefaults.standard.string(forKey: deviceKey)
        guard let host = hosts.first(where: { $0.id == saved }) ?? hosts.first(where: \.online) ?? hosts.first else { return nil }
        return PluginsViewController(app: app, device: host)
    }

    private init(app: AppModel, device: HostOption) {
        self.app = app
        self.device = device
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        navigationItem.largeTitleDisplayMode = .never
        navigationItem.backButtonDisplayMode = .minimal
        titleButton.showsMenuAsPrimaryAction = true
        titleButton.accessibilityIdentifier = "plugins-device"
        navigationItem.titleView = titleButton
        let plus = UIBarButtonItem(image: UIImage(systemName: "plus"), menu: UIMenu(children: [
            UIAction(title: "Plugin from a Link", image: UIImage(systemName: "puzzlepiece.extension")) { [weak self] _ in self?.installFromLink() },
            UIAction(title: "MCP Server", image: UIImage(systemName: "server.rack")) { [weak self] _ in self?.addServer() },
        ]))
        plus.accessibilityLabel = "Add"
        plus.accessibilityIdentifier = "plugins-add"
        navigationItem.rightBarButtonItem = plus

        tabs.onSelect = { [weak self] in self?.pick(Part(rawValue: $0) ?? .plugins) }
        chips.onPick = { [weak self] id in
            self?.agent = id
            self?.reload(animated: false)
        }
        let head = UIView()
        tabs.translatesAutoresizingMaskIntoConstraints = false
        head.addSubview(tabs)
        NSLayoutConstraint.activate([
            tabs.topAnchor.constraint(equalTo: head.topAnchor, constant: 6),
            tabs.bottomAnchor.constraint(equalTo: head.bottomAnchor, constant: -12),
            tabs.leadingAnchor.constraint(equalTo: head.leadingAnchor, constant: 16),
            tabs.trailingAnchor.constraint(equalTo: head.trailingAnchor, constant: -16),
        ])
        list.own = ["tabs": head, "agents": chips, "message": message]
        list.frame = view.bounds
        list.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        list.topEdgeEffect.style = .soft
        list.accessibilityIdentifier = "plugins-list"
        list.refreshControl = UIRefreshControl(frame: .zero, primaryAction: UIAction { [weak self] _ in self?.pulled() })
        wire(list)
        view.addSubview(list)
        setContentScrollView(list, for: .top)
        token = app.observe { [weak self] in self?.hostsChanged() }
        paintTitle()
        reload(animated: false)
    }

    private func wire(_ list: ManageList) {
        list.onOpen = { [weak self] in self?.open($0) }
        list.onToggle = { [weak self, weak list] row, on in
            self?.toggle(row.id, on) { if !$0 { list?.putBack(row.id) } }
        }
        list.onChip = { [weak self] row in
            guard let self else { return }
            if let server = self.server(row.id) { self.signIn(server) } else { self.open(row) }
        }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        store.onChange = { [weak self] in self?.changed() }
        store.watch(device.id)
        reload(animated: false)
        mainShell?.search(in: SearchDeck.Subject(list: found, words: "Search plugins, skills, MCP", hint: "Search the plugins, skills and MCP servers on this computer"))
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        mainShell?.search(in: nil)
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        store.onChange = nil
        store.rest()
    }

    // MARK: Which computer

    private func hostsChanged() {
        // (Every change in the workspace comes by here, and an open menu goes when it is set anew.)
        guard app.hostOptions != hosts else { return }
        guard let now = app.hostOptions.first(where: { $0.id == device.id }), now != device else { return paintTitle() }
        let back = now.online && !device.online
        device = now
        paintTitle()
        if back { Task { await store.refresh(now.id) } }
        reload(animated: true)
    }

    private func pick(_ host: HostOption) {
        guard host.id != device.id else { return }
        UserDefaults.standard.set(host.id, forKey: Self.deviceKey)
        device = host
        agent = nil
        filled = false
        paintTitle()
        store.watch(host.id)
        reload(animated: false)
        list.fadeIn(under: "tabs")
    }

    private func paintTitle() {
        hosts = app.hostOptions
        let several = hosts.count > 1
        let words = NSMutableAttributedString(string: "Plugins", attributes: [.font: Fonts.ui(.sansSemibold, 17), .foregroundColor: Palette.text])
        if several, let arrow = UIImage(systemName: "chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10, weight: .bold))?.withTintColor(Palette.secondary, renderingMode: .alwaysOriginal) {
            words.append(NSAttributedString(string: " "))
            words.append(NSAttributedString(attachment: NSTextAttachment(image: arrow)))
        }
        words.append(NSAttributedString(string: "\n" + device.name, attributes: [.font: Fonts.ui(.sansMedium, 11.5), .foregroundColor: Palette.secondary]))
        let style = NSMutableParagraphStyle()
        style.alignment = .center
        style.lineBreakMode = .byTruncatingMiddle
        words.addAttribute(.paragraphStyle, value: style, range: NSRange(location: 0, length: words.length))
        titleButton.titleLabel?.numberOfLines = 2
        UIView.performWithoutAnimation {
            titleButton.setAttributedTitle(words, for: .normal)
            titleButton.sizeToFit()
            titleButton.layoutIfNeeded()
        }
        titleButton.isUserInteractionEnabled = several
        titleButton.accessibilityLabel = "Plugins on \(device.name)"
        titleButton.accessibilityHint = several ? "Picks another computer" : nil
        titleButton.accessibilityTraits = several ? .button : .header
        titleButton.menu = UIMenu(children: hosts.map { host in
            UIAction(title: host.name, subtitle: host.online ? nil : "Offline", attributes: host.online || host.id == device.id ? [] : .disabled, state: host.id == device.id ? .on : .off) { [weak self] _ in
                self?.pick(host)
            }
        })
    }

    // MARK: Showing

    private func pick(_ next: Part) {
        guard next != part else { return }
        part = next
        list.show(lines(), animated: false)
        list.fadeIn(under: "tabs")
    }

    private func changed() {
        let first = !filled
        reload(animated: true)
        found.refresh()
        (presentedViewController as? ManageSheet)?.refresh()
        guard first, filled, view.window != nil else { return }
        list.fadeIn(under: "tabs")
    }

    private func reload(animated: Bool) {
        let known = store[device.id]
        let next = lines()
        filled = !next.contains { if case .wait = $0 { true } else { false } }
        list.show(next, animated: animated && filled)
        tabs.count(0, known.plugins?.count)
        tabs.count(1, known.skills?.skills.count)
        tabs.count(2, known.servers?.servers.count)
    }

    private func lines() -> [ManageList.Line] {
        let known = store[device.id]
        var out: [ManageList.Line] = [.own("tabs")]
        switch part {
        case .plugins:
            guard let plugins = known.plugins else { return out + missing(.plugins) }
            if plugins.isEmpty {
                message.show("No plugins yet", "Install one from a link, or add it on \(device.name).", action: "Install from a Link") { [weak self] in self?.installFromLink() }
                out.append(.own("message"))
            }
            out += plugins.map { .row(PluginWords.row($0)) }
        case .skills:
            guard let skills = known.skills else { return out + missing(.skills) }
            if skills.skills.isEmpty {
                message.show("No skills yet", "The skills of the agents on \(device.name) show here.")
                return out + [.own("message")]
            }
            if let agent, !skills.agents.contains(where: { $0.id == agent }) { self.agent = nil }
            chips.show([.init(id: nil, name: "All", count: skills.skills.count)] + skills.agents.map { agent in
                .init(id: agent.id, name: agent.name, count: skills.skills.count { $0.agents.contains(agent.id) })
            }, on: agent)
            out.append(.own("agents"))
            out += skills.skills.filter { skill in agent.map(skill.agents.contains) ?? true }.map { .row(PluginWords.row($0)) }
        case .servers:
            guard let servers = known.servers else { return out + missing(.servers) }
            if !servers.servers.isEmpty { out.append(.head("Your servers", servers.servers.count)) }
            out += servers.servers.map { .row(row($0)) }
            if !servers.presets.isEmpty { out.append(.head("Add a service", nil)) }
            out += servers.presets.map { .row(PluginWords.row($0)) }
        }
        return out
    }

    private func row(_ server: McpServerInfo) -> ManageRow {
        var row = PluginWords.row(server, on: device.name)
        if signingIn.contains(server.id) {
            row.detail = "Waiting for sign-in…"
            row.detailColor = Palette.secondary
            row.trailing = .busy
        }
        return row
    }

    private func missing(_ part: PluginsStore.Part) -> [ManageList.Line] {
        guard let problem = store[device.id].problems[part] ?? (device.online ? nil : .offline(device: device.name)) else { return (0..<7).map { .wait($0) } }
        let again: () -> Void = { [weak self] in self?.retry() }
        switch problem {
        case let .offline(name):
            message.show("\(name) is offline", "Its plugins, skills and MCP servers show here once it's online again, with Zeron running.", action: "Try Again", press: again)
        case let .olderZeron(name):
            message.show("\(name) runs an older Zeron", "Update Zeron there to see and change this from your phone.", action: "Try Again", press: again)
        case .confirmPhone:
            message.show("Confirm this phone", "\(device.name) shows this only to a phone it knows.", action: "Confirm") { [weak self] in
                self?.confirmPhone { if $0 { again() } }
            }
        case .refused, .failed:
            message.show("Couldn't load this from \(device.name)", problem.line, action: "Try Again", press: again)
        }
        return [.own("message")]
    }

    private func retry() {
        let id = device.id
        filled = false
        Task { await store.refresh(id) }
        reload(animated: false)
        list.fadeIn(under: "tabs")
    }

    private func pulled() {
        let id = device.id
        Task { @MainActor in
            async let pause: Void? = try? Task.sleep(for: .milliseconds(600))
            await store.refresh(id)
            _ = await pause
            list.refreshControl?.endRefreshing()
        }
    }

    // MARK: Finding

    private func find(_ query: String) -> [ManageList.Line] {
        let words = query.split(separator: " ").map(String.init)
        let known = store[device.id]
        var out: [ManageList.Line] = []
        func add(_ title: String, _ rows: [ManageRow]) {
            guard !rows.isEmpty else { return }
            out.append(.head(title, rows.count))
            out += rows.map { .row($0) }
        }
        add("Plugins", (known.plugins ?? []).filter { PluginWords.has(words, $0.name, $0.description) }.map { PluginWords.row($0, switched: false) })
        add("MCP servers", (known.servers?.servers ?? []).filter { PluginWords.has(words, $0.name, $0.address ?? "") }.map(row)
            + (known.servers?.presets ?? []).filter { PluginWords.has(words, $0.name, $0.description) }.map(PluginWords.row))
        add("Skills", (known.skills?.skills ?? []).filter { PluginWords.has(words, $0.title, $0.name, $0.description) }.map(PluginWords.row))
        return out
    }

    // MARK: Doing

    /// Does something on the computer. When it first wants to know this phone, that comes in between.
    private func act(on sheet: ManageSheet? = nil, confirmed: Bool = false, _ work: @escaping @MainActor (CoreClient, String) async throws -> Void, then done: @escaping (Bool) -> Void = { _ in }) {
        guard let client = app.client else { return done(false) }
        let id = device.id
        Task { @MainActor [weak sheet] in
            do {
                #if DEBUG
                if PluginsStore.asksForThisPhone { throw ManageFailure.ConfirmPhone }
                #endif
                try await work(client, id)
                done(true)
            } catch is CancellationError {
                done(false)
            } catch ManageFailure.ConfirmPhone where !confirmed {
                confirmPhone { [weak self] ok in
                    guard ok, let self else { return done(false) }
                    self.act(on: sheet, confirmed: true, work, then: done)
                }
            } catch {
                let line = ManageProblem(error).line
                if let sheet { sheet.complain(line) } else { say(line) }
                done(false)
            }
        }
    }

    private func say(_ text: String, action: String? = nil, press: (() -> Void)? = nil) {
        Toast.show(text, action: action, in: view.window, handler: press)
    }

    private var top: UIViewController {
        var top: UIViewController = mainShell ?? self
        while let next = top.presentedViewController, !next.isBeingDismissed { top = next }
        return top
    }

    private func toggle(_ row: String, _ on: Bool, on sheet: ManageSheet? = nil, then done: @escaping (Bool) -> Void) {
        let store = store
        if let plugin = plugin(row) {
            act(on: sheet, { store.keep(try await $0.setPluginOn(deviceId: $1, id: plugin.id, on: on), $1) }, then: done)
        } else if let server = server(row) {
            act(on: sheet, { store.keep(try await $0.setMcpServerEnabled(deviceId: $1, id: server.id, enabled: on), $1) }, then: done)
        }
    }

    private func plugin(_ row: String) -> PluginInfo? { store[device.id].plugins?.first { "plugin:" + $0.id == row } }
    private func server(_ row: String) -> McpServerInfo? { store[device.id].servers?.servers.first { "server:" + $0.id == row } }

    private func open(_ row: ManageRow) {
        if plugin(row.id) != nil {
            openPlugin(row.id)
        } else if server(row.id) != nil {
            openServer(row.id)
        } else if let preset = store[device.id].servers?.presets.first(where: { "service:" + $0.id == row.id }) {
            connect(preset)
        } else if let skill = store[device.id].skills?.skills.first(where: { PluginWords.id($0) == row.id }) {
            open(skill)
        }
    }

    private func ask(_ title: String, _ text: String, _ button: String, press: @escaping () -> Void) {
        let alert = UIAlertController(title: title, message: text, preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel))
        alert.addAction(UIAlertAction(title: button, style: .destructive) { _ in press() })
        top.present(alert, animated: true)
    }

    /// The button waits, and the sheet goes once the computer did it.
    private func act(_ button: SheetButton, on sheet: ManageSheet?, _ work: @escaping @MainActor (CoreClient, String) async throws -> Void, then done: @escaping () -> Void = {}) {
        button.busy = true
        sheet?.settling = true
        act(on: sheet, work) { [weak sheet] ok in
            button.busy = false
            guard ok else {
                sheet?.settling = false
                return
            }
            sheet?.dismiss(animated: true)
            done()
        }
    }

    // MARK: A plugin

    private func openPlugin(_ row: String) {
        let store = store, device = device
        let sheet = ManageSheet { [weak self] sheet in
            guard let self, let plugin = self.plugin(row) else { return nil }
            let asks = plugin.status == .waiting, runs = plugin.status == .on || plugin.status == .off
            var body: [UIView] = []
            if let about = plugin.description.nonEmpty { body.append(ManagePiece.text(about)) }
            func remove(_ title: String) -> UIView {
                ManagePiece.button(title, .danger, id: "remove") { [weak self, weak sheet] button in
                    self?.ask("Remove this plugin?", "It stops everywhere in Zeron on \(device.name) at once. Its folder goes to the removed items in that computer's plugins folder, in case you want it back.", "Remove") {
                        self?.act(button, on: sheet, { store.keep(try await $0.removePlugin(deviceId: $1, id: plugin.id), $1) }) { self?.say("Removed from \(device.name)") }
                    }
                }
            }
            switch plugin.status {
            case .waiting:
                if plugin.author == "Unknown author" {
                    body.append(ManagePiece.card("Unverified", "Zeron can't confirm who made this. Allow it only if you trust where it came from."))
                }
                if plugin.asks.isEmpty {
                    body.append(ManagePiece.text("It asks for nothing beyond running in its own space."))
                } else {
                    body += [ManagePiece.heading("It asks to"), ManagePiece.asks(plugin.asks)]
                }
                body.append(ManagePiece.button("Allow on \(device.name)", .main, id: "allow") { [weak self, weak sheet] button in
                    self?.act(button, on: sheet, { store.keep(try await $0.allowPlugin(deviceId: $1, id: plugin.id, hash: plugin.hash), $1) }) { self?.say("\(plugin.name) is on") }
                })
                body.append(ManagePiece.button("Not Now", .plain, id: "decline") { [weak self, weak sheet] button in
                    self?.act(button, on: sheet, { store.keep(try await $0.declinePlugin(deviceId: $1, id: plugin.id, hash: plugin.hash), $1) })
                })
            case .changed:
                body.append(ManagePiece.card("Changed since you allowed it", "It changed after you allowed it, so it won't run. Remove it, then install it again if you still want it."))
                body.append(remove("Remove from \(device.name)"))
            case .broken:
                body.append(ManagePiece.card("It can't load", plugin.error?.nonEmpty ?? "Update it or remove it."))
                body.append(self.updateButton(plugin, sheet))
                if !plugin.builtin { body.append(remove("Remove from \(device.name)")) }
            case .on, .off:
                if !plugin.asks.isEmpty { body += [ManagePiece.heading("It can"), ManagePiece.asks(plugin.asks)] }
                if plugin.builtin {
                    body.append(ManagePiece.note("Part of Zeron: it can be turned off, not removed."))
                } else {
                    if plugin.update != nil { body.append(self.updateButton(plugin, sheet)) }
                    body.append(remove("Remove from \(device.name)"))
                }
            }
            return .init(
                key: [plugin.status == .off ? .on : plugin.status, plugin.asks, plugin.update, plugin.error, plugin.version] as [AnyHashable],
                head: .init(art: PluginWords.art(plugin), title: asks ? "Allow \(plugin.name)?" : plugin.name, detail: [plugin.author, plugin.version].filter { !$0.isEmpty }.joined(separator: " · "), on: runs ? plugin.status == .on : nil),
                body: body
            )
        }
        present(sheet, toggles: row)
    }

    private func updateButton(_ plugin: PluginInfo, _ sheet: ManageSheet) -> UIView {
        let store = store
        guard let version = plugin.update else {
            return ManagePiece.button("Check for Updates", .plain, id: "check") { [weak self, weak sheet] button in
                button.busy = true
                self?.act(on: sheet, { store.keep(try await $0.checkPluginUpdates(deviceId: $1), $1) }) { ok in
                    button.busy = false
                    if ok, let self, self.plugin("plugin:" + plugin.id)?.update == nil { self.say("No newer version") }
                }
            }
        }
        return ManagePiece.button("Update to \(version)", .main, id: "update") { [weak self, weak sheet] button in
            self?.act(button, on: sheet, { store.keep(try await $0.updatePlugin(deviceId: $1, id: plugin.id), $1) }) { self?.say("Updated \(plugin.name)") }
        }
    }

    private func present(_ sheet: ManageSheet, toggles row: String? = nil) {
        if let row {
            sheet.onToggle = { [weak self, weak sheet] on in
                self?.toggle(row, on, on: sheet) { if !$0 { sheet?.putBack(!on) } }
            }
        }
        view.window?.endEditing(true)
        top.present(sheet, animated: true)
    }

    private func installFromLink() {
        let store = store, device = device
        let link = UITextField()
        link.placeholder = "https://"
        link.keyboardType = .URL
        link.textContentType = .URL
        link.autocapitalizationType = .none
        link.returnKeyType = .done
        link.accessibilityIdentifier = "plugins-link"
        let sheet = ManageSheet { [weak self] sheet in
            .init(key: "link", head: .init(art: .init(source: .symbol("link"), tint: Palette.projectDots[1]), title: "Install a plugin", detail: "on \(device.name)"), body: [
                ManagePiece.text("Paste a link to a .zeron-plugin file, a GitHub release or a repository. You allow what it asks before it runs."),
                ManagePiece.field(link),
                ManagePiece.button("Install", .main, id: "install") { [weak self, weak sheet] button in
                    let url = (link.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    guard url.lowercased().hasPrefix("https://") else {
                        sheet?.complain("Paste a link that starts with https://")
                        return
                    }
                    let before = Set((store[device.id].plugins ?? []).map(\.id))
                    self?.act(button, on: sheet, { store.keep(try await $0.installPlugin(deviceId: $1, url: url), $1) }) {
                        guard let self else { return }
                        guard let new = store[device.id].plugins?.first(where: { !before.contains($0.id) && $0.status == .waiting }) else { return self.say("Installed") }
                        self.say("Installed \(new.name). Allow it to turn it on.", action: "Review") { [weak self] in self?.openPlugin("plugin:" + new.id) }
                    }
                },
            ])
        }
        sheet.firstField = link
        present(sheet)
    }

    // MARK: A server

    private func openServer(_ row: String) {
        let store = store, device = device
        let sheet = ManageSheet { [weak self] sheet in
            guard let self, let server = self.server(row) else { return nil }
            let said = PluginWords.status(server, on: device.name)
            let waits = self.signingIn.contains(server.id), wants = PluginWords.wantsSignIn(server) && !waits
            let reach = server.runsCommand ? "It runs on \(device.name) and stays there."
                : server.synced ? "Every agent can use it, on each of your devices." : "Every agent on \(device.name) can use it."
            var body = [ManagePiece.text(reach)]
            if let address = server.address?.nonEmpty { body.append(ManagePiece.note(address)) }
            if waits {
                body.append(ManagePiece.button("Cancel Sign-In", .plain, id: "cancel-sign-in") { [weak self] _ in self?.signIn.cancel() })
            } else if wants {
                body.append(ManagePiece.button(server.status == .signInAgain ? "Sign In Again" : "Sign In", .main, id: "sign-in") { [weak self] _ in self?.signIn(server) })
            }
            body.append(ManagePiece.button("Remove", .danger, id: "remove") { [weak self, weak sheet] button in
                self?.ask("Remove \(server.name)?", server.runsCommand ? "It is taken off \(device.name)." : "Its sign-in is deleted from \(server.synced ? "Zeron Vault and " : "")\(device.name). You can connect it again any time.", "Remove") {
                    self?.act(button, on: sheet, { store.keep(try await $0.removeMcpServer(deviceId: $1, id: server.id), $1) }) { self?.say("\(server.name) removed") }
                }
            })
            return .init(
                key: [waits, wants, server.status, server.synced, server.address] as [AnyHashable],
                head: .init(art: PluginWords.art(server), title: server.name, detail: waits ? "Waiting for sign-in…" : said.text, detailColor: waits ? Palette.secondary : said.color, on: wants || waits ? nil : server.enabled && server.status != .off),
                body: body
            )
        }
        present(sheet, toggles: row)
    }

    private func signIn(_ server: McpServerInfo) {
        guard signingIn.insert(server.id).inserted else { return }
        changed()
        let store = store, name = device.name
        act({ [weak self] client, id in
            guard let self else { throw CancellationError() }
            try await self.signIn.run(server.id, on: id, client: client, from: self.view.window)
            store.keep(try await client.mcpServers(deviceId: id), id)
        }) { [weak self] ok in
            guard let self else { return }
            self.signingIn.remove(server.id)
            self.changed()
            if ok { self.say("\(server.name) connected on \(name)") }
        }
    }

    private func connect(_ preset: McpPresetInfo) {
        let store = store, device = device, vault = store[device.id].servers?.vault == true
        let sheet = ManageSheet { [weak self] sheet in
            .init(key: "connect", head: .init(art: PluginWords.art(service: preset.id), title: "Connect \(preset.name)", detail: preset.description), body: [
                ManagePiece.text((preset.signsIn ? "You sign in to \(preset.name) in the browser." : "It needs no sign-in.") + " Your agents can use it in every chat, " + (vault ? "and it syncs to your devices with Zeron Vault." : "on \(device.name).")),
                ManagePiece.button(preset.signsIn ? "Continue in Browser" : "Connect", .main, id: "connect") { [weak self, weak sheet] button in
                    self?.act(button, on: sheet, { store.keep(try await $0.addMcpPreset(deviceId: $1, preset: preset.id), $1) }) {
                        self?.added(preset.name) { $0.preset == preset.id }
                    }
                },
                ManagePiece.button("Cancel", .plain, id: "cancel") { [weak sheet] _ in sheet?.dismiss(animated: true) },
            ])
        }
        present(sheet)
    }

    /// A server just added signs in at once, when it has to.
    private func added(_ name: String, _ which: (McpServerInfo) -> Bool) {
        guard let server = store[device.id].servers?.servers.last(where: which) else { return }
        if PluginWords.wantsSignIn(server) { signIn(server) } else { say("\(name) added") }
    }

    private func addServer() {
        let store = store, device = device
        let name = UITextField(), url = UITextField(), asks = UISwitch()
        name.placeholder = "Name"
        name.autocapitalizationType = .words
        name.accessibilityIdentifier = "plugins-server-name"
        url.placeholder = "https://"
        url.keyboardType = .URL
        url.textContentType = .URL
        url.autocapitalizationType = .none
        url.accessibilityIdentifier = "plugins-server-url"
        asks.isOn = true
        asks.accessibilityIdentifier = "plugins-server-signs-in"
        let sheet = ManageSheet { [weak self] sheet in
            .init(key: "server", head: .init(art: .init(source: .symbol("server.rack"), tint: Palette.projectDots[1]), title: "Add an MCP server", detail: "on \(device.name)"), body: [
                ManagePiece.text("Any server your agents can reach by its address. One that runs a command is added on \(device.name), in Settings → MCP."),
                ManagePiece.field(name),
                ManagePiece.field(url),
                ManagePiece.toggle("Sign in in the browser", asks),
                ManagePiece.button("Add Server", .main, id: "add-server") { [weak self, weak sheet] button in
                    let called = (name.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    let address = (url.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !called.isEmpty, address.lowercased().hasPrefix("https://") else {
                        sheet?.complain(called.isEmpty ? "Give the server a name" : "Enter an address that starts with https://")
                        return
                    }
                    let before = Set((store[device.id].servers?.servers ?? []).map(\.id)), signsIn = asks.isOn
                    self?.act(button, on: sheet, { store.keep(try await $0.addMcpServer(deviceId: $1, name: called, url: address, signsIn: signsIn), $1) }) {
                        self?.added(called) { !before.contains($0.id) }
                    }
                },
            ])
        }
        sheet.firstField = name
        present(sheet)
    }

    // MARK: A skill

    private func open(_ skill: SkillInfo) {
        let store = store, device = device, agents = store[device.id].skills?.agents ?? []
        let text = SkillText()
        let sheet = ManageSheet { [weak self] sheet in
            var body: [UIView] = []
            if let about = skill.description.nonEmpty { body.append(ManagePiece.text(about)) }
            body.append(ManagePiece.badges(skill.agents.map { id in (id, agents.first { $0.id == id }?.name ?? HarnessNames.label(id)) }))
            body.append(ManagePiece.heading("SKILL.md"))
            body.append(ManagePiece.view(text, above: 8))
            body.append(ManagePiece.button("Try in a New Chat", .main, id: "try") { [weak self, weak sheet] button in
                button.busy = true
                self?.tryOut(skill) { sheet?.dismiss(animated: true, completion: $0) }
            })
            if skill.removable {
                body.append(ManagePiece.button("Uninstall", .danger, id: "uninstall") { [weak self, weak sheet] button in
                    self?.ask("Uninstall \(skill.title)?", "Moves the skill to the Trash on \(device.name). Every agent that loads it loses it.", "Move to Trash") {
                        self?.act(button, on: sheet, { store.keep(try await $0.uninstallSkill(deviceId: $1, skill: skill), $1) }) { self?.say("Moved to the Trash on \(device.name)") }
                    }
                })
            }
            return .init(key: "skill", head: .init(art: PluginWords.skillArt, title: skill.title, detail: skill.folder), body: body)
        }
        text.onResize = { [weak sheet] in sheet?.resize() }
        present(sheet)
        guard let client = app.client else { return }
        Task { @MainActor in
            do {
                text.show(PluginWords.body(try await client.readSkill(deviceId: device.id, skill: skill)))
            } catch {
                text.show("*\(ManageProblem(error).line)*")
            }
        }
    }

    /// A new chat on this computer, by an agent that has the skill, with the skill first in what is typed.
    private func tryOut(_ skill: SkillInfo, close: @escaping (@escaping () -> Void) -> Void) {
        guard let client = app.client, let shell = mainShell else { return close {} }
        let id = device.id, agents = agent.map { skill.agents.contains($0) ? [$0] : skill.agents } ?? skill.agents
        let agent = agents.contains(app.lastDraft.harness) ? app.lastDraft.harness : agents.first ?? app.lastDraft.harness
        Task { @MainActor in
            let entry = await client.invocationCatalog(deviceId: id, harness: agent, chatId: nil, spaceId: nil, skill: true).entries.first { $0.name == skill.name }
            let word = entry.map { $0.link ?? $0.insert } ?? "$" + skill.name
            close { shell.startChat(with: word, agent: agent, on: id) }
        }
    }

    // MARK: This phone

    private func confirmPhone(_ done: @escaping (Bool) -> Void) {
        var confirmed = false
        let device = device
        let sheet = ManageSheet { [weak self] sheet in
            .init(key: "phone", head: .init(art: .init(source: .symbol("iphone")), title: "Confirm this phone", detail: "Once, for all your computers"), body: [
                ManagePiece.text("\(device.name) lets only a phone it knows change its plugins, skills and MCP servers. Sign in to Zeron again to confirm this one."),
                ManagePiece.button("Sign In", .main, id: "confirm") { [weak self, weak sheet] button in
                    guard let self, let sheet else { return }
                    button.busy = true
                    Task { @MainActor in
                        let problem = await self.thisPhone.confirm(app: self.app, from: sheet)
                        button.busy = false
                        switch problem {
                        case .done:
                            confirmed = true
                            sheet.dismiss(animated: true)
                        case .cancelled: break
                        case let .failed(why): sheet.complain(why)
                        }
                    }
                },
                ManagePiece.button("Not Now", .plain, id: "confirm-later") { [weak sheet] _ in sheet?.dismiss(animated: true) },
            ])
        }
        sheet.onClose = { done(confirmed) }
        present(sheet)
    }
}

/// What the page's search found, in the same rows.
private final class PluginResults: UIView, SearchList {
    let list = ManageList()
    var nothing: (() -> String)?
    private let message = ManageMessage()
    private let find: (String) -> [ManageList.Line]
    private var query = ""

    init(find: @escaping (String) -> [ManageList.Line]) {
        self.find = find
        super.init(frame: .zero)
        list.own = ["nothing": message]
        list.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        list.keyboardDismissMode = .interactive
        list.contentInsetAdjustmentBehavior = .never
        list.contentInset = UIEdgeInsets(top: 10, left: 0, bottom: 20, right: 0)
        list.accessibilityIdentifier = "plugins-results"
        addSubview(list)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        list.frame = bounds
    }

    func search(_ text: String) {
        query = text.trimmingCharacters(in: .whitespaces)
        refresh()
    }

    func refresh() {
        guard !query.isEmpty else { return list.show([], animated: false) }
        var lines = find(query)
        if lines.isEmpty {
            message.show("Nothing called “\(query)”", nothing?() ?? "")
            lines = [.own("nothing")]
        }
        list.show(lines, animated: false)
    }
}
