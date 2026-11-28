import Network
import Security
import UIKit

/// App-wide state owner: holds the Rust `CoreClient`, maps its snapshots
/// into view models, and fans change notifications out to screens. All
/// members are main-thread; core events hop here through `ListenerBridge`.
final class AppModel {
    struct FrontPage: Equatable {
        var folders: [FolderRowVM] = []
        var sessions: [SessionRowVM] = []
        var sectionSessions: [String: [SessionRowVM]] = [:]
        /// `sessions` by project (the Chats group first) or by device.
        var groups: [GroupVM] = []
        var settled: [SessionRowVM] = []
        /// Step threads and agent-opened chats, by the lead they draw under.
        var nested: [String: [SessionRowVM]] = [:]
    }

    struct GroupVM: Equatable {
        /// Section id: `group:<project key or device id>` (`group:chats` without a project).
        let id: String
        var name: String
        var sessions: [SessionRowVM]
    }

    private static let organizations: [(String, SidebarOrganization)] = [("byDevice", .byDevice), ("byProject", .byProject), ("inOneList", .inOneList), ("inbox", .inbox)]
    private static let sorts: [(String, SidebarSort)] = [("lastUpdated", .lastUpdated), ("created", .created)]

    /// The Sessions page's Organize choice (the desktop sidebar's). Local to this phone.
    var organization: SidebarOrganization {
        get {
            let saved = UserDefaults.standard.string(forKey: "sidebarOrganization")
            if let match = Self.organizations.first(where: { $0.0 == saved }) { return match.1 }
            return UserDefaults.standard.bool(forKey: "groupByProject") ? .byProject : .inbox
        }
        set {
            guard newValue != organization else { return }
            UserDefaults.standard.set(Self.organizations.first { $0.1 == newValue }?.0, forKey: "sidebarOrganization")
            applySidebarView()
        }
    }

    var sort: SidebarSort {
        get {
            let saved = UserDefaults.standard.string(forKey: "sidebarSort")
            return Self.sorts.first { $0.0 == saved }?.1 ?? .lastUpdated
        }
        set {
            guard newValue != sort else { return }
            UserDefaults.standard.set(Self.sorts.first { $0.1 == newValue }?.0, forKey: "sidebarSort")
            applySidebarView()
        }
    }

    /// Live sessions lead each list (the desktop's "Active first"). Local to this phone.
    var activeFirst: Bool {
        get { UserDefaults.standard.bool(forKey: "activeFirst") }
        set {
            guard newValue != activeFirst else { return }
            UserDefaults.standard.set(newValue, forKey: "activeFirst")
            applySidebarView()
        }
    }

    var groupByProject: Bool {
        get { organization == .byProject }
        set { organization = newValue ? .byProject : .inbox }
    }

    private func applySidebarView() {
        client?.setSidebarView(organization: organization, sort: sort, activeFirst: activeFirst)
    }

    /// Activity: the Sessions page as one list of the chats that need you,
    /// Working, Asleep and Archived folded at its foot (the desktop
    /// sidebar's Activity view). Local to this phone; off by default.
    var activityOn: Bool {
        get { UserDefaults.standard.bool(forKey: ActivityList.Keys.on) }
        set {
            guard newValue != activityOn else { return }
            UserDefaults.standard.set(newValue, forKey: ActivityList.Keys.on)
            settingsChanged()
        }
    }

    /// Activity folds chats under way (working, or waiting on work that
    /// will wake them) into Working.
    var activityWorkingShelf: Bool {
        get { UserDefaults.standard.object(forKey: ActivityList.Keys.workingShelf) as? Bool ?? true }
        set {
            guard newValue != activityWorkingShelf else { return }
            UserDefaults.standard.set(newValue, forKey: ActivityList.Keys.workingShelf)
            settingsChanged()
        }
    }

    /// Days a chat may sit idle before Activity archives it (0: never).
    var activityArchiveAfter: Int {
        get { UserDefaults.standard.integer(forKey: ActivityList.Keys.archiveAfter) }
        set {
            guard newValue != activityArchiveAfter else { return }
            UserDefaults.standard.set(newValue, forKey: ActivityList.Keys.archiveAfter)
            settingsChanged()
        }
    }

    /// A view setting changed: redraw, and sweep at once rather than a
    /// minute on.
    private func settingsChanged() {
        lastSweep = nil
        refreshWorkspace()
        observers.values.forEach { $0() }
    }

    /// Chats on screen now (a session page): never archived for being idle.
    var openChatIds = Set<String>()
    private var lastSweep: Date?
    /// The archived chats the last sweep saw (nil until the first: it only
    /// looks).
    private var sweptArchived: Set<String>?

    struct LiveCounts: Equatable {
        var working = 0
        var awaiting = 0
    }

    @MainActor lazy var voice = RemoteVoiceController(app: self)
    /// Every chat's terminals (shells on their hosts).
    @MainActor lazy var terminals = TerminalStore(app: self)
    /// Cloud for this account (status, GitHub, agent logins, billing).
    @MainActor lazy var cloud = CloudStore(app: self)
    private(set) var client: CoreClient?
    private var credentials: Credentials?
    private(set) var frontPage = FrontPage()
    private(set) var archived: [SessionRowVM] = []
    private(set) var connectivity: Connectivity?
    /// Front-page sessions that are working / waiting on the user.
    private(set) var live = LiveCounts()
    private(set) var tasks = TasksPage(needsYou: [], working: [], toDo: [], done: [], board: [], needsYouCount: 0)
    private(set) var needsYou: [NeedsYouAsk] = []
    private var answeredAsks = Set<String>()
    private(set) var today = TodayPage(greeting: "", summary: "", tasks: [], openTasks: 0, prompts: 0, digest: [], slots: [], usage: nil, pullRequests: nil, runsLoaded: false, updated: nil)
    private var needsYouObservers: [UUID: () -> Void] = [:]
    private var rows: [String: SessionRow] = [:]
    private var rawProjects: [ProjectView] = []
    private var lastHosts: [HostOption] = []
    private var workspaceRevision: UInt64 = 0
    private var observers: [UUID: () -> Void] = [:]
    private var sessionObservers: [String: [UUID: () -> Void]] = [:]
    /// Told on every workspace rebuild, changed rows or not (a chat a
    /// transcript names may not be in any list).
    private var workspaceObservers: [UUID: () -> Void] = [:]
    private lazy var bridge = ListenerBridge(app: self)
    private var refreshScheduled = false
    private var clock: Timer?
    private let path = NWPathMonitor()
    /// The network path's shape last seen (interfaces in order), so only a
    /// real change re-pairs direct connections.
    private var pathShape: String?

    var onSignedIn: (() -> Void)?
    var onSignOut: (() -> Void)?
    /// The new-session page's options (project, host, branch, model,
    /// effort), kept across launches.
    var lastDraft: NewSessionDraft = {
        var d = !Drafts.persists ? NewSessionDraft() : UserDefaults.standard.data(forKey: "newSessionDraft").flatMap { try? JSONDecoder().decode(NewSessionDraft.self, from: $0) } ?? NewSessionDraft()
        // `-harness mock`: live-stack tests must never start a real agent.
        let args = ProcessInfo.processInfo.arguments
        if let i = args.firstIndex(of: "-harness"), i + 1 < args.count { d.harness = args[i + 1] }
        return d
    }() {
        didSet {
            guard Drafts.persists else { return }
            UserDefaults.standard.set(try? JSONEncoder().encode(lastDraft), forKey: "newSessionDraft")
        }
    }

    /// What was typed on the new-session page when it was closed unsent.
    var newSessionText: String {
        get { Drafts.load(Self.newSessionDraftKey) }
        set { Drafts.save(Self.newSessionDraftKey, newValue) }
    }

    /// Images staged there (this launch only).
    var newSessionImages: [StagedImage] = []

    private static let newSessionDraftKey = "new-session"

    var isSignedIn: Bool { client != nil }
    var isDemo: Bool { client?.isDemo() ?? false }

    init() {
        // Online/offline + interface changes cut sync backoff short.
        path.pathUpdateHandler = { [weak self] p in
            // What a direct connection's path depends on: the interfaces in
            // use and their order (Wi-Fi first, or cellular), and whether
            // there's a route at all. Re-delivered paths with the same shape
            // must not tear down a healthy direct link.
            let shape = p.status == .satisfied
                ? p.availableInterfaces.map { "\($0.type)/\($0.name)" }.joined(separator: ",") + (p.isExpensive ? "!" : "")
                : ""
            DispatchQueue.main.async {
                guard let self else { return }
                #if DEBUG
                // A simulator shares its Mac's network, so a rig plays airplane mode
                // with this and an edge URL it can take away.
                if ProcessInfo.processInfo.arguments.contains("-network-offline") {
                    self.client?.setNetworkOnline(online: false)
                    return
                }
                #endif
                self.client?.setNetworkOnline(online: p.status == .satisfied)
                if let last = self.pathShape, last != shape, !shape.isEmpty {
                    self.client?.networkPathChanged()
                }
                self.pathShape = shape
            }
        }
        path.start(queue: DispatchQueue(label: "sh.zeron.path"))
        let args = ProcessInfo.processInfo.arguments
        #if DEBUG
        // Test hooks (never in release builds): wipe the Keychain, or run
        // against a local dev stack.
        if args.contains("-signedout") {
            Credentials.clearStored()
        }
        if let i = args.firstIndex(of: "-dev"), i + 2 < args.count {
            start(.dev(userId: args[i + 1], orgId: args[i + 2]))
            return
        }
        #endif
        if args.contains("-demo") {
            // The demo (and its UI tests) start Activity as asked (`-activity
            // on`), off otherwise: one run's choice must not seed the next.
            let i = args.firstIndex(of: "-activity")
            let on = i.map { $0 + 1 < args.count && args[$0 + 1] == "on" } ?? false
            UserDefaults.standard.set(on, forKey: ActivityList.Keys.on)
            for key in [ActivityList.Keys.workingShelf, ActivityList.Keys.archiveAfter, ActivityList.Keys.unarchived, ActivityList.Keys.openShelves] {
                UserDefaults.standard.removeObject(forKey: key)
            }
            // A test that says how Activity starts says how the list folds
            // too: nothing folded.
            if i != nil { UserDefaults.standard.removeObject(forKey: "collapsedSections") }
        }
        if args.contains("-demo") || args.contains("-route") && Credentials.stored() == nil {
            start(.demo(options: Self.demoOptions()))
        } else if let stored = Credentials.stored() {
            start(stored)
        }
    }

    static func demoOptions() -> DemoOptions {
        let args = ProcessInfo.processInfo.arguments
        let scale: TranscriptScale = args.contains("-huge") ? .huge : args.contains("-big") ? .big : .normal
        return DemoOptions(
            fixture: args.contains("-no-projects") ? .noProjects : args.contains("-ios-only") ? .iosOnly : .standard,
            transcriptScale: scale,
            streamSpeed: args.contains("-fast") ? .fast : .realistic,
            longReply: args.contains("-longreply"),
            computerStill: args.contains("-still"),
            flakyPages: args.contains("-flaky-pages")
        )
    }

    // MARK: Lifecycle

    private static var coreDir: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("core", isDirectory: true)
    }

    /// Local docs belong to one identity: another account/org starts from an
    /// empty store (it must never see — or sync — the last one's cache).
    private static func claimCoreDir(for credentials: Credentials) {
        let owner: String
        switch credentials {
        case let .workOs(userId, orgId, _), let .dev(userId, orgId): owner = "\(userId)/\(orgId)"
        case .demo: return
        }
        let marker = coreDir.appendingPathComponent(".owner")
        if (try? String(contentsOf: marker, encoding: .utf8)) != owner {
            try? FileManager.default.removeItem(at: coreDir)
        }
        try? FileManager.default.createDirectory(at: coreDir, withIntermediateDirectories: true)
        try? owner.write(to: marker, atomically: true, encoding: .utf8)
    }

    @discardableResult
    private func start(_ credentials: Credentials) -> Bool {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let dir = credentials.isDemo ? support.appendingPathComponent("demo", isDirectory: true) : Self.coreDir
        if !credentials.isDemo { Self.claimCoreDir(for: credentials) }
        // `-fresh-demo`: the demo from its fixtures alone, none of an earlier
        // run's writes (sleeps, archives) carried over.
        if credentials.isDemo, ProcessInfo.processInfo.arguments.contains("-fresh-demo") {
            try? FileManager.default.removeItem(at: dir)
        }
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let config = CoreConfig(
            edgeUrl: Self.edgeURL,
            dataDir: dir.path,
            deviceId: Self.deviceId,
            deviceName: UIDevice.current.name,
            platform: "ios",
            appVersion: Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0",
            relayLayer: Self.runsRelayLayer
        )
        do {
            client = try CoreClient(config: config, credentials: credentials, listener: bridge)
            self.credentials = credentials
            applySidebarView()
            // Only real accounts persist; dev bearers come from launch args
            // (and would be rejected by the production edge next launch).
            if case .workOs = credentials { Credentials.store(credentials) }
            refreshWorkspace()
            client?.preloadSessions()
            backfillProfile()
            clock?.invalidate()
            // Relative times ("4m") and 45s staleness age without events.
            clock = Timer.scheduledTimer(withTimeInterval: 30, repeats: true) { [weak self] _ in self?.refreshWorkspace() }
            return true
        } catch {
            NSLog("core start failed: \(error)")
            client = nil
            return false
        }
    }

    /// Whether this build follows relayed chats (docs/design/relay-mobile.md). The
    /// room's answer decides the rest, so an edge with the flag off changes nothing.
    /// `-no-relay-layer` behaves as a shipped build does, for testing an old phone in
    /// an account of new devices.
    static var runsRelayLayer: Bool {
        #if DEBUG
        if ProcessInfo.processInfo.arguments.contains("-no-relay-layer") { return false }
        #endif
        return true
    }

    /// `-edge <url>` points at a local `wrangler dev` edge; otherwise production.
    static var edgeURL: String {
        #if DEBUG
        if let edge = Endpoints.debugOverride("-edge", key: "debugEdgeURL") { return edge }
        #endif
        return Endpoints.edgeURL.absoluteString
    }

    static var deviceId: String {
        if let id = UserDefaults.standard.string(forKey: "deviceId") { return id }
        let id = "ios-" + UUID().uuidString.lowercased().prefix(8)
        UserDefaults.standard.set(id, forKey: "deviceId")
        return id
    }

    /// WorkOS code → tokens → org (the first, or the only one) → client.
    func signIn(code: String, chooseOrg: @escaping ([AuthOrg]) async -> AuthOrg?) async throws {
        let edge = Self.edgeURL
        let exchange = try await authExchangeCode(edgeUrl: edge, code: code)
        let orgs = try await authListOrgs(edgeUrl: edge, accessToken: exchange.tokens.accessToken)
        guard !orgs.isEmpty else { throw CoreError.Auth(message: "This account isn't in an organization yet. Sign in with a different account.") }
        guard let org = orgs.count == 1 ? orgs[0] : await chooseOrg(orgs) else { return }
        let tokens = try await authRefresh(edgeUrl: edge, refreshToken: exchange.tokens.refreshToken, organizationId: org.organizationId)
        let user = exchange.user
        let name = [user.firstName, user.lastName].compactMap { $0?.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }.joined(separator: " ")
        AccountProfile(name: name.nonEmpty, email: user.email, orgName: org.name).save()
        let started = await MainActor.run { start(.workOs(userId: exchange.user.id, orgId: org.organizationId, tokens: tokens)) }
        guard started else { throw CoreError.Auth(message: "Couldn't open your workspace. Try signing in again.") }
        await MainActor.run { onSignedIn?() }
    }

    /// The user signing out: this device forgets the account's local docs.
    @MainActor func signOut() {
        voice.stop()
        forgetOnSignOut = true
        onSignOut?()
    }

    /// Set only by a sign-out the user asked for. An expired session keeps its
    /// store (the outbox may hold unsent messages); the `.owner` marker still
    /// keeps a different account out of it.
    private var forgetOnSignOut = false

    @MainActor func signOutLocally() {
        voice.stop()
        terminals.signOut()
        endDeliveryBackgroundTask()
        lastDeliveryActivity = .distantPast
        client?.shutdown()
        client = nil
        credentials = nil
        Credentials.clearStored()
        AccountProfile.clear()
        clock?.invalidate()
        if forgetOnSignOut { try? FileManager.default.removeItem(at: Self.coreDir) }
        cloud.reset()
        forgetOnSignOut = false
        // Nothing of the account stays in memory.
        frontPage = FrontPage()
        archived = []
        rows = [:]
        rawProjects = []
        lastHosts = []
        connectivity = nil
        live = LiveCounts()
        workspaceRevision = 0
        lastDraft = NewSessionDraft()
        newSessionText = ""
        newSessionImages = []
    }

    private var lastDeliveryActivity = Date.distantPast

    func noteDeliveryActivity() { lastDeliveryActivity = Date() }

    private var deliveryBackgroundTask: UIBackgroundTaskIdentifier = .invalid
    private var deliveryBackgroundDeadline: DispatchWorkItem?

    private func endDeliveryBackgroundTask() {
        deliveryBackgroundDeadline?.cancel()
        deliveryBackgroundDeadline = nil
        guard deliveryBackgroundTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(deliveryBackgroundTask)
        deliveryBackgroundTask = .invalid
    }

    func didEnterBackground() {
        // Give the already-durable room outbox and host wake time to reach
        // the edge when the user leaves immediately after tapping Send.
        endDeliveryBackgroundTask()
        if client != nil, !isDemo,
           Date().timeIntervalSince(lastDeliveryActivity) < 120 || rows.values.contains(where: { $0.sendState == .sending || $0.sendState == .queued }) {
            deliveryBackgroundTask = UIApplication.shared.beginBackgroundTask(withName: "Finish message delivery") { [weak self] in
                self?.endDeliveryBackgroundTask()
            }
            let deadline = DispatchWorkItem { [weak self] in self?.endDeliveryBackgroundTask() }
            deliveryBackgroundDeadline = deadline
            DispatchQueue.main.asyncAfter(deadline: .now() + 25, execute: deadline)
        }
        client?.onBackground()
    }
    func willEnterForeground() {
        endDeliveryBackgroundTask()
        client?.onForeground()
        refreshWorkspace()
        WallpaperSync.refresh(self)
    }

    /// Pull to refresh: redial the registry and rooms and re-probe health (the
    /// same resync as returning to the foreground), then report back once the
    /// workspace has updated — at least `minimum` so the spinner doesn't
    /// flicker, at most `maximum` if nothing changes.
    func refresh(minimum: TimeInterval = 0.6, maximum: TimeInterval = 3, completion: @escaping () -> Void) {
        let started = Date()
        var finished = false
        var token: AnyObject?
        let finish = {
            guard !finished else { return }
            finished = true
            token = nil
            let wait = max(0, minimum - Date().timeIntervalSince(started))
            DispatchQueue.main.asyncAfter(deadline: .now() + wait, execute: completion)
        }
        // A reconnecting/offline blip from the redial isn't the resync landing.
        token = observe { [weak self] in
            if let state = self?.connectivity?.state, state == .reconnecting || state == .offline { return }
            finish()
        }
        client?.onForeground()
        refreshWorkspace()
        refreshToday()
        DispatchQueue.main.asyncAfter(deadline: .now() + maximum) {
            finish()
            _ = token
        }
    }

    func refreshToday() {
        guard let client else { return }
        Task { await client.refreshToday() }
    }

    func addTodayTask(_ title: String) async throws {
        guard let client else { return }
        _ = try await client.addTodayTask(title: title)
    }

    // MARK: Observation

    @discardableResult
    func observe(_ handler: @escaping () -> Void) -> AnyObject {
        let id = UUID()
        observers[id] = handler
        return Token { [weak self] in self?.observers[id] = nil }
    }

    func observeNeedsYou(_ handler: @escaping () -> Void) -> AnyObject {
        let id = UUID()
        needsYouObservers[id] = handler
        return Token { [weak self] in self?.needsYouObservers[id] = nil }
    }

    /// Every workspace rebuild (`WorkspaceChanged`), whatever changed.
    func observeWorkspace(_ handler: @escaping () -> Void) -> AnyObject {
        let id = UUID()
        workspaceObservers[id] = handler
        return Token { [weak self] in self?.workspaceObservers[id] = nil }
    }

    func observeSession(_ chatId: String, _ handler: @escaping () -> Void) -> AnyObject {
        let id = UUID()
        sessionObservers[chatId, default: [:]][id] = handler
        return Token { [weak self] in self?.sessionObservers[chatId]?[id] = nil }
    }

    fileprivate final class Token {
        let cancel: () -> Void
        init(cancel: @escaping () -> Void) { self.cancel = cancel }
        deinit { cancel() }
    }

    fileprivate func handle(_ event: ClientEvent) {
        switch event {
        case .workspaceChanged:
            scheduleRefresh()
        case let .sessionChanged(chatId, _):
            sessionObservers[chatId]?.values.forEach { $0() }
        case let .composerChanged(chatId, _):
            sessionObservers[chatId]?.values.forEach { $0() }
            if rows[chatId]?.indicator == .awaitingInput { setNeedsYou(waitingAsks()) }
        case let .connectivityChanged(c):
            connectivity = c
            observers.values.forEach { $0() }
        case let .authRefreshed(tokens):
            Credentials.updateTokens(tokens)
        case .authExpired:
            onSignOut?()
        }
    }

    /// Coalesce bursts of registry frames into one rebuild per runloop turn.
    private func scheduleRefresh() {
        guard !refreshScheduled else { return }
        refreshScheduled = true
        DispatchQueue.main.async { [weak self] in
            self?.refreshScheduled = false
            self?.refreshWorkspace()
        }
    }

    /// Something outside the registry stream changed the workspace (a Cloud
    /// project written here): rebuild now rather than on the next frame.
    func workspaceDidChange() { refreshWorkspace() }

    private func refreshWorkspace() {
        guard let client else { return }
        let ws = client.workspace()
        workspaceRevision = ws.revision
        var all: [String: SessionRow] = [:]
        func vm(_ r: SessionRow) -> SessionRowVM {
            all[r.id] = r
            return Self.vm(r)
        }
        var page = FrontPage()
        let pinned = ws.front.pinned.map(vm)
        if !pinned.isEmpty {
            page.folders.append(FolderRowVM(id: "pinned", name: "Pinned", count: pinned.count, symbol: "pin"))
        }
        page.sectionSessions["pinned"] = pinned
        for s in ws.front.sections {
            let list = s.sessions.map(vm)
            page.folders.append(FolderRowVM(id: s.id, name: s.name, count: list.count, symbol: "folder", collapsed: s.collapsed))
            page.sectionSessions[s.id] = list
        }
        page.sessions = ws.front.recent.map(vm)
        page.groups = ws.front.groups.map { GroupVM(id: "group:" + $0.id, name: $0.name, sessions: $0.sessions.map(vm)) }
        page.settled = ws.front.settled.map(vm)
        page.nested = ws.front.nested.mapValues { $0.map(vm) }
        rawProjects = ws.projects
        // Sessions reachable only through their project still resolve by id.
        for p in ws.projects {
            for r in p.sessions where all[r.id] == nil { all[r.id] = r }
        }
        let archivedVMs = ws.archived.map(vm)
        var counts = LiveCounts()
        var seen = Set<String>()
        for row in page.sessions + page.sectionSessions.values.flatMap({ $0 }) + page.nested.values.flatMap({ $0 }) where seen.insert(row.id).inserted {
            if row.status == .working { counts.working += 1 }
        }
        // A row's own content (its model, say) counts even when the lists
        // don't show it: open sessions read their chips from it.
        let rowsChanged = all.count != rows.count || all.contains { rows[$0.key]?.revision != $0.value.revision }
        rows = all
        let nextNeeds = waitingAsks()
        counts.awaiting = nextNeeds.count
        // Devices coming and going (Settings, host pickers) count as changes.
        let hosts = hostOptions
        let tasksPage = client.tasksPage()
        let todayPage = client.todayPage()
        let changed = rowsChanged || page != frontPage || archivedVMs != archived || counts != live || hosts != lastHosts
            || tasksPage != tasks || nextNeeds != needsYou || todayPage != today
        let needsChanged = nextNeeds != needsYou
        if hosts != lastHosts { refreshToday() }
        lastHosts = hosts
        today = todayPage
        tasks = tasksPage
        live = counts
        if !freshSideChats.isEmpty { sweepFreshSideChats() }
        frontPage = page
        archived = archivedVMs
        needsYou = nextNeeds
        if changed { observers.values.forEach { $0() } }
        if needsChanged { needsYouObservers.values.forEach { $0() } }
        workspaceObservers.values.forEach { $0() }
        sweepIdle(pinsReady: ws.pinsReady)
    }

    /// Activity's auto-archive, at most once a minute: each chat idle longer
    /// than the days set goes to Archived. Never one that's pinned, open now,
    /// asleep, woken, under way or needing you; nothing until the pins are
    /// known (or a pinned chat could look unpinned). A chat brought back
    /// from Archived counts as just moved, so being old doesn't send it
    /// straight back. (As the desktop's sweep: screens/shell/activity.)
    private func sweepIdle(pinsReady: Bool, now: Date = Date()) {
        if let last = lastSweep, now.timeIntervalSince(last) < 60 { return }
        guard pinsReady else { return }
        lastSweep = now
        let active = frontPage.sessions + frontPage.groups.flatMap(\.sessions) + frontPage.sectionSessions.values.flatMap { $0 }
        let archivedNow = Set(archived.map(\.id))
        var back = UserDefaults.standard.dictionary(forKey: ActivityList.Keys.unarchived) as? [String: Double] ?? [:]
        let was = sweptArchived
        sweptArchived = archivedNow
        let here = Set(active.map(\.id))
        var changed = false
        if let was {
            for id in here where was.contains(id) {
                back[id] = now.timeIntervalSince1970
                changed = true
            }
        }
        for id in back.keys where !here.contains(id) {
            back[id] = nil
            changed = true
        }
        if changed { UserDefaults.standard.set(back, forKey: ActivityList.Keys.unarchived) }
        guard was != nil, activityOn, activityArchiveAfter > 0 else { return }
        let cutoff = now.addingTimeInterval(-Double(activityArchiveAfter) * 86_400)
        var seen = Set<String>()
        for vm in active where seen.insert(vm.id).inserted {
            let idleSince = max(vm.lastActivity, back[vm.id].map { Date(timeIntervalSince1970: $0) } ?? .distantPast)
            if ActivityList.archivesWhenIdle(vm, open: openChatIds.contains(vm.id)), idleSince < cutoff {
                attempt("auto-archive") { try client?.archiveSession(chatId: vm.id) }
            }
        }
    }

    private func waitingAsks() -> [NeedsYouAsk] {
        guard let client else { return [] }
        var open = Set<String>()
        let asks = rows.values
            .filter { !$0.archived && $0.indicator == .awaitingInput }
            .sorted { ($0.workingSinceMs ?? $0.lastActivityMs) > ($1.workingSinceMs ?? $1.lastActivityMs) }
            .compactMap { row -> NeedsYouAsk? in
                let input = (try? client.openSession(chatId: row.id))?.composer().openInput
                if let id = input?.requestId {
                    open.insert(id)
                    if answeredAsks.contains(id) { return nil }
                }
                return NeedsYouAsk(chatId: row.id, requestId: input?.requestId, questions: input?.questions ?? [], destructive: input?.destructive ?? false, hostName: row.deviceName ?? "", atMs: row.workingSinceMs ?? row.lastActivityMs)
            }
        answeredAsks.formIntersection(open)
        return asks
    }

    private func setNeedsYou(_ next: [NeedsYouAsk]) {
        guard next != needsYou else { return }
        needsYou = next
        needsYouObservers.values.forEach { $0() }
    }

    static func status(_ i: ChatIndicator) -> SessionRowVM.Status {
        switch i {
        // Waiting is drawn exactly as Working (`SessionRowVM.waiting` tells
        // them apart).
        case .working, .waiting: .working
        case .awaitingInput: .awaiting
        case .errored: .errored
        case .completed: .completed
        case .idle: .idle
        }
    }

    static func vm(_ r: SessionRow) -> SessionRowVM {
        SessionRowVM(
            id: r.id,
            title: r.title,
            projectName: r.project?.name ?? r.deviceName ?? "No project",
            hasProject: r.project != nil,
            // Project-less sessions tone like the desktop's "home" tile.
            colorIndex: Int(r.project?.colorIndex ?? projectColorIndex(spacePath: "home")),
            harness: r.harness,
            marks: r.harnessMarks,
            deviceId: r.deviceId,
            instanceId: r.instanceId,
            branch: r.branch,
            pr: r.pullRequest.map { pr in
                switch pr.state {
                case .open: .open
                case .merged: .merged
                case .closed: .closed
                }
            },
            prNumber: r.pullRequest?.number,
            status: status(r.indicator),
            timeLabel: r.timeLabel,
            backgroundRing: r.backgroundRing,
            background: r.backgroundLabel,
            unseen: r.unseen,
            pinned: r.pinned,
            sendFailed: r.sendState == .failed,
            settled: r.settled,
            expired: r.sidechatExpired,
            waiting: r.indicator == .waiting,
            canStopWaiting: r.waitsOnProcess,
            waitingOn: r.waitingOn.first,
            waitingMore: max(0, r.waitingOn.count - 1),
            sleepUntil: r.sleepUntilMs.map { Date(timeIntervalSince1970: TimeInterval($0) / 1000) },
            wokeAt: r.wokeAtMs.map { Date(timeIntervalSince1970: TimeInterval($0) / 1000) },
            lastActivity: Date(timeIntervalSince1970: TimeInterval(r.lastActivityMs) / 1000)
        )
    }

    func session(_ id: String) -> SessionRowVM? {
        rows[id].map(Self.vm) ?? client?.sessionRow(chatId: id).map(Self.vm)
    }

    func row(_ id: String) -> SessionRow? {
        rows[id] ?? client?.sessionRow(chatId: id)
    }

    var sessionRows: Dictionary<String, SessionRow>.Values { rows.values }

    func interrupt(_ chatId: String) {
        guard let client else { return }
        try? (client.session(chatId: chatId) ?? (try? client.openSession(chatId: chatId)))?.interrupt()
    }

    var edgeAccess: (url: String, org: String, bearer: String)? {
        switch credentials {
        case let .dev(userId, orgId)?: return (Self.edgeURL, orgId, "\(userId)@\(orgId)")
        case .workOs?:
            guard case let .workOs(_, orgId, tokens)? = Credentials.stored() else { return nil }
            return (Self.edgeURL, orgId, tokens.accessToken)
        default: return nil
        }
    }

    func sessions(inFolder id: String) -> [SessionRowVM] {
        id == "archived" ? archived : frontPage.sectionSessions[id] ?? []
    }

    func search(_ query: String) -> [SessionRowVM] {
        let q = query.trimmingCharacters(in: .whitespaces)
        guard let client, !q.isEmpty else { return frontPage.sessions }
        return client.search(query: q, limit: 60).map { Self.vm($0.session) }
    }

    // MARK: Writes

    private func attempt(_ what: String, _ body: () throws -> Void) {
        do { try body() } catch { NSLog("\(what) failed: \(error)") }
    }

    func setPinned(_ id: String, _ pinned: Bool) {
        attempt("pin") { pinned ? try client?.pinSession(chatId: id) : try client?.unpinSession(chatId: id) }
    }

    func archive(_ id: String) {
        attempt("archive") { try client?.archiveSession(chatId: id) }
        let window = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
        Toast.show("Archived", action: "Undo", in: window) { [weak self] in self?.unarchive(id) }
    }
    func unarchive(_ id: String) { attempt("unarchive") { try client?.unarchiveSession(chatId: id) } }

    /// Activity's Sleep: asleep until `until`, on every device.
    func sleep(_ id: String, until: Date) {
        do {
            try client?.sleepSession(chatId: id, untilMs: Int64((until.timeIntervalSince1970 * 1000).rounded()))
        } catch {
            NSLog("sleep failed: \(error)")
            Self.toast("Couldn't put this chat to sleep")
        }
    }

    /// Activity's Wake: awake now.
    func wake(_ id: String) {
        do {
            try client?.sleepSession(chatId: id, untilMs: nil)
        } catch {
            NSLog("wake failed: \(error)")
            Self.toast("Couldn't wake this chat")
        }
    }

    /// Stop waiting on the background process its agent said it waits on
    /// (asked of the chat's host): its turn then reads as finished.
    func stopWaiting(_ id: String) {
        guard let client else { return }
        Task { @MainActor in
            do {
                _ = try await client.stopWaiting(chatId: id)
            } catch {
                NSLog("stop waiting failed: \(error)")
                Self.toast("Couldn't stop waiting")
            }
        }
    }

    private static func toast(_ text: String) {
        let window = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
        Toast.show(text, in: window)
    }
    /// Permanently: the row on every device (a Cloud chat's machine too).
    func delete(_ id: String) { attempt("delete") { try client?.deleteSession(chatId: id) } }
    func move(_ id: String, toSection section: String?) { attempt("assign") { try client?.assignSection(chatId: id, sectionId: section) } }
    func movePin(_ id: String, after: String?, before: String?) {
        attempt("move pin") { try client?.movePin(chatId: id, after: after, before: before) }
    }
    /// Pin between neighbours (`nil` at either end), as a drop into Pinned does.
    func pin(_ id: String, after: String?, before: String?) {
        attempt("pin") { try client?.pinSessionAt(chatId: id, after: after, before: before) }
    }
    /// Move into a section between its members (`nil` at either end).
    func place(_ id: String, inSection section: String, after: String?, before: String?) {
        attempt("assign") { try client?.placeSession(chatId: id, sectionId: section, after: after, before: before) }
    }
    func setSettled(_ id: String, _ settled: Bool) {
        attempt("settle") { try client?.setSessionSettled(chatId: id, settled: settled) }
    }
    func setSectionCollapsed(_ id: String, _ collapsed: Bool) {
        attempt("fold section") { try client?.setSectionCollapsed(sectionId: id, collapsed: collapsed) }
    }
    /// Move Up (-1) / Move Down (+1) among the user's sections.
    func moveSection(_ id: String, by step: Int) {
        let ids = frontPage.folders.map(\.id).filter { $0 != "pinned" }
        guard let at = ids.firstIndex(of: id), ids.indices.contains(at + step) else { return }
        let neighbour = ids[at + step]
        attempt("move section") {
            try client?.moveSection(sectionId: id, after: step > 0 ? neighbour : nil, before: step < 0 ? neighbour : nil)
        }
    }
    func renameSection(_ id: String, _ name: String) { attempt("rename section") { try client?.renameSection(sectionId: id, name: name) } }
    func deleteSection(_ id: String) { attempt("delete section") { try client?.deleteSection(sectionId: id) } }
    func createSection(_ name: String) { attempt("section") { _ = try client?.createSection(name: name) } }
    func rename(_ id: String, _ title: String) { attempt("rename") { try client?.renameSession(chatId: id, title: title) } }
    func markSeen(_ id: String) { attempt("seen") { try client?.markSeen(chatId: id) } }

    // MARK: Sessions

    func sessionSource(_ chatId: String) -> SessionSource? {
        guard let client else { return nil }
        do {
            let handle = try client.openSession(chatId: chatId)
            return CoreSessionSource(app: self, client: client, handle: handle, chatId: chatId)
        } catch {
            NSLog("open session failed: \(error)")
            return nil
        }
    }

    func answer(_ ask: NeedsYouAsk, _ answers: [(questionId: String, labels: [String])]) -> Bool {
        guard let requestId = ask.requestId, let handle = try? client?.openSession(chatId: ask.chatId) else { return false }
        do {
            try handle.respondInput(requestId: requestId, answers: answers.map { UserInputAnswer(questionId: $0.questionId, labels: $0.labels) })
        } catch {
            NSLog("answer failed: \(error)")
            return false
        }
        noteDeliveryActivity()
        answeredAsks.insert(requestId)
        setNeedsYou(waitingAsks())
        return true
    }

    // MARK: Companions (side chats, subagents)

    /// A session's side chats, newest first (the chats its agent delegated
    /// to are its subagents, not side chats).
    func sideChats(of chatId: String) -> [SessionRowVM] {
        (client?.childSessions(parentId: chatId) ?? []).filter { !$0.archived && !$0.delegated }.map(Self.vm)
    }

    /// A session's subagents: those its agent spawned (its open transcript),
    /// then the chats it delegated to.
    func sessionSubagents(_ chatId: String) -> [SubagentRow] {
        guard let client, !chatId.contains("--sub--") else { return [] }
        return (client.session(chatId: chatId) ?? (try? client.openSession(chatId: chatId)))?.subagents() ?? []
    }

    /// Side chats started here that nothing has been sent in yet: closed
    /// unused, they go (the desktop only writes one at its first send).
    /// Kept across launches, so one left open when the app was killed goes
    /// too.
    private(set) var freshSideChats = Set(UserDefaults.standard.stringArray(forKey: "freshSideChats") ?? []) {
        didSet { UserDefaults.standard.set(Array(freshSideChats), forKey: "freshSideChats") }
    }

    func forgetFreshSideChat(_ id: String) {
        freshSideChats.remove(id)
    }

    /// Fresh side chats nobody has open: empty a minute on, they go; one
    /// that got a message (from any device) is just a side chat now.
    private func sweepFreshSideChats() {
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        for id in freshSideChats {
            guard let row = rows[id] ?? client?.sessionRow(chatId: id) else { continue }
            if row.preview != nil {
                freshSideChats.remove(id)
            } else if SessionViewController.live(id) == nil, now - row.createdAtMs > 60_000 {
                freshSideChats.remove(id)
                delete(id)
            }
        }
    }

    /// A fresh side chat under `parentId`; nil when it couldn't be made.
    func createSideChat(parentId: String) -> String? {
        do {
            let id = try client?.createSideChat(parentId: parentId)
            if let id { freshSideChats.insert(id) }
            refreshWorkspace()
            return id
        } catch {
            NSLog("side chat failed: \(error)")
            return nil
        }
    }

    /// Fork `sourceId` into a side chat (its host copies the conversation).
    func forkSideChat(sourceId: String) async throws -> String {
        guard let client else { throw CoreError.Closed }
        let id = try await client.forkSideChat(sourceId: sourceId)
        await MainActor.run { refreshWorkspace() }
        return id
    }

    // MARK: New session

    /// Who's signed in, by name (never the WorkOS user / org ids).
    var accountName: String {
        if isDemo { return "Demo" }
        guard client != nil else { return "Signed out" }
        let p = AccountProfile.load()
        return p.name ?? p.email ?? "Signed in"
    }

    var accountDetail: String {
        if isDemo { return "Offline demo workspace" }
        let p = AccountProfile.load()
        return [p.name != nil ? p.email : nil, p.orgName].compactMap { $0 }.joined(separator: " · ").nonEmpty ?? "Zeron account"
    }

    /// Logins from before profiles were saved: recover the org name (the
    /// user's name comes back at the next sign-in).
    private func backfillProfile() {
        guard case let .workOs(_, orgId, tokens)? = Credentials.stored(), AccountProfile.load().orgName == nil else { return }
        let edge = Self.edgeURL
        Task { @MainActor [weak self] in
            guard let orgs = try? await authListOrgs(edgeUrl: edge, accessToken: tokens.accessToken),
                  let org = orgs.first(where: { $0.organizationId == orgId })
            else { return }
            var p = AccountProfile.load()
            p.orgName = org.name
            p.save()
            self?.observers.values.forEach { $0() }
        }
    }

    @MainActor var projectOptions: [ProjectOption] {
        // A Cloud project runs only on Cloud: hidden when this account isn't
        // offered Cloud (or no longer is).
        rawProjects.filter { !$0.isCloud || isDemo || cloud.available }.map { ProjectOption(id: $0.id, name: $0.name, path: $0.path, device: $0.deviceId, deviceName: $0.deviceName ?? deviceName($0.deviceId), online: $0.deviceOnline, git: $0.gitDetected, groupKey: $0.groupKey, groupName: $0.groupName, colorIndex: Int($0.colorIndex), isCloud: $0.isCloud, githubRepo: $0.githubRepo) }
    }

    var hostOptions: [HostOption] {
        (client?.executionDevices() ?? []).map { HostOption(id: $0.id, name: $0.name, online: $0.online) }
    }

    /// A device's name; never its id.
    func deviceName(_ id: String) -> String {
        client?.devices().first { $0.id == id }?.name ?? "Unknown device"
    }

    func models(for deviceId: String) async -> (harnesses: [HarnessInfo], models: [ModelChoice]) {
        guard let client else { return ([], []) }
        let harnesses = (try? await client.listHarnesses(deviceId: deviceId)) ?? fallbackHarnesses()
        var out: [ModelChoice] = []
        for h in harnesses where h.offered {
            let models = (try? await client.listModels(deviceId: deviceId, harness: h.id)) ?? fallbackModels(harness: h.id)
            out += models.map { ModelChoice(harness: h.id, harnessLabel: h.label, id: $0.id, label: $0.label, efforts: $0.reasoningLevels, detail: $0.description) }
        }
        return (harnesses, out)
    }

    /// A Cloud chat created whose first message didn't go out yet.
    private var unsentCloudChat: (key: String, chatId: String)?

    /// The agents Cloud runs: every built-in one (mirrors
    /// `zeron_proto::CLOUD_HARNESSES`).
    static let cloudHarnesses = [
        "claude-code", "codex", "cursor", "devin", "grok", "hermes", "fx", "pi", "opencode", "antigravity", "muse",
    ]

    /// Cloud's models, as the edge lists them (no computer or Cloud machine
    /// is asked).
    func cloudModels() async -> [ModelChoice] {
        guard let client else { return [] }
        // One request per agent, all at once; the list keeps the agents' order.
        let lists = await withTaskGroup(of: (Int, [ModelChoice]).self) { group in
            for (i, h) in Self.cloudHarnesses.enumerated() {
                group.addTask {
                    let label = HarnessNames.label(h)
                    let models = await client.cloudModels(harness: h).map { ModelChoice(harness: h, harnessLabel: label, id: $0.id, label: $0.label, efforts: $0.reasoningLevels, detail: $0.description) }
                    return (i, models)
                }
            }
            var byIndex: [Int: [ModelChoice]] = [:]
            for await (i, models) in group { byIndex[i] = models }
            return byIndex
        }
        return Self.cloudHarnesses.indices.flatMap { lists[$0] ?? [] }
    }

    func listFolders(deviceId: String, path: String?) async -> FolderListing? {
        try? await client?.listFolders(deviceId: deviceId, path: path)
    }

    @MainActor
    func createProject(deviceId: String, path: String, gitDetected: Bool) async -> String? {
        guard let client else { return nil }
        do {
            let id = try await client.createProject(deviceId: deviceId, path: path, gitDetected: gitDetected)
            refreshWorkspace()
            return id
        } catch {
            NSLog("create project failed: \(error)")
            return nil
        }
    }

    func searchFiles(deviceId: String, spaceId: String, query: String) async -> [FileMatch] {
        guard let client else { return [] }
        return (try? await client.searchFiles(deviceId: deviceId, chatId: nil, spaceId: spaceId, query: query)) ?? []
    }

    func threadMentions(deviceId: String, spaceId: String, query: String) -> [ThreadMention] {
        client?.threadMentions(deviceId: deviceId, spaceId: spaceId, exclude: nil, query: query) ?? []
    }

    func refs(projectId: String) async -> [String] {
        guard let client, let p = rawProjects.first(where: { $0.id == projectId }) else { return [] }
        let refs = (try? await client.listRefs(deviceId: p.deviceId, repoPath: p.path)) ?? []
        return refs.sorted { $0.current && !$1.current }.map(\.name)
    }

    /// A session on its own Cloud machine in `draft.projectId` (a Cloud
    /// project, or any project whose repository Cloud reaches): the edge
    /// mints the machine, then the first message is sent as usual — it
    /// waits in the chat until the machine is up.
    @MainActor
    func createCloudSession(draft: NewSessionDraft, text: String, images: [StagedImage]) async throws -> String {
        guard let client, let spaceId = draft.projectId else { throw CoreError.Closed }
        let config = draft.config
        // A retry after a failed first send reuses that chat (and machine)
        // instead of starting a second one.
        let chatId: String
        // Only while nothing the chat was made with changed (its project,
        // branch, provider, model): otherwise that's a different chat.
        let key = "\(spaceId)|\(draft.branch ?? "")|\(draft.harness)|\(draft.model ?? "")"
        if let unsent = unsentCloudChat, unsent.key == key, client.sessionRow(chatId: unsent.chatId) != nil {
            chatId = unsent.chatId
        } else {
            chatId = try await client.createCloudSession(spaceId: spaceId, config: config, branch: draft.branch, title: nil)
            unsentCloudChat = (key, chatId)
        }
        let handle = try client.openSession(chatId: chatId)
        _ = try handle.send(request: SendRequest(text: text, attachments: images.map(\.outgoing), worktree: nil, busy: .queue))
        unsentCloudChat = nil
        noteDeliveryActivity()
        refreshWorkspace()
        return chatId
    }

    /// Branches of a Cloud project's repository (GitHub's, through Cloud).
    func cloudBranches(repo: String) async -> [String] {
        (try? await client?.githubBranches(repo: repo)) ?? []
    }

    /// The worktree a new session starts in. Only a git project can make one:
    /// the pick outlives a switch to a plain folder (where its chip is hidden)
    /// and the host would refuse the run, so there it's left for the next git
    /// project rather than sent.
    static func worktreeSpec(draft: NewSessionDraft, project: ProjectView?) -> WorktreeSpec? {
        guard draft.worktree, let project, project.gitDetected else { return nil }
        return WorktreeSpec(repoPath: project.path, base: draft.branch ?? "HEAD", spaceId: project.id)
    }

    /// Create the chat, open it, and send the first message.
    func createSession(draft: NewSessionDraft, text: String, images: [StagedImage]) -> String? {
        guard let client, let session = newSession(draft) else { return nil }
        do {
            let worktree = Self.worktreeSpec(draft: draft, project: rawProjects.first { $0.id == draft.projectId })
            var session = session
            session.branch = worktree == nil ? draft.branch : nil
            let chatId = try client.createSession(newSession: session)
            let handle = try client.openSession(chatId: chatId)
            _ = try handle.send(request: SendRequest(text: text, attachments: images.map(\.outgoing), worktree: worktree, busy: .queue))
            noteDeliveryActivity()
            refreshWorkspace()
            return chatId
        } catch {
            NSLog("create session failed: \(error)")
            return nil
        }
    }

    func createChat(draft: NewSessionDraft) -> String? {
        guard let client, let session = newSession(draft) else { return nil }
        do {
            let chatId = try client.createSession(newSession: session)
            _ = try client.openSession(chatId: chatId)
            refreshWorkspace()
            return chatId
        } catch {
            NSLog("create chat failed: \(error)")
            return nil
        }
    }

    private func newSession(_ draft: NewSessionDraft) -> NewSession? {
        let target: SessionTarget
        if let p = draft.projectId {
            target = .project(spaceId: p)
        } else if let h = draft.hostId {
            target = .projectless(deviceId: h)
        } else {
            return nil
        }
        return NewSession(target: target, config: draft.config, branch: draft.worktree ? nil : draft.branch, cwd: nil, title: nil)
    }
}

extension NewSessionDraft {
    var config: ChatConfig {
        ChatConfig(harness: harness, model: model, reasoning: effort, modelOptions: modelOptions ?? [:], sandbox: .workspaceWrite, profileId: profileId, access: permission.flatMap(Self.access), instructions: instructions ?? "", disabledTools: disabledTools ?? [], plan: plan)
    }

    mutating func adopt(_ config: ChatConfig) {
        harness = config.harness
        model = config.model
        effort = config.reasoning
        modelOptions = config.modelOptions
        permission = config.access.map(Self.wire)
        plan = config.plan ?? plan
        profileId = config.profileId
        instructions = config.instructions
        disabledTools = config.disabledTools
    }

    mutating func setAccess(_ mode: AccessMode) {
        permission = Self.wire(mode)
    }

    private static func wire(_ mode: AccessMode) -> String {
        switch mode {
        case .supervised: "supervised"
        case .autoAcceptEdits: "auto-accept-edits"
        case .fullAccess: "full-access"
        }
    }

    /// Drafts saved before access modes hold ask, auto or full.
    private static func access(_ wire: String) -> AccessMode? {
        switch wire {
        case "supervised", "ask": .supervised
        case "auto-accept-edits", "auto": .autoAcceptEdits
        case "full-access", "full": .fullAccess
        default: nil
        }
    }
}

extension StagedImage {
    var outgoing: OutgoingAttachment { OutgoingAttachment(name: name, mimeType: mimeType, data: data) }
}

/// Core events arrive on Rust runtime threads; hop to main.
private final class ListenerBridge: ClientListener, @unchecked Sendable {
    weak var app: AppModel?

    init(app: AppModel) { self.app = app }

    func onEvent(event: ClientEvent) {
        DispatchQueue.main.async { [weak self] in self?.app?.handle(event) }
    }
}

// MARK: - Credential persistence (Keychain)

extension Credentials {
    var isDemo: Bool {
        if case .demo = self { return true }
        return false
    }

    private static let service = "sh.zeron.ios"
    private static let account = "credentials"

    static func stored() -> Credentials? {
        guard let data = Keychain.load(service: service, account: account),
              let dict = try? JSONSerialization.jsonObject(with: data) as? [String: String]
        else { return nil }
        switch dict["kind"] {
        case "workos":
            guard let u = dict["userId"], let o = dict["orgId"], let a = dict["access"], let r = dict["refresh"] else { return nil }
            return .workOs(userId: u, orgId: o, tokens: AuthTokens(accessToken: a, refreshToken: r))
        case "dev":
            guard let u = dict["userId"], let o = dict["orgId"] else { return nil }
            return .dev(userId: u, orgId: o)
        default:
            return nil
        }
    }

    static func store(_ c: Credentials) {
        var dict: [String: String] = [:]
        switch c {
        case let .workOs(userId, orgId, tokens):
            dict = ["kind": "workos", "userId": userId, "orgId": orgId, "access": tokens.accessToken, "refresh": tokens.refreshToken]
        case let .dev(userId, orgId):
            dict = ["kind": "dev", "userId": userId, "orgId": orgId]
        case .demo:
            return
        }
        if let data = try? JSONSerialization.data(withJSONObject: dict) {
            Keychain.save(data, service: service, account: account)
        }
    }

    static func updateTokens(_ tokens: AuthTokens) {
        guard case let .workOs(userId, orgId, _) = stored() else { return }
        store(.workOs(userId: userId, orgId: orgId, tokens: tokens))
    }

    static func clearStored() {
        Keychain.delete(service: service, account: account)
    }
}

enum Keychain {
    static func save(_ data: Data, service: String, account: String) {
        delete(service: service, account: account)
        let q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlock,
        ]
        SecItemAdd(q as CFDictionary, nil)
    }

    static func load(service: String, account: String) -> Data? {
        let q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var out: AnyObject?
        return SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess ? out as? Data : nil
    }

    static func delete(service: String, account: String) {
        let q: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        SecItemDelete(q as CFDictionary)
    }
}

/// Display identity of the signed-in account (Keychain, next to the
/// credentials): the client itself only knows ids.
struct AccountProfile: Codable {
    var name: String?
    var email: String?
    var orgName: String?

    private static let service = "sh.zeron.ios"
    private static let account = "profile"

    static func load() -> AccountProfile {
        Keychain.load(service: service, account: account).flatMap { try? JSONDecoder().decode(AccountProfile.self, from: $0) } ?? AccountProfile()
    }

    func save() {
        if let data = try? JSONEncoder().encode(self) { Keychain.save(data, service: Self.service, account: Self.account) }
    }

    static func clear() {
        Keychain.delete(service: service, account: account)
    }
}

extension String {
    var nonEmpty: String? { isEmpty ? nil : self }
}
