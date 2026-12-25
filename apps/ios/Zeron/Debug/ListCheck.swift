#if DEBUG
import UIKit

/// `-demo -listcheck [steps]`: the list the app keeps from change to change against one built from `workspace()`, over a
/// random run of changes made here and elsewhere. A row left standing shows at no line of the code.
@MainActor
enum ListCheck {
    private struct Dice {
        var state: UInt64
        mutating func roll(_ sides: Int) -> Int {
            state ^= state << 13
            state ^= state >> 7
            state ^= state << 17
            return Int((state >> 8) % UInt64(sides))
        }

        mutating func of<T>(_ all: [T]) -> T? { all.isEmpty ? nil : all[roll(all.count)] }
    }

    /// The whole list as the app made it before it kept one.
    private struct Whole {
        var page = AppModel.FrontPage()
        var rows: [String: SessionRow] = [:]
        let archived: [SessionRowVM]

        init(_ ws: WorkspaceSnapshot) {
            var all: [String: SessionRow] = [:]
            func vm(_ row: SessionRow) -> SessionRowVM {
                all[row.id] = row
                return AppModel.vm(row)
            }
            let pinned = ws.front.pinned.map(vm)
            if !pinned.isEmpty { page.folders.append(FolderRowVM(id: "pinned", name: "Pinned", count: pinned.count, symbol: "pin")) }
            page.sectionSessions["pinned"] = pinned
            for section in ws.front.sections {
                let list = section.sessions.map { row -> SessionRowVM in
                    var on = vm(row)
                    on.railed = true
                    return on
                }
                let symbol = section.sessions.first?.pinned == true ? "pin" : "list.bullet.indent"
                page.folders.append(FolderRowVM(id: section.id, name: section.name, count: list.count, symbol: symbol, collapsed: section.collapsed))
                page.sectionSessions[section.id] = list
            }
            page.sessions = ws.front.recent.map(vm)
            page.groups = ws.front.groups.map { AppModel.GroupVM(id: "group:" + $0.id, name: $0.name, sessions: $0.sessions.map(vm)) }
            page.settled = ws.front.settled.map(vm)
            page.nested = ws.front.nested.mapValues { $0.map(vm) }
            for project in ws.projects { for row in project.sessions where all[row.id] == nil { all[row.id] = row } }
            archived = ws.archived.map(vm)
            rows = all
        }
    }

    /// What of the kept list says something else than the core does; nil while one of them is ahead.
    static func faults(_ app: AppModel) -> [String]? {
        guard let client = app.client else { return nil }
        let ws = client.workspace(), tasks = client.tasksPage(), today = client.todayPage(), hosts = client.executionDevices()
        let list = app.list
        guard ws.revision == list.revision, client.workspaceRevision() == ws.revision else { return nil }
        let whole = Whole(ws)
        let heads = ws.projects.map { project in
            var project = project
            project.sessions = []
            return project
        }
        var faults: [String] = []
        func same(_ part: String, _ holds: Bool) { if !holds { faults.append(part) } }
        same("folders", list.page.folders == whole.page.folders)
        same("recent", list.page.sessions == whole.page.sessions)
        same("sections", list.page.sectionSessions == whole.page.sectionSessions)
        same("groups", list.page.groups == whole.page.groups)
        same("settled", list.page.settled == whole.page.settled)
        same("nested", list.page.nested == whole.page.nested)
        same("archived", list.archived == whole.archived)
        same("rows", list.rows.mapValues(\.row) == whole.rows)
        same("projects", list.projects == heads)
        same("tasks", list.tasks == tasks)
        same("today", list.today == today)
        same("pins ready", list.pinsReady == ws.pinsReady)
        same("hosts", app.lastHosts == hosts.map { HostOption(id: $0.id, name: $0.name, online: $0.online) })
        return faults
    }

    static func runIfAsked(app: AppModel) {
        let args = ProcessInfo.processInfo.arguments
        guard let at = args.firstIndex(of: "-listcheck"), let client = app.client else { return }
        let steps = at + 1 < args.count ? Int(args[at + 1]) ?? 600 : 600
        Task {
            try? await Task.sleep(for: .seconds(3))
            var dice = Dice(state: 0x9E37_79B9_7F4A_7C15)
            var compared = 0, kept = 0, faults: [[String: Any]] = [], late: [Int] = []
            for step in 0 ..< steps {
                for _ in 0 ... dice.roll(3) {
                    let change = one(&dice, app, client)
                    if dice.roll(2) == 0 {
                        change()
                        app.workspaceDidChange()
                    } else {
                        Task.detached { change() }
                    }
                    if dice.roll(3) == 0 { await Task.yield() }
                }
                var found: [String]?
                for _ in 0 ..< 400 {
                    found = Self.faults(app)
                    if found != nil { break }
                    try? await Task.sleep(for: .milliseconds(5))
                }
                if let found {
                    compared += 1
                    if !found.isEmpty { faults.append(["step": step, "parts": found]) }
                } else {
                    late.append(step)
                }
                kept = max(kept, app.list.rows.count)
            }
            let report: [String: Any] = ["steps": steps, "compared": compared, "rows": kept, "neverCaughtUp": late, "faults": faults]
            if let data = try? JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys]) {
                try? data.write(to: FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0].appendingPathComponent("listcheck.json"))
            }
        }
    }

    private static func one(_ dice: inout Dice, _ app: AppModel, _ client: CoreClient) -> @Sendable () -> Void {
        let ids = app.list.rows.keys.sorted()
        let sections = app.list.page.folders.map(\.id).filter { $0 != "pinned" }
        guard let id = dice.of(ids), let other = dice.of(ids) else { return {} }
        let section = dice.of(sections), flag = dice.roll(2) == 0, n = dice.roll(1000)
        let host = app.list.rows[id]?.row.deviceId ?? ""
        switch dice.roll(20) {
        case 0, 1: return { try? client.renameSession(chatId: id, title: "Named \(n)") }
        case 2, 3: return { try? client.setSessionSettled(chatId: id, settled: flag) }
        case 4: return { try? client.archiveSession(chatId: id) }
        case 5: return { try? client.unarchiveSession(chatId: id) }
        case 6: return { try? client.pinSession(chatId: id) }
        case 7: return { try? client.unpinSession(chatId: id) }
        case 8: return { try? client.movePin(chatId: id, after: other, before: nil) }
        case 9, 10: return { try? client.assignSection(chatId: id, sectionId: flag ? section : nil) }
        case 11: return { _ = try? client.createSection(name: "Group \(n)") }
        case 12:
            guard let section else { return {} }
            return { try? client.renameSection(sectionId: section, name: "Group \(n)") }
        case 13:
            guard let section else { return {} }
            return { n % 3 == 0 ? try? client.deleteSection(sectionId: section) : try? client.setSectionCollapsed(sectionId: section, collapsed: flag) }
        case 14:
            let organization = dice.of([SidebarOrganization.inbox, .inbox, .byProject, .byDevice, .inOneList]) ?? .inbox
            return { client.setSidebarView(organization: organization, sort: n % 2 == 0 ? .lastUpdated : .created, activeFirst: flag) }
        case 15: return { try? client.sleepSession(chatId: id, untilMs: flag ? Int64(Date().timeIntervalSince1970 * 1000) + 5000 : nil) }
        case 16, 17: return { _ = try? client.createSession(newSession: NewSession(target: .projectless(deviceId: host), config: nil, branch: nil, cwd: nil, title: "New \(n)")) }
        case 18: return { n % 2 == 0 ? _ = try? client.openThread(from: id, prompt: "Step \(n)") : client.markSeen(chatId: id) }
        default: return { if n % 4 == 0 { try? client.deleteSession(chatId: id) } else { _ = try? client.openSession(chatId: id).send(request: SendRequest(text: "Say \(n)", attachments: [], worktree: nil, busy: .queue)) } }
        }
    }
}
#endif
