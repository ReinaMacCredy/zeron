import UIKit

final class FilesViewController: UIViewController, UITableViewDelegate, UITextFieldDelegate {
    private let app: AppModel
    private let place: SidePaneController.Place
    private let table = UITableView(frame: .zero, style: .plain)
    private let field = UITextField()
    private let clear = UIButton(type: .custom)
    private let message = PaneMessage()

    private enum Load: Equatable {
        case loading
        case failed(String)
        case listed(FileFolder)
    }

    private var folders: [String: Load] = [:]
    /// Folders that have been loading long enough to say so.
    private var slow: Set<String> = []
    private var open: Set<String> = []
    private var letters: [String: String] = [:]
    private var found: Result<[FileMatch], Error>?
    private var search: Task<Void, Never>?
    private var checkout: GitCheckout?

    private enum Row: Hashable {
        case entry(String)
        case note(String)
        case match(String)
    }

    private struct Item {
        var row: Row
        var entry: FileEntry?
        var depth = 0
        var text = ""
        var retry = false
    }

    private var items: [Row: Item] = [:]
    private lazy var rows = UITableViewDiffableDataSource<Int, Row>(tableView: table) { [weak self] table, path, row in
        self?.cell(table, path, row) ?? UITableViewCell()
    }

    init(app: AppModel, place: SidePaneController.Place) {
        self.app = app
        self.place = place
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    private var query: String { field.text?.trimmingCharacters(in: .whitespaces) ?? "" }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        table.delegate = self
        table.backgroundColor = .clear
        table.separatorStyle = .none
        table.keyboardDismissMode = .onDrag
        table.contentInset.bottom = 40
        table.accessibilityIdentifier = "files"
        table.register(FileRowCell.self, forCellReuseIdentifier: FileRowCell.id)
        table.refreshControl = UIRefreshControl(frame: .zero, primaryAction: UIAction { [weak self] _ in self?.reload() })
        table.translatesAutoresizingMaskIntoConstraints = false
        table.tableHeaderView = searchHead()
        rows.defaultRowAnimation = .fade
        message.isHidden = true
        message.frame = view.bounds
        message.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(message)
        view.addSubview(table)
        view.keyboardLayoutGuide.usesBottomSafeArea = false
        NSLayoutConstraint.activate([
            table.topAnchor.constraint(equalTo: view.topAnchor),
            table.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            table.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            table.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
        ])
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (self: FilesViewController, _) in
            self.styleField()
            self.paint(animated: false)
        }
        load("")
    }

    private var appeared = false

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        if appeared { reload() } else { loadLetters() }
        appeared = true
    }

    private func searchHead() -> UIView {
        let head = UIView(frame: CGRect(x: 0, y: 0, width: 0, height: 66))
        let box = UIView()
        box.backgroundColor = Palette.controlFill
        box.layer.cornerRadius = 21
        box.translatesAutoresizingMaskIntoConstraints = false
        let icon = UIImageView(image: UIImage(systemName: "magnifyingglass", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .medium)))
        icon.tintColor = Palette.tertiary
        icon.contentMode = .center
        icon.setContentHuggingPriority(.required, for: .horizontal)
        icon.setContentCompressionResistancePriority(.required, for: .horizontal)
        field.textColor = Palette.text
        field.tintColor = Palette.accent
        field.autocorrectionType = .no
        field.autocapitalizationType = .none
        field.returnKeyType = .search
        field.delegate = self
        field.accessibilityIdentifier = "files-search"
        field.addAction(UIAction { [weak self] _ in self?.searchChanged() }, for: .editingChanged)
        clear.setImage(UIImage(systemName: "xmark.circle.fill", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15)), for: .normal)
        clear.tintColor = Palette.tertiary
        clear.isHidden = true
        clear.accessibilityLabel = "Clear search"
        clear.addAction(UIAction { [weak self] _ in self?.endSearch() }, for: .touchUpInside)
        let row = UIStackView(arrangedSubviews: [icon, field, clear])
        row.spacing = 9
        row.translatesAutoresizingMaskIntoConstraints = false
        box.addSubview(row)
        head.addSubview(box)
        let trailing = box.trailingAnchor.constraint(equalTo: head.trailingAnchor, constant: -14)
        trailing.priority = .defaultHigh
        NSLayoutConstraint.activate([
            box.topAnchor.constraint(equalTo: head.topAnchor, constant: 14),
            box.heightAnchor.constraint(equalToConstant: 42),
            box.leadingAnchor.constraint(equalTo: head.leadingAnchor, constant: 14),
            trailing,
            row.topAnchor.constraint(equalTo: box.topAnchor),
            row.bottomAnchor.constraint(equalTo: box.bottomAnchor),
            row.leadingAnchor.constraint(equalTo: box.leadingAnchor, constant: 14),
            row.trailingAnchor.constraint(equalTo: box.trailingAnchor, constant: -4),
            clear.widthAnchor.constraint(equalToConstant: 40),
        ])
        styleField()
        return head
    }

    private func styleField() {
        let font = PaneFont.ui(.sans, 15, atMost: 1.3)
        field.font = font
        let project = app.projectOptions.first { $0.id == place.projectId }?.name
        field.attributedPlaceholder = NSAttributedString(string: project.map { "Search files in \($0)" } ?? "Search files", attributes: [.font: font, .foregroundColor: Palette.tertiary])
    }

    private func reload() {
        loadLetters()
        for folder in [""] + open.sorted() where folders[folder] != .loading { load(folder, quiet: true) }
        if !query.isEmpty { searchChanged() }
    }

    private func load(_ folder: String, quiet: Bool = false) {
        guard let client = app.client else { return }
        if !quiet {
            folders[folder] = .loading
            slow.remove(folder)
            Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(200))
                guard folders[folder] == .loading else { return }
                slow.insert(folder)
                paint()
            }
        }
        Task { @MainActor in
            do {
                folders[folder] = .listed(try await client.listFiles(deviceId: place.deviceId, chatId: place.chatId, spaceId: place.chatId == nil ? place.projectId : nil, directory: folder))
            } catch {
                folders[folder] = .failed(GitText.failure(error, fallback: "Couldn't read this folder.", host: app.deviceName(place.deviceId)))
            }
            table.refreshControl?.endRefreshing()
            paint()
        }
    }

    private func loadLetters() {
        guard let client = app.client, let project = place.projectId else { return }
        checkout = checkout ?? (try? client.gitCheckout(projectId: project, checkoutPath: place.checkout(in: client.gitCheckouts(projectId: project))))
        guard let checkout else { return }
        Task { @MainActor in
            guard let tree = try? await checkout.refresh() else { return }
            letters = Dictionary((tree.staged + tree.changes).map { ($0.path, $0.letter) }) { _, last in last }
            paint()
        }
    }

    private func searchChanged() {
        search?.cancel()
        clear.isHidden = field.text?.isEmpty != false
        let query = query
        guard !query.isEmpty, let client = app.client else {
            found = nil
            return paint(animated: false)
        }
        search = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(180))
            guard !Task.isCancelled else { return }
            let result: Result<[FileMatch], Error>
            do {
                result = .success(try await client.searchFiles(deviceId: place.deviceId, chatId: place.chatId, spaceId: place.chatId == nil ? place.projectId : nil, query: query))
            } catch {
                result = .failure(error)
            }
            guard !Task.isCancelled else { return }
            found = result
            paint(animated: false)
        }
    }

    private func endSearch() {
        search?.cancel()
        field.text = nil
        field.resignFirstResponder()
        clear.isHidden = true
        found = nil
        paint(animated: false)
    }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        textField.resignFirstResponder()
        return true
    }

    private func tree(_ folder: String, depth: Int) -> [Item] {
        switch folders[folder] {
        case .none:
            return []
        case .loading:
            return slow.contains(folder) ? [Item(row: .note(folder), depth: depth, text: "Loading…")] : []
        case let .failed(text):
            return [Item(row: .note(folder), depth: depth, text: text, retry: true)]
        case let .listed(list):
            if list.entries.isEmpty { return [Item(row: .note(folder), depth: depth, text: "Empty folder")] }
            let sorted = list.entries.sorted {
                $0.isDir == $1.isDir ? $0.name.localizedStandardCompare($1.name) == .orderedAscending : $0.isDir
            }
            var out: [Item] = []
            for entry in sorted {
                out.append(Item(row: .entry(entry.path), entry: entry, depth: depth))
                if entry.isDir, open.contains(entry.path) { out += tree(entry.path, depth: depth + 1) }
            }
            if !list.whole { out.append(Item(row: .note(folder), depth: depth, text: "Only part of this folder is listed. Search finds the rest.")) }
            return out
        }
    }

    private func paint(animated: Bool = true) {
        var list: [Item] = []
        var text: (String, String?)?
        if let found, !query.isEmpty {
            switch found {
            case let .success(matches):
                list = matches.map { match in
                    Item(row: .match(match.path), entry: FileEntry(path: match.path, name: (match.path as NSString).lastPathComponent, isDir: match.isDir, size: nil, ignored: false))
                }
                if list.isEmpty { text = ("No files match “\(query)”.", nil) }
            case let .failure(error):
                text = (GitText.failure(error, fallback: "Couldn't search. Try again.", host: app.deviceName(place.deviceId)), "Try again")
            }
        } else {
            switch folders[""] {
            case .none, .loading: text = (slow.contains("") ? "Loading…" : "", nil)
            case let .failed(reason): text = (reason, "Try again")
            case let .listed(root) where root.entries.isEmpty: text = ("This folder is empty.", nil)
            case .listed: list = tree("", depth: 0)
            }
        }
        message.isHidden = text == nil
        if let text {
            message.show(text.0, action: text.1) { [weak self] in
                guard let self else { return }
                if self.query.isEmpty { self.load("") } else { self.searchChanged() }
            }
        }
        view.bringSubviewToFront(text?.1 == nil ? table : message)
        var seen = Set<Row>()
        list = list.filter { seen.insert($0.row).inserted }
        items = Dictionary(uniqueKeysWithValues: list.map { ($0.row, $0) })
        var next = NSDiffableDataSourceSnapshot<Int, Row>()
        next.appendSections([0])
        next.appendItems(list.map(\.row))
        let known = Set(rows.snapshot().itemIdentifiers)
        next.reconfigureItems(next.itemIdentifiers.filter(known.contains))
        rows.apply(next, animatingDifferences: animated && view.window != nil && !UIAccessibility.isReduceMotionEnabled)
    }

    private func cell(_ table: UITableView, _ path: IndexPath, _ row: Row) -> UITableViewCell {
        let cell = table.dequeueReusableCell(withIdentifier: FileRowCell.id, for: path) as! FileRowCell
        guard let item = items[row] else { return cell }
        if let entry = item.entry {
            var folder: String?
            if case .match = row { folder = (entry.path as NSString).deletingLastPathComponent }
            cell.show(entry, depth: item.depth, open: open.contains(entry.path), letter: letters[entry.path], folder: folder)
            cell.accessibilityIdentifier = "file-\(entry.path)"
        } else {
            cell.show(note: item.text, depth: item.depth, loading: item.text == "Loading…", retry: item.retry)
            cell.accessibilityIdentifier = "files-note"
        }
        return cell
    }

    func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        guard let row = rows.itemIdentifier(for: indexPath), let item = items[row] else { return }
        guard let entry = item.entry else {
            if item.retry, case let .note(folder) = row { load(folder) }
            return
        }
        guard entry.isDir else { return openFile(entry, from: tableView.cellForRow(at: indexPath)) }
        if case .match = row { return reveal(entry.path) }
        if open.remove(entry.path) == nil {
            open.insert(entry.path)
            if case .listed = folders[entry.path] { load(entry.path, quiet: true) } else { load(entry.path) }
        }
        paint()
    }

    private func reveal(_ folder: String) {
        var parts: [String] = []
        for part in folder.split(separator: "/") {
            parts.append(String(part))
            let path = parts.joined(separator: "/")
            open.insert(path)
            load(path)
        }
        endSearch()
    }

    private func openFile(_ entry: FileEntry, from cell: UIView?) {
        guard let client = app.client else { return }
        let place = place
        view.endEditing(true)
        FilePreviewController.open(name: entry.name, path: entry.path, from: self, source: cell, fetch: { path in
            if let chat = place.chatId { return try await client.readChatFile(chatId: chat, path: path) }
            return try await client.readProjectFile(deviceId: place.deviceId, spaceId: place.projectId ?? "", path: path)
        }, showText: { [weak self] text in
            let page = FileViewerController(title: entry.name, path: entry.path, text: text)
            page.loadViewIfNeeded()
            page.navigationItem.leftBarButtonItem = nil
            page.navigationItem.subtitle = (entry.path as NSString).deletingLastPathComponent
            self?.navigationController?.pushViewController(page, animated: true)
        })
    }
}

final class FileRowCell: UITableViewCell {
    static let id = "file-row"
    private let chevron = UIImageView(image: UIImage(systemName: "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold)))
    private let spinner = StatusGlyph()
    private let icon = UIImageView()
    private let name = UILabel()
    private let folder = UILabel()
    private let letter = UILabel()
    private var leading: NSLayoutConstraint!
    private var path = ""

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        PaneCell.style(self)
        chevron.tintColor = Palette.tertiary
        chevron.contentMode = .center
        icon.contentMode = .center
        name.lineBreakMode = .byTruncatingMiddle
        folder.textColor = Palette.secondary
        folder.lineBreakMode = .byTruncatingMiddle
        letter.setContentHuggingPriority(.required, for: .horizontal)
        letter.setContentCompressionResistancePriority(.required, for: .horizontal)
        let text = UIStackView(arrangedSubviews: [name, folder])
        text.axis = .vertical
        for v in [chevron, spinner, icon, text, letter] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(v)
        }
        leading = chevron.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 16)
        NSLayoutConstraint.activate([
            contentView.heightAnchor.constraint(greaterThanOrEqualToConstant: 42),
            leading,
            chevron.widthAnchor.constraint(equalToConstant: 13),
            chevron.heightAnchor.constraint(equalToConstant: 13),
            chevron.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            icon.leadingAnchor.constraint(equalTo: chevron.trailingAnchor, constant: 9),
            icon.widthAnchor.constraint(equalToConstant: 20),
            icon.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            spinner.centerXAnchor.constraint(equalTo: icon.centerXAnchor),
            spinner.centerYAnchor.constraint(equalTo: icon.centerYAnchor),
            spinner.widthAnchor.constraint(equalToConstant: 12),
            spinner.heightAnchor.constraint(equalToConstant: 12),
            text.leadingAnchor.constraint(equalTo: icon.trailingAnchor, constant: 9),
            text.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            text.topAnchor.constraint(greaterThanOrEqualTo: contentView.topAnchor, constant: 6),
            letter.leadingAnchor.constraint(greaterThanOrEqualTo: text.trailingAnchor, constant: 10),
            letter.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -18),
            letter.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    private func indent(_ depth: Int) {
        leading.constant = 16 + CGFloat(min(depth, 8)) * 20
    }

    func show(_ entry: FileEntry, depth: Int, open: Bool, letter status: String?, folder parent: String?) {
        indent(depth)
        name.numberOfLines = 1
        name.text = entry.name
        name.font = PaneFont.ui(entry.isDir ? .sansMedium : .sans, 15)
        name.textColor = Palette.text
        folder.text = parent
        folder.font = PaneFont.ui(.sans, 12.5)
        folder.isHidden = parent?.isEmpty != false
        icon.isHidden = false
        icon.image = UIImage(systemName: entry.isDir ? "folder" : "doc", withConfiguration: UIImage.SymbolConfiguration(pointSize: entry.isDir ? 15 : 14, weight: .regular))
        icon.tintColor = entry.isDir ? Palette.accent : Palette.tertiary
        spinner.kind = .none
        letter.text = status
        letter.font = PaneFont.ui(.mono, 12.5)
        letter.textColor = GitText.color(status ?? "")
        chevron.isHidden = !entry.isDir || parent != nil
        selectionStyle = .default
        accessibilityTraits = .button
        accessibilityLabel = [entry.name, status.map(GitText.word)].compactMap { $0 }.joined(separator: ", ")
        accessibilityValue = !entry.isDir || parent != nil ? nil : open ? "Expanded" : "Collapsed"
        let turn = { self.chevron.transform = open ? CGAffineTransform(rotationAngle: .pi / 2) : .identity }
        if path == entry.path, window != nil, !UIAccessibility.isReduceMotionEnabled {
            UIViewPropertyAnimator(duration: 0.24, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1), animations: turn).startAnimation()
        } else {
            UIView.performWithoutAnimation(turn)
        }
        path = entry.path
    }

    func show(note: String, depth: Int, loading: Bool, retry: Bool) {
        indent(depth)
        path = ""
        name.numberOfLines = 0
        name.text = retry ? "\(note) Tap to try again." : note
        name.font = PaneFont.ui(.sans, 14)
        name.textColor = retry ? Palette.danger : Palette.secondary
        folder.isHidden = true
        icon.isHidden = true
        chevron.isHidden = true
        letter.text = nil
        spinner.kind = loading ? .spinner : retry ? .symbol("exclamationmark.circle", Palette.danger) : .none
        selectionStyle = retry ? .default : .none
        accessibilityTraits = retry ? .button : .staticText
        accessibilityLabel = name.text
        accessibilityValue = nil
    }
}
