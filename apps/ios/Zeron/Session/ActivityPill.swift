import UIKit

struct ActivitySummary: Equatable {
    var asking = 0
    var working = 0
    var total = 0
    var shells = 0
    var terminals = 0
    var yours = 0
    var review = false

    init() {}

    init(threads: ThreadList, background: SessionChrome.Background, terminals: Int) {
        let kinds = threads.lines.compactMap(ActivityCounts.kind)
        asking = kinds.filter { $0 == .asking }.count
        working = background.working + kinds.filter { $0 == .working }.count
        total = background.agents + kinds.count
        shells = background.shells
        self.terminals = terminals
        yours = threads.lines.filter(\.yours).count
        review = background.review
    }

    var isEmpty: Bool { total == 0 && shells == 0 && terminals == 0 && yours == 0 && !review && asking == 0 }

    var title: String {
        asking > 0 ? "\(asking) need\(asking == 1 ? "s" : "") you" : working > 0 ? "\(working) working" : "Activity"
    }

    var tails: [String] {
        [
            asking > 0 && working > 0 ? "\(working) working" : nil,
            shells > 0 ? Self.count(shells, "shell") : nil,
            terminals > 0 ? Self.count(terminals, "terminal") : nil,
            yours > 0 ? Self.count(yours, "thread") : nil,
            review ? "review" : nil,
        ].compactMap { $0 }
    }

    var line: String {
        var parts: [String] = []
        if asking > 0 { parts.append("\(asking) need\(asking == 1 ? "s" : "") you") }
        if working > 0 {
            parts.append("\(working) of \(max(total, working)) working")
        } else if shells > 0 {
            parts.append("\(Self.count(shells, "shell")) running")
        } else if parts.isEmpty {
            parts.append("Nothing running")
        }
        return parts.joined(separator: " \u{00B7} ")
    }

    private static func count(_ n: Int, _ noun: String) -> String {
        "\(n) \(noun)\(n == 1 ? "" : "s")"
    }
}

extension ThreadList {
    /// Every thread, a batch's own ones in its place.
    var lines: [ThreadLine] { groups.flatMap(\.lines).flatMap { $0.batch.isEmpty ? [$0] : $0.batch } }
}

final class ActivityPill: UIControl {
    private let glass = Glass.surface(interactive: true)
    private let glyph = StatusGlyph()
    private let icon = UIImageView(image: UIImage(named: "tool-bot")?.withRenderingMode(.alwaysTemplate))
    private let label = UILabel()
    private let chevron = UIImageView(image: UIImage(systemName: "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold)))

    override init(frame: CGRect) {
        super.init(frame: frame)
        glass.isUserInteractionEnabled = false
        glass.translatesAutoresizingMaskIntoConstraints = false
        addSubview(glass)
        icon.tintColor = Palette.tertiary
        icon.contentMode = .scaleAspectFit
        chevron.tintColor = Palette.tertiary
        chevron.contentMode = .center
        label.lineBreakMode = .byTruncatingTail
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        for v in [glyph, icon, chevron] as [UIView] {
            v.setContentCompressionResistancePriority(.required, for: .horizontal)
            v.setContentHuggingPriority(.required, for: .horizontal)
        }
        let row = UIStackView(arrangedSubviews: [glyph, icon, label, chevron])
        row.spacing = 7
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        glass.contentView.addSubview(row)
        NSLayoutConstraint.activate([
            glass.topAnchor.constraint(equalTo: topAnchor),
            glass.bottomAnchor.constraint(equalTo: bottomAnchor),
            glass.leadingAnchor.constraint(equalTo: leadingAnchor),
            glass.trailingAnchor.constraint(equalTo: trailingAnchor),
            heightAnchor.constraint(equalToConstant: 32),
            glyph.widthAnchor.constraint(equalToConstant: 12),
            glyph.heightAnchor.constraint(equalToConstant: 12),
            icon.widthAnchor.constraint(equalToConstant: 14),
            icon.heightAnchor.constraint(equalToConstant: 14),
            chevron.widthAnchor.constraint(equalToConstant: 10),
            row.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor, constant: 11),
            row.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor, constant: -9),
            row.centerYAnchor.constraint(equalTo: glass.contentView.centerYAnchor),
        ])
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityIdentifier = "activity-pill"
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(_ s: ActivitySummary) {
        let warn = s.asking > 0
        glyph.isHidden = !warn && s.working == 0
        if warn { glyph.kind = .dot(Palette.warning) } else if s.working > 0 { glyph.kind = .trailer }
        icon.isHidden = !glyph.isHidden
        let tails = s.tails
        let text = NSMutableAttributedString(string: s.title, attributes: [.font: Fonts.ui(.sansSemibold, 13), .foregroundColor: warn ? Palette.warning : Palette.text])
        let tail = tails.prefix(2).map { " \u{00B7} \($0)" }.joined() + (tails.count > 2 ? " +\(tails.count - 2)" : "")
        text.append(NSAttributedString(string: tail, attributes: [.font: Fonts.ui(.sans, 13), .foregroundColor: Palette.tertiary]))
        label.attributedText = text
        accessibilityLabel = ([s.title] + tails).joined(separator: ", ")
    }

    override var isHighlighted: Bool {
        didSet { alpha = isHighlighted ? 0.7 : 1 }
    }
}

final class QueuePill: UIControl {
    private let glass = Glass.surface(interactive: true)
    private let clock = UIImageView(image: UIImage(systemName: "clock", withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .medium)))
    private let label = UILabel()
    private let chevron = UIImageView(image: UIImage(systemName: "chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold)))
    private(set) var open = false

    override init(frame: CGRect) {
        super.init(frame: frame)
        glass.isUserInteractionEnabled = false
        glass.translatesAutoresizingMaskIntoConstraints = false
        addSubview(glass)
        clock.tintColor = Palette.tertiary
        clock.contentMode = .center
        chevron.tintColor = Palette.tertiary
        chevron.contentMode = .center
        label.font = Fonts.ui(.sansMedium, 13)
        label.textColor = Palette.secondary
        let row = UIStackView(arrangedSubviews: [clock, label, chevron])
        row.spacing = 7
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        glass.contentView.addSubview(row)
        NSLayoutConstraint.activate([
            glass.topAnchor.constraint(equalTo: topAnchor),
            glass.bottomAnchor.constraint(equalTo: bottomAnchor),
            glass.leadingAnchor.constraint(equalTo: leadingAnchor),
            glass.trailingAnchor.constraint(equalTo: trailingAnchor),
            heightAnchor.constraint(equalToConstant: 32),
            chevron.widthAnchor.constraint(equalToConstant: 12),
            row.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor, constant: 11),
            row.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor, constant: -9),
            row.centerYAnchor.constraint(equalTo: glass.contentView.centerYAnchor),
        ])
        setContentHuggingPriority(.required, for: .horizontal)
        setContentCompressionResistancePriority(.required, for: .horizontal)
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityIdentifier = "queue-pill"
        accessibilityValue = "Closed"
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(count: Int) {
        label.text = "\(count) queued"
        accessibilityLabel = "\(count) queued"
    }

    func setOpen(_ open: Bool, animated: Bool) {
        guard open != self.open else { return }
        self.open = open
        accessibilityValue = open ? "Open" : "Closed"
        let turn = { self.chevron.transform = open ? CGAffineTransform(rotationAngle: .pi) : .identity }
        guard animated, window != nil, !UIAccessibility.isReduceMotionEnabled else { return turn() }
        UIView.animate(withDuration: 0.25, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction], animations: turn)
    }

    override var isHighlighted: Bool {
        didSet { alpha = isHighlighted ? 0.7 : 1 }
    }
}
