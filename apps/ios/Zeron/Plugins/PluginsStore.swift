import UIKit

/// The computers' plugins, MCP servers and skills. What a computer last said stays while the app runs, so the page
/// opens on it and then catches up.
@MainActor
final class PluginsStore {
    enum Part: Hashable { case plugins, skills, servers }

    struct Known {
        var plugins: [PluginInfo]?
        var skills: Skills?
        var servers: McpServers?
        var problems: [Part: ManageProblem] = [:]
    }

    var onChange: (() -> Void)?
    private weak var app: AppModel?
    private var all: [String: Known] = [:]
    private var watched: String?
    private var watches: [ManageWatch] = []

    init(app: AppModel) { self.app = app }

    subscript(device: String) -> Known { all[device] ?? Known() }

    /// Follows a computer until `rest` or the next one.
    func watch(_ device: String) {
        guard device != watched else { return }
        follow(device)
        Task { await loadSkills(device) }
    }

    private func follow(_ device: String) {
        guard let client = app?.client else { return }
        watched = device
        #if DEBUG
        if let problem = Self.staged {
            watches = []
            return change(device) { known in [Part.plugins, .skills, .servers].forEach { known.problems[$0] = problem } }
        }
        #endif
        watches = [
            client.watchPlugins(deviceId: device, listener: PluginsRelay { [weak self] in self?.take(device, .plugins, $0) { $0.plugins = $1 } }),
            client.watchMcpServers(deviceId: device, listener: ServersRelay { [weak self] in self?.take(device, .servers, $0) { $0.servers = $1 } }),
        ]
    }

    func rest() {
        watched = nil
        watches = []
    }

    func reset() {
        rest()
        all = [:]
    }

    /// Asks again for all of it, and for newer versions of the plugins that came from a link.
    func refresh(_ device: String) async {
        guard let client = app?.client else { return }
        if watched != device || !self[device].problems.isEmpty {
            change(device) { $0.problems = [:] }
            follow(device)
        }
        async let skills: Void = loadSkills(device)
        if let plugins = try? await client.checkPluginUpdates(deviceId: device) { keep(plugins, device) }
        await skills
    }

    func keep(_ plugins: [PluginInfo], _ device: String) { take(device, .plugins, .success(plugins)) { $0.plugins = $1 } }
    func keep(_ servers: McpServers, _ device: String) { take(device, .servers, .success(servers)) { $0.servers = $1 } }
    func keep(_ skills: Skills, _ device: String) { take(device, .skills, .success(skills)) { $0.skills = $1 } }

    private func loadSkills(_ device: String) async {
        guard let client = app?.client else { return }
        #if DEBUG
        if Self.staged != nil { return }
        #endif
        do {
            keep(try await client.skills(deviceId: device), device)
        } catch {
            take(device, .skills, Result<Skills, ManageProblem>.failure(ManageProblem(error))) { $0.skills = $1 }
        }
    }

    private func take<T>(_ device: String, _ part: Part, _ said: Result<T, ManageProblem>, _ keep: (inout Known, T) -> Void) {
        change(device) { known in
            switch said {
            case let .success(value):
                keep(&known, value)
                known.problems[part] = nil
            case let .failure(problem):
                known.problems[part] = problem
            }
        }
    }

    private func change(_ device: String, _ body: (inout Known) -> Void) {
        body(&all[device, default: Known()])
        onChange?()
    }

    #if DEBUG
    /// `-plugins-problem older | offline | confirm`: what the demo's computers never say.
    private static let stagedName: String? = {
        let args = ProcessInfo.processInfo.arguments
        return args.firstIndex(of: "-plugins-problem").flatMap { $0 + 1 < args.count ? args[$0 + 1] : nil }
    }()
    private static var staged: ManageProblem? {
        switch stagedName {
        case "older": .olderZeron(device: "MacBook Pro")
        case "offline": .offline(device: "MacBook Pro")
        default: nil
        }
    }
    static var asksForThisPhone = stagedName == "confirm"
    #endif
}

private final class PluginsRelay: PluginsListener, @unchecked Sendable {
    private let take: @MainActor (Result<[PluginInfo], ManageProblem>) -> Void
    init(_ take: @escaping @MainActor (Result<[PluginInfo], ManageProblem>) -> Void) { self.take = take }
    func plugins(plugins: [PluginInfo]) { DispatchQueue.main.async { self.take(.success(plugins)) } }
    func failed(problem: ManageProblem) { DispatchQueue.main.async { self.take(.failure(problem)) } }
}

private final class ServersRelay: McpServersListener, @unchecked Sendable {
    private let take: @MainActor (Result<McpServers, ManageProblem>) -> Void
    init(_ take: @escaping @MainActor (Result<McpServers, ManageProblem>) -> Void) { self.take = take }
    func servers(servers: McpServers) { DispatchQueue.main.async { self.take(.success(servers)) } }
    func failed(problem: ManageProblem) { DispatchQueue.main.async { self.take(.failure(problem)) } }
}

extension ManageProblem: Error {
    init(_ error: Error) {
        self = switch error as? ManageFailure {
        case .ConfirmPhone: .confirmPhone
        case let .OlderZeron(device): .olderZeron(device: device)
        case let .Offline(device): .offline(device: device)
        case let .Refused(message): .refused(message: message)
        case let .Failed(message): .failed(message: message)
        case nil: .failed(message: "")
        }
    }

    /// In one line, for what was just tried.
    var line: String {
        switch self {
        case .confirmPhone: "Confirm this phone first"
        case let .olderZeron(device): "\(device) runs an older Zeron. Update it there first."
        case let .offline(device): "\(device) is offline"
        case let .refused(message): message
        case let .failed(message): message.isEmpty ? "That didn't work. Try again." : message
        }
    }
}
