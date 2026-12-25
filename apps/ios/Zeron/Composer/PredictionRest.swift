import UIKit

/// The key or gesture that takes a prediction, on a small chip after it.
final class KeyBadge: UIButton {
    init(_ title: String) {
        super.init(frame: .zero)
        var c = UIButton.Configuration.filled()
        c.title = title
        c.baseBackgroundColor = Palette.chip
        c.baseForegroundColor = Palette.secondary
        c.cornerStyle = .capsule
        c.contentInsets = NSDirectionalEdgeInsets(top: 1, leading: 6, bottom: 1, trailing: 6)
        c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var attrs = attrs
            attrs.font = .systemFont(ofSize: 11, weight: .semibold)
            return attrs
        }
        configuration = c
        isUserInteractionEnabled = false
        setContentCompressionResistancePriority(.required, for: .horizontal)
    }

    required init?(coder: NSCoder) { fatalError() }
}

/// The rest of a prediction after the words that begin it; a tap takes it.
final class PredictionRest: PressableControl {
    var font: UIFont? { didSet { label.font = font } }
    /// The words and the chip, uncut.
    private(set) var width: CGFloat = 0

    // Hidden inside a text view, it would still be read out.
    override var isHidden: Bool { didSet { isAccessibilityElement = !isHidden } }

    private let label = UILabel()
    private let badge = KeyBadge("tap")
    private static let gap: CGFloat = 6
    private static let least: CGFloat = 24

    init() {
        super.init(frame: .zero)
        label.textColor = Palette.tertiary
        label.lineBreakMode = .byTruncatingTail
        addSubview(label)
        addSubview(badge)
        accessibilityTraits = .button
        accessibilityLabel = "Use suggestion"
        accessibilityIdentifier = "composer-prediction-rest"
    }

    required init?(coder: NSCoder) { fatalError() }

    /// False when the line has no room for any of it.
    func show(_ words: String, room: CGFloat) -> Bool {
        label.text = words
        accessibilityValue = words
        let chip = Self.gap + badge.intrinsicContentSize.width
        width = ceil(label.intrinsicContentSize.width) + chip
        setNeedsLayout()
        return room >= min(width, Self.least + chip)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let chip = badge.intrinsicContentSize
        label.frame = CGRect(x: 0, y: 0, width: bounds.width - chip.width - Self.gap, height: bounds.height)
        badge.frame = CGRect(x: bounds.width - chip.width, y: (bounds.height - chip.height) / 2, width: chip.width, height: chip.height)
    }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.insetBy(dx: -4, dy: -8).contains(point)
    }
}
