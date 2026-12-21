import UIKit

struct NewSessionDraft: Equatable, Codable {
    var projectId: String?
    var hostId: String?
    var branch: String?
    var worktree = false
    var harness = "claude-code"
    var model: String?
    var effort: String?
    var cloud: Bool?
    var modelOptions: [String: String]?
    var permission: String?
    var profileId: String?
    var instructions: String?
    var disabledTools: [String]?
    var plan: Bool?
}

struct ProjectOption: Equatable {
    let id: String
    let name: String
    let path: String
    let device: String
    let deviceName: String
    let online: Bool
    let git: Bool
    let groupKey: String
    let groupName: String
    let colorIndex: Int
    var isCloud = false
    var githubRepo: String?
}

struct HostOption: Equatable {
    let id: String
    let name: String
    let online: Bool
}

struct ModelChoice: Equatable {
    let harness: String
    let harnessLabel: String
    let id: String
    let label: String
    let efforts: [String]
    var detail: String? = nil
    let info: ModelInfo
}

final class NewSessionViewController: UIViewController, UIGestureRecognizerDelegate {
    private let app: AppModel
    private let onCreated: (String, DraftHandoff?) -> Void
    private let composer = ComposerBar()
    private let hero = UILabel()
    private let wallpaper = WallpaperView()
    private let mark = UIImageView()
    private let heroLine = UILabel()
    private let heroStack = UIStackView()
    private let runInPill = RunInPill()
    private weak var runIn: RunInSheet?
    private weak var shownContextCard: ContextCardViewController?
    private weak var shownModel: ModelCardViewController?
    private var refs: (key: String, names: [String])?
    private var refsLoading: String?
    private var draft: NewSessionDraft
    private var models: [ModelChoice] = []
    private var harnesses: [HarnessInfo] = []
    private let invocationCatalogs = InvocationCatalogs()
    private var profiles: [ProfileRow] = []
    private var profilesFor: (device: String, config: ChatConfig)?

    private let embedded: Bool
    private let inTab: Bool
    private let bot: BotRow?
    private(set) var composing = false
    private var composerRest: NSLayoutConstraint?
    private var backgroundObserver: NSObjectProtocol?

    deinit {
        if let backgroundObserver { NotificationCenter.default.removeObserver(backgroundObserver) }
    }
    var focusOnAppear: Bool

    init(app: AppModel, prompt: String?, embedded: Bool = false, inTab: Bool = false, seed: NewSessionDraft? = nil, bot: BotRow? = nil, onCreated: @escaping (String, DraftHandoff?) -> Void) {
        self.app = app
        self.embedded = embedded
        self.inTab = inTab
        self.bot = bot
        self.focusOnAppear = !embedded && !inTab
        self.onCreated = onCreated
        self.seeded = seed != nil
        self.draft = seed ?? app.lastDraft
        super.init(nibName: nil, bundle: nil)
        // Pick up where the page was left (closed without sending).
        composer.text = prompt ?? (seeded ? "" : app.newSessionText)
        composer.images = seeded ? [] : app.newSessionImages
    }

    private let seeded: Bool
    fileprivate func keepPicks() {
        if !seeded { app.lastDraft = draft }
    }
    fileprivate func forgetText() {
        guard !seeded else { return }
        app.newSessionText = ""
        app.newSessionImages = []
    }

    private var created = false
    fileprivate var cloudStarting = false
    fileprivate func markCreated() { created = true }
    fileprivate var onCreatedHandler: (String, DraftHandoff?) -> Void { onCreated }

    private func rememberDraft() {
        guard !created, !seeded, !inTab || viewIfLoaded?.window != nil else { return }
        app.lastDraft = draft
        app.newSessionText = composer.text
        app.newSessionImages = composer.images
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        if inTab { created = false }
    }

    var isTyping: Bool { composer.textView.isFirstResponder || !composer.text.isEmpty || !composer.images.isEmpty }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        rememberDraft()
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        backgroundObserver = NotificationCenter.default.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
            self?.rememberDraft()
        }
        let dismissTap = UITapGestureRecognizer(target: self, action: #selector(dismissKeyboard))
        dismissTap.cancelsTouchesInView = false
        dismissTap.delegate = self
        view.addGestureRecognizer(dismissTap)
        view.backgroundColor = Palette.background
        title = inTab ? nil : "New Session"
        if inTab {
            navigationItem.largeTitleDisplayMode = .never
            navigationItem.backButtonDisplayMode = .minimal
        } else if !embedded {
            navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .close, primaryAction: UIAction { [weak self] _ in
                self?.dismiss(animated: true)
            })
        }

        mark.image = bot.map { BotBlob.image($0, side: 56) } ?? BrandMarks.image(for: draft.harness, side: 34)
        mark.tintColor = Palette.text
        mark.contentMode = .center
        hero.text = bot?.name ?? "What are we building?"
        hero.numberOfLines = 2
        hero.font = Fonts.ui(.sansSemibold, 22)
        hero.textColor = Palette.text
        hero.textAlignment = .center
        heroStack.addArrangedSubview(mark)
        heroStack.addArrangedSubview(hero)
        if let line = bot?.instructions.split(separator: "\n").first {
            heroLine.text = String(line)
            heroLine.numberOfLines = 2
            heroLine.font = Fonts.ui(.sans, 15)
            heroLine.textColor = Palette.secondary
            heroLine.textAlignment = .center
            heroStack.addArrangedSubview(heroLine)
        }
        heroStack.addArrangedSubview(runInPill)
        heroStack.axis = .vertical
        heroStack.spacing = 14
        heroStack.setCustomSpacing(12, after: heroLine.superview == nil ? hero : heroLine)
        if heroLine.superview != nil { heroStack.setCustomSpacing(6, after: hero) }
        runInPill.addAction(UIAction { [weak self] _ in self?.openRunIn() }, for: .touchUpInside)
        heroStack.alignment = .center
        heroStack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(wallpaper)
        view.addSubview(heroStack)

        composer.translatesAutoresizingMaskIntoConstraints = false
        composer.controlsAlwaysVisible = true
        composer.onModelTap = { [weak self] in self?.openModel() }
        composer.onContextTap = { [weak self] in self?.openContext() }
        composer.mentionSearch = { [weak self] q in
            guard let self, let p = self.project else { return [] }
            return await self.app.searchFiles(deviceId: p.device, spaceId: p.id, query: q)
        }
        composer.threadSearch = { [weak self] q in
            guard let self, let p = self.project else { return [] }
            return self.app.threadMentions(deviceId: p.device, spaceId: p.id, query: q)
        }
        composer.invocationCatalog = { [weak self] skill in
            guard let self, let client = self.app.client, !self.deviceId.isEmpty else { return nil }
            let (device, space, harness) = (self.deviceId, self.project?.id, self.draft.harness)
            return await self.invocationCatalogs.get("\(device)|\(space ?? "")|\(harness)|\(skill)") {
                await client.invocationCatalog(deviceId: device, harness: harness, chatId: nil, spaceId: space, skill: skill)
            }
        }
        composer.onWorkspaceCommand = { [weak self] command in
            guard let self else { return }
            switch command {
            case .model: self.composer.openModelCard()
            case .resume: self.router?.showSearch()
            case .settings: self.router?.showSettings()
            case .new, .diff, .files, .terminal, .rename, .stop: break
            }
        }
        composer.onSend = { [weak self] text, images, _ in
            guard let self else { return .kept }
            if let refusal = draftCommandRefusal(text: text, claudeCode: self.draft.harness == "claude-code") {
                Toast.show(refusal, in: self.view.window, above: self.composer)
                return .kept
            }
            let skills = self.invocationCatalogs.skillNames
            if self.draft.harness == "claude-code", !self.runsOnCloud, !self.deviceId.isEmpty, opensUsagePage(text: text, skills: skills) {
                self.presentPageSheet(HostPageViewController(app: self.app, deviceId: self.deviceId, page: "usage", title: "Usage"))
                return .sent
            }
            if self.draft.harness == "claude-code", !self.runsOnCloud, isClaudeCardCommand(text: text, skills: skills) {
                if let host = self.offlineHost {
                    Toast.show("\(host) is offline, so Claude Code can't answer \(text.trimmingCharacters(in: .whitespaces)).", in: self.view.window, above: self.composer)
                    return .kept
                }
                return self.createForCard(text: text, skills: skills) ? .sent : .kept
            }
            return self.create(text: text, images: images) ? .sent : .kept
        }
        view.addSubview(composer)
        if inTab {
            composer.alpha = 0
            composer.accessibilityElementsHidden = true
            composer.onFocusChange = { [weak self] focused in
                guard let self, !focused, self.composing, self.presentedViewController == nil,
                      self.composer.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, self.composer.images.isEmpty else { return }
                self.setComposing(false, animated: true)
            }
        }
        heroStack.leadingAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 24).isActive = true
        let free = UILayoutGuide()
        view.addLayoutGuide(free)
        heroStack.setContentCompressionResistancePriority(.required, for: .vertical)
        let fill = composer.widthAnchor.constraint(equalTo: view.safeAreaLayoutGuide.widthAnchor, constant: -24)
        fill.priority = .defaultHigh
        NSLayoutConstraint.activate([
            free.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            free.bottomAnchor.constraint(equalTo: composer.topAnchor, constant: -20),
            free.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            free.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            heroStack.centerXAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerXAnchor),
            heroStack.centerYAnchor.constraint(equalTo: free.centerYAnchor),
            heroStack.topAnchor.constraint(greaterThanOrEqualTo: free.topAnchor),
            heroStack.bottomAnchor.constraint(lessThanOrEqualTo: free.bottomAnchor),
            composer.centerXAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerXAnchor),
            composer.leadingAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 12),
            composer.widthAnchor.constraint(lessThanOrEqualToConstant: 768),
            fill,
        ])
        composerRest = pinAboveKeyboard(composer)
        if draft.projectId == nil, draft.hostId == nil { draft.projectId = app.projectOptions.first?.id }
        if draft.projectId == nil, draft.hostId == nil {
            draft.hostId = app.hostOptions.first(where: \.online)?.id ?? app.hostOptions.first?.id
        }
        #if DEBUG
        if ProcessInfo.processInfo.arguments.contains("-cloud-draft"),
           let p = app.projectOptions.first(where: { $0.isCloud || $0.githubRepo != nil }) {
            draft.projectId = p.id
            draft.hostId = nil
            draft.cloud = true
        }
        #endif
        cloudToken = app.cloud.observe { [weak self] in self?.loadModels() }
        appToken = app.observe { [weak self] in self?.showPlace() }
        if app.cloud.info == nil { app.cloud.refresh() }
        loadModels()
    }

    private var cloudToken: AnyObject?
    private var appToken: AnyObject?

    private var runsOnCloud: Bool {
        guard let p = project else { return false }
        return p.isCloud || (draft.cloud == true && app.cloud.reaches(p.githubRepo))
    }

    private var cloudOffered: Bool {
        guard let p = project, app.cloud.available else { return false }
        return p.isCloud || app.cloud.reaches(p.githubRepo)
    }

    /// The last catalog each host reported, so the chip opens on a real model
    /// name while a fresh one comes back over the relay.
    private static var modelCache: [String: (harnesses: [HarnessInfo], models: [ModelChoice])] = [:]
    private var modelsDevice: String?

    private func loadModels() {
        let device = runsOnCloud ? Self.cloudModelsKey : deviceId
        guard device != modelsDevice else { return refreshControls() }
        modelsDevice = device
        let cloud = device == Self.cloudModelsKey
        if cloud {
            // Cloud runs the agents it has accounts for: Claude Code, Codex.
            harnesses = []
            models = Self.modelCache[device]?.models ?? Self.catalogModels().filter { AppModel.cloudHarnesses.contains($0.harness) }
            if !models.contains(where: { $0.harness == draft.harness }), let first = models.first {
                draft.harness = first.harness
                draft.model = nil
                draft.effort = nil
            }
        } else {
            harnesses = Self.modelCache[device]?.harnesses ?? []
            models = Self.modelCache[device]?.models ?? Self.catalogModels()
        }
        refreshControls()
        Task { [weak self] in
            guard let self else { return }
            let fresh = cloud ? (harnesses: [], models: await self.app.cloudModels()) : await self.app.models(for: device)
            guard !fresh.models.isEmpty else { return }
            Self.modelCache[device] = fresh
            guard self.modelsDevice == device else { return }
            self.harnesses = fresh.harnesses
            self.models = fresh.models
            self.refreshControls()
        }
    }

    private static let cloudModelsKey = "\u{0}cloud"

    private static func catalogModels() -> [ModelChoice] {
        fallbackHarnesses().filter(\.offered).flatMap { h in
            fallbackModels(harness: h.id).map { ModelChoice(harness: h.id, harnessLabel: h.label, id: $0.id, label: $0.label, efforts: $0.reasoningLevels, detail: $0.description, info: $0) }
        }
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if focusOnAppear { composer.becomeFirstResponder() }
        if inTab { focusOnAppear = false }
    }

    func compose(prompt: String?) {
        loadViewIfNeeded()
        if let prompt { composer.text = prompt }
        setComposing(true, animated: view.window != nil)
    }

    func setComposing(_ on: Bool, animated: Bool) {
        guard inTab else { return }
        guard on != composing else {
            if on { focusComposer() }
            return
        }
        composing = on
        composer.accessibilityElementsHidden = !on
        (tabBarController as? MainTabController)?.syncHome(animated: animated)
        let fade = { self.composer.alpha = on ? 1 : 0 }
        if animated {
            UIViewPropertyAnimator(duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.3, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1), animations: fade).startAnimation()
        } else {
            fade()
        }
        view.setNeedsLayout()
        if on { focusComposer() } else { view.endEditing(true) }
    }

    private func focusComposer() {
        if view.window != nil {
            composer.becomeFirstResponder()
        } else {
            focusOnAppear = true
        }
    }

    override func viewWillLayoutSubviews() {
        super.viewWillLayoutSubviews()
        guard inTab, let shell = tabBarController as? MainTabController, view.window != nil else {
            composerRest?.constant = -composerRestGap
            return
        }
        composerRest?.constant = shell.barTop(in: view) - composerRestGap - (view.bounds.height - view.safeAreaInsets.bottom)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        wallpaper.frame = CGRect(x: 0, y: 0, width: view.bounds.width, height: min(view.bounds.height * 0.72, 760))
        wallpaper.cutout = inTab && !composing ? nil : composer.convert(composer.bounds, to: wallpaper)
        fitHero()
    }

    private func fitHero() {
        let room = composer.frame.minY - 20 - view.safeAreaInsets.top
        let width = max(0, view.safeAreaLayoutGuide.layoutFrame.width - 48)
        let lines = [hero, heroLine].filter { $0.superview != nil }
        let line = lines.reduce(0) { $0 + $1.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height }
            + (lines.count > 1 ? heroStack.customSpacing(after: hero) : 0)
        let pill: CGFloat = 32 + heroStack.customSpacing(after: lines.last ?? hero)
        let showMark = room >= line + pill + heroStack.spacing + mark.intrinsicContentSize.height
        if mark.isHidden == showMark { mark.isHidden = !showMark }
        let showLine = room >= line + pill
        if hero.isHidden == showLine { lines.forEach { $0.isHidden = !showLine } }
        let alpha: CGFloat = room >= 32 ? 1 : 0
        if heroStack.alpha != alpha { heroStack.alpha = alpha }
    }

    @objc private func dismissKeyboard() {
        view.endEditing(true)
    }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        touch.view.map { !composer.owns($0) && !$0.isDescendant(of: runInPill) } ?? true
    }

    private var project: ProjectOption? { app.projectOptions.first { $0.id == draft.projectId } }
    /// The picked project when its folder is on a computer.
    var paneProject: ProjectOption? { runsOnCloud ? nil : project }
    private var deviceId: String { project?.device ?? draft.hostId ?? "" }
    private var offlineHost: String? {
        if let project { return project.online ? nil : project.deviceName }
        let host = app.hostOptions.first { $0.id == draft.hostId }
        return host.flatMap { $0.online ? nil : $0.name }
    }

    private var checkouts: [ProjectOption] {
        guard let p = project else { return [] }
        return app.projectOptions
            .filter { $0.groupKey == p.groupKey }
            .sorted { ($0.deviceName.lowercased(), $0.path) < ($1.deviceName.lowercased(), $1.path) }
    }

    private func refreshControls() {
        var controls = ComposerControls(harness: draft.harness)
        controls.model = draftModelLabel
        if let effort = draftEffort {
            controls.effort = draftFast == true ? "\(reasoningLabel(level: effort)) · Fast" : reasoningLabel(level: effort)
        }
        controls.context = draftContextCard.map(ComposerControls.Context.init(card:))
        controls.access = CoreSessionSource.accessTag(draftAccess.current, plan: draftAccess.plan)
        composer.placeholder = bot.map { "Message \($0.name)" } ?? "Describe the task"
        composer.controls = controls
        composer.accessMenu = { [weak self] in self?.accessMenu() }
        if bot == nil { mark.image = BrandMarks.image(for: draft.harness, side: 34) }
        loadRefs()
        syncPlace()
        shownContextCard?.reload()
        shownModel?.reload()
        loadProfiles()
    }

    private func syncPlace() {
        mainShell?.syncHomePane()
        showPlace()
        runIn?.reload()
    }

    private func showPlace() {
        let place = runInPlace
        runInPill.show(icon: place.icon, text: place.text)
    }

    private var draftContextCard: ContextCard? {
        draftModel.flatMap { contextCard(model: $0.info, config: draft.config, tokens: nil) }
    }

    private func openContext() {
        guard draftContextCard != nil else { return }
        let card = ContextCardViewController(
            state: { [weak self] in .init(usage: "New session", card: self?.draftContextCard) },
            toggleLong: { [weak self] in
                guard let self, let info = self.draftModel?.info else { return }
                self.draft.adopt(toggleLongContext(model: info, config: self.draft.config))
                self.refreshControls()
            },
            pick: { [weak self] position in
                guard let self, let info = self.draftModel?.info else { return }
                self.draft.adopt(pickContext(model: info, config: self.draft.config, position: position))
                self.refreshControls()
            },
            limit: { [weak self] limit in
                guard let self, let info = self.draftModel?.info else { return }
                self.draft.adopt(pickContextLimit(model: info, config: self.draft.config, limit: limit))
                self.refreshControls()
            }
        )
        shownContextCard = card
        composer.showCard(card, from: .context)
    }

    private var runInPlace: (icon: UIImage?, text: String) {
        guard let p = project else {
            let host = app.hostOptions.first { $0.id == draft.hostId }
            return (UIImage(systemName: "tray", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .medium)), ["No project", host?.name].compactMap { $0 }.joined(separator: " · "))
        }
        let start: String? = runsOnCloud ? draft.branch : p.git ? (draft.worktree ? "worktree" : draft.branch ?? currentRefs?.first) : nil
        let parts = [p.groupName, runsOnCloud ? "Cloud" : nil, start].compactMap { $0 }
        return (ProjectTile.image(name: p.groupName, colorIndex: p.colorIndex, side: 16), parts.joined(separator: " · "))
    }

    private var refsKey: String? {
        guard let p = project else { return nil }
        if runsOnCloud { return p.githubRepo.map { "cloud|\($0)" } }
        return p.git ? "local|\(p.id)" : nil
    }

    private var currentRefs: [String]? {
        guard let key = refsKey, refs?.key == key else { return nil }
        return refs?.names
    }

    private func loadRefs(force: Bool = false) {
        guard let key = refsKey, let p = project, !key.hasPrefix("cloud|") || runIn != nil else { return }
        guard force || (refs?.key != key && refsLoading != key) else { return }
        refsLoading = key
        let repo = p.githubRepo ?? ""
        Task { @MainActor [weak self] in
            guard let self else { return }
            let names = key.hasPrefix("cloud|") ? await self.app.cloudBranches(repo: repo) : await self.app.refs(projectId: p.id)
            if self.refsLoading == key { self.refsLoading = nil }
            self.refs = (key, names)
            guard self.refsKey == key else { return }
            self.syncPlace()
        }
    }

    private func openRunIn() {
        let sheet = RunInSheet { [weak self] in self?.runInGroups() ?? [] }
        runIn = sheet
        present(sheet.wrapped, animated: true)
        loadRefs(force: true)
    }

    private func presentOnTop(_ vc: UIViewController) {
        var top: UIViewController = self
        while let next = top.presentedViewController, !next.isBeingDismissed { top = next }
        top.present(vc, animated: true)
    }

    private func runInGroups() -> [RunInSheet.Group] {
        [projectGroup(), startGroup(), deviceGroup()].compactMap { $0 }
    }

    private func loadProfiles() {
        let device = deviceId
        let config = draft.config
        guard let client = app.client, !device.isEmpty, profilesFor?.device != device || profilesFor?.config != config else { return }
        profilesFor = (device, config)
        Task { @MainActor [weak self] in
            let rows = await client.draftProfileRows(deviceId: device, config: config)
            guard let self, self.profilesFor?.device == device, self.profilesFor?.config == config, rows != self.profiles else { return }
            self.profiles = rows
            self.refreshControls()
        }
    }

    private func applyProfile(_ id: String) {
        guard let client = app.client else { return }
        let device = deviceId
        let config = draft.config
        Task { @MainActor [weak self] in
            do {
                let applied = try await client.applyDraftProfile(deviceId: device, config: config, profileId: id)
                self?.draft.adopt(applied)
                self?.refreshControls()
            } catch {
                Toast.show("\(error)", in: self?.view.window)
            }
        }
    }

    private func saveProfile(_ id: String) {
        guard let client = app.client else { return }
        let device = deviceId
        let config = draft.config
        Task { @MainActor [weak self] in
            do {
                try await client.saveDraftIntoProfile(deviceId: device, config: config, profileId: id)
                self?.profilesFor = nil
                self?.refreshControls()
            } catch {
                Toast.show("\(error)", in: self?.view.window)
            }
        }
    }

    private func projectGroup() -> RunInSheet.Group {
        var groups: [[ProjectOption]] = []
        for p in app.projectOptions {
            if let i = groups.firstIndex(where: { $0[0].groupKey == p.groupKey }) {
                groups[i].append(p)
            } else {
                groups.append([p])
            }
        }
        groups.sort { $0[0].groupName.localizedCaseInsensitiveCompare($1[0].groupName) == .orderedAscending }
        let picked = project?.groupKey
        var rows: [RunInSheet.Row] = groups.enumerated().map { i, members in
            let first = members[0]
            var hosts: [String] = []
            for m in members where !hosts.contains(m.deviceName) { hosts.append(m.deviceName) }
            return RunInSheet.Row(id: "run-in-project-\(i)", title: first.groupName, subtitle: hosts.sorted { $0.localizedCaseInsensitiveCompare($1) == .orderedAscending }.joined(separator: ", "), image: ProjectTile.image(name: first.groupName, colorIndex: first.colorIndex, side: 20), checked: first.groupKey == picked) { [weak self] in
                self?.pickProject(members)
            }
        }
        rows.append(RunInSheet.Row(id: "run-in-no-project", title: "No Project…", image: UIImage(systemName: "tray"), checked: draft.projectId == nil) { [weak self] in
            guard let self else { return }
            self.draft.projectId = nil
            self.draft.hostId = self.draft.hostId ?? self.app.hostOptions.first(where: \.online)?.id ?? self.app.hostOptions.first?.id
            self.loadModels()
        })
        if app.cloud.available {
            rows.append(RunInSheet.Row(id: "run-in-new-cloud-project", title: "New Cloud Project…", image: UIImage(systemName: "cloud")) { [weak self] in
                guard let self else { return }
                let vc = CloudRepoPickerViewController(app: self.app)
                vc.onCreated = { [weak self] id in
                    self?.draft.projectId = id
                    self?.draft.hostId = nil
                    self?.draft.branch = nil
                    self?.draft.cloud = true
                    self?.loadModels()
                }
                self.presentOnTop(UINavigationController(rootViewController: vc))
            })
        }
        rows.append(RunInSheet.Row(id: "run-in-new-project", title: "New Project…", image: UIImage(systemName: "folder.badge.plus")) { [weak self] in
            guard let self else { return }
            let vc = NewProjectViewController(app: self.app)
            vc.onCreated = { [weak self] id in
                self?.draft.projectId = id
                self?.draft.hostId = nil
                self?.draft.branch = nil
                self?.loadModels()
            }
            self.presentOnTop(UINavigationController(rootViewController: vc))
        })
        return RunInSheet.Group(title: "Project", rows: rows)
    }

    private func pickProject(_ members: [ProjectOption]) {
        let pick = members.first { $0.id == draft.projectId }
            ?? members.first { $0.device == deviceId }
            ?? members.first(where: \.online)
            ?? members[0]
        pickCheckout(pick)
    }

    private func pickCheckout(_ p: ProjectOption) {
        if p.id != draft.projectId || draft.cloud == true { draft.branch = nil }
        draft.projectId = p.id
        draft.hostId = nil
        draft.cloud = p.isCloud ? true : nil
        loadModels()
    }

    private func pickCloud() {
        draft.cloud = true
        draft.branch = nil
        draft.worktree = false
        loadModels()
    }

    private func deviceGroup() -> RunInSheet.Group {
        let dot = { (online: Bool) in
            UIImage(systemName: "circle.fill", withConfiguration: UIImage.SymbolConfiguration(pointSize: 8))?.withTintColor(online ? Palette.success : Palette.tertiary, renderingMode: .alwaysOriginal)
        }
        let checkouts = self.checkouts.filter { !$0.isCloud }
        guard checkouts.isEmpty, project == nil else {
            var rows: [RunInSheet.Row] = checkouts.enumerated().map { i, p in
                let shared = checkouts.filter { $0.device == p.device }.count > 1
                let state = p.online ? "Online" : "Offline"
                let on = p.id == draft.projectId && !runsOnCloud
                return RunInSheet.Row(id: "run-in-device-\(i)", title: p.deviceName, subtitle: shared ? "\(p.path) · \(state)" : state, image: dot(p.online), checked: on, note: on ? "Current device" : nil) { [weak self] in
                    self?.pickCheckout(p)
                }
            }
            if cloudOffered {
                let credits = app.cloud.credits.map { "\(CloudUI.credits($0)) credits left" } ?? "Its own machine"
                rows.append(RunInSheet.Row(id: "run-in-cloud", title: "Cloud", subtitle: credits, image: UIImage(systemName: "cloud"), checked: runsOnCloud, note: runsOnCloud ? "Current device" : nil) { [weak self] in
                    self?.pickCloud()
                })
            }
            return RunInSheet.Group(title: "Run on", rows: rows)
        }
        return RunInSheet.Group(title: "Run on", rows: app.hostOptions.enumerated().map { i, h in
            let on = h.id == draft.hostId
            return RunInSheet.Row(id: "run-in-device-\(i)", title: h.name, subtitle: h.online ? "Online" : "Offline", image: dot(h.online), checked: on, note: on ? "Current device" : nil) { [weak self] in
                self?.draft.hostId = h.id
                self?.loadModels()
            }
        })
    }

    private func startGroup() -> RunInSheet.Group? {
        guard let p = project else { return nil }
        let names = currentRefs
        let loading = RunInSheet.Row(id: "run-in-branches-loading", title: "Loading branches…", enabled: false)
        if runsOnCloud {
            guard p.githubRepo != nil else { return nil }
            var rows = [RunInSheet.Row(id: "run-in-default-branch", title: "Default branch", image: BranchIcon.sized(), checked: draft.branch == nil) { [weak self] in
                self?.draft.branch = nil
                self?.refreshControls()
            }]
            rows += (names ?? []).enumerated().map { i, b in
                RunInSheet.Row(id: "run-in-branch-\(i)", title: b, image: BranchIcon.sized(), checked: b == draft.branch) { [weak self] in
                    self?.draft.branch = b
                    self?.refreshControls()
                }
            }
            return RunInSheet.Group(title: "Start from", rows: names == nil ? rows + [loading] : rows)
        }
        guard p.git else { return nil }
        let rows = (names ?? []).enumerated().map { i, ref in
            RunInSheet.Row(id: "run-in-branch-\(i)", title: ref, image: BranchIcon.sized(), checked: ref == (draft.branch ?? names?.first)) { [weak self] in
                self?.draft.branch = ref
                self?.refreshControls()
            }
        }
        let segment = RunInSheet.Segment(items: ["Current branch", "New worktree"], selected: draft.worktree ? 1 : 0) { [weak self] i in
            self?.draft.worktree = i == 1
            self?.refreshControls()
        }
        return RunInSheet.Group(title: "Start from", segment: segment, rows: names == nil ? [loading] : rows)
    }

    private var draftAccess: (current: AccessMode, offered: [AccessMode]?, plan: Bool?) {
        let harness = harnesses.first { $0.id == draft.harness }
        let offered = harness?.accessModes
        return (resolveAccess(wanted: draft.config.access ?? .fullAccess, offered: offered), offered, harness?.supportsPlan == true ? draft.plan ?? false : nil)
    }

    private func accessMenu() -> UIMenu {
        let access = draftAccess
        return CoreSessionSource.accessMenu(current: access.current, offered: access.offered, plan: access.plan, onPlan: { [weak self] on in
            self?.draft.plan = on
            self?.refreshControls()
        }, onPick: { [weak self] mode in
            self?.draft.setAccess(mode)
            self?.refreshControls()
        })
    }

    private var draftModel: ModelChoice? {
        draft.model == nil
            ? models.first { $0.harness == draft.harness }
            : models.first { $0.harness == draft.harness && $0.id == draft.model }
    }

    private var draftModelLabel: String {
        draftModel?.label ?? draft.model.map { modelLabel(harness: draft.harness, model: $0) } ?? fallbackModels(harness: draft.harness).first?.label ?? HarnessNames.label(draft.harness)
    }

    private var draftEffort: String? {
        guard let efforts = draftModel?.efforts, !efforts.isEmpty else { return nil }
        return draft.effort ?? efforts[efforts.count / 2]
    }

    private var draftFast: Bool? {
        draftModel.flatMap { speedToggle(model: $0.info, config: draft.config) }
    }

    private func openModel() {
        let card = ModelCardViewController(
            state: { [weak self] in self?.modelCardState ?? .init() },
            setEffort: { [weak self] level in
                self?.draft.effort = level
                self?.refreshControls()
            },
            toggleFast: { [weak self] in
                guard let self, let info = self.draftModel?.info else { return }
                self.draft.adopt(toggleSpeed(model: info, config: self.draft.config))
                self.refreshControls()
            },
            setExtend: { [weak self] level in
                guard let self, let info = self.draftModel?.info else { return }
                self.draft.adopt(ContextExtend.pick(level, model: info, config: self.draft.config))
                self.refreshControls()
            },
            accessMenu: { [weak self] in self?.accessMenu() },
            groups: { [weak self] in self?.modelGroups() ?? [] }
        )
        shownModel = card
        composer.showCard(card, from: .model)
    }

    private var modelCardState: ModelCardViewController.State {
        let access = draftAccess
        return .init(harness: draft.harness, model: draftModelLabel, efforts: draftModel?.efforts ?? [], effort: draftEffort, fast: draftFast, access: CoreSessionSource.accessRow(access.current, plan: access.plan), extend: draftModel.flatMap { ContextExtend(model: $0.info, config: draft.config) })
    }

    private func modelGroups() -> [ModelCardViewController.Group] {
        var groups: [ModelCardViewController.Group] = []
        if !profiles.isEmpty {
            groups.append(ModelCardViewController.profiles(profiles, apply: { [weak self] id in self?.applyProfile(id) }, save: { [weak self] id in self?.saveProfile(id) }, detach: { [weak self] in
                guard let self, let config = try? detachDraftProfile(config: self.draft.config) else { return }
                self.draft.adopt(config)
                self.refreshControls()
            }))
        }
        let current = draftModel
        let byHarness = Dictionary(grouping: models, by: \.harness)
        for h in byHarness.keys.sorted() {
            guard let list = byHarness[h], let first = list.first else { continue }
            groups.append(.init(title: first.harnessLabel, rows: list.map { m in
                .init(id: m.id, agent: h, title: m.label, detail: m.detail, current: m == current, action: .pick { [weak self] in
                    self?.draft.harness = m.harness
                    self?.draft.model = m.id
                    self?.draft.effort = nil
                    self?.refreshControls()
                })
            }))
        }
        return groups
    }

    private func showCreateFailed() {
        let alert = UIAlertController(title: "Couldn't start the session", message: "Choose a project or a host that can run it.", preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "OK", style: .default))
        present(alert, animated: true)
    }

    /// False when the session couldn't be created (the prompt stays put).
    private func create(text: String, images: [StagedImage]) -> Bool {
        keepPicks()
        if runsOnCloud {
            createOnCloud(text: text, images: images)
            return false
        }
        guard let chatId = app.createSession(draft: draft, text: text, images: images) else {
            showCreateFailed()
            return false
        }
        created = true
        PushNotifications.shared.askAfterFirstSession()
        forgetText()
        // Lift the draft out (page + composer + typed text) so the chat can
        // take over in one motion.
        let handoff = DraftHandoff.capture(from: self, composer: composer, text: text)
        setComposing(false, animated: false)
        onCreated(chatId, handoff)
        return true
    }
}

extension NewSessionViewController {
    fileprivate func createForCard(text: String, skills: [String]) -> Bool {
        keepPicks()
        guard let chatId = app.createChat(draft: draft) else {
            showCreateFailed()
            return false
        }
        created = true
        PushNotifications.shared.askAfterFirstSession()
        forgetText()
        let client = app.client
        var config = draft.config
        Task { @MainActor in
            do {
                if let model = try await client?.runClaudeCard(chatId: chatId, text: text, skills: skills)?.model {
                    config.model = model
                    try client?.setSessionConfig(chatId: chatId, config: config)
                }
            } catch {
                NSLog("Claude Code card failed: \(error)")
            }
        }
        setComposing(false, animated: false)
        onCreated(chatId, nil)
        return true
    }

    /// Cloud: the edge mints the machine first (a moment), then the chat
    /// takes over as for any session; the text stays put until then.
    fileprivate func createOnCloud(text: String, images: [StagedImage]) {
        guard !cloudStarting else { return }
        if app.cloud.outOfCredits {
            return CloudRoutes.showOutOfCredits(app: app, from: self, above: composer)
        }
        cloudStarting = true
        composer.isUserInteractionEnabled = false
        let hud = CloudStartingHUD()
        hud.show(over: composer)
        Task { @MainActor in
            defer {
                self.cloudStarting = false
                self.composer.isUserInteractionEnabled = true
                hud.removeFromSuperview()
            }
            do {
                let chatId = try await self.app.createCloudSession(draft: self.draft, text: text, images: images)
                self.markCreated()
                PushNotifications.shared.askAfterFirstSession()
                self.forgetText()
                let handoff = DraftHandoff.capture(from: self, composer: self.composer, text: text)
                self.composer.text = ""
                self.composer.images = []
                self.setComposing(false, animated: false)
                self.onCreatedHandler(chatId, handoff)
            } catch where CloudRoutes.isOutOfCredits(error) {
                CloudRoutes.showOutOfCredits(app: self.app, from: self, above: self.composer)
            } catch {
                let alert = UIAlertController(title: "Couldn't start on Cloud", message: CloudStore.message(error), preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: "OK", style: .default))
                self.present(alert, animated: true)
            }
        }
    }
}

final class CloudStartingHUD: UIView {
    func show(over anchor: UIView) {
        guard let host = anchor.superview else { return }
        let glass = Glass.surface()
        let spinner = UIActivityIndicatorView(style: .medium)
        spinner.startAnimating()
        let label = UILabel()
        label.text = "Starting on Cloud…"
        label.font = Fonts.ui(.sansMedium, 14)
        label.textColor = Palette.text
        let row = UIStackView(arrangedSubviews: [spinner, label])
        row.spacing = 8
        row.alignment = .center
        row.translatesAutoresizingMaskIntoConstraints = false
        glass.contentView.addSubview(row)
        glass.translatesAutoresizingMaskIntoConstraints = false
        addSubview(glass)
        translatesAutoresizingMaskIntoConstraints = false
        host.addSubview(self)
        NSLayoutConstraint.activate([
            row.topAnchor.constraint(equalTo: glass.contentView.topAnchor, constant: 10),
            row.bottomAnchor.constraint(equalTo: glass.contentView.bottomAnchor, constant: -10),
            row.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor, constant: 16),
            row.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor, constant: -16),
            glass.topAnchor.constraint(equalTo: topAnchor),
            glass.bottomAnchor.constraint(equalTo: bottomAnchor),
            glass.leadingAnchor.constraint(equalTo: leadingAnchor),
            glass.trailingAnchor.constraint(equalTo: trailingAnchor),
            centerXAnchor.constraint(equalTo: anchor.centerXAnchor),
            bottomAnchor.constraint(equalTo: anchor.topAnchor, constant: -10),
        ])
    }
}

enum HarnessNames {
    static func label(_ id: String) -> String { harnessLabel(harness: id) }
}
