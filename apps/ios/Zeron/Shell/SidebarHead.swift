import UIKit

/// Home, the bot and More: the sidebar's first rows, which scroll away with its list.
final class SidebarHead: UIView {
    struct Entry: Equatable {
        let id: String
        let title: String
        let image: UIImage?
        let badge: String?
        let on: Bool
    }

    private static let pitch: CGFloat = 52
    /// Under the last row, before the list begins.
    private static let gap: CGFloat = 26

    var onSelect: ((String) -> Void)?
    private var entries: [Entry] = []
    private var rows: [Row] = []
    var height: CGFloat { Self.pitch * CGFloat(max(3, rows.count)) + Self.gap }

    func show(_ next: [Entry]) {
        guard next != entries else { return }
        entries = next
        rows.forEach { $0.removeFromSuperview() }
        rows = next.map { entry in
            let row = Row(entry) { [weak self] in self?.onSelect?(entry.id) }
            addSubview(row)
            return row
        }
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        for (i, row) in rows.enumerated() { row.frame = CGRect(x: 0, y: Self.pitch * CGFloat(i), width: bounds.width, height: Self.pitch) }
    }

    /// A plain view: the list's pan never takes a touch back from a control, and a drag from a row must scroll.
    private final class Row: UIView {
        private let icon = UIImageView()
        private let label = FadingLabel()
        private let badge = UILabel()
        private let onSelect: () -> Void

        init(_ entry: Entry, onSelect: @escaping () -> Void) {
            self.onSelect = onSelect
            super.init(frame: .zero)
            icon.image = entry.image?.applyingSymbolConfiguration(UIImage.SymbolConfiguration(pointSize: 19, weight: .medium)) ?? entry.image
            icon.contentMode = entry.image?.isSymbolImage == true ? .center : .scaleAspectFit
            icon.tintColor = Palette.text
            label.font = Fonts.ui(.sansMedium, 19.5)
            label.text = entry.title
            label.textColor = Palette.text
            badge.font = Fonts.ui(.sansSemibold, 11)
            badge.text = entry.badge
            badge.textColor = Palette.background
            badge.backgroundColor = Palette.ask
            badge.textAlignment = .center
            badge.isHidden = entry.badge == nil
            badge.layer.cornerRadius = 8
            badge.clipsToBounds = true
            for v in [icon, label, badge] as [UIView] {
                v.isUserInteractionEnabled = false
                addSubview(v)
            }
            isAccessibilityElement = true
            accessibilityIdentifier = "drawer-nav-\(entry.id)"
            accessibilityLabel = entry.title
            accessibilityValue = entry.badge
            accessibilityTraits = entry.on ? [.button, .selected] : .button
        }

        required init?(coder: NSCoder) { fatalError() }

        override func layoutSubviews() {
            super.layoutSubviews()
            let badgeWidth = badge.isHidden ? 0 : max(16, ceil(badge.intrinsicContentSize.width) + 8)
            let words = min(ceil(label.sizeThatFits(CGSize(width: 1000, height: bounds.height)).width), max(0, bounds.width - 65 - 28 - badgeWidth))
            icon.frame = CGRect(x: 27, y: bounds.midY - 12, width: 24, height: 24)
            label.frame = CGRect(x: 65, y: 0, width: words, height: bounds.height)
            badge.frame = CGRect(x: 65 + words + 8, y: bounds.midY - 8, width: badgeWidth, height: 16)
        }

        private func press(_ on: Bool) {
            UIView.animate(withDuration: 0.12, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) { self.alpha = on ? 0.55 : 1 }
        }

        override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) { press(true) }

        override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { press(false) }

        override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
            press(false)
            if let touch = touches.first, bounds.insetBy(dx: 0, dy: -20).contains(touch.location(in: self)) { onSelect() }
        }

        override func accessibilityActivate() -> Bool {
            onSelect()
            return true
        }
    }
}

/// The device chips with the list's menu at their end. Without chips the menu stands beside the greeting.
final class SidebarFilter: UIView {
    let scroll = FadingScrollView()
    let options: UIButton
    var hasChips = false { didSet { scroll.isHidden = !hasChips } }

    init(options: UIButton) {
        self.options = options
        super.init(frame: .zero)
        scroll.showsHorizontalScrollIndicator = false
        scroll.isHidden = true
        addSubview(scroll)
    }

    required init?(coder: NSCoder) { fatalError() }

    /// Takes the menu back from the greeting.
    func holdOptions() {
        options.configuration?.background.backgroundColor = Palette.controlFill
        if options.superview !== self { addSubview(options) }
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let side: CGFloat = 32
        if options.superview === self { options.frame = CGRect(x: bounds.width - 16 - side, y: 0, width: side, height: side) }
        scroll.frame = CGRect(x: 0, y: 0, width: options.superview === self ? bounds.width - 16 - side - 6 : bounds.width, height: side)
    }
}
