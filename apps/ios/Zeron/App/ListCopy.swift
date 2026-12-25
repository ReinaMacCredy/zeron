import Foundation

extension AppModel {
    /// A thread of the list: as the core says it, and as a row draws it.
    final class ListRow {
        let row: SessionRow
        let vm: SessionRowVM

        init(_ row: SessionRow) {
            self.row = row
            vm = AppModel.vm(row)
        }
    }

    /// What moved in the core's list since a revision, read and made into rows on any thread.
    struct ListNews {
        let change: WorkspaceChange
        let rows: [String: ListRow]

        init(_ client: CoreClient, since revision: UInt64) {
            change = client.workspaceSince(revision: revision)
            rows = Dictionary(change.rows.map { ($0.id, ListRow($0)) }) { $1 }
        }
    }

    /// What the list says that it did not before.
    struct ListChange {
        /// Threads whose row is new, says something else, or is gone.
        var rows: Set<String> = []
        /// One of them stands or counts for something else than before, not only its own words.
        var placed = false
        /// A list holds others, in another order or under another name.
        var order = false
        var tasks = false
        var today = false
        var isEmpty: Bool { rows.isEmpty && !order && !tasks && !today }
        /// Every row is where it was and counts as it did.
        var inPlace: Bool { !order && !placed }
    }

    /// The app's own copy of the core's list. Only what moved comes over, and goes on top of the copy it was read for.
    struct ListCopy {
        private(set) var revision: UInt64 = 0
        private(set) var pinsReady = false
        private(set) var page = FrontPage()
        private(set) var archived: [SessionRowVM] = []
        private(set) var rows: [String: ListRow] = [:]
        /// Without their threads.
        private(set) var projects: [ProjectView] = []
        private(set) var tasks = TasksPage(needsYou: [], working: [], toDo: [], done: [], board: [], needsYouCount: 0)
        private(set) var today = TodayPage(greeting: "", summary: "", tasks: [], openTasks: 0, prompts: 0, digest: [], slots: [], usage: nil, pullRequests: nil, runsLoaded: false, updated: nil)
        private var sections: [SectionIds] = []

        /// Nil where the copy has moved on from what the news was read for.
        mutating func take(_ news: ListNews) -> ListChange? {
            let change = news.change
            let startsOver = change.since == 0
            guard startsOver ? change.revision >= revision : change.since == revision else { return nil }
            let gone = startsOver ? rows.keys.filter { news.rows[$0] == nil } : change.gone
            var said = ListChange(rows: Set(gone), order: startsOver)
            for (id, new) in news.rows where rows[id]?.row.revision != new.row.revision {
                said.rows.insert(id)
                if rows[id]?.vm.worded(like: new.vm) != new.vm { said.placed = true }
            }
            for id in gone { rows[id] = nil }
            rows.merge(news.rows) { $1 }
            if startsOver {
                page = FrontPage()
                (archived, sections, projects) = ([], [], [])
            }
            revision = change.revision
            pinsReady = change.pinsReady
            if let projects = change.projects { self.projects = projects }
            if let tasks = change.tasks, tasks != self.tasks { (self.tasks, said.tasks) = (tasks, true) }
            if let today = change.today, today != self.today { (self.today, said.today) = (today, true) }

            let all = rows
            func put(_ ids: [String]?, in list: inout [SessionRowVM], _ drawn: (SessionRowVM) -> SessionRowVM = { $0 }) {
                if let ids {
                    list = ids.compactMap { all[$0].map { drawn($0.vm) } }
                    said.order = true
                } else if !news.rows.isEmpty {
                    for i in list.indices { if let new = news.rows[list[i].id] { list[i] = drawn(new.vm) } }
                }
            }
            func railed(_ row: SessionRowVM) -> SessionRowVM {
                var row = row
                row.railed = true
                return row
            }
            put(change.pinned, in: &page.sectionSessions["pinned", default: []])
            if let sections = change.sections {
                for old in self.sections { page.sectionSessions[old.id] = nil }
                self.sections = sections
                for section in sections { put(section.sessions, in: &page.sectionSessions[section.id, default: []], railed) }
                said.order = true
            } else {
                for section in sections { put(nil, in: &page.sectionSessions[section.id, default: []], railed) }
            }
            page.folders = folders
            put(change.recent, in: &page.sessions)
            if let groups = change.groups {
                page.groups = groups.map { group in
                    var sessions: [SessionRowVM] = []
                    put(group.sessions, in: &sessions)
                    return GroupVM(id: "group:" + group.id, name: group.name, sessions: sessions)
                }
                said.order = true
            } else {
                for i in page.groups.indices { put(nil, in: &page.groups[i].sessions) }
            }
            put(change.settled, in: &page.settled)
            if let nested = change.nested {
                page.nested = nested.mapValues { ids in
                    var sessions: [SessionRowVM] = []
                    put(ids, in: &sessions)
                    return sessions
                }
                said.order = true
            } else {
                for lead in page.nested.keys { put(nil, in: &page.nested[lead, default: []]) }
            }
            put(change.archived, in: &archived)
            return said
        }

        private var folders: [FolderRowVM] {
            let pinned = page.sectionSessions["pinned"] ?? []
            let head = pinned.isEmpty ? [] : [FolderRowVM(id: "pinned", name: "Pinned", count: pinned.count, symbol: "pin")]
            return head + sections.map { section in
                let first = page.sectionSessions[section.id]?.first
                return FolderRowVM(id: section.id, name: section.name, count: section.sessions.count, symbol: first?.pinned == true ? "pin" : "list.bullet.indent", collapsed: section.collapsed)
            }
        }
    }
}
