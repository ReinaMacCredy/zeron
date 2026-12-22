import UIKit

/// The Activity page of a chat's pane on iPhone: live work on top, finished work folded.
extension CompanionsViewController {
    enum Fold: String {
        case failed, done

        var title: String { rawValue.capitalized }
        var page: Int { self == .failed ? 4 : 8 }
    }

    enum Face: Equatable {
        case row(ActivityRow)
        case ask(ActivityAsk)
        case summary(ActivityCounts, picked: ActivityCounts.Kind?)
        case heading(String, adds: Bool)
        case sideCard(busy: Bool)
        case fold(Fold, count: Int, open: Bool, gap: CGFloat)
        case search(count: Int)
        case more(String)
        case note(title: String?, detail: String)
        case room(CGFloat)
    }

    struct PaneState {
        var items: [Item] = []
        var faces: [Item: Face] = [:]
        /// The one kind of work the page shows, picked by its count.
        var picked: ActivityCounts.Kind?
        var open: Set<Fold> = []
        var limits: [Fold: Int] = [:]
        var groups: Set<String> = []
        var query = ""
        var room: CGFloat = 0
        var lastActive: [String: Int64] = [:]
        var answered: Set<String> = []
        var leaving = false
        var stale = false
    }

    private struct Buckets {
        var asking: [String] = []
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
        }
        let ask = UICollectionView.CellRegistration<ActivityAskCell, Item> { [weak self] cell, _, item in
            guard let self, case let .ask(face) = self.pane.faces[item], case let .ask(id) = item else { return }
            cell.configure(face)
            cell.onAnswer = { [weak self] in self?.answer(id, $0) }
        }
        let summary = UICollectionView.CellRegistration<ActivitySummaryCell, Item> { [weak self] cell, _, item in
            if case let .summary(counts, picked) = self?.pane.faces[item] { cell.configure(counts, picked: picked) }
            cell.onPick = { [weak self] in self?.pick($0) }
        }
        let heading = UICollectionView.CellRegistration<ActivityHeadingCell, Item> { [weak self] cell, _, item in
            guard let self, case let .heading(text, adds) = self.pane.faces[item] else { return }
            cell.configure(text, add: adds ? self.addButton(item) : nil)
        }
        let card = UICollectionView.CellRegistration<ActivitySideCard, Item> { [weak self] cell, _, item in
            guard let self, case let .sideCard(busy) = self.pane.faces[item] else { return }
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
                self.pane.limits[.done] = nil
                self.refreshPane(animated: false)
            }
        }
        let more = UICollectionView.CellRegistration<ActivityMoreCell, Item> { [weak self] cell, _, item in
            guard case let .more(text) = self?.pane.faces[item], case let .more(fold) = item else { return }
            cell.configure(text, id: "activity-more-\(fold.rawValue)")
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
            case .sideCard: cv.dequeueConfiguredReusableCell(using: card, for: path, item: item)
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
        if item == .heading(.terminals) {
            button.addAction(UIAction { [weak self] _ in self?.perform(.newTerminal) }, for: .touchUpInside)
            button.accessibilityLabel = "New terminal"
            button.accessibilityIdentifier = "companions-add-terminals"
            return button
        }
        button.menu = UIMenu(children: [
            UIAction(title: "New side chat", image: UIImage(systemName: "bubble.left.and.text.bubble.right")) { [weak self] _ in self?.perform(.newSideChat) },
            UIAction(title: "Fork this chat", image: UIImage(systemName: "arrow.triangle.branch")) { [weak self] _ in self?.perform(.fork) },
            UIMenu(options: .displayInline, children: [
                UIAction(title: "New terminal", image: UIImage(systemName: "apple.terminal")) { [weak self] _ in self?.perform(.newTerminal) },
            ]),
        ])
        button.showsMenuAsPrimaryAction = true
        button.accessibilityLabel = "Add side chat or terminal"
        button.accessibilityIdentifier = "companions-add-sideChats"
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
        for id in kidOrder {
            guard let row = delegated[id] else { continue }
            if row.state == .running, row.asks { b.asking.append(id) } else { place(.delegated(id), row.state) }
        }
        for id in earlier {
            if let row = transcripts[id] { place(.agent(id), row.state) }
        }
        return b
    }

    private func addPicked(_ kind: ActivityCounts.Kind, _ b: Buckets, _ add: (Item, Face?) -> Void) {
        switch kind {
        case .asking:
            for id in b.asking { add(.ask(id), askFace(id)) }
        case .working:
            add(.heading(.agents), .heading("Working", adds: false))
            for item in b.working { add(item, row(item, depth: b.depths[item] ?? 0).map(Face.row)) }
        case .shells:
            add(.heading(.agents), .heading("Shells", adds: false))
            for id in shellOrder { add(.shell(id), row(.shell(id)).map(Face.row)) }
        case .failed:
            add(.heading(.agents), .heading("Failed", adds: false))
            for item in newestFirst(b.failed) { add(item, row(item).map(Face.row)) }
        case .done:
            add(.heading(.agents), .heading("Done", adds: false))
            if b.done.count > Fold.done.page || !pane.query.isEmpty { add(.search, .search(count: b.done.count)) }
            addDone(b.done, add)
            if pane.room > 0 { add(.room, .room(pane.room)) }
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
        let counts = ActivityCounts(asking: b.asking.count, working: b.working.count, shells: shellOrder.count, failed: b.failed.count, done: b.done.count)
        if !counts.parts.contains(where: { $0.kind == pane.picked }) { pane.picked = nil }
        if counts != ActivityCounts() { add(.summary, .summary(counts, picked: pane.picked)) }
        if let picked = pane.picked {
            addPicked(picked, b, add)
            return (items, faces)
        }
        for id in b.asking { add(.ask(id), askFace(id)) }
        if !b.working.isEmpty || !shellOrder.isEmpty {
            add(.heading(.agents), .heading("Working", adds: false))
            for item in b.working { add(item, row(item, depth: b.depths[item] ?? 0).map(Face.row)) }
            for id in shellOrder { add(.shell(id), row(.shell(id)).map(Face.row)) }
        } else if b.asking.isEmpty {
            if counts == ActivityCounts(), review == nil, terminals.isEmpty, sides.isEmpty {
                add(.calm, .note(title: "Nothing running", detail: "Agents and shells this chat starts show up here."))
            } else {
                add(.heading(.agents), .heading("Nothing running", adds: false))
            }
        }
        if review != nil {
            add(.heading(.review), .heading("Review", adds: false))
            add(.review, row(.review).map(Face.row))
        }
        if !terminalOrder.isEmpty {
            add(.heading(.terminals), .heading("Terminals", adds: true))
            for id in terminalOrder { add(.terminal(id), row(.terminal(id)).map(Face.row)) }
        }
        if sideOrder.isEmpty {
            add(.sideCard, .sideCard(busy: forking))
        } else {
            add(.heading(.sideChats), .heading(forking ? "Forking\u{2026}" : "Side chats", adds: true))
            for id in sideOrder { add(.sideChat(id), row(.sideChat(id)).map(Face.row)) }
        }
        let gap: CGFloat = sideOrder.isEmpty ? 0 : 12
        if !b.failed.isEmpty {
            let open = pane.open.contains(.failed)
            add(.fold(.failed), .fold(.failed, count: b.failed.count, open: open, gap: gap))
            if open {
                let limit = pane.limits[.failed] ?? Fold.failed.page
                for item in newestFirst(b.failed).prefix(limit) { add(item, row(item).map(Face.row)) }
                if b.failed.count > limit { add(.more(.failed), .more("Show \(b.failed.count - limit) more")) }
            }
        }
        if !b.done.isEmpty {
            let open = pane.open.contains(.done)
            add(.fold(.done), .fold(.done, count: b.done.count, open: open, gap: b.failed.isEmpty ? gap : 0))
            if open {
                if b.done.count > Fold.done.page || !pane.query.isEmpty { add(.search, .search(count: b.done.count)) }
                addDone(b.done, add)
                if pane.room > 0 { add(.room, .room(pane.room)) }
            }
        }
        return (items, faces)
    }

    private func addDone(_ done: [Item], _ add: (Item, Face?) -> Void) {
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
        let limit = pane.limits[.done] ?? Fold.done.page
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
        if titles.count > limit { add(.more(.done), .more("Show more")) }
    }

    private func activeMs(_ item: Item) -> Int64 {
        switch item {
        case let .delegated(id): pane.lastActive[id] ?? delegated[id]?.startedAtMs ?? 0
        case let .agent(id), let .run(id): pane.lastActive[id] ?? transcripts[id]?.startedAtMs ?? .max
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
        case let .delegated(id):
            let row = delegated[id]
            return (row?.title ?? "", [row?.kind, row?.deviceName, row?.model].compactMap { $0 }.joined(separator: " "))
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
        return line.isEmpty ? nil : line
    }

    private static func dotted(_ parts: [String?]) -> String {
        parts.compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " \u{00B7} ")
    }

    private func elapsed(_ startedAtMs: Int64) -> String {
        ActivityRow.elapsed(Int((nowMs() - startedAtMs) / 1000))
    }

    private func row(_ item: Item, depth: Int = 0, inGroup: Bool = false) -> ActivityRow? {
        switch item {
        case let .delegated(id):
            guard let row = delegated[id] else { return nil }
            var out = ActivityRow(id: "companion-delegated-\(id)", icon: .harness(row.harness), title: row.title, detail: Self.dotted([row.kind, row.deviceName]), depth: depth)
            switch row.state {
            case .running:
                out.badge = .working
                out.detail = Self.dotted([Self.model(row), row.deviceName, Self.oneLine(row.tail) ?? "Working"])
                out.time = elapsed(row.startedAtMs)
                out.trail = .stop(id: "delegated-stop")
            case .failed:
                out.badge = .failed
                out.alarm = "Failed"
                out.detail = Self.dotted([row.deviceName, Self.oneLine(row.tail)])
                out.time = age(item)
            case .done:
                out.badge = .done
                if inGroup { out.detail = Self.dotted([row.deviceName, Self.oneLine(row.tail) ?? row.kind]) }
                out.time = age(item)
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
        case let .sideChat(id):
            guard let vm = sides[id] else { return nil }
            let badge: ActivityRow.Badge = switch vm.status {
            case .working: .working
            case .awaiting: .ask
            case .errored: .failed
            case .completed: vm.unseen ? .done : .none
            case .idle, .woke: .none
            }
            return ActivityRow(id: "companion-side-chat", icon: .harness(vm.harness), badge: vm.sendFailed ? .failed : badge, title: vm.title, detail: SessionCell.corner(vm)?.word ?? "Side chat", time: vm.timeLabel, trail: .chevron)
        default:
            return nil
        }
    }

    private static func short(_ clock: String?) -> String {
        clock?.split(separator: " ").first.map(String.init) ?? ""
    }

    private func askFace(_ id: String) -> Face? {
        guard let row = delegated[id] else { return nil }
        let ask = askers[id]?.ask
        let when = pane.lastActive[id].map { "Asks \(elapsed($0)) ago" } ?? "Needs you"
        let head = ActivityRow(id: "companion-delegated-\(id)", icon: .harness(row.harness), badge: .ask, title: row.title, detail: Self.dotted([when, Self.model(row), row.deviceName]))
        return .ask(ActivityAsk(row: head, ask: ask, preview: Self.oneLine(row.tail) ?? "It has a question for you.", held: ask != nil && held[id]?.requestId == ask?.requestId))
    }

    // MARK: Keeping it current

    func refreshPane(animated: Bool, vanished: Bool = false) {
        guard !pane.leaving else { return }
        let next = layoutPane()
        let animates = animated && viewIfLoaded?.window != nil
        if animates, !vanished {
            let leaving = pane.items.filter { if case .ask = $0 { next.faces[$0] == nil } else { false } }
                .compactMap { dataSource.indexPath(for: $0).flatMap(collectionView.cellForItem) as? ActivityAskCell }
            if !leaving.isEmpty {
                pane.leaving = true
                leaving.forEach { $0.vanish() }
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.21) { [weak self] in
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
            if animates { Toast.show("Answered. It keeps going", in: view.window) }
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
        var s = NSDiffableDataSourceSnapshot<Section, Item>()
        s.appendSections([.agents])
        s.appendItems(next.items)
        s.reconfigureItems(reshaped)
        guard moved, animates else { return dataSource.apply(s, animatingDifferences: false) }
        if UIAccessibility.isReduceMotionEnabled {
            UIView.transition(with: collectionView, duration: 0.12, options: [.transitionCrossDissolve, .allowUserInteraction]) { self.dataSource.apply(s, animatingDifferences: false) }
        } else {
            ActivityMotion.run(0.28) { self.dataSource.apply(s, animatingDifferences: true) }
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

    func selectInPane(_ item: Item) -> Bool {
        switch item {
        case let .fold(fold):
            let opens = !pane.open.contains(fold)
            if opens { pane.open.insert(fold) } else { pane.open.remove(fold) }
            pane.limits[fold] = nil
            if fold == .done, !opens {
                view.endEditing(true)
                pane.query = ""
                pane.groups = []
            }
            refreshPane(animated: true)
            if opens {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.24) { [weak self] in
                    guard let self, self.pane.open.contains(fold) else { return }
                    self.bringToTop(item)
                }
            }
        case let .group(title):
            pane.groups.formSymmetricDifference([title])
            refreshPane(animated: true)
        case let .more(fold):
            pane.limits[fold] = fold == .failed ? .max : (pane.limits[fold] ?? fold.page) + 40
            refreshPane(animated: true)
        case .sideCard:
            perform(.newSideChat)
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
        case let .delegated(id), let .ask(id): stopDelegated(id)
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

    func paneAnchor(_ section: Section) -> Item? {
        if pane.picked != nil {
            pane.picked = nil
            refreshPane(animated: false)
        }
        let wanted: Item = switch section {
        case .needsYou: .summary
        case .agents, .chats: .heading(.agents)
        case .terminals: .heading(.terminals)
        case .sideChats: sideOrder.isEmpty ? .sideCard : .heading(.sideChats)
        case .review: .heading(.review)
        case .earlier: pane.faces[.fold(.done)] == nil ? .fold(.failed) : .fold(.done)
        }
        return pane.faces[wanted] == nil ? nil : wanted
    }

    func followKeyboard() {
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardMoved), name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
    }

    @objc private func keyboardMoved(_ note: Notification) {
        guard let end = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect, let window = view.window else { return }
        let covered = view.convert(view.bounds, to: window).maxY - end.minY
        collectionView.contentInset.bottom = max(Self.paneFoot, covered - view.safeAreaInsets.bottom)
        // Room below the list keeps the field where it is as matches come and go.
        pane.room = covered > 0 ? max(0, view.bounds.height - covered - 58) : 0
        refreshPane(animated: false)
        if covered > 0 { bringToTop(.search) }
    }

    static let paneFoot: CGFloat = 26
}
