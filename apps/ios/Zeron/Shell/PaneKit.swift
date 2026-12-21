import UIKit

enum PaneFont {
    static func ui(_ face: FaceRole, _ base: CGFloat, atMost limit: CGFloat = 1.6) -> UIFont {
        Fonts.ui(face, (base * min(TypeScale.factor, limit) * 2).rounded() / 2)
    }
}

/// The light that falls on the pane from its outer edge.
final class PaneWash: UIView {
    override class var layerClass: AnyClass { CAGradientLayer.self }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        let gradient = layer as! CAGradientLayer
        gradient.startPoint = CGPoint(x: 1, y: 0.5)
        gradient.endPoint = CGPoint(x: 0, y: 0.5)
        gradient.locations = [0, 0.62]
        restyle()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: PaneWash, _) in self.restyle() }
    }

    required init?(coder: NSCoder) { fatalError() }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        restyle()
    }

    private func restyle() {
        let tint = Palette.controlFill.resolvedColor(with: traitCollection)
        (layer as! CAGradientLayer).colors = [tint.cgColor, tint.withAlphaComponent(0).cgColor]
    }
}

class PaneChip: UIButton {
    static let fill = Palette.dynamic(0x27272C, 0xE8E8EA, alpha: 0.125)

    let row = UIStackView()
    let label = UILabel()
    private let glyph = StatusGlyph()
    var on = false { didSet { if on != oldValue { restyle(animated: window != nil) } } }

    init(title: String? = nil, symbol: String? = nil) {
        super.init(frame: .zero)
        layer.cornerRadius = 18
        glyph.isHidden = true
        label.text = title
        label.setContentCompressionResistancePriority(.required, for: .horizontal)
        label.setContentHuggingPriority(.required, for: .horizontal)
        label.isHidden = title == nil
        accessibilityLabel = title
        row.spacing = 7
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        row.addArrangedSubview(glyph)
        if let symbol {
            let icon = UIImageView(image: UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 14, weight: .semibold)))
            icon.tintColor = Palette.secondary
            row.addArrangedSubview(icon)
        }
        row.addArrangedSubview(label)
        addSubview(row)
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 36),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 13),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -13),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
        restyle(animated: false)
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (self: PaneChip, _) in self.restyle(animated: false) }
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(title: String, glyph kind: StatusGlyph.Kind) {
        label.text = title
        accessibilityLabel = title
        glyph.kind = kind
        glyph.isHidden = kind == .none
    }

    private func restyle(animated: Bool) {
        label.font = PaneFont.ui(on ? .sansSemibold : .sansMedium, 14.5, atMost: 1.3)
        accessibilityTraits = on ? [.button, .selected] : .button
        let paint = {
            self.backgroundColor = self.on ? Self.fill : .clear
            self.label.textColor = self.on ? Palette.text : Palette.secondary
        }
        guard animated else { return paint() }
        UIView.animate(withDuration: 0.16, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction], animations: paint)
    }

    override var intrinsicContentSize: CGSize { CGSize(width: UIView.noIntrinsicMetric, height: 36) }

    override var isHighlighted: Bool { didSet { alpha = isHighlighted ? 0.6 : 1 } }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.insetBy(dx: 0, dy: -4).contains(point)
    }
}

/// What a tab says when it has nothing to list.
final class PaneMessage: UIView {
    private let label = UILabel()
    private let button = UIButton(type: .custom)
    private var act: (() -> Void)?

    init() {
        super.init(frame: .zero)
        label.numberOfLines = 0
        label.textAlignment = .center
        label.textColor = Palette.secondary
        label.accessibilityIdentifier = "pane-message"
        button.backgroundColor = Palette.accentSoft
        button.setTitleColor(Palette.accent, for: .normal)
        button.layer.cornerRadius = 20
        button.accessibilityIdentifier = "pane-message-action"
        button.addAction(UIAction { [weak self] _ in self?.act?() }, for: .touchUpInside)
        let stack = UIStackView(arrangedSubviews: [label, button])
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 16
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: centerYAnchor, constant: -40),
            stack.widthAnchor.constraint(lessThanOrEqualTo: widthAnchor, constant: -64),
            button.heightAnchor.constraint(equalToConstant: 40),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    // Only the button takes touches, so a page's header and list behind the message stay usable.
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        return hit === self ? nil : hit
    }

    func show(_ text: String, action title: String? = nil, act: (() -> Void)? = nil) {
        self.act = act
        label.font = PaneFont.ui(.sans, 15)
        label.text = text
        button.isHidden = title == nil
        button.configuration = {
            var c = UIButton.Configuration.plain()
            c.contentInsets = .init(top: 0, leading: 18, bottom: 0, trailing: 18)
            c.attributedTitle = AttributedString(title ?? "", attributes: AttributeContainer([.font: PaneFont.ui(.sansSemibold, 14), .foregroundColor: Palette.accent]))
            return c
        }()
    }
}
