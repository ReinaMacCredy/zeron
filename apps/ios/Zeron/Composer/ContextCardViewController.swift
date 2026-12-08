import UIKit

final class ContextCardViewController: ComposerCard {
    struct Compact: Equatable {
        var blocked: String?
        var running: Bool
    }

    struct State: Equatable {
        var usage: String?
        var fraction: Double?
        var card: ContextCard?
        var compact: Compact?
    }

    private let state: () -> State
    private let toggleLong: () -> Void
    private let pick: (UInt32) -> Void
    private let limit: (UInt32) -> Void
    private let compact: (() -> Void)?
    private let stats: (() -> UIViewController?)?
    private var shown = State()

    private let stack = UIStackView()
    private let usageLabel = UILabel()
    private let longLabel = UILabel()
    private let longSwitch = UISwitch()
    private let longRow = UIStackView()
    private let bar = Bar()
    private let sizeRow = UIStackView()
    private let base = UIButton(type: .system)
    private let slider = StopSlider()
    private let caption = UILabel()
    private let extendLabel = UILabel()
    private let extendRow = UIStackView()
    private let warning = UILabel()
    private let actions = UIStackView()
    private let compactButton = UIButton(type: .system)
    private let blocked = UILabel()

    init(state: @escaping () -> State, toggleLong: @escaping () -> Void, pick: @escaping (UInt32) -> Void, limit: @escaping (UInt32) -> Void, compact: (() -> Void)? = nil, stats: (() -> UIViewController?)? = nil) {
        self.state = state
        self.toggleLong = toggleLong
        self.pick = pick
        self.limit = limit
        self.compact = compact
        self.stats = stats
        super.init()
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.accessibilityIdentifier = "context-card"
        build()
        shown = state()
        render()
    }

    override var fittingHeight: CGFloat {
        stack.systemLayoutSizeFitting(CGSize(width: contentWidth, height: 0), withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel).height
    }

    func reload() {
        guard isViewLoaded else { return }
        let next = state()
        guard next != shown else { return }
        shown = next
        render()
        fit()
    }

    private func build() {
        stack.axis = .vertical
        stack.isLayoutMarginsRelativeArrangement = true
        stack.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 13, leading: 16, bottom: 14, trailing: 16)
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)

        let title = UILabel()
        title.text = "Context"
        title.font = Fonts.ui(.sansSemibold, 16)
        title.textColor = Palette.text
        title.accessibilityTraits = .header
        usageLabel.font = Fonts.ui(.sans, 12.5)
        let names = UIStackView(arrangedSubviews: [title, usageLabel])
        names.axis = .vertical
        names.alignment = .leading
        names.spacing = 1

        longLabel.text = "Long context"
        longLabel.font = Fonts.ui(.sansSemibold, 13)
        longSwitch.onTintColor = Palette.accent
        longSwitch.accessibilityIdentifier = "context-long"
        longSwitch.accessibilityLabel = "Long context"
        longSwitch.addAction(UIAction { [weak self] _ in self?.toggleLong() }, for: .valueChanged)
        longRow.addArrangedSubview(longLabel)
        longRow.addArrangedSubview(longSwitch)
        longRow.spacing = 8
        longRow.alignment = .center

        let header = UIStackView(arrangedSubviews: [names, UIView(), longRow])
        header.alignment = .center
        header.spacing = 8

        var chip = UIButton.Configuration.plain()
        chip.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 11, bottom: 0, trailing: 11)
        chip.background.cornerRadius = 18
        chip.background.strokeWidth = 1
        chip.cornerStyle = .fixed
        base.configuration = chip
        base.accessibilityIdentifier = "context-size-base"
        base.addAction(UIAction { [weak self] _ in
            guard let self, self.shown.card?.position != 0 else { return }
            UISelectionFeedbackGenerator().selectionChanged()
            self.pick(0)
        }, for: .touchUpInside)
        base.setContentHuggingPriority(.required, for: .horizontal)
        base.setContentCompressionResistancePriority(.required, for: .horizontal)
        slider.accessibilityIdentifier = "context-size"
        slider.accessibilityLabel = "Long context size"
        slider.onCommit = { [weak self] i in self?.pick(UInt32(i + 1)) }
        sizeRow.addArrangedSubview(base)
        sizeRow.addArrangedSubview(slider)
        sizeRow.alignment = .top
        sizeRow.spacing = 8

        caption.font = Fonts.ui(.sans, 12)
        caption.textColor = Palette.tertiary
        caption.numberOfLines = 0
        caption.accessibilityIdentifier = "context-readout"
        extendLabel.text = "Agent may extend to"
        extendLabel.font = Fonts.ui(.sans, 12)
        extendLabel.textColor = Palette.tertiary
        extendRow.spacing = 6
        extendRow.alignment = .center
        extendRow.accessibilityIdentifier = "context-extend"
        warning.font = Fonts.ui(.sans, 12)
        warning.textColor = Palette.warning
        warning.numberOfLines = 0

        compactButton.accessibilityIdentifier = "context-compact"
        compactButton.addAction(UIAction { [weak self] _ in self?.compact?() }, for: .touchUpInside)
        var more = UIButton.Configuration.plain()
        var label = AttributedString("Stats")
        label.font = Fonts.ui(.sans, 13)
        more.attributedTitle = label
        more.image = UIImage(systemName: "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold))
        more.imagePlacement = .trailing
        more.imagePadding = 2
        more.baseForegroundColor = Palette.secondary
        more.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 6, bottom: 0, trailing: 0)
        let statsButton = UIButton(configuration: more, primaryAction: UIAction { [weak self] _ in self?.openStats() })
        statsButton.accessibilityIdentifier = "context-stats"
        actions.addArrangedSubview(compactButton)
        actions.addArrangedSubview(UIView())
        actions.addArrangedSubview(statsButton)
        actions.alignment = .center
        actions.spacing = 8
        blocked.font = Fonts.ui(.sans, 12)
        blocked.textColor = Palette.tertiary
        blocked.numberOfLines = 0

        for v in [header, bar, sizeRow, caption, extendLabel, extendRow, warning, actions, blocked] as [UIView] { stack.addArrangedSubview(v) }
        stack.setCustomSpacing(6, after: extendLabel)
        stack.setCustomSpacing(10, after: extendRow)
        stack.setCustomSpacing(11, after: header)
        stack.setCustomSpacing(14, after: bar)
        stack.setCustomSpacing(10, after: sizeRow)
        stack.setCustomSpacing(12, after: warning)
        stack.setCustomSpacing(6, after: actions)

        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: view.topAnchor),
            stack.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            bar.heightAnchor.constraint(equalToConstant: 8),
            base.heightAnchor.constraint(equalToConstant: 36),
            compactButton.heightAnchor.constraint(equalToConstant: 34),
            actions.heightAnchor.constraint(equalToConstant: 34),
        ])
    }

    private func render() {
        let s = shown
        let f = s.fraction ?? 0
        usageLabel.text = s.usage
        usageLabel.isHidden = s.usage == nil
        usageLabel.textColor = ComposerControls.Context.tone(f, base: Palette.secondary)
        bar.fraction = min(1, max(0, f))
        bar.ink = ComposerControls.Context.tone(f, base: Palette.accent)
        bar.accessibilityValue = s.fraction.map { "\(Int(($0 * 100).rounded()))% used" }

        let card = s.card
        longRow.isHidden = card == nil
        sizeRow.isHidden = card == nil
        caption.isHidden = card == nil
        if let card {
            longSwitch.setOn(card.longContext, animated: view.window != nil)
            longLabel.textColor = card.longContext ? Palette.accent : Palette.secondary
            let short = card.position == 0
            var title = AttributedString(card.shortLabel)
            title.font = Fonts.ui(.sansSemibold, 12.5)
            base.configuration?.attributedTitle = title
            base.configuration?.baseForegroundColor = short ? Palette.accent : Palette.secondary
            base.configuration?.background.backgroundColor = short ? Palette.accentSoft : .clear
            base.configuration?.background.strokeColor = short ? Palette.accent : Palette.hairline
            base.accessibilityLabel = "\(card.shortLabel) window"
            base.accessibilityTraits = short ? [.button, .selected] : .button
            slider.isHidden = card.stops.isEmpty
            slider.names = card.stops
            slider.configure(count: card.stops.count, current: short ? nil : Int(card.position) - 1, captions: card.stops)
            caption.text = "\(card.windowLabel) · \(card.thresholdLabel)"
        }
        let limits = card?.limits ?? []
        extendLabel.isHidden = limits.isEmpty
        extendRow.isHidden = limits.isEmpty
        stack.setCustomSpacing(limits.isEmpty ? 3 : 10, after: caption)
        extendRow.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for (i, name) in (["Off"] + limits).enumerated() where !limits.isEmpty {
            let on = Int(card?.limit ?? 0) == i
            var config = Self.pill(name, tint: on ? Palette.accent : Palette.secondary, fill: on ? Palette.accentSoft : Palette.controlFill)
            config.contentInsets = NSDirectionalEdgeInsets(top: 5, leading: 11, bottom: 5, trailing: 11)
            let chip = UIButton(configuration: config, primaryAction: UIAction { [weak self] _ in
                UISelectionFeedbackGenerator().selectionChanged()
                self?.limit(UInt32(i))
            })
            chip.accessibilityIdentifier = "context-extend-\(i)"
            chip.accessibilityTraits = on ? [.button, .selected] : .button
            extendRow.addArrangedSubview(chip)
        }
        if !limits.isEmpty { extendRow.addArrangedSubview(UIView()) }
        warning.text = card?.warning
        warning.isHidden = card?.warning == nil

        actions.isHidden = compact == nil && stats == nil
        compactButton.isHidden = s.compact == nil
        if let c = s.compact {
            let off = c.blocked != nil || c.running
            var config = Self.pill(c.running ? "Compacting…" : "Compact now", tint: off ? Palette.tertiary : Palette.accent, fill: off ? Palette.controlFill : Palette.accentSoft)
            config.showsActivityIndicator = c.running
            config.imagePadding = 6
            compactButton.configuration = config
            compactButton.isEnabled = !off
            compactButton.accessibilityHint = c.blocked
        }
        blocked.text = s.compact?.blocked
        blocked.isHidden = s.compact?.blocked == nil
    }

    private func openStats() {
        guard let sheet = stats?(), let host = presentingViewController else { return }
        close { host.present(sheet, animated: true) }
    }

    private final class Bar: UIView {
        var fraction: Double = 0 { didSet { if fraction != oldValue { animateFill() } } }
        var ink: UIColor = Palette.accent { didSet { fill.backgroundColor = ink } }
        private let fill = UIView()

        override init(frame: CGRect) {
            super.init(frame: frame)
            backgroundColor = Palette.chip
            layer.cornerRadius = 4
            fill.layer.cornerRadius = 4
            fill.backgroundColor = ink
            addSubview(fill)
            isAccessibilityElement = true
            accessibilityLabel = "Context used"
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError() }

        private func animateFill() {
            guard window != nil, !UIAccessibility.isReduceMotionEnabled else { return setNeedsLayout() }
            UIViewPropertyAnimator(duration: 0.4, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
                self.layoutFill()
            }.startAnimation()
        }

        private func layoutFill() {
            let width = fraction > 0 ? max(4, bounds.width * CGFloat(fraction)) : 0
            fill.frame = CGRect(x: 0, y: 0, width: width, height: bounds.height)
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            layoutFill()
        }
    }
}
