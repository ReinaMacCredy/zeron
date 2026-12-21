import UIKit

final class RunInMenu: UIView {
    struct Item {
        var id: String
        var title: String
        var subtitle: String? = nil
        var image: UIImage? = nil
        var checked = false
        var enabled = true
        var pick: () -> Void = {}
    }

    private let anchor: UIView
    private let items: () -> [Item]
    private let panel = UIView()
    private let clip = UIView()
    private let scroll = UIScrollView()
    private let header = UILabel()
    private let keyboardEdge = UIView()
    private var rows: [MenuRow] = []
    private var fitted: CGSize = .zero
    private var closing = false

    @discardableResult
    static func show(_ title: String, from anchor: UIView, items: @escaping () -> [Item]) -> RunInMenu? {
        guard let window = anchor.window else { return nil }
        let menu = RunInMenu(title: title, anchor: anchor, items: items)
        menu.frame = window.bounds
        menu.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        window.addSubview(menu)
        menu.open()
        return menu
    }

    private init(title: String, anchor: UIView, items: @escaping () -> [Item]) {
        self.anchor = anchor
        self.items = items
        super.init(frame: .zero)
        accessibilityViewIsModal = true
        accessibilityIdentifier = "run-in-menu"
        panel.backgroundColor = RunInIcon.solid
        panel.layer.cornerRadius = 22
        panel.layer.cornerCurve = .continuous
        panel.layer.shadowColor = UIColor.black.cgColor
        panel.layer.shadowOffset = CGSize(width: 0, height: 14)
        panel.layer.shadowRadius = 22
        clip.layer.cornerRadius = 22
        clip.layer.cornerCurve = .continuous
        clip.layer.borderWidth = 0.75
        clip.clipsToBounds = true
        keyboardEdge.translatesAutoresizingMaskIntoConstraints = false
        keyboardEdge.isUserInteractionEnabled = false
        addSubview(keyboardEdge)
        NSLayoutConstraint.activate([
            keyboardEdge.topAnchor.constraint(equalTo: keyboardLayoutGuide.topAnchor),
            keyboardEdge.leadingAnchor.constraint(equalTo: leadingAnchor),
        ])
        addSubview(panel)
        panel.addSubview(clip)
        clip.addSubview(scroll)
        scroll.alwaysBounceVertical = false
        scroll.contentInsetAdjustmentBehavior = .never
        header.text = title
        header.font = Fonts.ui(.sansMedium, TypeScale.size(12.5))
        header.textColor = Palette.secondary
        header.accessibilityTraits = .header
        scroll.addSubview(header)
        restyle()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: RunInMenu, _) in self.restyle() }
    }

    required init?(coder: NSCoder) { fatalError() }

    private func restyle() {
        clip.layer.borderColor = RunInIcon.rim.resolvedColor(with: traitCollection).cgColor
        panel.layer.shadowOpacity = traitCollection.userInterfaceStyle == .dark ? 0.5 : 0.16
    }

    func reload() {
        guard !closing else { return }
        build()
        place()
    }

    private func build() {
        rows.forEach { $0.removeFromSuperview() }
        rows = items().map { item in
            let row = MenuRow(item)
            row.addAction(UIAction { [weak self] _ in
                UISelectionFeedbackGenerator().selectionChanged()
                self?.close()
                item.pick()
            }, for: .touchUpInside)
            scroll.addSubview(row)
            return row
        }
    }

    private func place() {
        fitted = bounds.size
        let pad: CGFloat = 6, edge: CGFloat = 12, gap: CGFloat = 8
        let spot = anchor.convert(anchor.bounds, to: self)
        let width = min(max(210, (rows.map(\.naturalWidth).max() ?? 0) + pad * 2), min(340, bounds.width - edge * 2))
        let headHeight = ceil(header.font.lineHeight)
        header.frame = CGRect(x: pad + 11, y: pad + 6, width: width - (pad + 11) * 2, height: headHeight)
        var y = header.frame.maxY + 3
        for row in rows {
            row.frame = CGRect(x: pad, y: y, width: width - pad * 2, height: row.height)
            y += row.height
        }
        let full = y + pad
        let keys = keyboardEdge.frame.minY
        let floor = keys < bounds.height - safeAreaInsets.bottom - 1 ? keys - edge : bounds.height - 22
        let below = floor - spot.maxY - gap
        let above = spot.minY - gap - safeAreaInsets.top
        let up = full > below && above > below
        let height = min(full, max(120, up ? above : below))
        let wanted = spot.midX > bounds.midX && spot.maxX - width > edge ? spot.maxX - width : spot.minX
        let x = max(edge, min(wanted, bounds.width - width - edge))
        let t = panel.transform
        panel.transform = .identity
        panel.layer.anchorPoint = CGPoint(x: min(1, max(0, (spot.midX - x) / width)), y: up ? 1 : 0)
        panel.frame = CGRect(x: x, y: up ? spot.minY - gap - height : spot.maxY + gap, width: width, height: height)
        panel.layer.shadowPath = UIBezierPath(roundedRect: panel.bounds, cornerRadius: 22).cgPath
        panel.transform = t
        clip.frame = panel.bounds
        scroll.frame = clip.bounds
        scroll.contentSize = CGSize(width: width, height: full)
        scroll.isScrollEnabled = full > height + 0.5
    }

    private func open() {
        build()
        layoutIfNeeded()
        place()
        let still = UIAccessibility.isReduceMotionEnabled
        panel.alpha = 0
        if !still {
            panel.transform = CGAffineTransform(scaleX: 0.86, y: 0.86)
            curve(0.2) { self.panel.transform = .identity }
        }
        UIView.animate(withDuration: still ? 0.12 : 0.14, delay: 0, options: [.allowUserInteraction]) { self.panel.alpha = 1 }
        UIAccessibility.post(notification: .screenChanged, argument: header)
    }

    func close() {
        guard !closing else { return }
        closing = true
        isUserInteractionEnabled = false
        let still = UIAccessibility.isReduceMotionEnabled
        if !still { curve(0.2) { self.panel.transform = CGAffineTransform(scaleX: 0.86, y: 0.86) } }
        UIView.animate(withDuration: still ? 0.12 : 0.14, animations: { self.panel.alpha = 0 }, completion: { _ in
            self.removeFromSuperview()
            UIAccessibility.post(notification: .layoutChanged, argument: self.anchor)
        })
    }

    private func curve(_ duration: TimeInterval, _ change: @escaping () -> Void) {
        UIViewPropertyAnimator(duration: duration, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1), animations: change).startAnimation()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        if fitted != .zero, fitted != bounds.size { close() }
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        guard let touch = touches.first, !panel.frame.contains(touch.location(in: self)) else { return }
        close()
    }

    override func accessibilityPerformEscape() -> Bool {
        close()
        return true
    }

    private final class MenuRow: UIControl {
        private let icon = UIImageView()
        private let title = UILabel()
        private let subtitle = UILabel()
        private let check = UIImageView(image: RunInIcon.symbol("checkmark", 14, .semibold))
        let height: CGFloat

        init(_ item: Item) {
            title.text = item.title
            title.font = Fonts.ui(.sans, TypeScale.size(15))
            title.textColor = item.enabled ? Palette.text : Palette.tertiary
            subtitle.text = item.subtitle
            subtitle.font = Fonts.ui(.sans, TypeScale.size(12))
            subtitle.textColor = Palette.secondary
            icon.image = item.image
            icon.tintColor = Palette.text
            icon.contentMode = .center
            check.tintColor = Palette.accent
            check.contentMode = .center
            check.isHidden = !item.checked
            height = max(42, ceil(title.font.lineHeight + (item.subtitle == nil ? 0 : subtitle.font.lineHeight)) + 11)
            super.init(frame: .zero)
            layer.cornerRadius = 16
            layer.cornerCurve = .continuous
            isEnabled = item.enabled
            for v in [icon, title, subtitle, check] as [UIView] {
                v.isUserInteractionEnabled = false
                addSubview(v)
            }
            isAccessibilityElement = true
            accessibilityIdentifier = item.id
            accessibilityLabel = [item.title, item.subtitle].compactMap { $0 }.joined(separator: ", ")
            accessibilityTraits = item.checked ? [.button, .selected] : item.enabled ? .button : [.button, .notEnabled]
        }

        required init?(coder: NSCoder) { fatalError() }

        private var lead: CGFloat { icon.image == nil ? 11 : 11 + 20 + 10 }

        var naturalWidth: CGFloat {
            lead + ceil(max(title.intrinsicContentSize.width, subtitle.text == nil ? 0 : subtitle.intrinsicContentSize.width)) + (check.isHidden ? 0 : 28) + 11
        }

        override var isHighlighted: Bool {
            didSet { backgroundColor = isHighlighted ? Palette.controlFill : .clear }
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            let h = bounds.height, end = bounds.width - 11
            icon.frame = CGRect(x: 11, y: (h - 20) / 2, width: 20, height: 20)
            check.frame = CGRect(x: end - 17, y: (h - 17) / 2, width: 17, height: 17)
            let width = end - lead - (check.isHidden ? 0 : 28)
            let a = ceil(title.font.lineHeight), b = subtitle.text == nil ? 0 : ceil(subtitle.font.lineHeight)
            title.frame = CGRect(x: lead, y: (h - a - b) / 2, width: width, height: a)
            subtitle.frame = CGRect(x: lead, y: title.frame.maxY, width: width, height: b)
        }
    }
}
