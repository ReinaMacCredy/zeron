import ActivityKit
import Foundation
import UIKit

@MainActor
final class SessionActivityController {
    typealias State = SessionActivityAttributes.ContentState

    private let app: AppModel
    private var tokens: [AnyObject] = []
    private var activity: Activity<SessionActivityAttributes>?
    private var sent: State?
    private var heard: Double?
    private var tokenTask: Task<Void, Never>?
    private var pulse: Task<Void, Never>?
    private var finished: [String: (at: Date, row: SessionActivityRow)] = [:]
    private var lastLive: [String: SessionActivityRow] = [:]
    /// Read from a card this process did not draw: when they ended is not known to the second.
    private var inherited: Set<String> = []
    private var pending: Task<Void, Never>?
    private var sentAt = Date.distantPast
    private var next: State?
    private var asking: Set<String> = []
    private var working = false

    private static let interval: TimeInterval = 1
    private static let settle: TimeInterval = 1.5
    private static let maxAge: TimeInterval = 7.5 * 60 * 60
    private static let startsKey = "sessionActivityStarts"
    /// How long a card without pushes may still run its clock after Zeron left the screen.
    private static let grace: TimeInterval = 60

    init(app: AppModel) {
        self.app = app
    }

    private var inBackground: Bool { UIApplication.shared.applicationState == .background }

    func attach() {
        guard tokens.isEmpty else { return }
        let wanted = LiveActivityPrefs.current.attributes
        for old in Activity<SessionActivityAttributes>.activities where old.activityState == .active || old.activityState == .stale {
            if activity == nil, old.attributes == wanted {
                activity = old
                adopt(old)
            } else {
                Task { await old.end(nil, dismissalPolicy: .immediate) }
            }
        }
        tokens = [app.observe { [weak self] in self?.sync() }, app.observeNeedsYou { [weak self] in self?.sync() }]
        on(LiveActivityPrefs.didChange) { $0.restart() }
        on(LiveActivityPush.didChange) { if $0.inBackground { $0.push() } }
        on(UIApplication.didEnterBackgroundNotification) { $0.leave() }
        // Not willEnterForeground: the app still counts as in the background there, where no activity can start.
        on(UIApplication.didBecomeActiveNotification) { $0.come() }
        sync()
    }

    private func on(_ name: Notification.Name, _ body: @escaping @MainActor (SessionActivityController) -> Void) {
        tokens.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self.map(body) }
        })
    }

    private func adopt(_ old: Activity<SessionActivityAttributes>) {
        let state = old.content.state
        heard = state.asOf
        for row in state.rows {
            if row.state == .working || row.state == .asking {
                lastLive[row.id] = row
                inherited.insert(row.id)
            } else {
                finished[row.id] = (Date(), row)
            }
        }
        watchToken(old)
    }

    private func sync() {
        guard !working else { return }
        let state = state(LiveActivityPrefs.current)
        let asks = Set(state?.rows.filter { $0.state == .asking }.map(\.id) ?? [])
        let fresh = asks.subtracting(asking)
        asking = asks
        guard state != next || activity != nil && state != sent else { return }
        next = state
        pending?.cancel()
        let live = state?.isLive ?? false
        // Right after a launch the rows are last time's until the edge answered, and must not end the card.
        let ending = !live && activity != nil
        let urgent = !fresh.isEmpty || live && activity == nil
        let delay = ending ? Self.settle : urgent ? 0 : Self.interval - Date().timeIntervalSince(sentAt)
        pending = Task { [weak self] in
            if delay > 0 { try? await Task.sleep(for: .seconds(delay)) }
            guard !Task.isCancelled, let self else { return }
            if ending, app.isSignedIn, !hears {
                next = sent
                return
            }
            push(alerting: fresh)
        }
    }

    // MARK: Content

    private func state(_ prefs: LiveActivityPrefs) -> State? {
        guard prefs.enabled else { return nil }
        let rows = rows(prefs)
        guard !rows.isEmpty else { return nil }
        func count(_ state: SessionActivityState) -> Int { rows.filter { $0.state == state }.count }
        return State(
            rows: rows.prefix(5).enumerated().map { ix, row in ix == 0 ? row : Self.folded(row) },
            running: count(.working),
            asking: count(.asking),
            failed: count(.failed),
            done: count(.done)
        )
    }

    /// A row in the fold is a mark and a count, and the whole card has 4 KB.
    private static func folded(_ row: SessionActivityRow) -> SessionActivityRow {
        SessionActivityRow(id: row.id, title: "", project: "", state: row.state, since: row.since, agent: row.agent)
    }

    private func rows(_ prefs: LiveActivityPrefs) -> [SessionActivityRow] {
        guard app.isSignedIn else {
            lastLive = [:]
            finished = [:]
            return []
        }
        let now = Date()
        let asks = Dictionary(app.needsYou.map { ($0.chatId, $0) }, uniquingKeysWith: { a, _ in a })
        var live: [String: SessionActivityRow] = [:]
        for kept in app.list.rows.values where !kept.row.archived && kept.row.parentChatId == nil {
            let r = kept.row
            if prefs.which == .pinned, !r.pinned { continue }
            switch r.indicator {
            case .working, .waiting:
                live[r.id] = Self.row(r, .working)
            case .awaitingInput:
                // An ask that is gone from the list was answered here; the host has not picked it up yet.
                guard let ask = asks[r.id] else {
                    live[r.id] = Self.row(r, .working)
                    continue
                }
                var row = Self.row(r, .asking)
                let before = lastLive[r.id]
                row.since = before?.state == .asking ? before?.since : before != nil ? now.timeIntervalSince1970 : Double(r.lastActivityMs) / 1000
                row.ask = Self.ask(ask)
                live[r.id] = row
            default: continue
            }
        }
        for (id, last) in lastLive where live[id] == nil {
            guard let r = app.row(id) else { continue }
            var row = Self.row(r, r.indicator == .errored ? .failed : .done)
            let ended = inherited.contains(id) ? Double(r.lastActivityMs) / 1000 : now.timeIntervalSince1970
            row.took = (last.state == .working ? last.since : nil).flatMap { ended > $0 ? ended - $0 : nil }
            finished[id] = (now, row)
        }
        inherited.formIntersection(live.keys)
        for id in live.keys { finished[id] = nil }
        finished = finished.filter { now.timeIntervalSince($0.value.at) < max(prefs.endAfter.seconds, 1) }
        lastLive = live
        // A row adopted from the fold of an older card came without its title.
        let ended = finished.values.compactMap { old -> SessionActivityRow? in
            guard old.row.title.isEmpty else { return old.row }
            return app.row(old.row.id).map { Self.row($0, old.row.state) }
        }
        let all = Array(live.values) + ended
        return all
            .filter { prefs.which != .asking || $0.state == .asking }
            .sorted { ($0.state.rank, $0.since ?? 0, $0.id) < ($1.state.rank, $1.since ?? 0, $1.id) }
    }

    static func row(_ r: SessionRow, _ state: SessionActivityState) -> SessionActivityRow {
        SessionActivityRow(
            id: r.id,
            title: clip(r.title, 80),
            project: clip(r.project?.name ?? r.deviceName ?? "", 40),
            branch: r.branch.map { clip($0, 40) },
            state: state,
            since: state == .working ? r.workingSinceMs.map { Double($0) / 1000 } : nil,
            step: state == .working ? step(r.preview).flatMap { $0 == r.title ? nil : $0 } : nil,
            agent: r.harness
        )
    }

    static func step(_ preview: String?) -> String? {
        let line = preview?.split(whereSeparator: \.isNewline).lazy.map { $0.trimmingCharacters(in: .whitespaces) }.first { !$0.isEmpty }
        return line.map { clip($0, 80) }
    }

    static func ask(_ ask: NeedsYouAsk) -> SessionActivityAsk? {
        guard let q = ask.questions.first else { return nil }
        let command = ask.approval == nil ? nil : command(q.question)
        let text = (command ?? q.question).split(whereSeparator: \.isWhitespace).joined(separator: " ")
        var options: [SessionActivityAsk.Option] = []
        // The app never takes a quick answer for a push, a delete or an edit, so the card does not either.
        if ask.questions.count == 1, ask.requestId != nil, !ask.destructive, !q.multiSelect, !q.secret, !q.multiline {
            if let approval = ask.approval {
                options = [(approval.deny, "Deny"), (approval.allow, "Allow")].compactMap { ix, title in
                    q.options.indices.contains(Int(ix)) ? .init(label: q.options[Int(ix)], title: title) : nil
                }
            } else {
                options = q.options.map { .init(label: $0, title: $0.replacingOccurrences(of: " (Recommended)", with: "")) }
            }
        }
        let room = [1: 40, 2: 20, 3: 12][options.count] ?? 0
        var out = SessionActivityAsk(requestId: ask.requestId, questionId: q.id, text: clip(text, 120), approval: ask.approval != nil, command: command != nil, options: options)
        // Never an answer to words the card cannot show in full.
        if text.count > 120 || lines(out) > 2 || options.contains(where: { $0.title.count > room }) || Set(options.map(\.label)).count != options.count {
            out.options = []
        }
        return out
    }

    private static func lines(_ ask: SessionActivityAsk) -> Int {
        let font = Fonts.ui(ask.command ? .monoMedium : .sansMedium, ask.command ? 12.5 : 13.5)
        let screen = UIScreen.main.bounds
        // The island is the narrower of the two, 58.5 pt less than the screen, and the rest is room for error.
        let width = (UIDevice.current.userInterfaceIdiom == .pad ? 375 : min(screen.width, screen.height)) - 64
        let box = (ask.shown as NSString).boundingRect(with: CGSize(width: width, height: .greatestFiniteMagnitude), options: .usesLineFragmentOrigin, attributes: [.font: font], context: nil)
        return Int((box.height / font.lineHeight).rounded())
    }

    private static func command(_ question: String) -> String? {
        guard let start = question.range(of: "wants to run `"),
              let end = question.range(of: "`. Allow it?", options: .backwards), start.upperBound < end.lowerBound else { return nil }
        return String(question[start.upperBound..<end.lowerBound])
    }

    private static func clip(_ text: String, _ limit: Int) -> String {
        text.count > limit ? text.prefix(limit - 1) + "…" : text
    }

    // MARK: The activity

    private var hears: Bool { app.client?.connectivity().state == .connected }

    private var staleDate: Date? {
        inBackground && LiveActivityPush.accepted != activity?.id ? Date().addingTimeInterval(Self.grace) : nil
    }

    private func content(_ state: State) -> ActivityContent<State> {
        if hears { heard = Date().timeIntervalSince1970 }
        var state = state
        state.asOf = heard
        return ActivityContent(state: state, staleDate: staleDate)
    }

    private func push(alerting: Set<String> = []) {
        sentAt = Date()
        let prefs = LiveActivityPrefs.current
        guard let state = next, state.isLive else {
            return end(final: next ?? sent, prefs: prefs)
        }
        guard ActivityAuthorizationInfo().areActivitiesEnabled else { return }
        guard let activity else {
            if !inBackground { start(state, prefs: prefs) }
            return
        }
        sent = state
        let content = content(state)
        let alert = prefs.alertAsk ? state.rows.first { $0.state == .asking && alerting.contains($0.id) } : nil
        let title = alert.map { $0.title.isEmpty ? app.row($0.id)?.title ?? "Session" : $0.title }
        hold {
            if let title {
                await activity.update(content, alertConfiguration: AlertConfiguration(title: "Needs you", body: "\(title)", sound: .default))
            } else {
                await activity.update(content)
            }
        }
    }

    /// Keeps the process awake until the update left it.
    private func hold(_ body: @escaping () async -> Void) {
        let id = UIApplication.shared.beginBackgroundTask(withName: "Live Activity")
        Task {
            await body()
            UIApplication.shared.endBackgroundTask(id)
        }
    }

    private func start(_ state: State, prefs: LiveActivityPrefs) {
        for old in Activity<SessionActivityAttributes>.activities {
            Task { await old.end(nil, dismissalPolicy: .immediate) }
        }
        let content = content(state)
        let started = (try? Activity.request(attributes: prefs.attributes, content: content, pushType: .token))
            ?? (try? Activity.request(attributes: prefs.attributes, content: content, pushType: nil))
        guard let started else { return }
        activity = started
        sent = state
        UserDefaults.standard.set([started.id: Date().timeIntervalSince1970], forKey: Self.startsKey)
        watchToken(started)
    }

    private func end(final: State?, prefs: LiveActivityPrefs, immediate: Bool = false) {
        guard let activity else { return }
        self.activity = nil
        sent = nil
        tokenTask?.cancel()
        LiveActivityPush.accepted = nil
        EdgeLiveActivity.unregister(app: app, activityId: activity.id)
        let seconds = prefs.endAfter.seconds
        let policy: ActivityUIDismissalPolicy = immediate || seconds == 0 ? .immediate : .after(Date().addingTimeInterval(seconds))
        let last = final.map { ActivityContent(state: Self.finished($0), staleDate: nil) }
        hold { await activity.end(last, dismissalPolicy: policy) }
    }

    private static func finished(_ state: State) -> State {
        var state = state
        state.rows = state.rows.map { row in
            guard row.state == .working || row.state == .asking else { return row }
            return SessionActivityRow(id: row.id, title: row.title, project: row.project, branch: row.branch, state: .done, agent: row.agent)
        }
        state.done = (state.done ?? 0) + state.running + state.asking
        state.running = 0
        state.asking = 0
        state.busy = nil
        state.quiet = nil
        return state
    }

    private func restart() {
        end(final: nil, prefs: LiveActivityPrefs.current, immediate: true)
        next = nil
        sync()
    }

    private func come() {
        pulse?.cancel()
        let starts = UserDefaults.standard.dictionary(forKey: Self.startsKey) as? [String: Double] ?? [:]
        let now = Date().timeIntervalSince1970
        if let activity, now - (starts[activity.id] ?? now) > Self.maxAge {
            end(final: nil, prefs: LiveActivityPrefs.current, immediate: true)
        }
        push()
    }

    private func leave() {
        push()
        pulse?.cancel()
        // A call keeps the process running behind the Lock Screen, so the card is still fed.
        pulse = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(Self.grace / 2))
                guard !Task.isCancelled, let self else { return }
                if app.voice.live, hears, !working { push() }
            }
        }
    }

    // MARK: Buttons

    /// Runs a button of the card, also in a process iOS started for it, with no scene.
    func perform(_ action: SessionActivityAction) async {
        attach()
        guard !working, let activity else { return }
        working = true
        pending?.cancel()
        let background = UIApplication.shared.beginBackgroundTask(withName: "Live Activity button")
        defer { UIApplication.shared.endBackgroundTask(background) }
        var shown = activity.content.state
        shown.busy = action.busy
        shown.quiet = nil
        await activity.update(ActivityContent(state: shown, staleDate: Date().addingTimeInterval(Self.grace)))
        let asleep = inBackground
        if asleep { app.wakeForButton() }
        let done = await listens() ? await run(action) : false
        working = false
        if done {
            next = state(LiveActivityPrefs.current)
            asking = Set(next?.rows.filter { $0.state == .asking }.map(\.id) ?? [])
            push()
        } else {
            shown.busy = nil
            shown.quiet = true
            await activity.update(ActivityContent(state: shown, staleDate: nil))
        }
        if asleep, inBackground { app.restAfterButton() }
    }

    /// False when nothing came back: the card must not look as if the button had worked.
    private func run(_ action: SessionActivityAction) async -> Bool {
        switch action {
        case .check:
            return true
        case let .stop(chatId):
            guard isWorking(chatId) else { return true }
            app.interrupt(chatId)
            return await wait(10) { !self.isWorking(chatId) }
        case let .answer(chatId, requestId, questionId, label):
            func open() -> Bool { app.needsYou.contains { $0.chatId == chatId && $0.requestId == requestId } }
            // The question comes from the chat's own document, which opens after the session list.
            await wait(5) { open() || self.app.row(chatId)?.indicator != .awaitingInput }
            guard open() else { return app.row(chatId)?.indicator != .awaitingInput }
            guard app.answer(chatId: chatId, requestId: requestId, [(questionId, [label])]) else { return false }
            return await wait(10) { self.app.row(chatId)?.indicator != .awaitingInput }
        }
    }

    private func isWorking(_ chatId: String) -> Bool {
        let indicator = app.row(chatId)?.indicator
        return indicator == .working || indicator == .waiting
    }

    /// True once the edge answered and its rows had a moment to land.
    private func listens() async -> Bool {
        try? await Task.sleep(for: .seconds(0.4))
        guard await wait(10, { self.hears }) else { return false }
        try? await Task.sleep(for: .seconds(0.8))
        app.workspaceDidChange()
        return hears
    }

    @discardableResult
    private func wait(_ seconds: TimeInterval, _ done: () -> Bool) async -> Bool {
        let end = Date().addingTimeInterval(seconds)
        while !done() {
            guard Date() < end else { return false }
            try? await Task.sleep(for: .seconds(0.15))
        }
        return true
    }

    private func watchToken(_ activity: Activity<SessionActivityAttributes>) {
        tokenTask?.cancel()
        let prefs = LiveActivityPrefs.current
        let pinned = prefs.which == .pinned ? app.sessionRows.filter(\.pinned).map(\.id) : []
        tokenTask = Task { [weak self] in
            for await data in activity.pushTokenUpdates {
                guard let self else { return }
                let token = data.map { String(format: "%02x", $0) }.joined()
                EdgeLiveActivity.register(app: self.app, activityId: activity.id, token: token, prefs: prefs, pinned: pinned)
            }
        }
    }
}

private extension SessionActivityAttributes.ContentState {
    var isLive: Bool { running + asking > 0 }
}

private extension SessionActivityState {
    var rank: Int {
        switch self {
        case .asking: 0
        case .failed: 1
        case .working: 2
        case .done: 3
        }
    }
}

@MainActor
enum EdgeLiveActivity {
    static func register(app: AppModel, activityId: String, token: String, prefs: LiveActivityPrefs, pinned: [String]) {
        let body: [String: Any] = [
            "id": activityId,
            "token": token,
            "environment": PushNotifications.apnsEnvironment,
            "which": prefs.which.rawValue,
            "alert": prefs.alertAsk,
            "endAfter": Int(prefs.endAfter.seconds),
            "pinned": pinned,
        ]
        send(app: app, method: "POST", activityId: activityId, body: body) { LiveActivityPush.accepted = activityId }
    }

    static func unregister(app: AppModel, activityId: String) {
        send(app: app, method: "DELETE", activityId: activityId, body: nil) {}
    }

    private static func send(app: AppModel, method: String, activityId: String, body: [String: Any]?, accepted: @escaping @MainActor () -> Void) {
        guard !app.isDemo, let edge = app.edgeAccess,
              var components = URLComponents(string: edge.url) else { return }
        components.path = (components.path.hasSuffix("/") ? String(components.path.dropLast()) : components.path) + "/registry/\(edge.org)/live-activity"
        components.queryItems = [URLQueryItem(name: "device", value: AppModel.deviceId), URLQueryItem(name: "id", value: activityId)]
        guard let url = components.url else { return }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.setValue("Bearer \(edge.bearer)", forHTTPHeaderField: "Authorization")
        if let body {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = try? JSONSerialization.data(withJSONObject: body)
        }
        Task.detached {
            do {
                let (_, response) = try await URLSession.shared.data(for: request)
                if let http = response as? HTTPURLResponse, http.statusCode >= 300 {
                    NSLog("live activity target \(method) failed: \(http.statusCode)")
                    return
                }
                await accepted()
            } catch {
                NSLog("live activity target \(method) failed: \(error)")
            }
        }
    }
}
