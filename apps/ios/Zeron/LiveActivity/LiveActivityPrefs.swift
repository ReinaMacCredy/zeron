import Foundation

struct LiveActivityPrefs: Codable, Equatable {
    enum Which: String, Codable, CaseIterable {
        case all, pinned, asking
    }

    enum EndAfter: String, Codable, CaseIterable {
        case now, quarter, hour

        var seconds: TimeInterval {
            switch self {
            case .now: 0
            case .quarter: 15 * 60
            case .hour: 60 * 60
            }
        }
    }

    var enabled = true
    var which = Which.all
    var lockHide = false
    var alertAsk = true
    var endAfter = EndAfter.quarter

    static let didChange = Notification.Name("LiveActivityPrefs.didChange")
    private static let key = "liveActivityPrefs"

    static var current: LiveActivityPrefs {
        get { UserDefaults.standard.data(forKey: key).flatMap { try? JSONDecoder().decode(Self.self, from: $0) } ?? Self() }
        set {
            guard newValue != current else { return }
            UserDefaults.standard.set(try? JSONEncoder().encode(newValue), forKey: key)
            NotificationCenter.default.post(name: didChange, object: nil)
        }
    }

    var attributes: SessionActivityAttributes { SessionActivityAttributes(lockHide: lockHide) }
}

/// Whether the edge took this phone's push token, so the card stays current with the app closed.
enum LiveActivityPush {
    static let didChange = Notification.Name("LiveActivityPush.didChange")
    private static let key = "liveActivityPushed"

    /// The activity whose token the edge accepted.
    static var accepted: String? {
        get { UserDefaults.standard.string(forKey: key) }
        set {
            guard newValue != accepted else { return }
            UserDefaults.standard.set(newValue, forKey: key)
            NotificationCenter.default.post(name: didChange, object: nil)
        }
    }

    /// A build signed without the push entitlement never gets a token.
    static let entitled: Bool = {
        #if targetEnvironment(simulator)
        return false
        #else
        guard let url = Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision"),
              let data = try? Data(contentsOf: url),
              let text = String(data: data, encoding: .isoLatin1)
        else { return true }
        return text.contains("<key>aps-environment</key>")
        #endif
    }()
}
