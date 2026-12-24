import UIKit

extension UIView {
    /// The slow pulse of something still loading.
    func breathe() {
        layer.removeAnimation(forKey: "breathe")
        guard !UIAccessibility.isReduceMotionEnabled else { return }
        let pulse = CABasicAnimation(keyPath: "opacity")
        pulse.toValue = 0.45
        pulse.duration = 0.7
        pulse.autoreverses = true
        pulse.repeatCount = .infinity
        layer.add(pulse, forKey: "breathe")
    }
}

/// A grouped page that has not arrived: headings, and cards with a line and a meter. It fades into the real one.
final class SkeletonPage: UIView {
    private let stack = UIStackView()

    init() {
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        accessibilityIdentifier = "page-loading"
        stack.axis = .vertical
        stack.spacing = 9
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: safeAreaLayoutGuide.topAnchor, constant: 18),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -20),
        ])
        for (index, width) in [150.0, 190, 128, 176, 142, 168].enumerated() {
            if index % 3 == 0 {
                let head = UIView()
                let bar = Self.bar(index == 0 ? 74 : 92, 11)
                bar.frame.origin = CGPoint(x: 16, y: index == 0 ? 0 : 14)
                head.addSubview(bar)
                head.heightAnchor.constraint(equalToConstant: index == 0 ? 15 : 29).isActive = true
                stack.addArrangedSubview(head)
            }
            stack.addArrangedSubview(card(width))
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { stack.breathe() }
    }

    private static func bar(_ width: CGFloat, _ height: CGFloat) -> UIView {
        let bar = UIView(frame: CGRect(x: 0, y: 0, width: width, height: height))
        bar.backgroundColor = Palette.controlFill
        bar.layer.cornerRadius = height / 2
        return bar
    }

    private func card(_ width: CGFloat) -> UIView {
        let card = UIView()
        card.backgroundColor = Palette.elevated
        card.layer.cornerRadius = 22
        card.layer.cornerCurve = .continuous
        let line = Self.bar(width, 11), meter = Self.bar(0, 7)
        line.frame.origin = CGPoint(x: 18, y: 17)
        meter.translatesAutoresizingMaskIntoConstraints = false
        card.addSubview(line)
        card.addSubview(meter)
        NSLayoutConstraint.activate([
            card.heightAnchor.constraint(equalToConstant: 64),
            meter.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 18),
            meter.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -18),
            meter.topAnchor.constraint(equalTo: card.topAnchor, constant: 40),
            meter.heightAnchor.constraint(equalToConstant: 7),
        ])
        return card
    }

    func leave() {
        UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.2) { self.alpha = 0 } completion: { _ in self.removeFromSuperview() }
    }
}
