import UIKit

struct SessionChrome: Equatable {
    enum Banner: Equatable {
        case none
        case working(since: Date?, word: String)
        case sending(progress: Double?)
        case offline
        case reconnecting(in: Int)
        case notDelivered
        case failed(String)
        case editing
        case limit(String)
        case notice(String)
        case offer(title: String, body: String)
    }

    struct Question: Equatable {
        let id: String
        let header: String
        let text: String
        var command: String? = nil
        let options: [String]
        let multiSelect: Bool
        var prefill: String? = nil
        var multiline: Bool = false
        var secret: Bool = false
        var secretNote: String? = nil
    }

    /// What the agent waits on, by request: the same question asked again is another request.
    struct Ask: Equatable {
        let id: String
        let questions: [Question]
        var approval: ApprovalOptions? = nil
    }

    var uploadProgress: Double?

    struct QueuedItem: Equatable {
        let id: String
        let text: String
        let thumbnail: UIImage?
        let gate: String?
        var from: String? = nil
        /// What the row's arrow does; nil while it cannot deliver.
        var action: QueuePrimaryAction? = nil
        /// An image attachment's reference, loaded as the row's thumbnail.
        var image: String? = nil
    }

    var title = ""
    var subtitle = ""
    var hostName: String?
    var running = false
    var resumable = false
    var canSteer = false
    var placeholder = "Message"
    var controls = ComposerControls()
    var banner: Banner = .none
    var ask: Ask?
    var queue: [QueuedItem] = []
    var error: String?
    var limitPill: LimitPill?
    var prediction: String?
    var move: MoveBanner?
    var moveChatId: String?
    var closed = false

    struct Comments: Equatable {
        let title: String
        let clear: String
        let items: [StagedCommentChip]
    }

    var comments: Comments?

    struct Background: Equatable {
        var agents = 0
        var working = 0
        var shells = 0
        var review = false

        init() {}

        init(roster: BackgroundRosterView, review chip: ReviewChipView?) {
            let own = roster.agents.filter { !$0.delegated }
            agents = own.count
            working = own.filter { $0.state == .working }.count
            shells = roster.shells.count
            review = chip.map { $0.busy || $0.action == .openFindings } ?? false
        }
    }

    var background = Background()
    /// The agent's pages in this chat and what was sent on each (`PagePicks`).
    var pickPages: [PickPage] = []
    /// What to say in place of an empty transcript, if anything.
    var emptyNotice: EmptyNotice?

    enum EmptyNotice: Equatable {
        case syncing
        case reconnecting
        case offline
        case hostAway
        case missing

        var text: String {
            switch self {
            case .syncing: "Syncing…"
            case .reconnecting: "Reconnecting…"
            case .offline: "Offline — this chat loads when you're back online"
            case .hostAway: "This chat lives on another device — it loads when that device is back online"
            case .missing: "Can't open this session: it was deleted or isn't in your workspace"
            }
        }

        var isWorking: Bool { self == .syncing || self == .reconnecting }
    }

    static func == (a: SessionChrome, b: SessionChrome) -> Bool {
        a.title == b.title && a.subtitle == b.subtitle && a.hostName == b.hostName && a.running == b.running && a.canSteer == b.canSteer
            && a.placeholder == b.placeholder && a.controls == b.controls && a.banner == b.banner
            && a.ask == b.ask && a.queue == b.queue && a.error == b.error && a.limitPill == b.limitPill && a.prediction == b.prediction
            && a.comments == b.comments && a.background == b.background && a.emptyNotice == b.emptyNotice
            && a.move == b.move && a.moveChatId == b.moveChatId && a.closed == b.closed && a.pickPages == b.pickPages
    }
}

protocol SessionSource: AnyObject {
    var chrome: SessionChrome { get }
    var onChange: (() -> Void)? { get set }
    var onPresent: ((UIViewController) -> Void)? { get set }
    /// Bind the Rust layout engine to this session's transcript.
    func attach(_ engine: TranscriptView)
    func detach()
    func reattach()
    @discardableResult
    func send(text: String, images: [StagedImage], mode: DeliveryMode) -> Bool
    /// Only these words: what the person has staged for their own message stays.
    func sendAlone(text: String, mode: DeliveryMode) -> Bool
    /// The person's message to another chat, written in this one.
    func send(text: String, images: [StagedImage], to chat: String, mode: DeliveryMode) -> Bool
    func stop()
    /// False when it could not be sent; the question stays open.
    func answer(requestId: String, answers: [(questionId: String, labels: [String])]) -> Bool
    func answerConsent(requestId: String, questionId: String, answer: String)
    func controlRun(_ turn: String) -> ControlRun?
    func controlPicture(_ turn: String, _ seq: UInt32) async -> UIImage?
    func stopControl() async throws
    func terminals() async throws -> [AgentTerminalTab]
    func terminal(_ id: String, dark: Bool) async throws -> AgentTerminalScreen
    func projectActions() async throws -> ProjectActions?
    func runProjectAction(_ id: String) async throws -> String
    func queueAction(_ id: String, _ action: QueueAction)
    /// The queue error was shown; a repeat of it shows again.
    func clearQueueError()
    func retryDelivery()
    /// Sends the host took that never came to the chat.
    var lostSends: [PendingSend] { get }
    func files(of send: PendingSend) async throws -> [StagedImage]
    /// Whether it was still lost: one that came to the chat meanwhile stays there.
    func takeBack(_ send: PendingSend) -> Bool
    func discardPending()
    func beginEdit(_ id: String) async -> String?
    func finishEdit(text: String?) async
    func modelCardController() -> ComposerCard?
    func accessMenu() -> UIMenu?
    /// Where this chat's provider signs in (an error card's "Log in").
    func signInTarget() -> AgentAccountsViewController.Target?
    func contextCardController() -> ComposerCard?
    func pullRequestMenu() -> UIMenuElement?
    @MainActor
    func loadImage(_ reference: String, into view: UIImageView)
    @MainActor
    func openImage(_ reference: String) -> FileLoad?
    func attachmentText(_ reference: String) async -> String?
    @MainActor
    func chatFile(_ path: String) -> FileLoad?
    /// Workspace files for `@` mentions.
    func searchFiles(_ query: String) async -> [FileMatch]
    func branchBlocked(rewind: Bool) async -> String?
    func fork(from entryId: String) async throws -> String
    func rewind(to entryId: String) async throws -> String
    func skillFile(name: String, path: String?) async throws -> SkillFile
    func chatUsage() async -> UsageMeter?
    func limitCard(chatId: String) -> LimitCard?
    func resolveLimit(chatId: String, choice: String) async throws
    func setLimitResume(chatId: String, auto: Bool) async throws
    func htmlPage(deviceId: String, path: String) -> FileLoad?
    func threadMentions(_ query: String) -> [ThreadMention]
    @MainActor
    func invocationCatalog(skill: Bool) async -> InvocationCatalog?
    var compactBlocked: String? { get }
    func compact(focus: String?)
    func keepFullHistory()
    func handoffMenu(open: @escaping (String) -> Void) -> UIMenuElement?
    func reviewAction() -> UIAction?
    func chatChanges() async -> ChatChangesView?
    func openChanges(from host: UIViewController, title: String)
    func removeStagedComment(_ id: String)
    func clearStagedComments()
    var runsClaudeCode: Bool { get }
    func claudeConfigPanel() -> ClaudeConfigPanel?
    func applyChip(_ write: ChipWrite)
    func usagePage() -> UIViewController?
    var skillNames: [String] { get }
    func runClaudeCard(_ text: String)
    func retryClaudeCard(messageId: String, command: String)
    func claudeSettingsFile() async throws -> SkillFile
    func exportMarkdown() -> ChatExport?
    func closePickPage(_ title: String)
}

extension SessionSource {
    var runsClaudeCode: Bool { false }
    func claudeConfigPanel() -> ClaudeConfigPanel? { nil }
    func applyChip(_ write: ChipWrite) {}
    func usagePage() -> UIViewController? { nil }
    var skillNames: [String] { [] }
    func runClaudeCard(_ text: String) {}
    func retryClaudeCard(messageId: String, command: String) {}
    func claudeSettingsFile() async throws -> SkillFile { throw CancellationError() }
    func exportMarkdown() -> ChatExport? { nil }
    func closePickPage(_ title: String) {}
    func clearQueueError() {}
    func accessMenu() -> UIMenu? { nil }
    func contextCardController() -> ComposerCard? { nil }
    func pullRequestMenu() -> UIMenuElement? { nil }
    @MainActor
    func invocationCatalog(skill: Bool) async -> InvocationCatalog? { nil }
    var compactBlocked: String? { nil }
    func compact(focus: String?) {}
    func keepFullHistory() {}
    func handoffMenu(open: @escaping (String) -> Void) -> UIMenuElement? { nil }
    func reviewAction() -> UIAction? { nil }
    func chatChanges() async -> ChatChangesView? { nil }
    func openChanges(from host: UIViewController, title: String) {}
    func removeStagedComment(_ id: String) {}
    func clearStagedComments() {}
}

extension SessionChrome.Question {
    init(_ q: UserInputQuestion) {
        self.init(id: q.id, header: q.header, text: q.question, command: q.command, options: q.options, multiSelect: q.multiSelect, prefill: q.prefill, multiline: q.multiline, secret: q.secret, secretNote: q.secretNote)
    }
}

enum QueueAction {
    case sendNow
    case edit
    case moveUp
    case moveDown
    case remove
}

final class FixtureSessionSource: SessionSource {
    private(set) var chrome = SessionChrome()
    var onChange: (() -> Void)?
    var onPresent: ((UIViewController) -> Void)?
    private weak var engine: TranscriptView?
    private var entries: [DebugEntry] = []
    private var timer: Timer?
    private let fixture = layoutFixtureMarkdown()
    private weak var shownModel: ModelCardViewController?

    init(title: String, subtitle: String) {
        chrome.title = title
        chrome.subtitle = subtitle
        chrome.placeholder = "Message Claude"
        chrome.controls = ComposerControls(model: "Opus 4.5", effort: "High")
        for i in 0..<3 {
            entries.append(DebugEntry(id: "u\(i)", user: true, text: TranscriptLabViewController.prompts[i], streaming: false))
            entries.append(DebugEntry(id: "a\(i)", user: false, text: fixture, streaming: false))
        }
    }

    func attach(_ engine: TranscriptView) {
        self.engine = engine
        engine.setDebugEntries(entries: entries, working: chrome.running)
    }

    func detach() {
        timer?.invalidate()
    }

    func reattach() {}

    private func update(_ change: (inout SessionChrome) -> Void) {
        let old = chrome
        change(&chrome)
        if chrome != old { onChange?() }
        shownModel?.reload()
    }

    func sendAlone(text: String, mode: DeliveryMode) -> Bool {
        send(text: text, images: [], mode: mode)
    }

    func send(text: String, images: [StagedImage], to chat: String, mode: DeliveryMode) -> Bool { true }

    func send(text: String, images: [StagedImage], mode: DeliveryMode) -> Bool {
        if chrome.running, mode == .queue {
            update { $0.queue.append(.init(id: UUID().uuidString, text: text, thumbnail: images.first?.thumbnail, gate: nil, action: images.isEmpty ? .steer : .sendNow)) }
            return true
        }
        timer?.invalidate()
        let n = entries.count
        entries.append(DebugEntry(id: "u\(n)", user: true, text: text, streaming: false))
        entries.append(DebugEntry(id: "a\(n)", user: false, text: "", streaming: true))
        update {
            $0.running = true
            $0.banner = .working(since: Date(), word: "Thinking")
        }
        let words = fixture.split(separator: " ", omittingEmptySubsequences: false).map(String.init)
        var i = 0
        engine?.setDebugEntries(entries: entries, working: true)
        timer = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { [weak self] t in
            guard let self else { return t.invalidate() }
            let step = Int.random(in: 2...4)
            let next = words[i..<min(words.count, i + step)].joined(separator: " ")
            i += step
            var last = self.entries[self.entries.count - 1]
            last.text += (last.text.isEmpty ? "" : " ") + next
            last.streaming = i < words.count
            self.entries[self.entries.count - 1] = last
            self.engine?.setDebugEntries(entries: self.entries, working: last.streaming)
            if !last.streaming { self.finish() }
        }
        return true
    }

    private func finish() {
        timer?.invalidate()
        update {
            $0.running = false
            $0.banner = .none
        }
        if let next = chrome.queue.first {
            update { $0.queue.removeFirst() }
            send(text: next.text, images: [], mode: .queue)
        }
    }

    func stop() {
        guard var last = entries.last, last.streaming else { return }
        last.streaming = false
        entries[entries.count - 1] = last
        engine?.setDebugEntries(entries: entries, working: false)
        timer?.invalidate()
        update {
            $0.running = false
            $0.banner = .none
        }
    }

    func answer(requestId: String, answers: [(questionId: String, labels: [String])]) -> Bool {
        update { $0.ask = nil }
        return true
    }

    func answerConsent(requestId: String, questionId: String, answer: String) {}
    func controlRun(_ turn: String) -> ControlRun? { nil }
    func controlPicture(_ turn: String, _ seq: UInt32) async -> UIImage? { nil }
    func stopControl() async throws {}
    func terminals() async throws -> [AgentTerminalTab] { [] }
    func terminal(_ id: String, dark: Bool) async throws -> AgentTerminalScreen { throw CancellationError() }
    func projectActions() async throws -> ProjectActions? { nil }
    func runProjectAction(_ id: String) async throws -> String { throw CancellationError() }

    func queueAction(_ id: String, _ action: QueueAction) {
        update { chrome in
            guard let i = chrome.queue.firstIndex(where: { $0.id == id }) else { return }
            switch action {
            case .remove: chrome.queue.remove(at: i)
            case .moveUp where i > 0: chrome.queue.swapAt(i, i - 1)
            case .moveDown where i + 1 < chrome.queue.count: chrome.queue.swapAt(i, i + 1)
            default: break
            }
        }
    }

    func retryDelivery() {}
    var lostSends: [PendingSend] { [] }
    func files(of send: PendingSend) async throws -> [StagedImage] { [] }
    func takeBack(_ send: PendingSend) -> Bool { false }
    func discardPending() {}
    func beginEdit(_ id: String) async -> String? { chrome.queue.first { $0.id == id }?.text }
    func finishEdit(text: String?) async {}
    func modelCardController() -> ComposerCard? {
        let efforts = ["low", "medium", "high", "max"]
        let card = ModelCardViewController(
            state: { [weak self] in
                let c = self?.chrome.controls ?? ComposerControls()
                return .init(harness: c.harness, modelId: c.model, model: c.model, efforts: efforts, effort: efforts.first { reasoningLabel(level: $0) == c.effort })
            },
            setEffort: { [weak self] e in self?.update { $0.controls.effort = reasoningLabel(level: e) } },
            toggleFast: {},
            accessMenu: { nil },
            groups: { [weak self] in
                [.init(title: "Claude", harness: "claude-code", rows: ["Opus 4.5", "Sonnet 4.5", "Haiku 4.5"].map { m in
                    .init(id: m, agent: "claude-code", title: m, action: .pick { [weak self] in self?.update { $0.controls.model = m } })
                })]
            }
        )
        shownModel = card
        return card
    }
    func loadImage(_ reference: String, into view: UIImageView) {}
    func openImage(_ reference: String) -> FileLoad? { nil }
    func attachmentText(_ reference: String) async -> String? { nil }
    func chatFile(_ path: String) -> FileLoad? { nil }
    func searchFiles(_ query: String) async -> [FileMatch] { [] }
    func branchBlocked(rewind: Bool) async -> String? { "Not available in the lab" }
    func fork(from entryId: String) async throws -> String { throw CancellationError() }
    func rewind(to entryId: String) async throws -> String { throw CancellationError() }
    func skillFile(name: String, path: String?) async throws -> SkillFile { throw CancellationError() }
    func chatUsage() async -> UsageMeter? { nil }
    func limitCard(chatId: String) -> LimitCard? { nil }
    func resolveLimit(chatId: String, choice: String) async throws { throw CancellationError() }
    func setLimitResume(chatId: String, auto: Bool) async throws { throw CancellationError() }
    func htmlPage(deviceId: String, path: String) -> FileLoad? { nil }
    func threadMentions(_ query: String) -> [ThreadMention] { [] }
}

extension SessionSource {
    var isUnused: Bool { false }
    func signInTarget() -> AgentAccountsViewController.Target? { nil }
}
