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
    private let wallpaper = WallpaperView()
    private let mark = UIImageView()
    private let heroLine = UILabel()
    private let heroStack = UIStackView()
    private lazy var headline = HomeHeadline(name: bot?.name)
    private let placeLine = PlaceLine()
    private var shownPlace: (place: RunInPlace, line: Bool)?
    private var tight = false
    private weak var runIn: RunInSheet?
    private weak var branches: BranchSheet?
    private weak var placeMenu: RunInMenu?
    private var recents: [(key: String, when: String)] = []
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
    private var heroCenter: (rest: NSLayoutConstraint, free: NSLayoutConstraint)?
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
        composer.chipSource = { [weak app] in app?.client?.composerChips(text: $0) ?? [] }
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

        mark.image = bot.map { BotBlob.image($0, side: 56) } ?? BrandMarks.image(for: draft.harness, side: 35)
        mark.tintColor = Palette.text
        mark.contentMode = .center
        heroStack.addArrangedSubview(mark)
        heroStack.addArrangedSubview(headline)
        if let line = bot?.instructions.split(separator: "\n").first {
            heroLine.text = String(line)
            heroLine.numberOfLines = 2
            heroLine.font = Fonts.ui(.sans, 15)
            heroLine.textColor = Palette.secondary
            heroLine.textAlignment = .center
            heroStack.addArrangedSubview(heroLine)
        }
        heroStack.addArrangedSubview(placeLine)
        heroStack.axis = .vertical
        heroStack.spacing = 22
        heroStack.setCustomSpacing(9, after: heroLine.superview == nil ? headline : heroLine)
        if heroLine.superview != nil { heroStack.setCustomSpacing(6, after: headline) }
        for project in [headline.project, placeLine.project] {
            project.addAction(UIAction { [weak self] _ in self?.openRunIn() }, for: .touchUpInside)
        }
        placeLine.device.addAction(UIAction { [weak self] _ in self?.openDevices(from: self?.placeLine.device) }, for: .touchUpInside)
        placeLine.branch.addAction(UIAction { [weak self] _ in self?.openBranches(from: self?.placeLine.branch, worktree: true) }, for: .touchUpInside)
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
        let free = UILayoutGuide()
        view.addLayoutGuide(free)
        heroStack.setContentCompressionResistancePriority(.required, for: .vertical)
        let fill = composer.widthAnchor.constraint(equalTo: view.safeAreaLayoutGuide.widthAnchor, constant: -24)
        fill.priority = .defaultHigh
        let across = heroStack.widthAnchor.constraint(equalTo: view.safeAreaLayoutGuide.widthAnchor, constant: -32)
        across.priority = .defaultHigh
        NSLayoutConstraint.activate([
            free.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            free.bottomAnchor.constraint(equalTo: composer.topAnchor, constant: -20),
            free.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            free.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            across,
            heroStack.widthAnchor.constraint(lessThanOrEqualToConstant: 560),
            heroStack.centerXAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerXAnchor),
            heroStack.topAnchor.constraint(greaterThanOrEqualTo: free.topAnchor),
            heroStack.bottomAnchor.constraint(lessThanOrEqualTo: free.bottomAnchor),
            composer.centerXAnchor.constraint(equalTo: view.safeAreaLayoutGuide.centerXAnchor),
            composer.leadingAnchor.constraint(greaterThanOrEqualTo: view.safeAreaLayoutGuide.leadingAnchor, constant: 12),
            composer.widthAnchor.constraint(lessThanOrEqualToConstant: 768),
            fill,
        ])
        composerRest = pinAboveKeyboard(composer)
        let rest = NSLayoutConstraint(item: heroStack, attribute: .centerY, relatedBy: .equal, toItem: view, attribute: .centerY, multiplier: 0.953, constant: 0)
        let center = heroStack.centerYAnchor.constraint(equalTo: free.centerYAnchor)
        for c in [rest, center] { c.priority = .defaultHigh }
        heroCenter = (rest, center)
        centerHero()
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
        appToken = app.observe { [weak self] in
            self?.showPlace()
            self?.composer.refreshChips()
        }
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
        fetchModels()
    }

    /// Asked again each time the picker opens: this screen outlives a host's catalog,
    /// which gains models when its agent updates.
    private func fetchModels() {
        guard let device = modelsDevice else { return }
        let cloud = device == Self.cloudModelsKey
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
        centerHero()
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

    private func centerHero() {
        let resting = inTab && !composing
        heroCenter?.free.isActive = !resting
        heroCenter?.rest.isActive = resting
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
        let width = heroStack.bounds.width
        var words = headline.height(for: width) + heroStack.customSpacing(after: headline)
        if heroLine.superview != nil {
            words += heroLine.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height + heroStack.customSpacing(after: heroLine)
        }
        let showWords = room >= words + PlaceLine.height
        let showMark = room >= words + PlaceLine.height + heroStack.spacing + mark.intrinsicContentSize.height
        if mark.isHidden == showMark { mark.isHidden = !showMark }
        if headline.isHidden == showWords { [headline, heroLine].filter { $0.superview != nil }.forEach { $0.isHidden = !showWords } }
        if tight == showWords {
            tight = !showWords
            showPlace()
        }
        let alpha: CGFloat = room >= PlaceLine.height ? 1 : 0
        if heroStack.alpha != alpha { heroStack.alpha = alpha }
    }

    @objc private func dismissKeyboard() {
        view.endEditing(true)
    }

    func gestureRecognizer(_ g: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        guard let hit = touch.view else { return true }
        return !composer.owns(hit) && ![headline.project, placeLine.project, placeLine.device, placeLine.branch].contains { hit.isDescendant(of: $0) }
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
        if bot == nil { mark.image = BrandMarks.image(for: draft.harness, side: 35) }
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
        branches?.reload()
        placeMenu?.reload()
    }

    private func showPlace(late: Bool = false) {
        var place = runInPlace
        if !late, let shown = shownPlace, shown.place.project == place.project, draft.branch == nil, let key = refsKey, refsLoading == key, currentRefs == nil {
            place.branch = shown.place.branch.map { .init(name: $0.name, worktree: place.branch?.worktree == true) }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { [weak self] in
                guard let self, self.refsLoading == key else { return }
                self.showPlace(late: true)
                self.runIn?.reload()
            }
        }
        let line = bot != nil || tight || place.project == nil
        guard shownPlace.map({ $0.place != place || $0.line != line }) ?? true else { return }
        let animated = shownPlace?.line == line && view.window != nil
        shownPlace = (place, line)
        headline.show(place.project, animated: animated)
        placeLine.show(place, withProject: line, animated: animated)
        view.setNeedsLayout()
        guard animated, !UIAccessibility.isReduceMotionEnabled else { return }
        UIViewPropertyAnimator(duration: 0.3, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            self.view.layoutIfNeeded()
        }.startAnimation()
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

    private var platforms: [String: String] {
        Dictionary((app.client?.devices() ?? []).map { ($0.id, $0.platform) }, uniquingKeysWith: { a, _ in a })
    }

    private var branchName: String {
        draft.branch ?? (runsOnCloud ? "Default branch" : currentRefs?.first ?? "Current branch")
    }

    private var runInPlace: RunInPlace {
        guard let p = project else {
            let host = app.hostOptions.first { $0.id == draft.hostId }
            return RunInPlace(device: host.map { .init(name: $0.name, symbol: RunInIcon.device(name: $0.name, platform: platforms[$0.id]), offline: !$0.online) })
        }
        let cloud = runsOnCloud
        return RunInPlace(
            project: .init(name: p.groupName, colorIndex: p.colorIndex),
            device: cloud ? .init(name: "Cloud", symbol: "cloud") : .init(name: p.deviceName, symbol: RunInIcon.device(name: p.deviceName, platform: platforms[p.device]), offline: !p.online),
            branch: refsKey == nil ? nil : .init(name: branchName, worktree: !cloud && draft.worktree)
        )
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
        guard let key = refsKey, let p = project, !key.hasPrefix("cloud|") || force else { return }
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
        let typing = composer.textView.isFirstResponder
        loadRecents()
        let sheet = RunInSheet(
            content: { [weak self] in self?.runInContent ?? .init(recents: [], projects: [], actions: [], place: .init()) },
            onDevice: { [weak self] anchor in self?.openDevices(from: anchor) },
            onBranch: { [weak self] anchor in self?.openBranches(from: anchor, worktree: false) },
            onWorktree: { [weak self] on in self?.setWorktree(on) }
        )
        sheet.onClose = { [weak self] in if typing { self?.composer.becomeFirstResponder() } }
        runIn = sheet
        present(sheet, animated: true)
        loadRefs(force: true)
    }

    private func openDevices(from anchor: UIView?) {
        guard let anchor else { return }
        placeMenu = RunInMenu.show("Runs on", from: anchor) { [weak self] in self?.deviceItems() ?? [] }
    }

    private func openBranches(from anchor: UIView?, worktree: Bool) {
        guard let anchor else { return }
        placeMenu = RunInMenu.show("Starts from", from: anchor) { [weak self] in self?.branchItems(worktree: worktree) ?? [] }
        loadRefs(force: true)
    }

    private func searchBranches() {
        let typing = composer.textView.isFirstResponder
        let sheet = BranchSheet { [weak self] in self?.branchRows ?? ([], "") }
        sheet.onClose = { [weak self] in if typing { self?.composer.becomeFirstResponder() } }
        branches = sheet
        presentOnTop(sheet)
    }

    private func setWorktree(_ on: Bool) {
        draft.worktree = on
        refreshControls()
    }

    private func presentOnTop(_ vc: UIViewController) {
        var top: UIViewController = self
        while let next = top.presentedViewController, !next.isBeingDismissed { top = next }
        top.present(vc, animated: true)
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

    private var projectGroups: [[ProjectOption]] {
        var groups: [[ProjectOption]] = []
        for p in app.projectOptions {
            if let i = groups.firstIndex(where: { $0[0].groupKey == p.groupKey }) {
                groups[i].append(p)
            } else {
                groups.append([p])
            }
        }
        return groups.sorted { $0[0].groupName.localizedCaseInsensitiveCompare($1[0].groupName) == .orderedAscending }
    }

    private func loadRecents() {
        let keys = Dictionary(app.projectOptions.map { ($0.id, $0.groupKey) }, uniquingKeysWith: { a, _ in a })
        var last: [String: Int64] = [:]
        for row in app.sessionRows {
            guard let key = row.project.flatMap({ keys[$0.id] }) else { continue }
            last[key] = max(last[key] ?? 0, row.lastActivityMs)
        }
        var top = last.sorted { $0.value > $1.value }.prefix(4).map(\.key)
        if let picked = project?.groupKey, !top.contains(picked) { top = [picked] + top.prefix(3) }
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        recents = top.map { key in
            let when = last[key].map { relativeTimeLabel(atMs: $0, nowMs: now) }
            return (key, when.map { $0 == "now" ? "Just now" : "\($0) ago" } ?? "No sessions yet")
        }
    }

    private var runInContent: RunInSheet.Content {
        let groups = projectGroups
        let picked = project?.groupKey
        let platforms = platforms
        let projects = groups.enumerated().map { i, members in
            let first = members[0]
            var hosts: [(name: String, symbol: String)] = []
            for m in members where !hosts.contains(where: { $0.name == m.deviceName }) {
                hosts.append((m.deviceName, m.isCloud ? "cloud" : RunInIcon.device(name: m.deviceName, platform: platforms[m.device])))
            }
            hosts.sort { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
            return RunInSheet.Entry(
                id: "run-in-project-\(i)",
                title: first.groupName,
                spoken: "\(first.groupName), \(hosts.map(\.name).joined(separator: ", "))",
                image: ProjectTile.image(name: first.groupName, colorIndex: first.colorIndex, side: 22),
                devices: hosts.prefix(4).map(\.symbol),
                checked: first.groupKey == picked
            ) { [weak self] in self?.pickProject(members) }
        }
        var actions = [RunInSheet.Entry(id: "run-in-no-project", title: "No project", spoken: "No project", image: RunInIcon.symbol("tray", 15), tint: Palette.secondary, color: Palette.secondary, checked: draft.projectId == nil) { [weak self] in
            guard let self else { return }
            self.draft.projectId = nil
            self.draft.hostId = self.draft.hostId ?? self.app.hostOptions.first(where: \.online)?.id ?? self.app.hostOptions.first?.id
            self.loadModels()
        }]
        actions.append(RunInSheet.Entry(id: "run-in-new-project", title: "New project", spoken: "New project", image: RunInIcon.symbol("plus", 16, .medium), tint: Palette.accent, color: Palette.accent, closes: false) { [weak self] in
            guard let self else { return }
            let vc = NewProjectViewController(app: self.app)
            vc.onCreated = { [weak self] id in self?.adopt(newProject: id, cloud: false) }
            self.presentOnTop(UINavigationController(rootViewController: vc))
        })
        if app.cloud.available {
            actions.append(RunInSheet.Entry(id: "run-in-new-cloud-project", title: "New Cloud project", spoken: "New Cloud project", image: RunInIcon.symbol("cloud", 15, .medium), tint: Palette.accent, color: Palette.accent, closes: false) { [weak self] in
                guard let self else { return }
                let vc = CloudRepoPickerViewController(app: self.app)
                vc.onCreated = { [weak self] id in self?.adopt(newProject: id, cloud: true) }
                self.presentOnTop(UINavigationController(rootViewController: vc))
            })
        }
        return RunInSheet.Content(
            recents: recents.compactMap { r in
                groups.firstIndex { $0[0].groupKey == r.key }.map { ($0, ProjectTile.image(name: groups[$0][0].groupName, colorIndex: groups[$0][0].colorIndex, side: 30), r.when) }
            },
            projects: projects,
            actions: actions,
            place: shownPlace?.place ?? runInPlace,
            worktree: project?.git == true && !runsOnCloud ? draft.worktree : nil
        )
    }

    private func adopt(newProject id: String, cloud: Bool) {
        draft.projectId = id
        draft.hostId = nil
        draft.branch = nil
        if cloud { draft.cloud = true }
        loadRecents()
        loadModels()
    }

    private func pickProject(_ members: [ProjectOption]) {
        let pick = members.first { $0.id == draft.projectId }
            ?? members.first { $0.device == deviceId }
            ?? members.first(where: \.online)
            ?? members[0]
        pickCheckout(pick)
    }

    func pick(project id: String) {
        if let project = app.projectOptions.first(where: { $0.id == id }) { pickCheckout(project) }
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

    private func deviceItems() -> [RunInMenu.Item] {
        let platforms = platforms
        let icon = { (name: String, id: String) in RunInIcon.symbol(RunInIcon.device(name: name, platform: platforms[id]), 14) }
        guard project != nil else {
            return app.hostOptions.enumerated().map { i, h in
                RunInMenu.Item(id: "run-in-device-\(i)", title: h.name, subtitle: h.online ? "Online" : "Offline", image: icon(h.name, h.id), checked: h.id == draft.hostId) { [weak self] in
                    self?.draft.hostId = h.id
                    self?.loadModels()
                }
            }
        }
        let checkouts = self.checkouts.filter { !$0.isCloud }
        var items = checkouts.enumerated().map { i, p in
            let shared = checkouts.filter { $0.device == p.device }.count > 1
            let state = p.online ? "Online" : "Offline"
            return RunInMenu.Item(id: "run-in-device-\(i)", title: p.deviceName, subtitle: shared ? "\(p.path) · \(state)" : state, image: icon(p.deviceName, p.device), checked: p.id == draft.projectId && !runsOnCloud) { [weak self] in
                self?.pickCheckout(p)
            }
        }
        if cloudOffered {
            let credits = app.cloud.credits.map { "\(CloudUI.credits($0)) credits left" } ?? "Its own machine"
            items.append(RunInMenu.Item(id: "run-in-cloud", title: "Cloud", subtitle: credits, image: RunInIcon.symbol("cloud", 14), checked: runsOnCloud) { [weak self] in
                self?.pickCloud()
            })
        }
        for h in app.hostOptions where !checkouts.contains(where: { $0.device == h.id }) {
            items.append(RunInMenu.Item(id: "run-in-device-\(items.count)", title: h.name, subtitle: "This project is not on it", image: icon(h.name, h.id)) { [weak self] in
                Toast.show("Not on that device", in: self?.view.window)
            })
        }
        return items
    }

    private var branchRows: (branches: [BranchSheet.Entry], empty: String) {
        let names = currentRefs
        let cloud = runsOnCloud
        let picked = draft.branch ?? (cloud ? nil : names?.first)
        var rows = (names ?? []).enumerated().map { i, name in
            BranchSheet.Entry(id: "run-in-branch-\(i)", title: name, spoken: name, image: BranchIcon.sized(18), checked: name == picked) { [weak self] in
                self?.draft.branch = name
                self?.refreshControls()
            }
        }
        if cloud {
            rows.insert(BranchSheet.Entry(id: "run-in-default-branch", title: "Default branch", spoken: "Default branch", image: BranchIcon.sized(18), checked: draft.branch == nil) { [weak self] in
                self?.draft.branch = nil
                self?.refreshControls()
            }, at: 0)
        }
        return (rows, names == nil ? "Loading branches…" : offlineHost.map { "\($0) is offline" } ?? "No branches found")
    }

    private func branchItems(worktree: Bool) -> [RunInMenu.Item] {
        let (rows, empty) = branchRows
        let most = composer.textView.isFirstResponder ? 3 : 5
        var shown = Array(rows.prefix(most))
        if let picked = rows.first(where: \.checked), !shown.contains(where: { $0.id == picked.id }) { shown = [picked] + shown.prefix(most - 1) }
        var items = shown.map { RunInMenu.Item(id: $0.id, title: $0.title, image: $0.image, checked: $0.checked, pick: $0.pick) }
        if currentRefs?.isEmpty ?? true { items.append(RunInMenu.Item(id: "run-in-branches-loading", title: empty, enabled: false)) }
        if worktree, !runsOnCloud {
            let on = draft.worktree
            items.append(RunInMenu.Item(id: "home-worktree", title: "New worktree", subtitle: on ? "Its own folder" : "Off: works in the current checkout", image: RunInIcon.worktree(17), checked: on) { [weak self] in
                self?.setWorktree(!on)
            })
        }
        if !rows.isEmpty {
            items.append(RunInMenu.Item(id: "run-in-search-branches", title: "Search branches", image: RunInIcon.symbol("magnifyingglass", 15)) { [weak self] in
                self?.searchBranches()
            })
        }
        return items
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
            profiles: .init(apply: { [weak self] in self?.applyProfile($0) }, save: { [weak self] in self?.saveProfile($0) }, detach: { [weak self] in
                guard let self, let config = try? detachDraftProfile(config: self.draft.config) else { return }
                self.draft.adopt(config)
                self.refreshControls()
            }),
            quota: (app, { [weak self] in
                guard let self else { return nil }
                if self.runsOnCloud { return .init(name: "Cloud") }
                return self.deviceId.isEmpty ? nil : .init(device: self.deviceId, name: self.app.deviceName(self.deviceId))
            }),
            groups: { [weak self] show in show(.init(groups: self?.modelGroups() ?? [])) }
        )
        shownModel = card
        composer.showCard(card, from: .model)
        fetchModels()
    }

    private var modelCardState: ModelCardViewController.State {
        let access = draftAccess
        return .init(harness: draft.harness, modelId: draftModel?.id, model: draftModelLabel, efforts: draftModel?.efforts ?? [], effort: draftEffort, fast: draftFast, access: CoreSessionSource.accessRow(access.current, plan: access.plan), extend: draftModel.flatMap { ContextExtend(model: $0.info, config: draft.config) }, profiles: profiles, catalog: models)
    }

    private func modelGroups() -> [ModelCardViewController.Group] {
        var groups: [ModelCardViewController.Group] = []
        var harnesses: [String] = []
        for m in models where !harnesses.contains(m.harness) { harnesses.append(m.harness) }
        for h in harnesses {
            let list = models.filter { $0.harness == h }
            groups.append(.init(title: ModelCardViewController.vendor(h), harness: h, rows: list.map { m in
                .init(id: m.id, agent: h, title: m.label, detail: m.detail, action: .pick { [weak self] in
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
