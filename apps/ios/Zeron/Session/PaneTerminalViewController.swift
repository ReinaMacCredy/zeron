import UIKit

/// The side pane's Terminal tab: the agent's shells and action runs, read only,
/// then the person's own.
final class PaneTerminalViewController: UIViewController {
    private enum Pick: Equatable {
        case run(String)
        case shell
    }

    private let app: AppModel
    private let chatId: String
    private let source: SessionSource
    private let shells: TerminalViewController
    private let strip = FadingScrollView()
    private let chips = UIStackView()
    private let plus = PaneChip(symbol: "plus")
    private let box = UIView()
    private let output = AgentTerminalOutput(inPane: true)
    private let message = PaneMessage()
    private let footer = UILabel()
    private var boxToKeys: NSLayoutConstraint!
    private var boxToFooter: NSLayoutConstraint!
    private var boxToEnd: NSLayoutConstraint!
    private var runs: [AgentTerminalTab] = []
    private var pick: Pick?
    private var listed = false
    private var failure: String?
    private var poll: Task<Void, Never>?
    private var storeToken: AnyObject?

    init(app: AppModel, chatId: String, source: SessionSource) {
        self.app = app
        self.chatId = chatId
        self.source = source
        shells = TerminalViewController(app: app, chatId: chatId, tab: nil, embedded: true)
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    private var own: [TerminalTab] { app.terminals.tabs(for: chatId) }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        strip.showsHorizontalScrollIndicator = false
        strip.contentInset = .init(top: 0, left: 14, bottom: 0, right: 14)
        strip.addSubview(chips)
        chips.spacing = 4
        chips.alignment = .center
        plus.accessibilityLabel = "New terminal"
        plus.accessibilityIdentifier = "terminal-new"
        plus.addAction(UIAction { [weak self] _ in self?.openShell() }, for: .touchUpInside)

        box.backgroundColor = Palette.elevated
        box.layer.cornerRadius = 20
        box.layer.cornerCurve = .continuous
        box.clipsToBounds = true
        addChild(shells)
        shells.onCurrentChange = { [weak self] in self?.shellChanged() }
        for v in [output, shells.view!, message] as [UIView] {
            v.frame = box.bounds
            v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            box.addSubview(v)
        }
        shells.didMove(toParent: self)

        footer.text = "Output only. Type into this terminal on \(source.chrome.hostName ?? "its host")."
        footer.textColor = Palette.secondary
        footer.numberOfLines = 0
        footer.accessibilityIdentifier = "terminal-footer"
        let keys = shells.keys
        for v in [strip, box, footer, keys] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(v)
        }
        chips.translatesAutoresizingMaskIntoConstraints = false
        view.keyboardLayoutGuide.usesBottomSafeArea = false
        let guide = view.safeAreaLayoutGuide
        let keysRest = keys.bottomAnchor.constraint(equalTo: guide.bottomAnchor, constant: 8)
        keysRest.priority = .defaultHigh
        let footerRest = footer.bottomAnchor.constraint(equalTo: guide.bottomAnchor)
        footerRest.priority = .defaultHigh
        boxToKeys = box.bottomAnchor.constraint(equalTo: keys.topAnchor, constant: -2)
        boxToFooter = box.bottomAnchor.constraint(equalTo: footer.topAnchor, constant: -10)
        boxToEnd = box.bottomAnchor.constraint(equalTo: guide.bottomAnchor)
        NSLayoutConstraint.activate([
            strip.topAnchor.constraint(equalTo: view.topAnchor, constant: 10),
            strip.leadingAnchor.constraint(equalTo: guide.leadingAnchor),
            strip.trailingAnchor.constraint(equalTo: guide.trailingAnchor),
            strip.heightAnchor.constraint(equalToConstant: 44),
            chips.topAnchor.constraint(equalTo: strip.contentLayoutGuide.topAnchor),
            chips.bottomAnchor.constraint(equalTo: strip.contentLayoutGuide.bottomAnchor),
            chips.leadingAnchor.constraint(equalTo: strip.contentLayoutGuide.leadingAnchor),
            chips.trailingAnchor.constraint(equalTo: strip.contentLayoutGuide.trailingAnchor),
            chips.heightAnchor.constraint(equalTo: strip.frameLayoutGuide.heightAnchor),
            box.topAnchor.constraint(equalTo: strip.bottomAnchor, constant: 6),
            box.leadingAnchor.constraint(equalTo: guide.leadingAnchor, constant: 14),
            box.trailingAnchor.constraint(equalTo: guide.trailingAnchor, constant: -14),
            footer.leadingAnchor.constraint(equalTo: guide.leadingAnchor, constant: 18),
            footer.trailingAnchor.constraint(equalTo: guide.trailingAnchor, constant: -18),
            footerRest,
            keys.leadingAnchor.constraint(equalTo: guide.leadingAnchor),
            keys.trailingAnchor.constraint(equalTo: guide.trailingAnchor),
            keysRest,
            keys.bottomAnchor.constraint(lessThanOrEqualTo: view.keyboardLayoutGuide.topAnchor),
        ])
        storeToken = app.terminals.observe { [weak self] chat in
            guard let self, chat == self.chatId else { return }
            self.settle()
        }
        registerForTraitChanges([UITraitUserInterfaceStyle.self, UITraitPreferredContentSizeCategory.self]) { (self: PaneTerminalViewController, _) in
            self.paint()
            Task { await self.readRun() }
        }
        settle()
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        app.client?.warmDirect(chatId: chatId)
        poll?.cancel()
        poll = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                await self?.refresh()
                try? await Task.sleep(for: AgentTerminalViewController.pollInterval)
            }
        }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        poll?.cancel()
        poll = nil
    }

    func select(run id: String) {
        loadViewIfNeeded()
        view.endEditing(true)
        pick = .run(id)
        output.attributedText = nil
        paint()
        Task { await refresh() }
    }

    func select(shell: TerminalTab) {
        loadViewIfNeeded()
        pick = .shell
        if shells.current === shell { paint() } else { shells.show(shell) }
    }

    func openShell() {
        loadViewIfNeeded()
        pick = .shell
        paint()
        shells.openAnother()
    }

    private func shellChanged() {
        if shells.current == nil { pick = nil } else { pick = .shell }
        settle()
    }

    private func refresh() async {
        do {
            let mine = Set(own.map(\.ref.id))
            runs = try await source.terminals().filter { !mine.contains($0.id) }
            failure = nil
            listed = true
        } catch is CancellationError {
            return
        } catch {
            failure = GitText.failure(error, fallback: "Couldn't list this chat's terminals.", host: source.chrome.hostName)
        }
        settle()
        await readRun()
    }

    private func readRun() async {
        guard case let .run(id) = pick, let screen = try? await source.terminal(id, dark: traitCollection.userInterfaceStyle == .dark), pick == .run(id) else { return }
        output.paint(screen)
    }

    /// Falls back to the first tab when the picked one is gone.
    private func settle() {
        if case let .run(id) = pick, listed, !runs.contains(where: { $0.id == id }) { pick = nil }
        if pick == nil {
            if let first = runs.first {
                pick = .run(first.id)
            } else if listed || failure != nil, let shell = own.first {
                return select(shell: shell)
            }
        }
        paint()
    }

    private func paint() {
        let own = own
        let current = shells.current
        var views: [UIView] = runs.map { run in
            let chip = PaneChip(title: run.title)
            let glyph: StatusGlyph.Kind = switch run.state {
            case .running: .spinner
            case .done: .check(Palette.success)
            case .failed: .symbol("xmark", Palette.danger)
            }
            chip.show(title: run.title, glyph: glyph)
            chip.on = pick == .run(run.id)
            chip.accessibilityIdentifier = "terminal-tab-\(run.id)"
            chip.accessibilityValue = run.status
            chip.addAction(UIAction { [weak self] _ in self?.select(run: run.id) }, for: .touchUpInside)
            return chip
        }
        views += own.map { shell in
            let chip = PaneChip(title: shell.name)
            chip.on = pick == .shell && shell === current
            chip.accessibilityIdentifier = "terminal-shell-\(shell.ordinal)"
            chip.accessibilityValue = shell.isLive ? nil : "Ended"
            if chip.on {
                chip.menu = shells.menu()
                chip.showsMenuAsPrimaryAction = true
                chip.accessibilityHint = "Opens this terminal's menu"
            } else {
                chip.addAction(UIAction { [weak self] _ in self?.select(shell: shell) }, for: .touchUpInside)
            }
            return chip
        }
        let key = runs.map { "\($0.id)|\($0.title)|\($0.status)" } + own.map { "\($0.ref.id)|\($0.name)|\($0.isLive)" } + ["\(String(describing: pick))|\(current?.ref.id ?? "")|\(TypeScale.factor)"]
        if key != chipKey {
            chipKey = key
            chips.arrangedSubviews.forEach { $0.removeFromSuperview() }
            for v in views + [plus] { chips.addArrangedSubview(v) }
            reveal(views.first { ($0 as? PaneChip)?.on == true })
        }

        let run = if case .run = pick { true } else { false }
        output.isHidden = !run
        shells.view.isHidden = pick != .shell
        footer.font = PaneFont.ui(.sans, 12.5)
        footer.isHidden = !run
        let typing = pick == .shell && current != nil
        shells.keys.isHidden = !typing
        let end: NSLayoutConstraint = run ? boxToFooter : typing ? boxToKeys : boxToEnd
        if !end.isActive {
            NSLayoutConstraint.deactivate([boxToKeys, boxToFooter, boxToEnd])
            end.isActive = true
        }
        message.isHidden = pick != nil
        if pick == nil {
            if listed {
                message.show("No terminals in this chat yet.", action: "New terminal") { [weak self] in self?.openShell() }
            } else {
                message.show(failure ?? "")
            }
        }
    }

    private var chipKey: [String] = []

    private func reveal(_ chip: UIView?) {
        strip.layoutIfNeeded()
        strip.updateFade()
        guard let chip else { return }
        let end = max(-14, strip.contentSize.width + 14 - strip.bounds.width)
        let x = min(max(chip.frame.midX - strip.bounds.width / 2, -14), end)
        strip.setContentOffset(CGPoint(x: x, y: 0), animated: view.window != nil && !UIAccessibility.isReduceMotionEnabled)
    }
}
