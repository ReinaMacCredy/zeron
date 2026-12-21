import UIKit

final class ProjectActionsViewController: UITableViewController {
    static let pollInterval: Duration = .seconds(1)

    var openTerminal: ((String) -> Void)?
    private let source: SessionSource
    private let inPane: Bool
    private let message = PaneMessage()
    private var failure: String?
    private var actions: ProjectActions?
    private var loaded = false
    private var runs: [String: String] = [:]
    private var tabs: [String: AgentTerminalTab] = [:]
    private var starting: Set<String> = []
    private var poll: Task<Void, Never>?

    init(source: SessionSource, inPane: Bool = false) {
        self.source = source
        self.inPane = inPane
        super.init(style: inPane ? .plain : .insetGrouped)
        title = "Project actions"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        tableView.backgroundColor = inPane ? .clear : Palette.background
        tableView.accessibilityIdentifier = "project-actions"
        navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak self] _ in
            self?.dismiss(animated: true)
        })
        if inPane {
            tableView.separatorStyle = .none
            tableView.sectionHeaderTopPadding = 0
            tableView.contentInset = .init(top: 14, left: 0, bottom: 40, right: 0)
            tableView.backgroundView = message
            tableView.register(ProjectActionCell.self, forCellReuseIdentifier: ProjectActionCell.id)
            registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (self: ProjectActionsViewController, _) in self.show() }
        }
        load()
    }

    private func load() {
        failure = nil
        show()
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                actions = try await source.projectActions()
            } catch {
                failure = GitText.failure(error, fallback: "Couldn't load project actions. Try again.", host: source.chrome.hostName)
                if !inPane { Toast.show("Couldn't load project actions. Try again.", in: view.window) }
            }
            loaded = true
            show()
        }
    }

    private func show() {
        tableView.reloadData()
        guard inPane else { return }
        message.isHidden = !items.isEmpty || !loaded
        message.show(failure ?? actions?.issue ?? empty, action: failure == nil ? nil : "Try again") { [weak self] in self?.load() }
    }

    private var empty: String {
        actions == nil ? "This chat has no project." : "This project has no actions yet. Add them on the Mac."
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        guard inPane else { return }
        for (action, run) in runs where seen.contains(run) { runs[action] = nil }
        tableView.reloadData()
        if !runs.isEmpty { follow() }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        poll?.cancel()
        poll = nil
        seen = Set(tabs.values.filter { $0.state != .running }.map(\.id))
    }

    /// Finished runs already shown here: the next visit offers Run again.
    private var seen: Set<String> = []

    private var items: [ProjectActionItem] { actions?.actions ?? [] }

    override func numberOfSections(in tableView: UITableView) -> Int { 1 }

    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        items.isEmpty ? (inPane ? 0 : 1) : items.count
    }

    private static let note = "Each run opens a tab named after the action in Terminal."

    override func tableView(_ tableView: UITableView, viewForFooterInSection section: Int) -> UIView? {
        guard inPane, !items.isEmpty else { return nil }
        let label = UILabel()
        label.text = actions?.issue ?? Self.note
        label.font = PaneFont.ui(.sans, 13)
        label.textColor = Palette.secondary
        label.numberOfLines = 0
        let foot = UIStackView(arrangedSubviews: [label])
        foot.isLayoutMarginsRelativeArrangement = true
        foot.directionalLayoutMargins = .init(top: 12, leading: 18, bottom: 12, trailing: 18)
        return foot
    }

    override func tableView(_ tableView: UITableView, titleForFooterInSection section: Int) -> String? {
        guard !inPane else { return nil }
        if let issue = actions?.issue { return issue }
        return items.isEmpty ? nil : Self.note
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        if inPane {
            let cell = tableView.dequeueReusableCell(withIdentifier: ProjectActionCell.id, for: indexPath) as! ProjectActionCell
            let item = items[indexPath.row]
            let tab = tabs[runs[item.id] ?? ""]
            cell.show(item, state: starting.contains(item.id) ? .running : tab?.state, status: tab?.status) { [weak self] in self?.run(item) }
            cell.accessibilityIdentifier = "project-action-\(item.id)"
            return cell
        }
        let cell = UITableViewCell(style: .subtitle, reuseIdentifier: nil)
        var content = cell.defaultContentConfiguration()
        content.textProperties.font = Fonts.ui(.sans, 15)
        content.textProperties.color = Palette.text
        guard !items.isEmpty else {
            content.text = !loaded ? "Loading…" : failure ?? empty
            content.textProperties.color = Palette.secondary
            cell.contentConfiguration = content
            cell.selectionStyle = .none
            return cell
        }
        let item = items[indexPath.row]
        content.image = UIImage(systemName: item.icon)
        content.imageProperties.tintColor = Palette.secondary
        content.text = item.name
        content.secondaryText = item.command
        content.secondaryTextProperties.font = Fonts.ui(.mono, 12)
        content.secondaryTextProperties.color = Palette.secondary
        cell.contentConfiguration = content
        cell.accessoryView = accessory(for: item)
        cell.selectionStyle = runs[item.id] == nil ? .none : .default
        cell.accessibilityIdentifier = "project-action-\(item.id)"
        return cell
    }

    private func accessory(for item: ProjectActionItem) -> UIView {
        if starting.contains(item.id) || tabs[runs[item.id] ?? ""]?.state == .running {
            let label = Self.status("Running", color: Palette.accent, id: item.id)
            let spinner = UIActivityIndicatorView(style: .medium)
            spinner.startAnimating()
            let stack = UIStackView(arrangedSubviews: [spinner, label])
            stack.spacing = 6
            stack.sizeToFit()
            return stack
        }
        if let tab = tabs[runs[item.id] ?? ""] {
            return Self.status(tab.status, color: tab.state == .done ? Palette.success : Palette.danger, id: item.id)
        }
        var config = UIButton.Configuration.tinted()
        config.cornerStyle = .capsule
        config.title = "Run"
        config.image = UIImage(systemName: "play.fill", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10))
        config.imagePadding = 4
        let button = UIButton(configuration: config, primaryAction: UIAction { [weak self] _ in self?.run(item) })
        button.accessibilityIdentifier = "project-action-run-\(item.id)"
        button.sizeToFit()
        return button
    }

    private static func status(_ text: String, color: UIColor, id: String) -> UILabel {
        let label = UILabel()
        label.text = text
        label.font = Fonts.ui(.sansMedium, 13)
        label.textColor = color
        label.accessibilityIdentifier = "project-action-status-\(id)"
        label.sizeToFit()
        return label
    }

    private func run(_ item: ProjectActionItem) {
        starting.insert(item.id)
        reload(item.id)
        Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                runs[item.id] = try await source.runProjectAction(item.id)
                await refreshRuns()
                follow()
            } catch {
                Toast.show("Couldn't run \(item.name). Try again.", in: view.window)
            }
            starting.remove(item.id)
            reload(item.id)
        }
    }

    private func follow() {
        guard poll == nil else { return }
        poll = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: Self.pollInterval)
                guard let self else { return }
                await refreshRuns()
                if !tabs.values.contains(where: { $0.state == .running }) {
                    poll = nil
                    return
                }
            }
        }
    }

    private func refreshRuns() async {
        guard let all = try? await source.terminals() else { return }
        let running = Set(runs.values)
        let next = Dictionary(uniqueKeysWithValues: all.filter { running.contains($0.id) }.map { ($0.id, $0) })
        guard next != tabs else { return }
        tabs = next
        tableView.reloadData()
    }

    private func reload(_ id: String) {
        guard let row = items.firstIndex(where: { $0.id == id }) else { return }
        tableView.reloadRows(at: [IndexPath(row: row, section: 0)], with: .none)
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        guard indexPath.row < items.count, let terminal = runs[items[indexPath.row].id] else { return }
        openTerminal?(terminal)
    }
}
final class ProjectActionCell: UITableViewCell {
    static let id = "project-action"
    private let icon = UIImageView()
    private let name = UILabel()
    private let command = UILabel()
    private let button = PaneRunButton()
    private let status = UILabel()
    private let glyph = StatusGlyph()
    private var act: (() -> Void)?

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        PaneCell.style(self)
        let tile = UIView()
        tile.backgroundColor = Palette.controlFill
        tile.layer.cornerRadius = 12
        tile.layer.cornerCurve = .continuous
        icon.tintColor = Palette.secondary
        icon.contentMode = .center
        name.textColor = Palette.text
        command.textColor = Palette.secondary
        command.lineBreakMode = .byTruncatingMiddle
        button.addAction(UIAction { [weak self] _ in self?.act?() }, for: .touchUpInside)
        let text = UIStackView(arrangedSubviews: [name, command])
        text.axis = .vertical
        text.spacing = 2
        let state = UIStackView(arrangedSubviews: [glyph, status])
        state.spacing = 7
        state.alignment = .center
        let end = UIStackView(arrangedSubviews: [state, button])
        end.setContentCompressionResistancePriority(.required, for: .horizontal)
        for v in [status, button] as [UIView] {
            v.setContentCompressionResistancePriority(.required, for: .horizontal)
            v.setContentHuggingPriority(.required, for: .horizontal)
        }
        for v in [tile, icon, text, end] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(v)
        }
        NSLayoutConstraint.activate([
            contentView.heightAnchor.constraint(greaterThanOrEqualToConstant: 62),
            tile.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 18),
            tile.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            tile.widthAnchor.constraint(equalToConstant: 38),
            tile.heightAnchor.constraint(equalToConstant: 38),
            icon.centerXAnchor.constraint(equalTo: tile.centerXAnchor),
            icon.centerYAnchor.constraint(equalTo: tile.centerYAnchor),
            text.leadingAnchor.constraint(equalTo: tile.trailingAnchor, constant: 13),
            text.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            text.topAnchor.constraint(greaterThanOrEqualTo: contentView.topAnchor, constant: 6),
            end.leadingAnchor.constraint(greaterThanOrEqualTo: text.trailingAnchor, constant: 13),
            end.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -16),
            end.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ item: ProjectActionItem, state: RunState?, status text: String?, run: @escaping () -> Void) {
        act = run
        icon.image = UIImage(systemName: item.icon, withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .medium))
        name.text = item.name
        name.font = PaneFont.ui(.sansMedium, 15.5)
        command.text = item.command
        command.font = PaneFont.ui(.mono, 12.5)
        button.isHidden = state != nil
        button.accessibilityIdentifier = "project-action-run-\(item.id)"
        button.accessibilityLabel = "Run \(item.name)"
        let tone = switch state {
        case .running, .none: Palette.accent
        case .done: Palette.success
        case .failed: Palette.danger
        }
        glyph.superview?.isHidden = state == nil
        glyph.kind = switch state {
        case .running: .spinner
        case .done: .check(tone)
        case .failed: .symbol("xmark", tone)
        case .none: .none
        }
        status.text = state == .running ? "Running" : text
        status.font = PaneFont.ui(.sansMedium, 14)
        status.textColor = tone
        status.accessibilityIdentifier = "project-action-status-\(item.id)"
        selectionStyle = state == nil ? .none : .default
        accessibilityHint = state == nil ? nil : "Opens its output in Terminal"
    }
}

private final class PaneRunButton: UIButton {
    init() {
        super.init(frame: .zero)
        var c = UIButton.Configuration.plain()
        c.attributedTitle = AttributedString("Run", attributes: AttributeContainer([.font: PaneFont.ui(.sansSemibold, 13.5, atMost: 1.3), .foregroundColor: Palette.accent]))
        c.contentInsets = .init(top: 0, leading: 16, bottom: 0, trailing: 16)
        c.background.backgroundColor = Palette.color(.accentWash)
        c.cornerStyle = .capsule
        configuration = c
        heightAnchor.constraint(equalToConstant: 32).isActive = true
    }

    required init?(coder: NSCoder) { fatalError() }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.insetBy(dx: -6, dy: -7).contains(point)
    }
}
