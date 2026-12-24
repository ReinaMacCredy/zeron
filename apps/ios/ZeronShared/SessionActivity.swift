import ActivityKit
import AppIntents
import Foundation

struct SessionActivityAttributes: ActivityAttributes, Hashable {
    struct ContentState: Codable, Hashable {
        var rows: [SessionActivityRow]
        var running: Int
        var asking: Int
        var failed: Int?
        var done: Int?
        /// When the phone last heard from the edge, for the card that has gone quiet.
        var asOf: Double?
        /// The button at work: "stop", "answer" or "check".
        var busy: String?
        /// Set when a check could not reach the edge.
        var quiet: Bool?
    }

    var lockHide: Bool
}

struct SessionActivityRow: Codable, Hashable, Identifiable {
    var id: String
    var title: String
    var project: String
    var branch: String?
    var state: SessionActivityState
    var since: Double?
    var step: String?
    var agent: String?
    var took: Double?
    var ask: SessionActivityAsk?
}

struct SessionActivityAsk: Codable, Hashable {
    struct Option: Codable, Hashable {
        var label: String
        var title: String
    }

    var requestId: String?
    var questionId: String
    var text: String
    var approval: Bool
    /// The text is a command, drawn in mono.
    var command: Bool
    /// Empty when the card cannot take the answer and opens the session instead.
    var options: [Option]

    /// A command never breaks after a hyphen, so `--lib` stays one word.
    var shown: String { command ? text.replacingOccurrences(of: "-", with: "-\u{2060}") : text }
}

enum SessionActivityState: String, Codable, Hashable {
    case working, asking, done, failed
}

enum SessionActivityAction {
    case stop(chatId: String)
    case answer(chatId: String, requestId: String, questionId: String, label: String)
    case check

    @MainActor static var handler: ((SessionActivityAction) async -> Void)?

    var busy: String {
        switch self {
        case .stop: "stop"
        case .answer: "answer"
        case .check: "check"
        }
    }
}

struct StopSessionIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Stop Session"
    static var isDiscoverable: Bool { false }

    @Parameter(title: "Session")
    var chatId: String

    init() {}

    init(chatId: String) {
        self.chatId = chatId
    }

    func perform() async throws -> some IntentResult {
        await SessionActivityAction.handler?(.stop(chatId: chatId))
        return .result()
    }
}

struct AnswerSessionIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Answer Session"
    static var isDiscoverable: Bool { false }

    @Parameter(title: "Session")
    var chatId: String
    @Parameter(title: "Request")
    var requestId: String
    @Parameter(title: "Question")
    var questionId: String
    @Parameter(title: "Answer")
    var label: String

    init() {}

    init(chatId: String, requestId: String, questionId: String, label: String) {
        self.chatId = chatId
        self.requestId = requestId
        self.questionId = questionId
        self.label = label
    }

    func perform() async throws -> some IntentResult {
        await SessionActivityAction.handler?(.answer(chatId: chatId, requestId: requestId, questionId: questionId, label: label))
        return .result()
    }
}

struct CheckSessionsIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Check Sessions"
    static var isDiscoverable: Bool { false }

    init() {}

    func perform() async throws -> some IntentResult {
        await SessionActivityAction.handler?(.check)
        return .result()
    }
}

enum SessionLink {
    static let sessions = URL(string: "zeron://sessions")!

    static func url(_ chatId: String?) -> URL {
        guard let chatId, let id = chatId.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: "-_"))) else { return sessions }
        return URL(string: "zeron://session/\(id)") ?? sessions
    }
}

extension SessionActivityAttributes.ContentState {
    var lead: SessionActivityRow? { rows.first }
    var others: [SessionActivityRow] { Array(rows.dropFirst()) }

    var othersSummary: String {
        func count(_ state: SessionActivityState, _ total: Int?) -> Int {
            max(0, (total ?? rows.filter { $0.state == state }.count) - (lead?.state == state ? 1 : 0))
        }
        let asks = count(.asking, asking)
        return [
            (asks, "need\(asks == 1 ? "s" : "") you"),
            (count(.failed, failed), "failed"),
            (count(.working, running), "working"),
            (count(.done, done), "done"),
        ].filter { $0.0 > 0 }.map { "\($0.0) \($0.1)" }.joined(separator: " · ")
    }

    var othersCount: Int {
        max(others.count, running + asking + (failed ?? 0) + (done ?? 0) - 1)
    }

    var asOfTime: String? {
        asOf.map { Date(timeIntervalSince1970: $0).formatted(date: .omitted, time: .shortened) }
    }
}

extension SessionActivityRow {
    var place: String {
        [project, branch].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    var tookLabel: String? {
        took.map { seconds in
            let s = Int(seconds)
            return s < 60 ? "\(max(s, 1))s" : s < 3600 ? "\(s / 60)m" : "\(s / 3600)h \(s % 3600 / 60)m"
        }
    }
}
