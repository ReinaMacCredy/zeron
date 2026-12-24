import UIKit

/// What a search found, in groups under one field. The phone answers for its own at once; the words in threads and the
/// files come in later, from the computers that have them.
final class SearchResults: UIView, UICollectionViewDelegate {
    enum Target {
        case thread(String)
        case message(String, MessagePlace)
        case project(String)
    }

    private enum Group: Int {
        case threads, messages, projects, tasks, files, docs

        var title: String {
            switch self {
            case .threads: "Threads"
            case .messages: "In messages"
            case .projects: "Projects"
            case .tasks: "Tasks"
            case .files: "Files"
            case .docs: "Docs"
            }
        }

        var room: Int {
            switch self {
            case .threads, .messages: 6
            case .files: 5
            case .projects, .tasks, .docs: 3
            }
        }
    }

    private enum Item: Hashable {
        case head(Group)
        case hit(Group, String)
        case wait(Int)
        case more(Group)
        case note
    }

    private struct Head: Equatable {
        var count: Int?
        var working = false
    }

    private static let pause: Duration = .milliseconds(400)

    var onOpen: ((Target) -> Void)?
    weak var host: UIViewController?
    private let app: AppModel
    private var collectionView: UICollectionView!
    private var dataSource: UICollectionViewDiffableDataSource<Int, Item>!
    private let nothing = UILabel()
    private var token: AnyObject?

    private var query = ""
    private var words: [String] = []
    private var found: SearchGroups?
    private var messages: [MessageHit] = []
    private var files: [FileHit] = []
    private var walk: MessageSearch?
    private var walking = false
    private var moreMessages = false
    private var silent: [String] = []
    private var room: [Group: Int] = [:]
    private var tasks: [Task<Void, Never>] = []
    private var heads: [Group: Head] = [:]
    private var rows: [Item: SearchRow] = [:]
    private var note = ""

    init(app: AppModel) {
        self.app = app
        super.init(frame: .zero)
        var config = UICollectionLayoutListConfiguration(appearance: .plain)
        config.backgroundColor = .clear
        config.showsSeparators = false
        collectionView = UICollectionView(frame: .zero, collectionViewLayout: UICollectionViewCompositionalLayout.list(using: config))
        collectionView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        collectionView.backgroundColor = .clear
        collectionView.alwaysBounceVertical = true
        collectionView.showsVerticalScrollIndicator = false
        collectionView.keyboardDismissMode = .interactive
        collectionView.contentInsetAdjustmentBehavior = .never
        collectionView.contentInset = UIEdgeInsets(top: 6, left: 0, bottom: 20, right: 0)
        collectionView.delegate = self
        collectionView.accessibilityIdentifier = "search-results"
        addSubview(collectionView)
        nothing.font = Fonts.ui(.sansMedium, TypeScale.size(16.5))
        nothing.textColor = Palette.secondary
        nothing.textAlignment = .center
        nothing.numberOfLines = 3
        nothing.isHidden = true
        nothing.accessibilityIdentifier = "search-nothing"
        addSubview(nothing)

        let head = UICollectionView.CellRegistration<SearchHeadCell, Item> { [weak self] cell, _, item in
            guard let self, case let .head(group) = item, let head = self.heads[group] else { return }
            cell.configure(group.title, count: head.count, working: head.working)
        }
        let row = UICollectionView.CellRegistration<SearchRowCell, Item> { [weak self] cell, _, item in
            guard let row = self?.rows[item] else { return }
            cell.configure(row)
        }
        let wait = UICollectionView.CellRegistration<SearchWaitCell, Item> { cell, _, item in
            if case let .wait(index) = item { cell.configure(index) }
        }
        let line = UICollectionView.CellRegistration<UICollectionViewListCell, Item> { [weak self] cell, _, item in
            var c = UIListContentConfiguration.cell()
            c.text = item == .note ? self?.note : "Show more"
            c.textProperties.font = Fonts.ui(item == .note ? .sans : .sansMedium, TypeScale.size(13.5))
            c.textProperties.color = item == .note ? Palette.tertiary : Palette.accent
            c.directionalLayoutMargins = NSDirectionalEdgeInsets(top: item == .note ? 18 : 7, leading: item == .note ? 20 : SearchRowCell.lead, bottom: 9, trailing: 20)
            cell.contentConfiguration = c
            cell.backgroundConfiguration = .clear()
            cell.accessibilityTraits = item == .note ? .staticText : .button
            if case let .more(group) = item { cell.accessibilityIdentifier = "search-more-\(group)" }
        }
        dataSource = UICollectionViewDiffableDataSource(collectionView: collectionView) { cv, path, item in
            switch item {
            case .head: cv.dequeueConfiguredReusableCell(using: head, for: path, item: item)
            case .hit: cv.dequeueConfiguredReusableCell(using: row, for: path, item: item)
            case .wait: cv.dequeueConfiguredReusableCell(using: wait, for: path, item: item)
            case .more, .note: cv.dequeueConfiguredReusableCell(using: line, for: path, item: item)
            }
        }
        token = app.observe { [weak self] in
            guard let self, !self.query.isEmpty, self.window != nil else { return }
            self.look()
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        collectionView.frame = bounds
        nothing.frame = CGRect(x: 30, y: bounds.midY - 32, width: max(0, bounds.width - 60), height: 64)
    }

    // MARK: Asking

    func search(_ text: String) {
        let next = text.trimmingCharacters(in: .whitespaces)
        guard next != query else { return }
        query = next
        words = next.split(separator: " ").map { Self.plain(String($0)) }
        tasks.forEach { $0.cancel() }
        tasks = []
        room = [:]
        silent = []
        walk = nil
        moreMessages = false
        guard !next.isEmpty else {
            found = nil
            messages = []
            files = []
            walking = false
            return show(animated: false)
        }
        // What still fits stays until the computers answer for the new words.
        messages.removeAll { hit in !words.allSatisfy { Self.has(hit.snippet, $0) } }
        files.removeAll { file in !words.allSatisfy { Self.has(file.path, $0) } }
        walking = next.count > 1
        look()
        guard walking, let client = app.client else { return }
        tasks.append(Task { [weak self] in
            try? await Task.sleep(for: Self.pause)
            guard !Task.isCancelled, let self else { return }
            self.walk = client.searchMessages(query: next)
            self.read(fresh: true)
            let files = await client.searchRecentFiles(query: next)
            guard !Task.isCancelled else { return }
            self.files = files
            self.show(animated: true)
        })
    }

    /// The threads, projects, tasks and docs, from what the phone holds.
    private func look() {
        guard let client = app.client else { return }
        let asked = query
        Task { [weak self] in
            let found = await Task.detached(priority: .userInitiated) { client.searchGroups(query: asked, threads: 60) }.value
            guard let self, self.query == asked else { return }
            self.found = found
            self.show(animated: false)
        }
    }

    /// Reads on through the threads until there is more than what shows.
    private func read(fresh: Bool = false) {
        guard let walk else { return }
        walking = true
        tasks.append(Task { [weak self] in
            var fresh = fresh
            while !Task.isCancelled {
                let page = await walk.next()
                guard !Task.isCancelled, let self else { return }
                if fresh { self.messages = [] }
                fresh = false
                self.messages += page.hits
                self.silent += page.unreached.filter { !self.silent.contains($0) }
                self.moreMessages = page.more
                self.walking = page.more && self.messages.count <= self.room(.messages)
                self.show(animated: true)
                if !self.walking { return }
            }
        })
    }

    private func room(_ group: Group) -> Int { room[group] ?? group.room }

    // MARK: Showing

    private func show(animated: Bool) {
        var items: [Item] = []
        let before = rows, headsBefore = heads
        rows = [:]
        heads = [:]
        func add(_ group: Group, _ hits: [(id: String, row: () -> SearchRow)], whole: Bool = true) {
            let waits = group == .messages && walking && hits.isEmpty
            guard !hits.isEmpty || waits else { return }
            heads[group] = Head(count: whole ? hits.count : nil, working: group == .messages && walking)
            items.append(.head(group))
            for hit in hits.prefix(room(group)) {
                let item = Item.hit(group, hit.id)
                rows[item] = hit.row()
                items.append(item)
            }
            if waits { items += [.wait(0), .wait(1)] }
            if hits.count > room(group) { items.append(.more(group)) }
        }
        if let found {
            add(.threads, found.threads.map { hit in (hit.session.id, { self.thread(hit) }) })
        }
        add(.messages, messages.map { hit in (hit.chatId, { self.message(hit) }) }, whole: !walking && !moreMessages)
        if let found {
            add(.projects, found.projects.map { p in (p.id, { self.project(p) }) })
            add(.tasks, found.tasks.map { t in (t.id, { self.task(t) }) })
        }
        add(.files, files.map { f in (f.deviceId + "\n" + f.projectId + "\n" + f.path, { self.file(f) }) })
        if let found {
            add(.docs, found.docs.map { d in (d.id, { self.doc(d) }) })
        }
        let done = found != nil && !walking && !query.isEmpty
        note = done && query.count > 1 ? silence() : ""
        if !note.isEmpty { items.append(.note) }
        nothing.text = "Nothing for “\(query)”"
        nothing.isHidden = !done || !rows.isEmpty

        var next = NSDiffableDataSourceSnapshot<Int, Item>()
        next.appendSections([0])
        next.appendItems(items)
        let old = Set(dataSource.snapshot().itemIdentifiers)
        next.reconfigureItems(items.filter { item in
            guard old.contains(item) else { return false }
            if case let .head(group) = item { return heads[group] != headsBefore[group] }
            return item == .note || rows[item] != before[item]
        })
        dataSource.apply(next, animatingDifferences: animated && window != nil && !UIAccessibility.isReduceMotionEnabled)
    }

    private func silence() -> String {
        func names(_ all: [String]) -> String {
            all.count > 2 ? "\(all.count) computers" : all.joined(separator: " and ")
        }
        var lines: [String] = []
        if let off = found?.off, !off.isEmpty {
            lines.append(off.count == 1 ? "\(off[0]) is offline, so its messages and files are not searched." : "\(names(off)) are offline, so their messages and files are not searched.")
        }
        if !silent.isEmpty { lines.append("\(names(silent)) did not answer, so some messages may be missing.") }
        return lines.joined(separator: " ")
    }

    private var titleFont: UIFont { Fonts.ui(.sansMedium, TypeScale.size(16.5)) }
    private var detailFont: UIFont { Fonts.ui(.sans, TypeScale.size(13.5)) }

    private func thread(_ hit: SearchHit) -> SearchRow {
        let row = AppModel.vm(hit.session)
        let detail: NSMutableAttributedString
        if hit.field == .preview, let last = hit.session.preview {
            detail = marked(last, detailFont, Palette.secondary)
        } else {
            detail = marked(row.projectName, detailFont, Palette.secondary)
            if let branch = row.branch, !branch.isEmpty { detail.append(marked(" · " + branch, detailFont, Palette.secondary)) }
        }
        return SearchRow(icon: brand(row), title: marked(row.title, titleFont, Palette.text), detail: detail, time: row.timeLabel, identifier: "session-\(row.id)")
    }

    private func message(_ hit: MessageHit) -> SearchRow {
        let row = app.row(hit.chatId).map(AppModel.vm)
        let who = hit.fromPerson ? "You" : app.row(hit.chatId)?.harnessLabel ?? "Agent"
        let detail = NSMutableAttributedString(string: who + ": ", attributes: [.font: Fonts.ui(.sansMedium, TypeScale.size(13.5)), .foregroundColor: Palette.secondary])
        detail.append(marked(hit.snippet, detailFont, Palette.secondary))
        let time = relativeTimeLabel(atMs: hit.createdAtMs, nowMs: Int64(Date().timeIntervalSince1970 * 1000))
        return SearchRow(icon: row.flatMap(brand), title: NSAttributedString(string: row?.title ?? "Thread", attributes: [.font: titleFont, .foregroundColor: Palette.text]), detail: detail, lines: 2, time: time, identifier: "message-\(hit.chatId)")
    }

    private func project(_ hit: ProjectHit) -> SearchRow {
        let threads = "\(hit.threads) thread\(hit.threads == 1 ? "" : "s")"
        return plain("folder", marked(hit.name, titleFont, Palette.text), [hit.deviceName, threads].compactMap { $0 }.joined(separator: " · "), "project-\(hit.id)")
    }

    private func task(_ row: TaskRow) -> SearchRow {
        plain("checklist", marked(row.title, titleFont, Palette.text), [row.word, row.project?.name].compactMap { $0 }.joined(separator: " · "), "task-\(row.id)")
    }

    private func file(_ hit: FileHit) -> SearchRow {
        let path = hit.path as NSString
        let place = [path.deletingLastPathComponent, hit.projectName, hit.deviceName].filter { !$0.isEmpty }.joined(separator: " · ")
        return plain("doc", marked(path.lastPathComponent, titleFont, Palette.text), place, "file-\(hit.path)")
    }

    private func doc(_ hit: DocsHit) -> SearchRow {
        plain("book", marked(hit.title, titleFont, Palette.text), hit.snippet, "doc-\(hit.id)")
    }

    private func plain(_ symbol: String, _ title: NSAttributedString, _ detail: String, _ identifier: String) -> SearchRow {
        let icon = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: TypeScale.size(17), weight: .medium))
        return SearchRow(icon: icon, title: title, detail: marked(detail, detailFont, Palette.secondary), identifier: identifier)
    }

    private func brand(_ row: SessionRowVM) -> UIImage? {
        let own = InstanceIcons.shared.icon(deviceId: row.deviceId, instanceId: row.instanceId, client: app.client)
        return BrandMarks.stack(row.marks.isEmpty ? [row.harness ?? "claude-code"] : row.marks, side: SearchRowCell.icon, tint: Palette.text.resolvedColor(with: traitCollection), current: own)
    }

    /// The core reads đ as d, which Foundation does not.
    private static func plain(_ text: String) -> String {
        text.replacingOccurrences(of: "đ", with: "d").replacingOccurrences(of: "Đ", with: "D")
    }

    private static func has(_ text: String, _ word: String) -> Bool {
        plain(text).range(of: word, options: [.caseInsensitive, .diacriticInsensitive]) != nil
    }

    private func marked(_ text: String, _ font: UIFont, _ color: UIColor) -> NSMutableAttributedString {
        let out = NSMutableAttributedString(string: text, attributes: [.font: font, .foregroundColor: color])
        let plain = Self.plain(text) as NSString
        for word in words {
            var from = 0
            while from < plain.length {
                let hit = plain.range(of: word, options: [.caseInsensitive, .diacriticInsensitive], range: NSRange(location: from, length: plain.length - from))
                guard hit.length > 0 else { break }
                out.addAttributes([.backgroundColor: Palette.accentSoft, .foregroundColor: Palette.text], range: hit)
                from = hit.upperBound
            }
        }
        return out
    }

    // MARK: Opening

    func collectionView(_ collectionView: UICollectionView, shouldSelectItemAt path: IndexPath) -> Bool {
        switch dataSource.itemIdentifier(for: path) {
        case .hit, .more: true
        case .head, .wait, .note, nil: false
        }
    }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt path: IndexPath) {
        collectionView.deselectItem(at: path, animated: true)
        switch dataSource.itemIdentifier(for: path) {
        case let .more(group):
            room[group] = room(group) + 20
            if group == .messages, !walking, moreMessages, messages.count <= room(.messages) { read() }
            show(animated: true)
        case let .hit(group, id):
            open(group, id)
        case .head, .wait, .note, nil:
            break
        }
    }

    private func open(_ group: Group, _ id: String) {
        guard let host else { return }
        window?.endEditing(true)
        switch group {
        case .threads:
            onOpen?(.thread(id))
        case .messages:
            guard let hit = messages.first(where: { $0.chatId == id }) else { return }
            onOpen?(.message(id, MessagePlace(entry: hit.entryId, words: words.joined(separator: " "))))
        case .projects:
            onOpen?(.project(id))
        case .tasks:
            TaskSheetViewController.present(app: app, taskId: id, from: host) { [weak self] chat in self?.onOpen?(.thread(chat)) }
        case .files:
            guard let client = app.client, let hit = files.first(where: { $0.deviceId + "\n" + $0.projectId + "\n" + $0.path == id }) else { return }
            let name = (hit.path as NSString).lastPathComponent
            FilePreviewController.open(name: name, path: hit.path, from: host, fetch: { path in
                try await client.readProjectFile(deviceId: hit.deviceId, spaceId: hit.projectId, path: path)
            }, showText: { [weak host] text in
                if let host { FileViewerController.present(title: name, path: hit.path, text: text, from: host) }
            })
        case .docs:
            guard let doc = found?.docs.first(where: { $0.id == id }) else { return }
            host.presentPageSheet(DocArticleViewController(id: id, title: doc.title))
        }
    }

    func collectionView(_ collectionView: UICollectionView, contextMenuConfigurationForItemsAt paths: [IndexPath], point: CGPoint) -> UIContextMenuConfiguration? {
        guard let path = paths.first, case let .hit(group, id) = dataSource.itemIdentifier(for: path), group == .threads || group == .messages,
              let row = app.row(id) else { return nil }
        let app = app
        return UIContextMenuConfiguration(identifier: id as NSString, previewProvider: { SessionPreviewController(row: row, steps: app.frontPage.nested[id]?.count ?? 0) }) { [weak self] _ in
            let delete = UIAction(title: "Delete", image: UIImage(systemName: "trash"), attributes: .destructive) { _ in self?.host?.confirmDelete(app: app, id) {} }
            guard !row.archived else {
                return UIMenu(children: [UIAction(title: "Unarchive", image: UIImage(systemName: "tray.and.arrow.up")) { _ in app.unarchive(id) }, delete])
            }
            return UIMenu(children: [
                UIAction(title: row.pinned ? "Unpin" : "Pin", image: UIImage(systemName: row.pinned ? "pin.slash" : "pin")) { _ in app.setPinned(id, !row.pinned) },
                UIAction(title: "Archive", image: UIImage(systemName: "archivebox")) { _ in app.archive(id) },
                delete,
            ])
        }
    }
}

/// A message a search found, and the words that found it.
struct MessagePlace {
    let entry: String
    let words: String
}

struct SearchRow: Equatable {
    var icon: UIImage?
    var title: NSAttributedString
    var detail: NSAttributedString
    var lines = 1
    var time = ""
    var identifier: String
}

private final class SearchHeadCell: UICollectionViewListCell {
    private let title = UILabel()
    private let count = UILabel()
    private let glyph = StatusGlyph()

    override init(frame: CGRect) {
        super.init(frame: frame)
        title.textColor = Palette.secondary
        count.textColor = Palette.tertiary
        for v in [title, count, glyph] as [UIView] { contentView.addSubview(v) }
        backgroundConfiguration = .clear()
        accessibilityTraits = .header
        isAccessibilityElement = true
    }

    required init?(coder: NSCoder) { fatalError() }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = SectionHeaderCell.height
        return attrs
    }

    func configure(_ text: String, count: Int?, working: Bool) {
        title.font = Fonts.ui(.sansSemibold, TypeScale.size(13.5))
        self.count.font = Fonts.ui(.sansMedium, TypeScale.size(13.5))
        title.text = text
        self.count.text = working ? nil : count.map(String.init)
        glyph.kind = working ? .spinner : .none
        glyph.isHidden = !working
        accessibilityLabel = [text, count.map(String.init)].compactMap { $0 }.joined(separator: ", ")
        accessibilityValue = working ? "Searching" : nil
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let h: CGFloat = 20, y = contentView.bounds.height - h - 4
        title.frame = CGRect(x: 20, y: y, width: ceil(title.intrinsicContentSize.width), height: h)
        count.frame = CGRect(x: title.frame.maxX + 7, y: y, width: ceil(count.intrinsicContentSize.width), height: h)
        glyph.frame = CGRect(x: title.frame.maxX + 8, y: y + 5, width: 10, height: 10)
    }
}

private final class SearchRowCell: UICollectionViewListCell {
    static var icon: CGFloat { (20 * TypeScale.factor).rounded() }
    static var lead: CGFloat { 20 + icon + 13 }
    private let icon = UIImageView()
    private let title = UILabel()
    private let detail = UILabel()
    private let time = UILabel()
    private var wide: NSLayoutConstraint!

    override init(frame: CGRect) {
        super.init(frame: frame)
        icon.contentMode = .scaleAspectFit
        icon.tintColor = Palette.secondary
        time.textColor = Palette.tertiary
        time.setContentHuggingPriority(.required, for: .horizontal)
        time.setContentCompressionResistancePriority(.required, for: .horizontal)
        for v in [icon, title, detail, time] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(v)
        }
        wide = icon.widthAnchor.constraint(equalToConstant: Self.icon)
        NSLayoutConstraint.activate([
            icon.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 20),
            icon.centerYAnchor.constraint(equalTo: title.centerYAnchor),
            wide,
            icon.heightAnchor.constraint(equalTo: icon.widthAnchor),
            title.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 8),
            title.leadingAnchor.constraint(equalTo: icon.trailingAnchor, constant: 13),
            title.trailingAnchor.constraint(lessThanOrEqualTo: time.leadingAnchor, constant: -10),
            time.firstBaselineAnchor.constraint(equalTo: title.firstBaselineAnchor),
            time.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -20),
            detail.topAnchor.constraint(equalTo: title.bottomAnchor, constant: 3),
            detail.leadingAnchor.constraint(equalTo: title.leadingAnchor),
            detail.trailingAnchor.constraint(lessThanOrEqualTo: contentView.trailingAnchor, constant: -20),
            detail.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -8),
        ])
        isAccessibilityElement = true
        accessibilityTraits = .button
    }

    required init?(coder: NSCoder) { fatalError() }

    override func updateConfiguration(using state: UICellConfigurationState) {
        backgroundConfiguration = SessionCell.background(state, current: false)
    }

    func configure(_ row: SearchRow) {
        wide.constant = Self.icon
        icon.image = row.icon
        title.attributedText = row.title
        title.lineBreakMode = .byTruncatingTail
        detail.numberOfLines = row.lines
        detail.attributedText = row.detail
        detail.lineBreakMode = .byTruncatingTail
        time.font = Fonts.ui(.sans, TypeScale.size(13))
        time.text = row.time
        accessibilityIdentifier = row.identifier
        accessibilityLabel = [row.title.string, row.detail.string, row.time].filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

/// A message row that has not come.
private final class SearchWaitCell: UICollectionViewListCell {
    private let bars = [UIView(), UIView(), UIView()]
    private var widths: [CGFloat] = []

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundConfiguration = .clear()
        for bar in bars {
            bar.backgroundColor = Palette.controlFill
            bar.layer.cornerCurve = .continuous
            contentView.addSubview(bar)
        }
        accessibilityIdentifier = "search-waiting"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = SessionCell.height
        return attrs
    }

    func configure(_ index: Int) {
        widths = index == 0 ? [0.42, 0.74] : [0.55, 0.6]
        setNeedsLayout()
        contentView.breathe()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard widths.count == 2 else { return }
        let b = contentView.bounds, lead = SearchRowCell.lead, room = b.width - lead - 20, side = SearchRowCell.icon
        bars[0].frame = CGRect(x: 20, y: b.midY - side + 2, width: side, height: side)
        bars[1].frame = CGRect(x: lead, y: b.midY - 14, width: room * widths[0], height: 11)
        bars[2].frame = CGRect(x: lead, y: b.midY + 7, width: room * widths[1], height: 9)
        bars[0].layer.cornerRadius = side / 2
        bars[1].layer.cornerRadius = 5.5
        bars[2].layer.cornerRadius = 4.5
    }
}
