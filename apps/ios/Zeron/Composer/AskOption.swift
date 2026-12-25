import UIKit

/// One answer to a question: a round check to pick one, a square one to pick several.
final class AskOption: UIControl {
    private let ring = UIView()
    private let mark = UIView()
    private let check = UIImageView(image: UIImage(systemName: "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10.5, weight: .bold)))
    private let label = UILabel()

    init(_ text: String, square: Bool) {
        super.init(frame: .zero)
        layer.cornerRadius = 14
        layer.cornerCurve = .continuous
        backgroundColor = Palette.controlFill
        ring.layer.cornerRadius = 14
        ring.layer.cornerCurve = .continuous
        ring.layer.borderWidth = 1.5
        ring.alpha = 0
        mark.layer.cornerRadius = square ? 6 : 10
        mark.layer.cornerCurve = .continuous
        mark.layer.borderWidth = 1.6
        check.tintColor = .white
        check.contentMode = .center
        check.alpha = 0
        label.text = text
        label.font = Fonts.ui(.sansMedium, TypeScale.size(15.5))
        label.textColor = Palette.text
        label.numberOfLines = 0
        mark.addSubview(check)
        for v in [ring, mark, label] as [UIView] {
            v.isUserInteractionEnabled = false
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
        }
        check.translatesAutoresizingMaskIntoConstraints = false
        let rest = heightAnchor.constraint(equalToConstant: 46)
        rest.priority = .defaultLow
        NSLayoutConstraint.activate([
            rest,
            heightAnchor.constraint(greaterThanOrEqualToConstant: 46),
            ring.topAnchor.constraint(equalTo: topAnchor),
            ring.bottomAnchor.constraint(equalTo: bottomAnchor),
            ring.leadingAnchor.constraint(equalTo: leadingAnchor),
            ring.trailingAnchor.constraint(equalTo: trailingAnchor),
            mark.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 13),
            mark.centerYAnchor.constraint(equalTo: centerYAnchor),
            mark.widthAnchor.constraint(equalToConstant: 20),
            mark.heightAnchor.constraint(equalToConstant: 20),
            check.centerXAnchor.constraint(equalTo: mark.centerXAnchor),
            check.centerYAnchor.constraint(equalTo: mark.centerYAnchor),
            label.leadingAnchor.constraint(equalTo: mark.trailingAnchor, constant: 11),
            label.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -13),
            label.centerYAnchor.constraint(equalTo: centerYAnchor),
            label.topAnchor.constraint(greaterThanOrEqualTo: topAnchor, constant: 9),
            label.bottomAnchor.constraint(lessThanOrEqualTo: bottomAnchor, constant: -9),
        ])
        isAccessibilityElement = true
        accessibilityLabel = text
        accessibilityTraits = .button
        paintBorders()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: AskOption, _) in self.paintBorders() }
    }

    required init?(coder: NSCoder) { fatalError() }

    private(set) var picked = false

    func setPicked(_ on: Bool, animated: Bool) {
        guard on != picked else { return }
        picked = on
        accessibilityTraits = on ? [.button, .selected] : .button
        mark.layer.borderWidth = on ? 0 : 1.6
        let still = !animated || UIAccessibility.isReduceMotionEnabled
        let paint = {
            self.backgroundColor = on ? Palette.dual(Palette.accent.withAlphaComponent(0.1), Palette.accent.withAlphaComponent(0.14)) : Palette.controlFill
            self.ring.alpha = on ? 1 : 0
            self.mark.backgroundColor = on ? Palette.accent : .clear
        }
        guard animated else {
            check.alpha = on ? 1 : 0
            check.transform = .identity
            return paint()
        }
        Ease.run(still ? Ease.reduced : 0.16, Ease.soft, paint)
        Ease.run(still ? Ease.reduced : 0.1, Ease.soft, { self.check.alpha = on ? 1 : 0 })
        guard !still else { return check.transform = .identity }
        let small = CGAffineTransform(scaleX: 0.4, y: 0.4)
        if on, check.transform.isIdentity { UIView.performWithoutAnimation { check.transform = small } }
        Ease.run(0.24, Ease.pop, { self.check.transform = on ? .identity : small })
    }

    private func paintBorders() {
        ring.layer.borderColor = Palette.accent.resolvedColor(with: traitCollection).cgColor
        mark.layer.borderColor = Palette.tertiary.resolvedColor(with: traitCollection).cgColor
    }
}

/// A flat capsule or block of the panel's own colours, faint while it can't be pressed.
final class AskButton: UIButton {
    enum Look { case solid, soft }

    private let ink: UIColor

    init(_ look: Look, radius: CGFloat?, action: @escaping () -> Void) {
        ink = look == .solid ? Palette.background : Palette.text
        super.init(frame: .zero)
        var c = UIButton.Configuration.filled()
        // (Set on the background, not as the base colour: a disabled button would turn that grey.)
        c.background.backgroundColor = look == .solid ? Palette.text : Palette.controlFillStrong
        if let radius {
            c.cornerStyle = .fixed
            c.background.cornerRadius = radius
        } else {
            c.cornerStyle = .capsule
        }
        c.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 20, bottom: 0, trailing: 20)
        c.titleLineBreakMode = .byTruncatingTail
        configuration = c
        addAction(UIAction { _ in action() }, for: .touchUpInside)
    }

    required init?(coder: NSCoder) { fatalError() }

    func setTitle(_ text: String, size: CGFloat) {
        var title = AttributedString(text)
        title.font = Fonts.ui(.sansSemibold, TypeScale.size(size))
        title.foregroundColor = ink
        configuration?.attributedTitle = title
    }

    func setReady(_ ready: Bool, animated: Bool) {
        isEnabled = ready
        let paint = { self.alpha = ready ? 1 : 0.35 }
        if animated { Ease.run(0.16, Ease.soft, paint) } else { paint() }
    }

    func confirm() {
        let mark = UIImageView(image: UIImage(systemName: "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 14, weight: .bold)))
        mark.tintColor = ink
        mark.translatesAutoresizingMaskIntoConstraints = false
        addSubview(mark)
        NSLayoutConstraint.activate([mark.centerXAnchor.constraint(equalTo: centerXAnchor), mark.centerYAnchor.constraint(equalTo: centerYAnchor)])
        UIView.performWithoutAnimation {
            mark.alpha = 0
            if !UIAccessibility.isReduceMotionEnabled { mark.transform = CGAffineTransform(scaleX: 0.4, y: 0.4) }
            layoutIfNeeded()
        }
        UIView.transition(with: self, duration: 0.1, options: [.transitionCrossDissolve, .allowUserInteraction]) {
            // (A bare .clear is SwiftUI's colour here, which UIKit does not read.)
            self.configuration?.attributedTitle?.foregroundColor = UIColor.clear
        }
        // Measured after a tap: the title takes 0.17 s to go, whatever the time above.
        Ease.run(0.08, Ease.soft, after: 0.16, { mark.alpha = 1 })
        Ease.run(0.2, Ease.pop, after: 0.16, { mark.transform = .identity })
    }

    func shake() {
        guard !UIAccessibility.isReduceMotionEnabled else { return }
        let shake = CAKeyframeAnimation(keyPath: "transform.translation.x")
        shake.values = [0, -5, 4, -2, 0]
        shake.duration = 0.32
        layer.add(shake, forKey: "shake")
    }

    override var isHighlighted: Bool {
        didSet { if isEnabled, isHighlighted != oldValue { UIView.animate(withDuration: 0.12) { self.alpha = self.isHighlighted ? 0.7 : 1 } } }
    }
}
