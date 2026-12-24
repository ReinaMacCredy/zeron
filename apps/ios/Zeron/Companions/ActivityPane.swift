import UIKit

/// The Activity page of a chat's pane on iPhone: live work on top, finished work folded.
extension CompanionsViewController {
    enum Fold: String {
        case failed, done

        var title: String { rawValue.capitalized }
        var page: Int { self == .failed ? 4 : CompanionsViewController.page }
    }

    static let page = 8

    enum Face: Equatable {
        case row(ActivityRow)
        case ask(ActivityAsk)
        case summary(ActivityCounts, picked: ActivityCounts.Kind?)
        /// `open` is nil on one that doesn't fold.
        case heading(String, adds: Bool, open: Bool?)
        case yoursCard(busy: Bool)
        case fold(Fold, count: Int, open: Bool, gap: CGFloat)
        case search(count: Int)
        case more(String, less: Bool)
        case note(title: String?, detail: String)
        case room(CGFloat)
    }

    struct PaneState {
        var items: [Item] = []
        var faces: [Item: Face] = [:]
        /// The one kind of work the page shows, picked by its count.
        var picked: ActivityCounts.Kind?
        var open: Set<Fold> = []
        var limits: [String: Int] = [:]
        /// What is unfolded: a batch by its key, finished work of one name by that name.
        var groups: Set<String> = []
        var query = ""
        var room: CGFloat = 0
        var answered: Set<String> = []
        var leaving = false
        var stale = false
        /// Alive as long as it moves.
        weak var motion: ListMotion<Int, Item>?
    }

    /// The turn's own agents, which are no threads.
    private struct Buckets {
        var working: [Item] = []
        var depths: [Item: Int] = [:]
        var failed: [Item] = []
        var done: [Item] = []
    }

    // MARK: Cells

    func paneCells() -> (UICollectionView, IndexPath, Item) -> UICollectionViewCell? {
        let row = UICollectionView.CellRegistration<ActivityRowCell, Item> { [weak self] cell, _, item in
            guard let self, case let .row(face) = self.pane.faces[item] else { return }
            cell.configure(face)
            cell.row.onStop = { [weak self] in self?.stop(item) }
            cell.row.menu = { [weak self] in self?.threadMenu(item) ?? [] }
        }
        let ask = UICollectionView.CellRegistration<ActivityAskCell, Item> { [weak self] cell, _, item in
            guard let self, case let .ask(face) = self.pane.faces[item], case let .ask(id) = item else { return }
            cell.configure(face)
            cell.onAnswer = { [weak self] in self?.answer(id, $0) ?? false }
        }
        let summary = UICollectionView.CellRegistration<ActivitySummaryCell, Item> { [weak self] cell, _, item in
            if case let .summary(counts, picked) = self?.pane.faces[item] { cell.configure(counts, picked: picked) }
            cell.onPick = { [weak self] in self?.pick($0) }
        }
        let heading = UICollectionView.CellRegistration<ActivityHeadingCell, Item> { [weak self] cell, _, item in
            guard let self, case let .heading(text, adds, open) = self.pane.faces[item], case let .heading(key) = item else { return }
            cell.configure(text, id: "activity-heading-\(key)", open: open, add: adds ? self.addButton(item) : nil)
        }
        let card = UICollectionView.CellRegistration<ActivityYoursCard, Item> { [weak self] cell, _, item in
            guard let self, case let .yoursCard(busy) = self.pane.faces[item] else { return }
            cell.configure(busy: busy, add: self.addButton(item))
        }
        let fold = UICollectionView.CellRegistration<ActivityFoldCell, Item> { [weak self] cell, _, item in
            if case let .fold(fold, count, open, gap) = self?.pane.faces[item] { cell.configure(fold, count: count, open: open, gap: gap) }
        }
        let search = UICollectionView.CellRegistration<ActivitySearchCell, Item> { [weak self] cell, _, item in
            guard let self, case let .search(count) = self.pane.faces[item] else { return }
            cell.configure(count: count, query: self.pane.query)
            cell.onChange = { [weak self] text in
                guard let self else { return }
                self.pane.query = text
                self.pane.limits[Fold.done.rawValue] = nil
                self.refreshPane(animated: false)
            }
        }
        let more = UICollectionView.CellRegistration<ActivityMoreCell, Item> { [weak self] cell, _, item in
            guard case let .more(text, _) = self?.pane.faces[item], case let .more(list) = item else { return }
            cell.configure(text, id: "activity-more-\(list)")
        }
        let note = UICollectionView.CellRegistration<ActivityNoteCell, Item> { [weak self] cell, _, item in
            if case let .note(title, detail) = self?.pane.faces[item] { cell.configure(title: title, detail: detail) }
        }
        let room = UICollectionView.CellRegistration<ActivityRoomCell, Item> { [weak self] cell, _, item in
            if case let .room(height) = self?.pane.faces[item] { cell.room = height }
        }
        return { [weak self] cv, path, item in
            switch self?.pane.faces[item] {
            case .row, nil: cv.dequeueConfiguredReusableCell(using: row, for: path, item: item)
            case .ask: cv.dequeueConfiguredReusableCell(using: ask, for: path, item: item)
            case .summary: cv.dequeueConfiguredReusableCell(using: summary, for: path, item: item)
            case .heading: cv.dequeueConfiguredReusableCell(using: heading, for: path, item: item)
            case .yoursCard: cv.dequeueConfiguredReusableCell(using: card, for: path, item: item)
            case .fold: cv.dequeueConfiguredReusableCell(using: fold, for: path, item: item)
            case .search: cv.dequeueConfiguredReusableCell(using: search, for: path, item: item)
            case .more: cv.dequeueConfiguredReusableCell(using: more, for: path, item: item)
            case .note: cv.dequeueConfiguredReusableCell(using: note, for: path, item: item)
            case .room: cv.dequeueConfiguredReusableCell(using: room, for: path, item: item)
            }
        }
    }

    private func addButton(_ item: Item) -> UIButton {
        let button = UIButton(type: .system)
        button.setImage(UIImage(systemName: "plus", withConfiguration: UIImage.SymbolConfiguration(pointSize: 14, weight: .semibold)), for: .normal)
        button.tintColor = Palette.accent
        if item == .heading(Self.terminalsKey) {
            button.addAction(UIAction { [weak self] _ in self?.perform(.newTerminal) }, for: .touchUpInside)
            button.accessibilityLabel = "New terminal"
            button.accessibilityIdentifier = "companions-add-terminals"
            return button
        }
        button.menu = UIMenu(children: [
            UIAction(title: "New thread from this chat", image: UIImage(systemName: "bubble.left.and.text.bubble.right")) { [weak self] _ in self?.perform(.newThread) },
            UIAction(title: "Fork this chat", image: UIImage(systemName: "arrow.triangle.branch")) { [weak self] _ in self?.perform(.fork) },
            UIMenu(options: .displayInline, children: [
                UIAction(title: "New terminal", image: UIImage(systemName: "apple.terminal")) { [weak self] _ in self?.perform(.newTerminal) },
            ]),
        ])
        button.showsMenuAsPrimaryAction = true
        button.accessibilityLabel = "Add thread or terminal"
        button.accessibilityIdentifier = "companions-add-threads"
        return button
    }

    // MARK: What the page lists

    private func buckets() -> Buckets {
        var b = Buckets()
        func place(_ item: Item, _ state: SubagentState) {
            switch state {
            case .running: b.working.append(item)
            case .failed: b.failed.append(item)
            case .done: b.done.append(item)
            }
        }
        var levels: [Int] = []
        for id in runOrder {
            guard let run = runs[id] else { continue }
            levels = Array(levels.prefix(Int(run.depth)))
            let above = levels.last ?? -1
            let working = run.state == .working
            levels.append(working ? above + 1 : above)
            if working { b.depths[.run(id)] = above + 1 }
            place(.run(id), working ? .running : run.state == .failed ? .failed : .done)
        }
        for id in earlier {
            if let row = transcripts[id] { place(.agent(id), row.state) }
        }
        return b
    }

    private func counted(_ kind: ActivityCounts.Kind) -> [ThreadLine] {
        threads.lines.filter { ActivityCounts.kind(of: $0) == kind }
    }

    private func addThread(_ line: ThreadLine, _ add: (Item, Face?) -> Void) {
        if line.mark == .asks, let id = line.chatId { return add(.ask(id), askFace(id)) }
        add(.thread(line.key), row(.thread(line.key)).map(Face.row))
        guard pane.groups.contains(line.key) else { return }
        for own in line.batch { add(.thread(own.key), row(.thread(own.key), depth: 1).map(Face.row)) }
    }

    /// The headings folded in each chat, for as long as the app runs.
    private static var folded: [String: Set<String>] = [:]

    /// A heading that folds what stands under it; says whether that is on the page.
    private func addHeading(_ key: String, _ text: String, folded: String? = nil, adds: Bool = false, _ add: (Item, Face?) -> Void) -> Bool {
        let open = Self.folded[chatId]?.contains(key) != true
        add(.heading(key), .heading(open ? text : folded ?? text, adds: adds, open: open))
        return open
    }

    private func addMore(_ list: String, _ count: Int, limit: Int, page: Int, words: String? = nil, _ add: (Item, Face?) -> Void) {
        if count > limit {
            add(.more(list), .more(words ?? "Show \(count - limit) more", less: false))
        } else if count > page {
            add(.more(list), .more("Show less", less: true))
        }
    }

    private func addGroup(_ group: ThreadGroup, _ add: (Item, Face?) -> Void) {
        let count = group.lines.reduce(0) { $0 + max(1, $1.batch.count) }
        guard addHeading(group.title, group.yours && forking ? "Forking\u{2026}" : "\(group.title) \u{00B7} \(count)", adds: group.yours, add) else { return }
        let limit = pane.limits[group.title] ?? Self.page
        for line in group.lines.prefix(limit) { addThread(line, add) }
        addMore(group.title, group.lines.count, limit: limit, page: Self.page, add)
    }

    private func addTurn(_ b: Buckets, shells: Bool, _ add: (Item, Face?) -> Void) {
        let shown = shells ? shellOrder : []
        guard !b.working.isEmpty || !shown.isEmpty else { return }
        let title = b.working.isEmpty ? "Shells" : "Agents in this turn"
        guard addHeading(Self.turnKey, title, folded: "\(title) \u{00B7} \(b.working.count + shown.count)", add) else { return }
        for item in b.working { add(item, row(item, depth: b.depths[item] ?? 0).map(Face.row)) }
        for id in shown { add(.shell(id), row(.shell(id)).map(Face.row)) }
    }

    private func addPicked(_ kind: ActivityCounts.Kind, _ b: Buckets, _ add: (Item, Face?) -> Void) {
        let lines = counted(kind)
        let items = lines.map { Item.thread($0.key) }
        switch kind {
        case .asking:
            for line in lines { addThread(line, add) }
        case .working:
            if !lines.isEmpty { add(.heading(kind.rawValue), .heading("Working", adds: false, open: nil)) }
            for line in lines { addThread(line, add) }
            addTurn(b, shells: false, add)
        case .shells:
            add(.heading(kind.rawValue), .heading("Shells", adds: false, open: nil))
            for id in shellOrder { add(.shell(id), row(.shell(id)).map(Face.row)) }
        case .failed:
            add(.heading(kind.rawValue), .heading("Failed", adds: false, open: nil))
            for item in newestFirst(items + b.failed) { add(item, row(item).map(Face.row)) }
        case .done:
            add(.heading(kind.rawValue), .heading("Done", adds: false, open: nil))
            addDone(items + b.done, add)
        }
    }

    private func pick(_ kind: ActivityCounts.Kind) {
        UISelectionFeedbackGenerator().selectionChanged()
        view.endEditing(true)
        pane.picked = pane.picked == kind ? nil : kind
        pane.query = ""
        pane.limits = [:]
        refreshPane(animated: true)
        collectionView.setContentOffset(CGPoint(x: 0, y: -collectionView.adjustedContentInset.top), animated: !UIAccessibility.isReduceMotionEnabled)
    }

    private func layoutPane() -> (items: [Item], faces: [Item: Face]) {
        let b = buckets()
        var items: [Item] = []
        var faces: [Item: Face] = [:]
        func add(_ item: Item, _ face: Face?) {
            guard let face, faces[item] == nil else { return }
            items.append(item)
            faces[item] = face
        }
        let counts = ActivityCounts(
            asking: counted(.asking).count,
            working: counted(.working).count + b.working.count,
            shells: shellOrder.count,
            failed: counted(.failed).count + b.failed.count,
            done: counted(.done).count + b.done.count
        )
        if !counts.parts.contains(where: { $0.kind == pane.picked }) { pane.picked = nil }
        if counts != ActivityCounts() { add(.summary, .summary(counts, picked: pane.picked)) }
        if let picked = pane.picked {
            addPicked(picked, b, add)
            return (items, faces)
        }
        let yours = threads.groups.first(where: \.yours)
        for group in threads.groups where !group.yours { addGroup(group, add) }
        addTurn(b, shells: true, add)
        if counts == ActivityCounts(), review == nil, terminals.isEmpty, threads.groups.isEmpty {
            add(.calm, .note(title: "Nothing running", detail: "Agents and shells this chat starts show up here."))
        }
        if review != nil {
            add(.heading(Self.reviewKey), .heading("Review", adds: false, open: nil))
            add(.review, row(.review).map(Face.row))
        }
        if !terminalOrder.isEmpty, addHeading(Self.terminalsKey, "Terminals", folded: "Terminals \u{00B7} \(terminalOrder.count)", adds: true, add) {
            for id in terminalOrder { add(.terminal(id), row(.terminal(id)).map(Face.row)) }
        }
        if let yours { addGroup(yours, add) } else { add(.yoursCard, .yoursCard(busy: forking)) }
        let gap: CGFloat = yours == nil ? 0 : 12
        if !b.failed.isEmpty {
            let open = pane.open.contains(.failed)
            add(.fold(.failed), .fold(.failed, count: b.failed.count, open: open, gap: gap))
            if open {
                let limit = pane.limits[Fold.failed.rawValue] ?? Fold.failed.page
                for item in newestFirst(b.failed).prefix(limit) { add(item, row(item).map(Face.row)) }
                addMore(Fold.failed.rawValue, b.failed.count, limit: limit, page: Fold.failed.page, add)
            }
        }
        if !b.done.isEmpty {
            let open = pane.open.contains(.done)
            add(.fold(.done), .fold(.done, count: b.done.count, open: open, gap: b.failed.isEmpty ? gap : 0))
            if open { addDone(b.done, add) }
        }
        return (items, faces)
    }

    static let turnKey = "turn", reviewKey = "review", terminalsKey = "terminals"

    private func addDone(_ done: [Item], _ add: (Item, Face?) -> Void) {
        if done.count > Self.page || !pane.query.isEmpty { add(.search, .search(count: done.count)) }
        defer { if pane.room > 0 { add(.room, .room(pane.room)) } }
        let query = pane.query.trimmingCharacters(in: .whitespaces)
        var titles: [String] = []
        var members: [String: [Item]] = [:]
        for item in newestFirst(done) {
            let (title, words) = searchable(item)
            guard query.isEmpty || title.localizedCaseInsensitiveContains(query) || words.localizedCaseInsensitiveContains(query) else { continue }
            if members[title] == nil { titles.append(title) }
            members[title, default: []].append(item)
        }
        if titles.isEmpty { return add(.noMatch, .note(title: nil, detail: "No finished work matches \u{201C}\(query)\u{201D}")) }
        let limit = pane.limits[Fold.done.rawValue] ?? Fold.done.page
        for title in titles.prefix(limit) {
            guard let same = members[title], var lead = row(same[0]) else { continue }
            guard same.count > 1 else {
                add(same[0], .row(lead))
                continue
            }
            let open = pane.groups.contains(title)
            lead.id = "activity-group-\(title)"
            lead.count = same.count
            lead.trail = .unfolds(open: open)
            lead.opens = true
            add(.group(title), .row(lead))
            if open { for item in same { add(item, row(item, depth: 1, inGroup: true).map(Face.row)) } }
        }
        addMore(Fold.done.rawValue, titles.count, limit: limit, page: Fold.done.page, words: "Show more", add)
    }

    private func activeMs(_ item: Item) -> Int64 {
        switch item {
        case let .thread(key): lines[key]?.atMs ?? 0
        case let .agent(id), let .run(id): app.row(id)?.lastActivityMs ?? transcripts[id]?.startedAtMs ?? .max
        default: 0
        }
    }

    private func newestFirst(_ items: [Item]) -> [Item] {
        items.map { ($0, activeMs($0)) }.enumerated()
            .sorted { $0.element.1 != $1.element.1 ? $0.element.1 > $1.element.1 : $0.offset < $1.offset }
            .map(\.element.0)
    }

    private func searchable(_ item: Item) -> (title: String, words: String) {
        switch item {
        case let .thread(key):
            return (lines[key]?.title ?? "", lines[key]?.line ?? "")
        case let .agent(id):
            return (transcripts[id]?.title ?? "", transcripts[id]?.kind ?? "")
        case let .run(id):
            return (runs[id]?.title ?? "", runs[id]?.line ?? "")
        default:
            return ("", "")
        }
    }

    // MARK: Rows

    private func age(_ item: Item) -> String {
        let at = activeMs(item)
        return at == .max || at == 0 ? "" : relativeTimeLabel(atMs: at, nowMs: nowMs())
    }

    private static func model(_ row: SubagentRow) -> String? {
        guard let id = row.model, !id.isEmpty else { return nil }
        let label = row.harness.map { modelLabel(harness: $0, model: id) } ?? id
        return label == id ? SubagentFormat.model(id) : label
    }

    private static func oneLine(_ text: String?) -> String? {
        guard let text else { return nil }
        let line = text.prefix(200).split(whereSeparator: \.isWhitespace).joined(separator: " ")
        guard line.contains(where: { "*`[~".contains($0) }) else { return line.isEmpty ? nil : line }
        let read = try? AttributedString(markdown: line, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))
        return read.map { String($0.characters) } ?? line
    }

    private static func dotted(_ parts: [String?]) -> String {
        parts.compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " \u{00B7} ")
    }

    private func elapsed(_ startedAtMs: Int64) -> String {
        ActivityRow.elapsed(Int((nowMs() - startedAtMs) / 1000))
    }

    private func row(_ item: Item, depth: Int = 0, inGroup: Bool = false) -> ActivityRow? {
        switch item {
        case let .thread(key):
            guard let line = lines[key] else { return nil }
            let badge: ActivityRow.Badge = switch line.mark {
            case .asks: .ask
            case .done: .done
            case .failed: .failed
            case .working: .working
            case .unseen: .unseen
            case .planned, .quiet: .none
            }
            let icon: ActivityRow.Icon = line.batch.isEmpty ? line.chatId.map { .harness(app.row($0)?.harness) } ?? .symbol("circle.dashed") : .symbol("square.stack")
            var out = ActivityRow(id: "companion-thread-\(line.chatId ?? key)", icon: icon, badge: badge, title: line.title, detail: Self.oneLine(line.line) ?? "", depth: depth)
            out.time = line.atMs.map { line.mark == .working ? elapsed($0) : relativeTimeLabel(atMs: $0, nowMs: nowMs()) } ?? ""
            out.opens = line.chatId != nil || !line.batch.isEmpty
            if !line.batch.isEmpty {
                out.count = line.batch.count
                out.trail = .unfolds(open: pane.groups.contains(key))
            } else if line.canStop {
                out.trail = .stop(id: "thread-stop")
            } else if !line.changes.isEmpty || line.canArchive {
                out.trail = .more(id: "thread-more")
            }
            return out
        case let .agent(id):
            guard let row = transcripts[id] else { return nil }
            var out = ActivityRow(id: "companion-agent", icon: .harness(harness), title: row.title, detail: Self.dotted([Self.model(row), row.kind]), depth: depth, opens: row.docId != nil)
            switch row.state {
            case .running:
                out.badge = .working
                out.detail = Self.dotted([Self.model(row), Self.oneLine(row.tail) ?? "Working"])
                out.time = elapsed(row.startedAtMs)
            case .failed:
                out.badge = .failed
                out.alarm = "Failed"
                out.time = age(item)
            case .done:
                out.badge = .done
                if out.detail.isEmpty { out.detail = "Finished" }
                out.time = age(item)
            }
            return out
        case let .run(id):
            guard let run = runs[id] else { return nil }
            let transcript = transcripts[id]
            var parts = run.line.components(separatedBy: " \u{00B7} ").dropFirst()
            let clock = run.state == .working ? parts.popFirst() : nil
            let model = transcript.flatMap(Self.model) ?? parts.first.map(SubagentFormat.model)
            let ordinal = "activity-run-\(runOrder.firstIndex(of: id) ?? 0)"
            var out = ActivityRow(id: ordinal, icon: .harness(run.delegated ? app.row(id)?.harness : harness), title: run.title, detail: Self.dotted([model, run.review]), depth: depth, opens: opens(run))
            switch run.state {
            case .working:
                out.badge = .working
                out.detail = Self.dotted([model, run.review, Self.oneLine(transcript?.tail)])
                out.time = transcript.map { elapsed($0.startedAtMs) } ?? Self.short(clock)
            case .completed: out.badge = .done
            case .failed:
                out.badge = .failed
                out.alarm = "Failed"
            case .stopped:
                out.badge = .stopped
                out.detail = Self.dotted(["Stopped", model])
            }
            if run.state != .working { out.time = age(item) }
            if run.canStop { out.trail = .stop(id: "\(ordinal)-stop") }
            return out
        case let .shell(id):
            guard let shell = shells[id] else { return nil }
            let ordinal = "activity-shell-\(shellOrder.firstIndex(of: id) ?? 0)"
            let parts = shell.line.components(separatedBy: " \u{00B7} ")
            return ActivityRow(id: ordinal, icon: .symbol("apple.terminal"), badge: .working, title: shell.label, mono: true, detail: "Background shell", time: Self.short(parts.last), trail: shell.canStop ? .stop(id: "\(ordinal)-stop") : .chevron)
        case .review:
            guard let review else { return nil }
            let diff = review.additions.flatMap { add in review.deletions.map { "+\(add) \u{2212}\($0)" } }
            return ActivityRow(id: "activity-review", icon: .symbol("checklist"), badge: review.busy ? .working : .none, title: review.label, detail: Self.dotted([diff, review.note]), trail: review.busy && review.stoppable ? .stop(id: "activity-review-stop") : .chevron)
        case let .terminal(id):
            guard let tab = terminals[id] else { return nil }
            let state = switch tab.phase {
            case .live, .connecting: "Live"
            case .reconnecting: "Reconnecting"
            case .exited, .gone: "Ended"
            }
            return ActivityRow(id: "companion-terminal", icon: .symbol("apple.terminal"), title: tab.name, mono: true, detail: Self.dotted([tab.folder, app.deviceName(tab.ref.deviceId)]), time: state, trail: .chevron)
        default:
            return nil
        }
    }

    private static func short(_ clock: String?) -> String {
        clock?.split(separator: " ").first.map(String.init) ?? ""
    }

    private func askFace(_ id: String) -> Face? {
        guard let line = chatLines[id] else { return nil }
        let ask = askers[id]?.ask
        let row = app.row(id)
        let when = line.atMs.map { "Asks \(elapsed($0)) ago" } ?? "Needs you"
        let device = row.flatMap { $0.deviceId == app.row(chatId)?.deviceId ? nil : $0.deviceName }
        let head = ActivityRow(id: "companion-thread-\(id)", icon: .harness(row?.harness), badge: .ask, title: line.title, detail: Self.dotted([when, device]))
        return .ask(ActivityAsk(row: head, ask: ask, preview: Self.oneLine(line.line) ?? "It has a question for you.", held: ask != nil && held[id]?.requestId == ask?.requestId))
    }

    // MARK: Keeping it current

    /// `head` is the row the person folded or unfolded: what stands under it moves as one piece.
    func refreshPane(animated: Bool, vanished: Bool = false, from head: Item? = nil) {
        guard !pane.leaving else { return }
        let next = layoutPane()
        let animates = animated && viewIfLoaded?.window != nil
        if animates, !vanished {
            let leaving = pane.items.filter { if case .ask = $0 { next.faces[$0] == nil } else { false } }
                .compactMap { dataSource.indexPath(for: $0).flatMap(collectionView.cellForItem) as? ActivityAskCell }
            if !leaving.isEmpty {
                pane.leaving = true
                let gone = leaving.map { $0.vanish() }.max() ?? 0
                DispatchQueue.main.asyncAfter(deadline: .now() + gone) { [weak self] in
                    self?.pane.leaving = false
                    self?.refreshPane(animated: true, vanished: true)
                }
                return
            }
        }
        let old = pane.faces
        let moved = next.items != pane.items
        let changed = next.items.filter { old[$0] != nil && old[$0] != next.faces[$0] && $0 != .search }
        let search = old[.search] != nil && old[.search] != next.faces[.search]
        pane.items = next.items
        pane.faces = next.faces
        for id in pane.answered where next.faces[.ask(id)] == nil {
            pane.answered.remove(id)
            if animates { Toast.show("Sent to \(app.row(id)?.title ?? "the thread")", in: view.window) }
        }
        if search, case let .search(count) = next.faces[.search], let path = dataSource.indexPath(for: .search) {
            (collectionView.cellForItem(at: path) as? ActivitySearchCell)?.configure(count: count, query: pane.query)
        }
        let reshaped = moved ? changed : changed.filter { item in
            guard isLight(old[item], next.faces[item]) else { return true }
            if let path = dataSource.indexPath(for: item), let cell = collectionView.cellForItem(at: path) { show(item, in: cell) }
            return false
        }
        guard moved || !reshaped.isEmpty else { return }
        var s = NSDiffableDataSourceSnapshot<Int, Item>()
        s.appendSections([0])
        s.appendItems(next.items)
        s.reconfigureItems(reshaped)
        guard moved, animates else { return dataSource.apply(s, animatingDifferences: false) }
        if UIAccessibility.isReduceMotionEnabled {
            UIView.transition(with: collectionView, duration: 0.12, options: [.transitionCrossDissolve, .allowUserInteraction]) { self.dataSource.apply(s, animatingDifferences: false) }
        } else {
            pane.motion?.finish()
            let motion: ListMotion<Int, Item>? = head.flatMap { ListFold(collectionView, dataSource, head: $0) } ?? ListMove(collectionView, dataSource, to: next.items)
            dataSource.apply(s, animatingDifferences: false)
            collectionView.layoutIfNeeded()
            pane.motion = motion
            motion?.play()
        }
    }

    /// A change that keeps the row's height, so its cell takes it without a new snapshot.
    private func isLight(_ old: Face?, _ next: Face?) -> Bool {
        switch (old, next) {
        case (.row, .row), (.summary, .summary): true
        case let (.ask(a), .ask(b)): a.ask == b.ask && a.preview == b.preview
        default: false
        }
    }

    func show(_ item: Item, in cell: UICollectionViewCell) {
        switch (pane.faces[item], cell) {
        case let (.row(face), cell as ActivityRowCell): cell.configure(face)
        case let (.ask(face), cell as ActivityAskCell): cell.configure(face)
        case let (.summary(counts, picked), cell as ActivitySummaryCell): cell.configure(counts, picked: picked)
        default: break
        }
    }

    private func bringToTop(_ item: Item) {
        guard let path = dataSource.indexPath(for: item), let frame = collectionView.layoutAttributesForItem(at: path)?.frame else { return }
        let inset = collectionView.adjustedContentInset
        let end = max(-inset.top, collectionView.contentSize.height + inset.bottom - collectionView.bounds.height)
        collectionView.setContentOffset(CGPoint(x: 0, y: max(-inset.top, min(end, frame.minY - 6))), animated: !UIAccessibility.isReduceMotionEnabled)
    }

    /// The head of a list that got shorter, when it is past the top.
    private func showHead(_ item: Item) {
        guard let path = dataSource.indexPath(for: item), let frame = collectionView.layoutAttributesForItem(at: path)?.frame,
              frame.minY < collectionView.contentOffset.y + collectionView.adjustedContentInset.top else { return }
        bringToTop(item)
    }

    func folds(_ item: Item) -> Bool {
        if case .heading(_, _, open: .some) = pane.faces[item] { true } else { false }
    }

    func selectInPane(_ item: Item) -> Bool {
        switch item {
        case let .fold(fold):
            let opens = !pane.open.contains(fold)
            if opens { pane.open.insert(fold) } else { pane.open.remove(fold) }
            pane.limits[fold.rawValue] = nil
            if fold == .done, !opens {
                view.endEditing(true)
                pane.query = ""
                pane.groups.formIntersection(lines.keys)
            }
            refreshPane(animated: true, from: item)
            if opens {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.24) { [weak self] in
                    guard let self, self.pane.open.contains(fold) else { return }
                    self.bringToTop(item)
                }
            }
        case let .heading(key):
            Self.folded[chatId, default: []].formSymmetricDifference([key])
            refreshPane(animated: true, vanished: true, from: item)
        case let .group(title):
            pane.groups.formSymmetricDifference([title])
            refreshPane(animated: true, from: item)
        case let .thread(key):
            guard lines[key]?.batch.isEmpty == false else { return false }
            pane.groups.formSymmetricDifference([key])
            refreshPane(animated: true, from: item)
        case let .more(list):
            if case .more(_, less: true) = pane.faces[item] {
                pane.limits[list] = nil
                refreshPane(animated: true)
                let head = Fold(rawValue: list).map(Item.fold) ?? .heading(list)
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.24) { [weak self] in self?.showHead(head) }
                return true
            }
            pane.limits[list] = list == Fold.failed.rawValue ? .max : (pane.limits[list] ?? Self.page) + 40
            refreshPane(animated: true)
        case .yoursCard:
            perform(.newThread)
        case let .ask(id):
            openSideChat?(id)
        default:
            return false
        }
        return true
    }

    private func stop(_ item: Item) {
        switch item {
        case let .run(id), let .shell(id): stopRun(id)
        case let .thread(key): lines[key]?.chatId.map(stopThread)
        case let .ask(id): stopThread(id)
        case .review: stopReview()
        default: break
        }
    }

    func stopSwipe(_ item: Item) -> UISwipeActionsConfiguration {
        let stop = UIContextualAction(style: .destructive, title: "Stop") { [weak self] _, _, done in
            self?.stop(item)
            done(true)
        }
        stop.image = UIImage(systemName: "stop.fill")
        return UISwipeActionsConfiguration(actions: [stop])
    }

    func followKeyboard() {
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardMoved), name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
    }

    @objc private func keyboardMoved(_ note: Notification) {
        guard let end = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect, let window = view.window else { return }
        let typing = collectionView.visibleCells.contains { ($0 as? ActivitySearchCell)?.typing == true }
        let covered = typing ? view.convert(view.bounds, to: window).maxY - end.minY : 0
        collectionView.contentInset.bottom = max(Self.paneFoot, covered - view.safeAreaInsets.bottom)
        // Room below the list keeps the field where it is as matches come and go.
        pane.room = covered > 0 ? max(0, view.bounds.height - covered - 58) : 0
        refreshPane(animated: false)
        if covered > 0 { bringToTop(.search) }
    }

    static let paneFoot: CGFloat = 26
}
