import UIKit

/// The foot of a chat: the composer, the agent's question over it, or the question folded into a bar above it.
/// The three stay in place and are laid over each other, so nothing here depends on a stack view's own
/// hiding or on animating the glass, both of which left an open question invisible on a phone.
final class AskDock: UIView {
    enum Shown {
        case composer
        case question
        case folded
    }

    let bar = FoldedAskBar()
    private(set) var shown = Shown.composer
    private let composer: ComposerBar
    private let panel: QuestionPanel
    private var tops: [Shown: NSLayoutConstraint] = [:]

    init(composer: ComposerBar, panel: QuestionPanel) {
        self.composer = composer
        self.panel = panel
        super.init(frame: .zero)
        for v in [composer, bar, panel] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
            NSLayoutConstraint.activate([
                v.leadingAnchor.constraint(equalTo: leadingAnchor),
                v.trailingAnchor.constraint(equalTo: trailingAnchor),
            ])
        }
        tops = [
            .composer: composer.topAnchor.constraint(equalTo: topAnchor),
            .question: panel.topAnchor.constraint(equalTo: topAnchor),
            .folded: bar.topAnchor.constraint(equalTo: topAnchor),
        ]
        NSLayoutConstraint.activate([
            composer.bottomAnchor.constraint(equalTo: bottomAnchor),
            panel.bottomAnchor.constraint(equalTo: bottomAnchor),
            bar.bottomAnchor.constraint(equalTo: composer.topAnchor, constant: -8),
        ])
        tops[.composer]?.isActive = true
        settle()
    }

    required init?(coder: NSCoder) { fatalError() }

    /// `layout` lays out the whole screen: the transcript's inset follows the dock's height.
    func show(_ next: Shown, animated: Bool, layout: @escaping () -> Void) {
        let changed = next != shown
        guard changed, animated else {
            if changed { move(to: next) }
            // Told again on every render: whatever became of an animation, what is wanted is what stands.
            if animated { hold() } else { settle() }
            if changed { layout() }
            return
        }
        UIView.performWithoutAnimation {
            layout()
            for v in parts where wanted(v, in: next) && v.isHidden {
                v.isHidden = false
                v.alpha = 0
                v.transform = UIAccessibility.isReduceMotionEnabled ? .identity : away(v)
            }
        }
        move(to: next)
        let reduced = UIAccessibility.isReduceMotionEnabled
        for v in parts {
            let on = wanted(v, in: next)
            v.isUserInteractionEnabled = on
            if reduced { v.transform = .identity }
            guard v.alpha != (on ? 1 : 0) || !(on ? v.transform.isIdentity : reduced || v.transform == away(v)) else { continue }
            Ease.run(reduced ? Ease.reduced : v === panel ? 0.22 : 0.2, Ease.soft, { v.alpha = on ? 1 : 0 }) { [weak self] in
                guard let self else { return }
                v.isHidden = !self.wanted(v, in: self.shown)
            }
            guard !reduced else { continue }
            Ease.run(v === panel ? 0.36 : 0.34, Ease.out, { v.transform = on ? .identity : self.away(v) })
        }
        if reduced { UIView.performWithoutAnimation(layout) } else { Ease.run(0.36, Ease.out, layout) }
    }

    func settle() {
        UIView.performWithoutAnimation {
            for v in parts {
                let on = wanted(v, in: shown)
                v.isHidden = !on
                v.alpha = on ? 1 : 0
                v.transform = .identity
                v.isUserInteractionEnabled = on
            }
        }
    }

    private func hold() {
        for v in parts where wanted(v, in: shown) && (v.isHidden || v.alpha != 1 || !v.transform.isIdentity || !v.isUserInteractionEnabled) {
            return settle()
        }
    }

    private var parts: [UIView] { [composer, bar, panel] }

    private func wanted(_ v: UIView, in shown: Shown) -> Bool {
        switch shown {
        case .composer: v === composer
        case .question: v === panel
        case .folded: v !== panel
        }
    }

    private func move(to next: Shown) {
        tops[shown]?.isActive = false
        shown = next
        tops[next]?.isActive = true
    }

    private func away(_ v: UIView) -> CGAffineTransform {
        if v === composer { return CGAffineTransform(translationX: 0, y: 30) }
        if v === bar { return CGAffineTransform(translationX: 0, y: 40).scaledBy(x: 0.95, y: 0.95) }
        // Scaled about its bottom edge.
        return CGAffineTransform(translationX: 0, y: 60 + v.bounds.height * 0.03).scaledBy(x: 0.94, y: 0.94)
    }
}

final class FoldedAskBar: UIControl {
    private let glass = Glass.surface(radius: 22)
    private let glyph = UIImageView(image: UIImage(systemName: "questionmark.bubble", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .medium)))
    private let label = UILabel()
    private let answer = UILabel()
    private let pill = UIView()

    override init(frame: CGRect) {
        super.init(frame: frame)
        glass.isUserInteractionEnabled = false
        glyph.tintColor = Palette.ask
        glyph.contentMode = .center
        label.textColor = Palette.text
        label.lineBreakMode = .byTruncatingTail
        label.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        label.setContentHuggingPriority(UILayoutPriority(1), for: .horizontal)
        answer.text = "Answer"
        answer.textColor = Palette.ask
        pill.backgroundColor = Palette.dual(Palette.ask.withAlphaComponent(0.12), Palette.ask.withAlphaComponent(0.16))
        pill.layer.cornerRadius = 16
        pill.addSubview(answer)
        let row = UIStackView(arrangedSubviews: [glyph, label, pill])
        row.spacing = 9
        row.alignment = .center
        for v in [glass, row, answer] as [UIView] { v.translatesAutoresizingMaskIntoConstraints = false }
        addSubview(glass)
        glass.contentView.addSubview(row)
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 44),
            glass.topAnchor.constraint(equalTo: topAnchor),
            glass.bottomAnchor.constraint(equalTo: bottomAnchor),
            glass.leadingAnchor.constraint(equalTo: leadingAnchor),
            glass.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.topAnchor.constraint(equalTo: glass.contentView.topAnchor),
            row.bottomAnchor.constraint(equalTo: glass.contentView.bottomAnchor),
            row.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor, constant: 14),
            row.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor, constant: -6),
            glyph.widthAnchor.constraint(equalToConstant: 18),
            pill.heightAnchor.constraint(equalToConstant: 32),
            answer.centerYAnchor.constraint(equalTo: pill.centerYAnchor),
            answer.leadingAnchor.constraint(equalTo: pill.leadingAnchor, constant: 13),
            answer.trailingAnchor.constraint(equalTo: pill.trailingAnchor, constant: -13),
        ])
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityIdentifier = "question-answer"
        setFonts()
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (self: FoldedAskBar, _) in self.setFonts() }
    }

    required init?(coder: NSCoder) { fatalError() }

    var text: String = "" {
        didSet {
            label.text = text.split(whereSeparator: \.isNewline).joined(separator: " ")
            accessibilityLabel = "Answer: \(text)"
        }
    }

    // The bar stays 44 pt high, so its words grow only as far as that holds them.
    private func setFonts() {
        label.font = Fonts.ui(.sansMedium, min(19, TypeScale.size(14)))
        answer.font = Fonts.ui(.sansSemibold, min(17, TypeScale.size(13)))
    }

    override var isHighlighted: Bool {
        didSet { UIView.animate(withDuration: 0.12) { self.glass.contentView.alpha = self.isHighlighted ? 0.6 : 1 } }
    }
}
