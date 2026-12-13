import UIKit

enum ActivityList {
    enum Keys {
        static let on = "activity.on"
        static let workingShelf = "activity.workingShelf"
        static let archiveAfter = "activity.archiveAfter"
        static let unarchived = "activity.unarchived"
        static let openShelves = "activity.openShelves"
    }

    enum Section {
        static let list = "activity"
        static let working = "activity.working"
        static let asleep = "activity.asleep"
        static let archived = "activity.archived"
        static let shelves: Set<String> = [working, asleep, archived]
    }

    enum Shelf: Equatable {
        case working, asleep
    }

    static let archiveAfterChoices = [0, 1, 3, 7, 14, 30]

    static func archiveAfterLabel(_ days: Int) -> String {
        switch days {
        case 0: "Never"
        case 1: "After 1 Day"
        default: "After \(days) Days"
        }
    }

    static func shelf(_ vm: SessionRowVM, workingShelf: Bool) -> Shelf? {
        if vm.sleepUntil != nil { return .asleep }
        if workingShelf, vm.status == .working { return .working }
        return nil
    }

    static func decorate(_ vm: SessionRowVM, now: Date) -> SessionRowVM {
        var vm = vm
        if vm.wokeAt != nil, vm.status == .idle || vm.status == .completed {
            vm.status = .woke
        }
        if let until = vm.sleepUntil {
            vm.timeLabel = wakesIn(until, now: now)
        }
        return vm
    }

    static func rank(_ vm: SessionRowVM, shelf: Shelf?) -> TimeInterval {
        if shelf == .asleep, let until = vm.sleepUntil { return -until.timeIntervalSince1970 }
        return max(vm.lastActivity, vm.wokeAt ?? .distantPast).timeIntervalSince1970
    }

    struct Page: Equatable {
        var list: [SessionRowVM] = []
        var working: [SessionRowVM] = []
        var asleep: [SessionRowVM] = []
    }

    /// `groupOf` maps a chat to its sidebar group: a group goes to Working
    /// with a member at work there unless one needs you, as on the desktop;
    /// Asleep stays per chat.
    static func page(_ rows: [SessionRowVM], groupOf: [String: String] = [:], workingShelf: Bool, now: Date) -> Page {
        var page = Page()
        var keyed: [(rank: TimeInterval, vm: SessionRowVM, shelf: Shelf?)] = []
        var seen = Set<String>()
        var working = Set<String>()
        var needy = Set<String>()
        for vm in rows where seen.insert(vm.id).inserted {
            let shelf = shelf(vm, workingShelf: workingShelf)
            if let g = groupOf[vm.id] {
                if shelf == .working { working.insert(g) }
                if vm.status == .awaiting || vm.status == .errored { needy.insert(g) }
            }
            keyed.append((rank(vm, shelf: shelf), decorate(vm, now: now), shelf))
        }
        for i in keyed.indices {
            guard let g = groupOf[keyed[i].vm.id], keyed[i].shelf != .asleep else { continue }
            keyed[i].shelf = working.contains(g) && !needy.contains(g) ? .working : nil
        }
        keyed.sort { $0.rank != $1.rank ? $0.rank > $1.rank : $0.vm.id < $1.vm.id }
        for k in keyed {
            switch k.shelf {
            case .working: page.working.append(k.vm)
            case .asleep: page.asleep.append(k.vm)
            case nil: page.list.append(k.vm)
            }
        }
        return page
    }

    enum Run: Equatable {
        case loose([SessionRowVM])
        case group(String, [SessionRowVM])
    }

    /// A shelf's rows with each group gathered where its newest member
    /// stands; a list always opens with a loose run, empty or not, to carry
    /// the shelf's header.
    static func runs(_ rows: [SessionRowVM], groupOf: [String: String]) -> [Run] {
        var out: [Run] = []
        var loose: [SessionRowVM] = []
        var done = Set<String>()
        for vm in rows {
            guard let g = groupOf[vm.id] else {
                loose.append(vm)
                continue
            }
            guard done.insert(g).inserted else { continue }
            if !loose.isEmpty || out.isEmpty { out.append(.loose(loose)) }
            loose = []
            out.append(.group(g, rows.filter { groupOf[$0.id] == g }))
        }
        if !loose.isEmpty || out.isEmpty { out.append(.loose(loose)) }
        return out
    }

    static func wakesIn(_ until: Date, now: Date) -> String {
        let left = max(0, until.timeIntervalSince(now))
        if left < 3600 { return "\(max(1, Int((left / 60).rounded(.up))))m" }
        if left < 86_400 { return "\(Int((left / 3600).rounded(.up)))h" }
        return "\(Int((left / 86_400).rounded(.up)))d"
    }

    struct Preset: Equatable {
        let id: String
        let title: String
        let detail: String
        let until: Date
    }

    static func presets(now: Date, calendar: Calendar = .current, locale: Locale = .current) -> [Preset] {
        let today = calendar.startOfDay(for: now)
        func at(days: Int, hour: Int) -> Date? {
            calendar.date(byAdding: .day, value: days, to: today).flatMap {
                calendar.date(bySettingHour: hour, minute: 0, second: 0, of: $0)
            }
        }
        let time = DateFormatter()
        time.locale = locale
        time.calendar = calendar
        time.timeZone = calendar.timeZone
        time.dateStyle = .none
        time.timeStyle = .short
        let weekday = DateFormatter()
        weekday.locale = locale
        weekday.calendar = calendar
        weekday.timeZone = calendar.timeZone
        weekday.setLocalizedDateFormatFromTemplate("EEE")
        var out: [Preset] = []
        func add(_ id: String, _ title: String, _ until: Date?, namesDay: Bool) {
            guard let until, until > now else { return }
            let sameDay = calendar.isDate(until, inSameDayAs: now)
            let detail = namesDay || sameDay ? time.string(from: until) : "\(weekday.string(from: until)) \(time.string(from: until))"
            out.append(Preset(id: id, title: title, detail: detail, until: until))
        }
        add("hour", "In 1 Hour", now.addingTimeInterval(3600), namesDay: false)
        add("hours", "In 3 Hours", now.addingTimeInterval(3 * 3600), namesDay: false)
        add("evening", "This Evening", at(days: 0, hour: 18), namesDay: true)
        add("tomorrow", "Tomorrow", at(days: 1, hour: 9), namesDay: true)
        let toMonday = (9 - calendar.component(.weekday, from: now)) % 7
        add("week", "Next Week", at(days: toMonday == 0 ? 7 : toMonday, hour: 9), namesDay: false)
        out.sort { $0.until < $1.until }
        var minutes = Set<Int>()
        return out.filter { minutes.insert(Int($0.until.timeIntervalSince1970 / 60)).inserted }
    }

    static func customStart(now: Date, calendar: Calendar = .current) -> Date {
        let tomorrow = calendar.date(byAdding: .day, value: 1, to: calendar.startOfDay(for: now)) ?? now
        return calendar.date(bySettingHour: 9, minute: 0, second: 0, of: tomorrow) ?? now.addingTimeInterval(86_400)
    }

    static func archivesWhenIdle(_ vm: SessionRowVM, open: Bool) -> Bool {
        if vm.pinned || open || vm.sleepUntil != nil || vm.wokeAt != nil || vm.sendFailed { return false }
        switch vm.status {
        case .working, .awaiting, .errored, .woke: return false
        case .idle, .completed: return true
        }
    }
}
