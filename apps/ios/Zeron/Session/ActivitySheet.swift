import UIKit

final class RunGlyph: UIView {
    var state: AgentRunState = .working { didSet { if state != oldValue { update() } } }
    private let grid = StatusGlyph(.trailer)
    private let mark = UIImageView()

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        mark.contentMode = .center
        for v in [grid, mark] {
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
            NSLayoutConstraint.activate([
                v.centerXAnchor.constraint(equalTo: centerXAnchor),
                v.centerYAnchor.constraint(equalTo: centerYAnchor),
                v.widthAnchor.constraint(equalToConstant: 12),
                v.heightAnchor.constraint(equalToConstant: 12),
            ])
        }
        update()
    }

    required init?(coder: NSCoder) { fatalError() }

    override var intrinsicContentSize: CGSize { CGSize(width: 12, height: 12) }

    private func update() {
        let symbol: (String, UIColor)? = switch state {
        case .working: nil
        case .completed: ("checkmark", StatusTone.done)
        case .failed: ("xmark", Palette.danger)
        case .stopped: ("stop.fill", Palette.secondary)
        }
        grid.isHidden = symbol != nil
        grid.kind = symbol == nil ? .trailer : .none
        mark.image = symbol.flatMap { UIImage(systemName: $0.0, withConfiguration: UIImage.SymbolConfiguration(pointSize: 10, weight: .bold)) }
        mark.tintColor = symbol?.1
    }
}

final class RunCell: UICollectionViewListCell {
    var onStop: (() -> Void)?
    private let glyph = RunGlyph()
    private let icon = UIImageView()
    private let title = UILabel()
    private let line = UILabel()
    private let chevron = UIImageView(image: UIImage(systemName: "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .semibold)))
    private lazy var stop = BackgroundRuns.stopButton(id: "") { [weak self] in
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        self?.onStop?()
    }
    private let stack: UIStackView
    private var leading: NSLayoutConstraint!

    override init(frame: CGRect) {
        stack = UIStackView()
        super.init(frame: frame)
        icon.contentMode = .center
        icon.tintColor = Palette.secondary
        chevron.tintColor = Palette.tertiary
        chevron.contentMode = .center
        title.textColor = Palette.text
        title.lineBreakMode = .byTruncatingTail
        title.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        title.setContentHuggingPriority(.defaultLow, for: .horizontal)
        line.font = Fonts.ui(.sans, 12)
        line.textColor = Palette.tertiary
        line.setContentCompressionResistancePriority(.defaultHigh, for: .horizontal)
        line.setContentHuggingPriority(.required, for: .horizontal)
        stop.setContentCompressionResistancePriority(.required, for: .horizontal)
        for v in [glyph, icon, title, line, stop, chevron] as [UIView] { stack.addArrangedSubview(v) }
        stack.spacing = 9
        stack.alignment = .center
        stack.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(stack)
        leading = stack.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 20)
        NSLayoutConstraint.activate([
            leading,
            stack.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -20),
            stack.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            glyph.widthAnchor.constraint(equalToConstant: 15),
            icon.widthAnchor.constraint(equalToConstant: 15),
            line.widthAnchor.constraint(lessThanOrEqualTo: contentView.widthAnchor, multiplier: 0.5),
            chevron.widthAnchor.constraint(equalToConstant: 12),
        ])
        var bg = UIBackgroundConfiguration.listCell()
        bg.backgroundColor = .clear
        backgroundConfiguration = bg
    }

    required init?(coder: NSCoder) { fatalError() }

    override func updateConfiguration(using state: UICellConfigurationState) {
        var bg = UIBackgroundConfiguration.listCell().updated(for: state)
        bg.backgroundColor = state.isHighlighted || state.isSelected ? Palette.controlFill : .clear
        bg.cornerRadius = 16
        bg.backgroundInsets = NSDirectionalEdgeInsets(top: 1, leading: 8, bottom: 1, trailing: 8)
        backgroundConfiguration = bg
    }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = 46
        return attrs
    }

    func configure(run: AgentRunRow, id: String, opens: Bool, stoppable: Bool) {
        apply(id: id, mono: false, depth: run.depth, title: run.title, line: [run.line, run.review].compactMap { $0 }.joined(separator: " \u{00B7} "))
        glyph.isHidden = false
        glyph.state = run.state
        icon.isHidden = true
        stop.isHidden = !stoppable
        stop.accessibilityIdentifier = "\(id)-stop"
        chevron.isHidden = !opens || stoppable
    }

    func configure(shell: ShellRow, id: String) {
        apply(id: id, mono: true, depth: 0, title: shell.label, line: shell.line)
        glyph.isHidden = false
        glyph.state = .working
        icon.isHidden = true
        stop.isHidden = !shell.canStop
        stop.accessibilityIdentifier = "\(id)-stop"
        chevron.isHidden = shell.canStop
    }

    func configure(review: ReviewChipView) {
        let diff = review.additions.flatMap { add in review.deletions.map { "+\(add) \u{2212}\($0)" } }
        apply(id: "activity-review", mono: false, depth: 0, title: review.label, line: diff ?? review.note ?? "")
        glyph.isHidden = !review.busy
        glyph.state = .working
        icon.isHidden = review.busy
        icon.image = UIImage(systemName: "checklist", withConfiguration: UIImage.SymbolConfiguration(pointSize: 13, weight: .semibold))
        let stoppable = review.busy && review.stoppable
        stop.isHidden = !stoppable
        stop.accessibilityIdentifier = "activity-review-stop"
        chevron.isHidden = stoppable
    }

    private func apply(id: String, mono: Bool, depth: UInt32, title text: String, line detail: String) {
        accessibilityIdentifier = id
        title.accessibilityIdentifier = "\(id)-title"
        line.accessibilityIdentifier = "\(id)-line"
        title.font = mono ? Fonts.ui(.mono, 12.5) : Fonts.ui(.sansMedium, 14)
        if title.text != text { title.text = text }
        if line.text != detail { line.text = detail }
        line.isHidden = detail.isEmpty
        leading.constant = 20 + 22 * CGFloat(depth)
    }
}

final class ShellOutputViewController: UIViewController {
    private let handle: SessionHandle
    private let shell: ShellRow
    private let onStop: () -> Void
    private let text = UITextView()
    private var timer: Timer?

    init(handle: SessionHandle, shell: ShellRow, onStop: @escaping () -> Void) {
        self.handle = handle
        self.shell = shell
        self.onStop = onStop
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        title = shell.label
        view.backgroundColor = .systemGroupedBackground
        if shell.canStop {
            let stop = UIBarButtonItem(title: "Stop", primaryAction: UIAction { [weak self] _ in
                self?.onStop()
                self?.navigationController?.popViewController(animated: true)
            })
            stop.accessibilityIdentifier = "shell-stop"
            navigationItem.rightBarButtonItem = stop
        }
        text.isEditable = false
        text.font = Fonts.ui(.mono, 12)
        text.textColor = Palette.text
        text.backgroundColor = .secondarySystemGroupedBackground
        text.layer.cornerRadius = 12
        text.textContainerInset = UIEdgeInsets(top: 12, left: 10, bottom: 12, right: 10)
        text.accessibilityIdentifier = "shell-output"
        text.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(text)
        NSLayoutConstraint.activate([
            text.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 12),
            text.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor, constant: -12),
            text.leadingAnchor.constraint(equalTo: view.layoutMarginsGuide.leadingAnchor),
            text.trailingAnchor.constraint(equalTo: view.layoutMarginsGuide.trailingAnchor),
        ])
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        handle.watchShellOutput(taskId: shell.taskId)
        reload()
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.reload() }
        }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        timer?.invalidate()
        timer = nil
        handle.watchShellOutput(taskId: nil)
    }

    private func reload() {
        let lines = handle.shellOutput(taskId: shell.taskId).joined(separator: "\n")
        guard text.text != lines else { return }
        text.text = lines
        text.scrollRangeToVisible(NSRange(location: (lines as NSString).length, length: 0))
    }
}

enum BackgroundRuns {
    static func stop(_ handle: SessionHandle, taskId: String, delegated: Bool, present: @escaping (UIViewController) -> Void, then reload: @escaping () -> Void) {
        Task { @MainActor in
            do {
                try await handle.stopBackgroundRun(taskId: taskId, delegated: delegated)
                reload()
            } catch {
                let alert = UIAlertController(title: nil, message: "\(error)", preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: "OK", style: .default))
                present(alert)
            }
        }
    }

    static func stopButton(id: String, action: @escaping () -> Void) -> UIButton {
        var config = UIButton.Configuration.gray()
        config.title = "Stop"
        config.buttonSize = .small
        config.cornerStyle = .capsule
        let button = UIButton(configuration: config, primaryAction: UIAction { _ in action() })
        button.accessibilityIdentifier = id
        button.sizeToFit()
        return button
    }
}

func nowMs() -> Int64 { Int64(Date().timeIntervalSince1970 * 1000) }
