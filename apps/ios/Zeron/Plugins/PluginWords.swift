import UIKit

/// How plugins, servers and skills read on the page, in the desktop's words where it has them.
enum PluginWords {
    private static let service = ["atlassian", "cloudflare", "linear", "notion", "posthog", "sentry", "stripe", "supabase", "vercel"]
    private static let coloured: Set<String> = ["atlassian", "cloudflare", "linear", "stripe", "supabase"]

    // MARK: Plugins

    static func art(_ plugin: PluginInfo) -> ManageArt {
        let source: ManageArt.Source = plugin.iconSvg.map { .svg($0) } ?? .symbol(plugin.status == .broken ? "exclamationmark.triangle" : "puzzlepiece.extension")
        let badge: UIColor? = switch plugin.status {
        case .waiting, .changed: Palette.warning
        case .broken: Palette.danger
        case .on, .off: nil
        }
        return ManageArt(source: source, badge: badge)
    }

    static func row(_ plugin: PluginInfo, switched: Bool = true) -> ManageRow {
        var row = ManageRow(id: "plugin:" + plugin.id, art: art(plugin), title: plugin.name, detail: plugin.description.nonEmpty ?? "No description")
        switch plugin.status {
        case .on, .off:
            row.faded = plugin.status == .off
            if switched { row.trailing = .toggle(plugin.status == .on) }
            if let version = plugin.update {
                row.detail = "Update available: \(version)"
                row.detailColor = Palette.accent
            }
        case .waiting:
            row.detail = "Waiting for you to allow it"
            row.detailColor = Palette.warning
            row.trailing = .chip("Review")
        case .changed:
            row.detail = "Changed since you allowed it"
            row.detailColor = Palette.warning
            row.trailing = .chip("Review")
        case .broken:
            row.detail = "It can't load"
            row.detailColor = Palette.danger
        }
        return row
    }

    // MARK: MCP servers

    static func art(service id: String?, command: Bool = false) -> ManageArt {
        guard let id, service.contains(id) else {
            return ManageArt(source: .symbol(id == "context7" ? "book" : command ? "server.rack" : "point.3.connected.trianglepath.dotted"))
        }
        return ManageArt(source: .asset("mcp-" + id), tint: coloured.contains(id) ? .clear : Palette.text)
    }

    static func art(_ server: McpServerInfo) -> ManageArt {
        var art = art(service: server.preset, command: server.runsCommand)
        if server.enabled {
            switch server.status {
            case .needsSignIn, .signInAgain: art.badge = Palette.warning
            case .error: art.badge = Palette.danger
            case .connected, .signingIn, .off: break
            }
        }
        return art
    }

    static func status(_ server: McpServerInfo, on device: String) -> (text: String, color: UIColor) {
        guard server.enabled else { return ("Off", Palette.secondary) }
        switch server.status {
        case .off: return ("Off", Palette.secondary)
        case .signingIn: return ("Waiting for sign-in…", Palette.secondary)
        case .needsSignIn: return ("Not signed in", Palette.warning)
        case .signInAgain: return ("Signed out. Sign in again to use it.", Palette.warning)
        case .error: return (server.error?.nonEmpty ?? "Needs attention", Palette.danger)
        case .connected:
            if server.runsCommand { return ("Runs a command on \(device)", Palette.secondary) }
            let place = server.synced ? "Syncs with Zeron Vault" : "Only on \(device)"
            return ([server.account?.nonEmpty ?? "Connected", place].joined(separator: " · "), Palette.secondary)
        }
    }

    static func wantsSignIn(_ server: McpServerInfo) -> Bool {
        server.enabled && (server.status == .needsSignIn || server.status == .signInAgain)
    }

    static func row(_ server: McpServerInfo, on device: String) -> ManageRow {
        let said = status(server, on: device)
        let on = server.enabled && server.status != .off
        return ManageRow(
            id: "server:" + server.id, art: art(server), title: server.name, detail: said.text, detailColor: said.color, faded: !on,
            trailing: wantsSignIn(server) ? .chip("Sign in") : server.enabled && server.status == .signingIn ? .busy : .toggle(on)
        )
    }

    static func row(_ preset: McpPresetInfo) -> ManageRow {
        ManageRow(id: "service:" + preset.id, art: art(service: preset.id), title: preset.name, detail: preset.description, trailing: .add)
    }

    // MARK: Skills

    static let skillArt = ManageArt(source: .symbol("sparkles"), tint: Palette.projectDots[2])

    /// Two skills can share a name; the file each comes from tells them apart.
    static func id(_ skill: SkillInfo) -> String { "skill:" + (skill.copies.first?.path ?? skill.folder) + "\n" + skill.name }

    static func row(_ skill: SkillInfo) -> ManageRow {
        ManageRow(id: id(skill), art: skillArt, title: skill.title, detail: skill.description.replacingOccurrences(of: "\n", with: " "), trailing: .marks(skill.agents))
    }

    /// A SKILL.md without the block of settings at its top.
    static func body(_ text: String) -> String {
        let lines = text.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n")
        guard lines.first?.trimmingCharacters(in: .whitespaces) == "---",
              let end = lines.dropFirst().firstIndex(where: { $0.trimmingCharacters(in: .whitespaces) == "---" })
        else { return text }
        return lines[(end + 1)...].joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    // MARK: Finding

    /// Every word is there, whatever its case or accents.
    static func has(_ words: [String], _ texts: String...) -> Bool {
        words.allSatisfy { word in texts.contains { $0.range(of: word, options: [.caseInsensitive, .diacriticInsensitive]) != nil } }
    }
}
