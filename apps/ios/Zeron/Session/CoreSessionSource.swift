import UIKit

final class CoreSessionSource: SessionSource {
    private(set) var chrome = SessionChrome()
    var onChange: (() -> Void)?
    var onPresent: ((UIViewController) -> Void)?
    private weak var app: AppModel?
    private let client: CoreClient
    private let handle: SessionHandle
    private let chatId: String
    private var token: AnyObject?
    private var appToken: AnyObject?
    private var hostDevice = "" {
        didSet { if hostDevice != oldValue { connectVisuals() } }
    }
    /// What a chat with no model of its own runs: its host's default (the
    /// catalog's first model), by "device|harness". Seeded from the built-in
    /// list so the chip never shows a bare provider name, then the host's.
    private var defaultModels: [String: ModelInfo] = [:]
    private var defaultModelsLoading: Set<String> = []
    private weak var engine: TranscriptView?
    private var models: [ModelInfo] = []
    private var modelsKey = ""
    /// The key `models` came for; `modelsKey` moves first, when they are asked for.
    private var modelsFrom = ""
    private let invocationCatalogs = InvocationCatalogs()
    private weak var shownContext: ContextSheetViewController?
    private weak var shownContextCard: ContextCardViewController?
    private weak var shownModel: ModelCardViewController?
    private var profiles: [ProfileRow] = []
    private var profilesFor: ChatConfig?
    private let reviewSheets = NSHashTable<AnyObject>.weakObjects()

    init(app: AppModel, client: CoreClient, handle: SessionHandle, chatId: String) {
        self.app = app
        self.client = client
        self.handle = handle
        self.chatId = chatId
        token = app.observeSession(chatId) { [weak self] in self?.refresh() }
        appToken = app.observe { [weak self] in self?.refresh() }
        refresh()
    }

    func attach(_ engine: TranscriptView) {
        _ = engine.attach(client: client, chatId: chatId)
        self.engine = engine
        connectVisuals()
        handle.setViewAttached(attached: true)
    }

    private func connectVisuals() {
        guard let engine, !hostDevice.isEmpty else { return }
        engine.setVisualSource(client: client, deviceId: hostDevice, pixelScale: Float(max(2, UITraitCollection.current.displayScale)))
    }

    func detach() {
        handle.setViewAttached(attached: false)
    }

    var isUnused: Bool {
        let t = handle.transcriptStatus()
        return t.entryCount == 0 && t.pendingCount == 0 && handle.composer().queue.isEmpty
    }

    func reattach() {
        handle.setViewAttached(attached: true)
    }

    private func refresh() {
        let c = handle.composer()
        let row = app?.row(chatId)
        hostDevice = c.host.deviceId
        var next = SessionChrome()
        next.title = c.title
        let project = row?.project?.name ?? "No project"
        let hostName = row?.isCloud == true ? row?.deviceName : c.host.name
        next.hostName = hostName
        next.subtitle = hostName.map { "\(project) @ \($0)" } ?? project
        next.running = c.live.turnRunning && c.live.canInterrupt
        next.resumable = c.live.resumable
        next.canSteer = c.host.capabilities.midTurnSteering ?? true
        next.placeholder = row?.moveComposerNote ?? "Message \(row?.harnessLabel ?? "the agent")"
        next.closed = row?.moveComposerNote != nil
        next.move = row?.moveBanner
        next.moveChatId = row?.moveChatId
        var controls = ComposerControls(harness: row?.harness ?? "claude-code")
        let config = client.sessionConfig(chatId: chatId)
        if let model = row?.modelLabel ?? row.flatMap({ defaultModel(for: $0)?.label }) ?? row?.harnessLabel {
            controls.model = model
        }
        loadModels(harness: row?.harness ?? "claude-code")
        let model = currentModel
        if let r = row?.reasoning, !r.isEmpty {
            let fast = model.flatMap { m in config.map { fastModeOn(model: m, config: $0) } } ?? false
            controls.effort = fast ? "\(reasoningLabel(level: r)) · Fast" : reasoningLabel(level: r)
        }
        let offered = c.host.capabilities.accessModes
        let plan = c.host.capabilities.supportsPlan == true ? config?.plan ?? false : nil
        controls.access = Self.accessTag(resolveAccess(wanted: config?.access ?? .fullAccess, offered: offered), plan: plan)
        if let usage = c.contextUsage, let window = usage.window, window > 0 {
            let fraction = usage.tokens.map { Double($0) / Double(window) }
            controls.context = .init(fraction: fraction, label: fraction.map { "\(Int(($0 * 100).rounded()))%" } ?? ComposerControls.Context.size(window))
        } else {
            let content = contextContent()
            if content != .init() {
                controls.context = content.card.map(ComposerControls.Context.init(card:)) ?? .init(fraction: nil, label: "Context")
            }
        }
        next.controls = controls
        if !c.stagedComments.isEmpty {
            let labels = handle.stagedCommentsLabels()
            next.comments = .init(title: labels.title, clear: labels.clear, items: c.stagedComments)
        }
        if let sendFailure {
            next.banner = .failed(sendFailure)
        } else if let compactNotice {
            next.banner = .notice(compactNotice)
        } else if c.compacting {
            next.banner = .working(since: nil, word: "Compacting context")
        } else if c.sendState == .failed {
            next.banner = .notDelivered
        } else if app?.connectivity?.state == .offline, c.sendState != nil {
            next.banner = .offline
        } else if c.sendState == .queued {
            if row?.isCloud != true {
                next.banner = .failed("\(c.host.name ?? "Host") is offline — will send when it's back")
            }
        } else if c.sendState == .sending, c.transferStalled {
            next.banner = .working(since: nil, word: "\(c.host.name ?? "Host") isn't answering, still trying")
        } else if c.sendState == .sending {
            next.banner = .sending(progress: c.transferProgress)
        } else if app?.connectivity?.state == .offline {
            next.banner = .offline
        } else if !c.room.connected, let retry = c.room.retryAtMs {
            next.banner = .reconnecting(in: max(1, Int((retry - Int64(Date().timeIntervalSince1970 * 1000)) / 1000)))
        } else if let pill = c.limitPill {
            next.banner = .limit(pill.text)
        }
        next.limitPill = c.limitPill
        if next.banner == .none, let offer = c.resumeCompaction {
            next.banner = .offer(title: offer.title, body: offer.body)
        }
        next.uploadProgress = c.transferProgress
        next.prediction = c.prediction
        // Working state is shown at the transcript tail (layout engine), not here.
        if let input = c.openInput, !input.answered {
            next.ask = .init(id: input.requestId, questions: input.questions.map(SessionChrome.Question.init), approval: input.approval)
        }
        next.queue = c.queue.map { q in
            let gate: String? = switch q.gate {
            case let .editing(_, _, mine)?: mine ? "Editing" : "Being edited"
            case .reviewRequired?: "Needs review"
            case nil: q.actionPending ? "Updating" : q.waitsLabel
            }
            return SessionChrome.QueuedItem(id: q.id, text: ChipText.named(q.visibleText, chips: client.composerChips(text: q.visibleText)), thumbnail: nil, gate: gate, from: q.fromLabel, action: q.primaryAction, image: q.image)
        }
        next.error = pickFailure ?? c.queueError
        next.pickPages = handle.pickPages()
        let roster = handle.backgroundRoster(nowMs: nowMs())
        next.background = .init(roster: roster, review: c.review)
        next.emptyNotice = switch c.transcriptLoad {
        case .ready: nil
        case .syncing: .syncing
        case .reconnecting: .reconnecting
        case .offline: .offline
        case .hostAway: .hostAway
        }
        if next != chrome {
            chrome = next
            onChange?()
        }
        shownContext?.reload()
        shownContextCard?.reload()
        if shownModel != nil { loadProfiles() }
        shownModel?.reload()
        for case let sheet as ReviewReloading in reviewSheets.allObjects { sheet.reload() }
    }

    private func loadModels(harness: String) {
        let key = "\(hostDevice)|\(harness)"
        guard key != modelsKey, !hostDevice.isEmpty else { return }
        modelsKey = key
        Task { @MainActor [weak self] in
            guard let self else { return }
            let models = await self.client.listModels(deviceId: self.hostDevice, harness: harness)
            guard self.modelsKey == key else { return }
            self.models = models
            self.modelsFrom = key
            self.refresh()
        }
    }

    private var currentModel: ModelInfo? {
        let id = app?.row(chatId)?.model
        return models.first { $0.id == id } ?? models.first
    }

    private func contextContent() -> ContextSheetViewController.Content {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        let stats = handle.statsView(nowMs: now)
        let compact = handle.compactSection(nowMs: now)
        guard let model = currentModel, let config = client.sessionConfig(chatId: chatId) else { return .init(stats: stats, compact: compact) }
        return .init(card: contextCard(model: model, config: config, tokens: handle.composer().contextUsage?.tokens), stats: stats, compact: compact)
    }

    func contextCardController() -> ComposerCard? {
        let card = ContextCardViewController(
            state: { [weak self] in self?.contextCardState() ?? .init() },
            toggleLong: { [weak self] in
                guard let self, let model = self.currentModel else { return }
                self.setConfig { $0 = toggleLongContext(model: model, config: $0) }
            },
            pick: { [weak self] position in
                guard let self, let model = self.currentModel else { return }
                self.setConfig { $0 = pickContext(model: model, config: $0, position: position) }
            },
            limit: { [weak self] limit in
                guard let self, let model = self.currentModel else { return }
                self.setConfig { $0 = pickContextLimit(model: model, config: $0, limit: limit) }
            },
            compact: { [weak self] in self?.compact(focus: nil) },
            stats: { [weak self] in self?.contextSheet() }
        )
        shownContextCard = card
        return card
    }

    private func contextCardState() -> ContextCardViewController.State {
        let c = handle.composer()
        var state = ContextCardViewController.State(compact: .init(blocked: c.compactBlocked, running: c.compacting))
        if let usage = c.contextUsage, let window = usage.window, window > 0, let tokens = usage.tokens {
            let fraction = Double(tokens) / Double(window)
            state.fraction = fraction
            state.usage = "\(ComposerControls.Context.size(tokens)) / \(ComposerControls.Context.size(window)) · \(Int((fraction * 100).rounded()))%"
        }
        if let model = currentModel, let config = client.sessionConfig(chatId: chatId) {
            state.card = contextCard(model: model, config: config, tokens: c.contextUsage?.tokens)
        }
        return state
    }

    private func contextSheet() -> UIViewController? {
        let sheet = ContextSheetViewController(
            content: { [weak self] in self?.contextContent() ?? .init() },
            toggleLong: { [weak self] in
                guard let self, let model = self.currentModel else { return }
                self.setConfig { $0 = toggleLongContext(model: model, config: $0) }
            },
            pick: { [weak self] position in
                guard let self, let model = self.currentModel else { return }
                self.setConfig { $0 = pickContext(model: model, config: $0, position: position) }
            }
        )
        shownContext = sheet
        return sheet.wrapped
    }

    @discardableResult
    func send(text: String, images: [StagedImage], mode: DeliveryMode) -> Bool {
        delivered {
            if mode == .interrupt, chrome.running { try handle.interrupt() }
            _ = try handle.send(request: SendRequest(text: text, attachments: images.map(\.outgoing), worktree: nil, busy: mode == .steer ? .steer : .queue))
        }
    }

    func sendAlone(text: String, mode: DeliveryMode) -> Bool {
        delivered { _ = try handle.sendAlone(text: text, busy: mode == .steer ? .steer : .queue) }
    }

    func send(text: String, images: [StagedImage], to chat: String, mode: DeliveryMode) -> Bool {
        delivered {
            let there = try client.session(chatId: chat) ?? client.openSession(chatId: chat)
            _ = try there.sendFromElsewhere(request: SendRequest(text: text, attachments: images.map(\.outgoing), worktree: nil, busy: mode == .steer ? .steer : .queue))
        }
    }

    private func delivered(_ send: () throws -> Void) -> Bool {
        do {
            try send()
            app?.forgetFreshSideChat(chatId)
            app?.noteDeliveryActivity()
            sendFailure = nil
            compactNotice = nil
            return true
        } catch {
            sendFailure = "Couldn't send: \(error)"
            refresh()
            return false
        }
    }

    private var sendFailure: String?
    private var compactNotice: String?

    var compactBlocked: String? { handle.composer().compactBlocked }

    func compact(focus: String?) {
        compactNotice = nil
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                self.compactNotice = try await self.handle.compact(focus: focus)
            } catch {
                self.compactNotice = "Compaction failed: \(error)"
            }
            self.refresh()
        }
    }

    func keepFullHistory() {
        handle.keepFullHistory()
    }

    func stop() {
        try? handle.interrupt()
    }

    func answer(requestId: String, answers: [(questionId: String, labels: [String])]) -> Bool {
        guard app?.answer(chatId: chatId, requestId: requestId, answers) == true else { return false }
        refresh()
        return true
    }

    func answerConsent(requestId: String, questionId: String, answer: String) {
        _ = try? handle.answerConsent(requestId: requestId, questionId: questionId, answer: answer)
    }

    func computerStill() async -> (sequence: UInt64, image: UIImage)? {
        guard let still = try? await handle.computerStillFrame(), let image = UIImage(data: still.image) else { return nil }
        return (still.sequence, image)
    }

    func computerStop() async throws -> Bool { try await handle.computerStop() }
    func terminals() async throws -> [AgentTerminalTab] { try await handle.listTerminals() }
    func terminal(_ id: String, dark: Bool) async throws -> AgentTerminalScreen { try await handle.readTerminal(terminalId: id, dark: dark) }
    func projectActions() async throws -> ProjectActions? { try await handle.listProjectActions() }
    func runProjectAction(_ id: String) async throws -> String { try await handle.runProjectAction(actionId: id) }

    func queueAction(_ id: String, _ action: QueueAction) {
        switch action {
        case .sendNow: Task { _ = try? await handle.deliverQueuedNow(id: id) }
        case .remove: Task { _ = try? await handle.removeQueued(id: id) }
        case .moveUp: _ = try? handle.moveQueuedBy(id: id, delta: -1)
        case .moveDown: _ = try? handle.moveQueuedBy(id: id, delta: 1)
        case .edit: break
        }
    }

    func clearQueueError() {
        pickFailure = nil
        handle.clearQueueError()
    }

    private var pickFailure: String?

    func closePickPage(_ title: String) {
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                try await self.handle.closePickPage(title: title)
            } catch {
                self.pickFailure = "Couldn't close the page: \(error)"
            }
            self.refresh()
        }
    }

    private var lease: QueueEditLease?
    private var renewal: Task<Void, Never>?
    private var editBase: (raw: String, visible: String)?

    func beginEdit(_ id: String) async -> String? {
        let start = await handle.beginQueuedEdit(id: id, instanceId: UUID().uuidString)
        guard case let .acquired(lease) = start else { return nil }
        self.lease = lease
        renewal?.cancel()
        renewal = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(20))
                guard let self, let lease = self.lease, !Task.isCancelled else { return }
                if await !self.handle.renewQueuedEdit(lease: lease) { return }
            }
        }
        guard let item = handle.composer().queue.first(where: { $0.id == id }) else { return nil }
        editBase = (item.text, item.visibleText)
        return item.visibleText
    }

    func finishEdit(text: String?) async {
        renewal?.cancel()
        let base = editBase
        editBase = nil
        guard let lease else { return }
        self.lease = nil
        var body = text
        if let edited = text, let base {
            body = edited == base.visible ? nil : Self.replacingVisible(in: base.raw, visible: base.visible, with: edited)
        }
        _ = await handle.finishQueuedEdit(lease: lease, action: body == nil ? .cancel : .commit, text: body)
    }

    static func replacingVisible(in raw: String, visible: String, with edited: String) -> String {
        if edited.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || raw == visible { return edited }
        let body = raw.drop(while: \.isWhitespace)
        if body.hasPrefix(visible) { return edited + body.dropFirst(visible.count) }
        return body.isEmpty ? edited : edited + "\n\n" + body
    }

    func retryDelivery() {
        try? handle.retryDelivery()
    }

    func discardPending() {
        for send in handle.composer().pendingSends { _ = try? handle.removeSend(messageId: send.messageId) }
    }

    func modelCardController() -> ComposerCard? {
        guard app?.row(chatId) != nil else { return nil }
        let card = ModelCardViewController(
            state: { [weak self] in self?.modelCardState() ?? .init() },
            setEffort: { [weak self] level in self?.setConfig { $0.reasoning = level } },
            toggleFast: { [weak self] in
                guard let self, let model = self.currentModel else { return }
                self.setConfig { $0 = toggleSpeed(model: model, config: $0) }
            },
            setExtend: { [weak self] level in
                guard let self, let model = self.currentModel else { return }
                self.setConfig { $0 = ContextExtend.pick(level, model: model, config: $0) }
            },
            accessMenu: { [weak self] in self?.accessMenu() },
            profiles: .init(apply: { [weak self] in self?.applyProfile($0) }, save: { [weak self] in self?.saveProfile($0) }, detach: { [weak self] in
                guard let self else { return }
                self.reportFailure { try self.client.detachAgentProfile(chatId: self.chatId) }
                self.profilesChanged()
            }),
            quota: app.map { app in (app, { [weak self] in self?.accountsPlace() }) },
            groups: { [weak self] show in self?.findModels(show) }
        )
        shownModel = card
        profilesFor = nil
        loadProfiles()
        return card
    }

    private func loadProfiles() {
        guard let config = client.sessionConfig(chatId: chatId), config != profilesFor else { return }
        profilesFor = config
        Task { @MainActor [weak self] in
            guard let self else { return }
            let rows = await self.client.profileRows(chatId: self.chatId)
            guard self.profilesFor == config, rows != self.profiles else { return }
            self.profiles = rows
            self.shownModel?.reload()
        }
    }

    private func profilesChanged() {
        profilesFor = nil
        refresh()
    }

    private func modelCardState() -> ModelCardViewController.State {
        let row = app?.row(chatId)
        let config = client.sessionConfig(chatId: chatId)
        let capabilities = handle.composer().host.capabilities
        let model = currentModel
        var state = ModelCardViewController.State(harness: row?.harness ?? "claude-code", instance: config?.instanceId, modelId: row?.model ?? model?.id, model: chrome.controls.model, profiles: profiles)
        state.efforts = model?.reasoningLevels ?? []
        if !state.efforts.isEmpty { state.effort = config?.reasoning ?? row?.reasoning ?? model?.defaultReasoning }
        state.fast = model.flatMap { m in config.flatMap { speedToggle(model: m, config: $0) } }
        state.extend = model.flatMap { m in config.flatMap { ContextExtend(model: m, config: $0) } }
        let plan = capabilities.supportsPlan == true ? config?.plan ?? false : nil
        state.access = Self.accessRow(resolveAccess(wanted: config?.access ?? .fullAccess, offered: capabilities.accessModes), plan: plan)
        return state
    }

    func accessMenu() -> UIMenu? {
        let capabilities = handle.composer().host.capabilities
        let config = client.sessionConfig(chatId: chatId)
        let current = resolveAccess(wanted: config?.access ?? .fullAccess, offered: capabilities.accessModes)
        let plan = capabilities.supportsPlan == true ? config?.plan ?? false : nil
        return Self.accessMenu(current: current, offered: capabilities.accessModes, plan: plan, onPlan: { [weak self] on in
            self?.setConfig { $0.plan = on }
        }, onPick: { [weak self] mode in
            self?.setConfig { $0.access = mode }
        })
    }

    func pullRequestMenu() -> UIMenuElement? {
        guard let pr = app?.row(chatId)?.pullRequest, let url = URL(string: pr.url) else { return nil }
        let device = hostDevice
        return UIMenu(title: "Pull Request #\(pr.number)", subtitle: pr.title, image: UIImage(systemName: "arrow.triangle.pull"), children: [
            UIAction(title: "Open Pull Request", image: UIImage(systemName: "arrow.triangle.pull")) { _ in
                let window = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
                guard pullRequestLink(url: url.absoluteString) != nil,
                      let router = window?.rootViewController as? AppRouter
                else { return UIApplication.shared.open(url) }
                router.openPullRequest(url: url.absoluteString, deviceId: device)
            },
            UIAction(title: "Copy Link", image: UIImage(systemName: "link")) { _ in UIPasteboard.general.url = url },
        ])
    }

    /// The chat's provider, where it runs: Cloud's account for a Cloud chat,
    /// else the computer hosting it.
    func signInTarget() -> AgentAccountsViewController.Target? {
        guard let row = app?.row(chatId) else { return nil }
        let harness = row.harness ?? "claude-code"
        if row.isCloud {
            return CloudStore.agents.first { $0.harness == harness }.map { .cloud($0) }
        }
        guard !hostDevice.isEmpty, let app else { return nil }
        return .device(id: hostDevice, name: app.deviceName(hostDevice), harness: harness, label: row.harnessLabel ?? HarnessNames.label(harness))
    }

    private func accountsPlace() -> ModelQuota.Place? {
        guard let app, let row = app.row(chatId) else { return nil }
        if row.isCloud { return .init(name: "Cloud") }
        guard !hostDevice.isEmpty else { return nil }
        return .init(device: hostDevice, name: app.deviceName(hostDevice), instance: client.sessionConfig(chatId: chatId)?.instanceId)
    }

    private func defaultModel(for row: SessionRow) -> ModelInfo? {
        let harness = row.harness ?? "claude-code"
        let key = "\(hostDevice)|\(harness)"
        if defaultModels[key] == nil, let first = fallbackModels(harness: harness).first {
            defaultModels[key] = first
        }
        if !hostDevice.isEmpty, defaultModelsLoading.insert(key).inserted {
            let device = hostDevice
            Task { @MainActor [weak self] in
                guard let self, let first = await self.client.listModels(deviceId: device, harness: harness).first else { return }
                guard self.defaultModels[key] != first else { return }
                self.defaultModels[key] = first
                self.refresh()
            }
        }
        return defaultModels[key]
    }

    static func accessTag(_ mode: AccessMode, plan: Bool?) -> ComposerControls.Access? {
        let full = mode == .fullAccess
        guard full || plan == true else { return nil }
        let label = accessModes(offered: nil).first(where: { $0.mode == mode })?.label ?? "Full access"
        return ComposerControls.Access(title: full ? (plan == true ? "\(label) · Plan" : label) : "Plan", warning: full)
    }

    static func accessRow(_ mode: AccessMode, plan: Bool?) -> ModelCardViewController.Access {
        let label = accessModes(offered: nil).first { $0.mode == mode }?.label ?? "Access"
        let short = switch mode {
        case .supervised: "Ask"
        case .autoAcceptEdits: "Edits"
        case .fullAccess: "Full"
        }
        return .init(title: plan == true ? "\(label) · Plan" : label, short: plan == true ? "Plan" : short, warning: mode == .fullAccess)
    }

    static func accessMenu(current: AccessMode, offered: [AccessMode]?, plan: Bool?, onPlan: @escaping (Bool) -> Void, onPick: @escaping (AccessMode) -> Void) -> UIMenu {
        var items: [UIMenuElement] = accessModes(offered: offered).map { m in
            UIAction(title: m.label, subtitle: m.description, image: UIImage(systemName: accessSymbol(m.mode)), state: m.mode == current ? .on : .off) { _ in onPick(m.mode) }
        }
        if let plan {
            items.append(UIMenu(options: .displayInline, children: [
                UIAction(title: "Plan mode", subtitle: "Explore and propose a plan before changing anything.", state: plan ? .on : .off) { _ in onPlan(!plan) },
            ]))
        }
        return UIMenu(title: "Access", subtitle: accessModes(offered: nil).first { $0.mode == current }?.label, image: UIImage(systemName: accessSymbol(current)), children: items)
    }

    static func accessSymbol(_ mode: AccessMode) -> String {
        switch mode {
        case .supervised: "checklist"
        case .autoAcceptEdits: "wand.and.sparkles"
        case .fullAccess: "exclamationmark.triangle"
        }
    }

    private func setConfig(_ change: (inout ChatConfig) -> Void) {
        try? client.setSessionConfig(chatId: chatId, config: changedConfig(change))
        // Access and plan are not in the row's revision, so no workspace event repaints the chip.
        refresh()
        onChange?()
    }

    private func changedConfig(_ change: (inout ChatConfig) -> Void) -> ChatConfig {
        var config = client.sessionConfig(chatId: chatId) ?? ChatConfig(harness: app?.row(chatId)?.harness ?? "claude-code", model: nil, reasoning: nil, modelOptions: [:], sandbox: .workspaceWrite)
        change(&config)
        return config
    }

    private struct Provider {
        let harness: String
        let instanceId: String?
        let label: String
    }

    /// Shows the chat's own models at once and adds every other provider as it answers.
    @MainActor
    private func findModels(_ show: @escaping @MainActor (ModelCardViewController.Found) -> Void) {
        guard let harness = app?.row(chatId).map({ $0.harness ?? "claude-code" }) else { return show(.init(groups: [])) }
        let device = hostDevice
        let instance = client.sessionConfig(chatId: chatId)?.instanceId
        let known = modelsFrom == "\(device)|\(harness)" && !models.isEmpty ? models : fallbackModels(harness: harness)
        var listing = Listing(harness: harness, instance: instance, host: app?.deviceName(device) ?? "")
        if !known.isEmpty { listing.answers[nil] = InstanceModels(models: known, error: nil) }
        show(found(listing, done: false))

        enum Answer {
            case instances([ProviderInstanceRow])
            case models(String?, InstanceModels)
        }
        Task { @MainActor [weak self, client, listing] in
            var listing = listing
            await withTaskGroup(of: Answer.self) { group in
                group.addTask { .instances(await client.listProviderInstances(deviceId: device)) }
                group.addTask { .models(nil, InstanceModels(models: await client.listModels(deviceId: device, harness: harness), error: nil)) }
                if let instance {
                    group.addTask { .models(instance, await client.listInstanceModels(deviceId: device, harness: harness, instanceId: instance, force: false)) }
                }
                for await answer in group {
                    guard let self else { return }
                    switch answer {
                    case let .instances(list):
                        listing.instances = list
                        for other in list where other.id != instance {
                            group.addTask { .models(other.id, await client.listInstanceModels(deviceId: device, harness: other.harness, instanceId: other.id, force: false)) }
                        }
                    case let .models(id, catalog):
                        if id == nil {
                            guard !catalog.models.isEmpty || known.isEmpty else { continue }
                            // The chat may have opened before its host's agent updated and gained models.
                            if self.modelsKey == "\(device)|\(harness)", catalog.models != self.models {
                                self.models = catalog.models
                                self.modelsFrom = self.modelsKey
                                self.refresh()
                            }
                        }
                        listing.answers[id] = catalog
                    }
                    show(self.found(listing, done: false))
                }
            }
            if let self { show(self.found(listing, done: true)) }
        }
    }

    private struct Listing {
        let harness: String
        let instance: String?
        let host: String
        var instances: [ProviderInstanceRow]?
        /// By provider instance; nil is the provider's own login.
        var answers: [String?: InstanceModels] = [:]
    }

    private func found(_ listing: Listing, done: Bool) -> ModelCardViewController.Found {
        guard let row = app?.row(chatId) else { return .init(groups: []) }
        let own = Provider(harness: listing.harness, instanceId: nil, label: ModelCardViewController.vendor(listing.harness))
        let instances = (listing.instances ?? []).map { Provider(harness: $0.harness, instanceId: $0.id, label: $0.label) }
        let current = listing.instance.map { id in instances.first { $0.instanceId == id } ?? Provider(harness: listing.harness, instanceId: id, label: own.label) } ?? own
        let providers = [current] + (listing.instance == nil ? [] : [own]) + instances.filter { $0.instanceId != listing.instance }
        let waiting = listing.instances == nil ? [] : providers.filter { listing.answers[$0.instanceId] == nil }.map(\.label)
        return .init(
            groups: providers.compactMap { provider in listing.answers[provider.instanceId].map { modelGroup(provider, $0, current: current, row: row) } },
            asking: done ? nil : waiting.isEmpty ? "" : "Asking \(listing.host) for \(waiting.joined(separator: ", "))")
    }

    private func modelGroup(_ provider: Provider, _ catalog: InstanceModels, current: Provider, row: SessionRow) -> ModelCardViewController.Group {
        let rows: [ModelCardViewController.Row]
        if let error = catalog.error, let id = provider.instanceId {
            rows = [
                .init(id: "instance-\(id)", title: provider.label, detail: error, image: UIImage(systemName: "exclamationmark.triangle"), action: .none),
                .init(id: "retry-\(id)", title: profileMenuLabels().retry, image: UIImage(systemName: "arrow.clockwise"), action: .retry { [weak self] in
                    await self?.retryInstance(provider.label, harness: provider.harness, id: id)
                }),
            ]
        } else {
            rows = catalog.models.map { m in
                .init(id: m.id, agent: provider.harness, title: m.label, detail: m.description, action: .pick { [weak self] in
                    if provider.instanceId == current.instanceId {
                        self?.pickModel(m, among: catalog.models)
                    } else {
                        self?.pickProvider(provider, model: m, from: current, row: row)
                    }
                })
            }
        }
        return .init(title: provider.label, harness: provider.harness, instance: provider.instanceId, rows: rows)
    }

    private func applyProfile(_ id: String) {
        let chat = chatId
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                guard let prompt = try await self.client.profileSwitchPrompt(chatId: chat, profileId: id) else {
                    try await self.client.applyAgentProfile(chatId: chat, profileId: id, note: nil, hint: nil)
                    return self.profilesChanged()
                }
                self.confirm(prompt) { [weak self] in
                    try await self?.client.applyAgentProfile(chatId: chat, profileId: id, note: prompt.note, hint: prompt.noteHint)
                }
            } catch {
                self.alert("\(error)")
            }
        }
    }

    private func saveProfile(_ id: String) {
        let chat = chatId
        Task { @MainActor [weak self] in
            do {
                try await self?.client.saveChatIntoProfile(chatId: chat, profileId: id)
                self?.profilesChanged()
            } catch {
                self?.alert("\(error)")
            }
        }
    }

    @MainActor
    private func retryInstance(_ label: String, harness: String, id: String) async {
        let catalog = await client.listInstanceModels(deviceId: hostDevice, harness: harness, instanceId: id, force: true)
        if let error = catalog.error { alert("\(label): \(error)") }
    }

    private func pickProvider(_ provider: Provider, model: ModelInfo, from current: Provider, row: SessionRow) {
        let prompt = client.providerSwitchPrompt(
            chatId: chatId,
            fromProvider: current.label,
            toProvider: provider.label,
            fromModel: row.modelLabel ?? row.model ?? "",
            toModel: model.label)
        confirmSwitch(prompt) {
            if $0.harness != provider.harness {
                $0.reasoning = nil
                $0.modelOptions = [:]
            }
            $0.harness = provider.harness
            $0.instanceId = provider.instanceId
            $0.model = model.id
        }
    }

    private func reportFailure(_ body: () throws -> Void) {
        do { try body() } catch { alert("\(error)") }
    }

    private func alert(_ message: String) {
        let alert = UIAlertController(title: nil, message: message, preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "OK", style: .default))
        onPresent?(alert)
    }

    private func pickModel(_ model: ModelInfo, among models: [ModelInfo]) {
        let current = client.sessionConfig(chatId: chatId)?.model
        let from = models.first { $0.id == current }?.label ?? current ?? ""
        confirmSwitch(client.modelSwitchPrompt(chatId: chatId, toModel: model.id, fromLabel: from, toLabel: model.label)) { $0.model = model.id }
    }

    private func confirmSwitch(_ prompt: ModelSwitchPrompt?, _ change: @escaping (inout ChatConfig) -> Void) {
        guard let prompt else { return setConfig(change) }
        let chat = chatId
        confirm(prompt) { [weak self] in
            guard let self else { return }
            try await self.client.setSessionConfigNoted(chatId: chat, config: self.changedConfig(change), note: prompt.note, hint: prompt.noteHint)
        }
    }

    private func confirm(_ prompt: ModelSwitchPrompt, then apply: @escaping @MainActor () async throws -> Void) {
        let alert = UIAlertController(title: prompt.title, message: "\(prompt.lead).\n\n\(prompt.body)", preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: prompt.cancel, style: .cancel))
        alert.addAction(UIAlertAction(title: prompt.confirm, style: .default) { _ in
            Task { @MainActor [weak self] in
                try? await apply()
                self?.profilesChanged()
            }
        })
        alert.preferredAction = alert.actions.last
        onPresent?(alert)
    }

    func reviewAction() -> UIAction? {
        guard let review = handle.composer().review else { return nil }
        return UIAction(title: review.menuLabel, image: UIImage(systemName: "checklist")) { [weak self] _ in
            guard let self else { return }
            let sheet = ReviewOptionsViewController(handle: self.handle)
            self.reviewSheets.add(sheet)
            self.onPresent?(ReviewUI.wrap(sheet))
        }
    }

    func chatChanges() async -> ChatChangesView? {
        guard handle.composer().review != nil else { return nil }
        return try? await handle.chatChanges()
    }

    var runsClaudeCode: Bool { (app?.row(chatId)?.harness ?? "claude-code") == "claude-code" }

    func claudeConfigPanel() -> ClaudeConfigPanel? {
        runsClaudeCode ? client.claudeConfigPanel(chatId: chatId) : nil
    }

    func applyChip(_ write: ChipWrite) {
        if let model = write.model {
            let current = client.sessionConfig(chatId: chatId)?.model
            let from = app?.row(chatId)?.modelLabel ?? current ?? ""
            confirmSwitch(client.modelSwitchPrompt(chatId: chatId, toModel: model, fromLabel: from, toLabel: write.modelLabel ?? model)) { $0.model = model }
        }
        if let reasoning = write.reasoning { setConfig { $0.reasoning = reasoning } }
        if let permission = write.permission { setConfig { $0.access = permission } }
    }

    var skillNames: [String] { invocationCatalogs.skillNames }

    func runClaudeCard(_ text: String) {
        let skills = skillNames
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                if let write = try await self.client.runClaudeCard(chatId: self.chatId, text: text, skills: skills) {
                    self.applyChip(write)
                }
            } catch {
                self.alert("\(error)")
            }
        }
    }

    func retryClaudeCard(messageId: String, command: String) {
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                try await self.client.retryClaudeCard(chatId: self.chatId, messageId: messageId, command: command)
            } catch {
                self.alert("\(error)")
            }
        }
    }

    func claudeSettingsFile() async throws -> SkillFile {
        try await client.claudeSettingsFile(chatId: chatId)
    }

    func exportMarkdown() -> ChatExport? {
        handle.exportMarkdown()
    }

    func usagePage() -> UIViewController? {
        guard let app, !hostDevice.isEmpty else { return nil }
        return HostPageViewController(app: app, deviceId: hostDevice, page: "usage", title: "Usage")
    }

    func openChanges(from host: UIViewController, title: String) {
        DiffSheetViewController.presentFindings(handle, from: host, title: title, focus: nil)
    }

    func removeStagedComment(_ id: String) {
        handle.removeStagedComment(id: id)
    }

    func clearStagedComments() {
        handle.clearStagedComments()
    }

    func handoffMenu(open: @escaping (String) -> Void) -> UIMenuElement? {
        let labels = handoffLabels()
        let image = UIImage(systemName: "arrow.left.arrow.right")
        guard !handle.handoffBlocked() else {
            return UIAction(title: labels.title, image: image, attributes: .disabled) { _ in }
        }
        return UIMenu(title: labels.title, image: image, children: [UIDeferredMenuElement.uncached { [weak self] done in
            guard let self else { return done([]) }
            let device = self.hostDevice
            Task { @MainActor [weak self] in
                let targets = await self?.client.handoffTargets(deviceId: device) ?? []
                let moves = await self?.client.moveTargets(chatId: self?.chatId ?? "") ?? []
                done(self?.handoffSections(targets, moves: moves, labels: labels, open: open) ?? [])
            }
        }])
    }

    @MainActor private func handoffSections(_ targets: [HandoffTarget], moves: [MoveTarget], labels: HandoffLabels, open: @escaping (String) -> Void) -> [UIMenuElement] {
        let row = app?.row(chatId)
        let current = client.sessionConfig(chatId: chatId)?.harness ?? row?.harness
        let title = { (t: HandoffTarget) in "\(t.name) · \(t.modelLabel)" }
        var sections: [UIMenuElement] = []
        let inPlace = targets.filter { $0.harness != current }.map { t in
            UIAction(title: title(t)) { [weak self] _ in self?.handOffInPlace(t, from: row) }
        }
        if !inPlace.isEmpty { sections.append(UIMenu(title: labels.thisThread, options: .displayInline, children: inPlace)) }
        let fresh = targets.map { t in
            UIAction(title: title(t)) { [weak self] _ in self?.continueInNewThread(harness: t.harness, model: t.model, spaceId: nil, open: open) }
        }
        if !fresh.isEmpty { sections.append(UIMenu(title: labels.newThread, options: .displayInline, children: fresh)) }
        if let row, row.project == nil {
            let projects = (app?.projectOptions ?? []).filter { $0.device == row.deviceId }.map { p in
                UIAction(title: p.name, image: UIImage(systemName: "folder")) { [weak self] _ in self?.continueInNewThread(harness: nil, model: nil, spaceId: p.id, open: open) }
            }
            if !projects.isEmpty { sections.append(UIMenu(title: labels.project, options: .displayInline, children: projects)) }
        }
        let devices = moves.map { m in
            UIAction(title: m.name, subtitle: m.blocked, image: UIImage(systemName: "desktopcomputer"), attributes: m.blocked == nil ? [] : .disabled) { [weak self] _ in self?.moveChat(to: m, open: open) }
        }
        if !devices.isEmpty { sections.append(UIMenu(title: labels.anotherDevice, options: .displayInline, children: devices)) }
        return sections
    }

    private func moveChat(to target: MoveTarget, open: @escaping (String) -> Void) {
        let source = chatId
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                open(try await self.client.moveChat(sourceChatId: source, toDeviceId: target.deviceId))
            } catch {
                let alert = UIAlertController(title: nil, message: moveFailedMessage(device: target.name, err: "\(error)"), preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: "OK", style: .default))
                self.onPresent?(alert)
            }
        }
    }

    private func handOffInPlace(_ target: HandoffTarget, from row: SessionRow?) {
        let prompt = client.providerSwitchPrompt(
            chatId: chatId,
            fromProvider: row?.harnessLabel ?? row?.harness ?? "",
            toProvider: target.name,
            fromModel: row?.modelLabel ?? row?.model ?? "",
            toModel: target.modelLabel)
        confirmSwitch(prompt) {
            $0.harness = target.harness
            $0.model = target.model
            $0.reasoning = nil
            $0.modelOptions = [:]
            $0.profileId = nil
        }
    }

    private func continueInNewThread(harness: String?, model: String?, spaceId: String?, open: @escaping (String) -> Void) {
        let source = chatId
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                open(try await self.client.continueInNewThread(sourceChatId: source, harness: harness, model: model, targetSpaceId: spaceId))
            } catch {
                let alert = UIAlertController(title: nil, message: handoffFailedMessage(err: "\(error)"), preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: "OK", style: .default))
                self.onPresent?(alert)
            }
        }
    }

    func searchFiles(_ query: String) async -> [FileMatch] {
        (try? await client.searchFiles(deviceId: hostDevice, chatId: chatId, spaceId: nil, query: query)) ?? []
    }

    func branchBlocked(rewind: Bool) async -> String? {
        await handle.branchBlocked(rewind: rewind)
    }

    func fork(from entryId: String) async throws -> String {
        try await handle.forkFrom(entryId: entryId)
    }

    func rewind(to entryId: String) async throws -> String {
        try await handle.rewindTo(entryId: entryId)
    }

    func skillFile(name: String, path: String?) async throws -> SkillFile {
        try await handle.skillFile(name: name, path: path)
    }

    func chatUsage() async -> UsageMeter? {
        try? await client.chatUsage(chatId: chatId)
    }

    func limitCard(chatId: String) -> LimitCard? {
        client.limitCard(chatId: chatId)
    }

    func resolveLimit(chatId: String, choice: String) async throws {
        _ = try await client.resolveLimitOffer(chatId: chatId, choice: choice)
    }

    func setLimitResume(chatId: String, auto: Bool) async throws {
        _ = try await client.setLimitResume(chatId: chatId, autoResume: auto)
    }

    func threadMentions(_ query: String) -> [ThreadMention] {
        app?.threadMentions(deviceId: hostDevice, spaceId: app?.row(chatId)?.project?.id, exclude: chatId, query: query) ?? []
    }

    @MainActor
    func invocationCatalog(skill: Bool) async -> InvocationCatalog? {
        let harness = app?.row(chatId)?.harness ?? "claude-code"
        return await invocationCatalogs.get("\(hostDevice)|\(harness)|\(skill)") { [client, hostDevice, chatId] in
            await client.invocationCatalog(deviceId: hostDevice, harness: harness, chatId: chatId, spaceId: nil, skill: skill)
        }
    }

    private static let images = NSCache<NSString, UIImage>()
    private static let pages = NSCache<NSString, NSString>()

    func htmlPage(deviceId: String, path: String) async throws -> String {
        let device = deviceId.isEmpty ? hostDevice : deviceId
        let key = "\(device)\n\(path)" as NSString
        if let hit = Self.pages.object(forKey: key) { return hit as String }
        let data = try await client.readAttachment(deviceId: device, path: path)
        guard let html = String(data: data, encoding: .utf8) else { throw CoreError.HostError(message: "not UTF-8 text") }
        Self.pages.setObject(html as NSString, forKey: key)
        return html
    }

    func image(_ reference: String) async -> UIImage? {
        if let hit = Self.images.object(forKey: reference as NSString) { return hit }
        guard let data = try? await client.readAttachment(deviceId: hostDevice, path: reference),
              let image = await UIImage(data: data)?.byPreparingForDisplay()
        else { return nil }
        Self.images.setObject(image, forKey: reference as NSString)
        return image
    }

    func attachmentText(_ reference: String) async -> String? {
        guard let data = try? await client.readAttachment(deviceId: hostDevice, path: reference) else { return nil }
        return String(decoding: data, as: UTF8.self)
    }

    func chatFile(_ path: String) async throws -> Data {
        try await client.readChatFile(chatId: chatId, path: path)
    }

    func loadImage(_ reference: String, into view: UIImageView) {
        view.accessibilityIdentifier = reference
        if let hit = Self.images.object(forKey: reference as NSString) {
            view.image = hit
            return
        }
        let device = hostDevice
        let client = self.client
        view.accessibilityIdentifier = reference
        Task.detached(priority: .userInitiated) {
            guard let data = try? await client.readAttachment(deviceId: device, path: reference),
                  let image = UIImage(data: data)?.preparingForDisplay()
            else { return }
            Self.images.setObject(image, forKey: reference as NSString)
            await MainActor.run {
                guard view.accessibilityIdentifier == reference else { return }
                UIView.transition(with: view, duration: 0.2, options: .transitionCrossDissolve) { view.image = image }
            }
        }
    }
}
