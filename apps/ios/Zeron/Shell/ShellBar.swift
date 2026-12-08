import UIKit

final class ShellBar: UIView {
    var onSelect: ((UITab) -> Void)?
    private let row = UIStackView()
    private let marker = UIView()
    private let fill = UIView()
    private let lens = Glass.surface()
    private var items: [(tab: UITab, button: UIButton, badge: UILabel)] = []
    private var selected: UITab?
    private var settle: DispatchWorkItem?
    private static let slot = CGSize(width: 66, height: 40)

    override init(frame: CGRect) {
        super.init(frame: frame)
        accessibilityIdentifier = "shell-bar"
        marker.isUserInteractionEnabled = false
        marker.bounds.size = Self.slot
        marker.isHidden = true
        fill.backgroundColor = Palette.controlFill
        fill.layer.cornerRadius = Self.slot.height / 2
        fill.layer.cornerCurve = .continuous
        lens.effect = nil
        for v in [fill, lens] as [UIView] {
            v.frame = marker.bounds
            v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            marker.addSubview(v)
        }
        addSubview(marker)
        row.axis = .horizontal
        row.spacing = 26
        row.alignment = .center
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: leadingAnchor),
            row.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    private static let symbols: [String: (String, String)] = [
        "sessions": ("house", "house.fill"),
        "more": ("square.grid.2x2", "square.grid.2x2.fill"),
    ]

    func set(_ tabs: [UITab], selected next: UITab?) {
        if items.count != tabs.count || zip(items, tabs).contains(where: { $0.tab !== $1 }) { rebuild(tabs) }
        let moved = selected != nil && selected !== next && window != nil
        selected = next
        for item in items { style(item, animated: moved) }
        place(animated: moved)
    }

    private func rebuild(_ tabs: [UITab]) {
        row.arrangedSubviews.forEach { $0.removeFromSuperview() }
        items = tabs.map { tab in
            let button = UIButton(configuration: .plain(), primaryAction: UIAction { [weak self] _ in self?.onSelect?(tab) })
            button.accessibilityIdentifier = "tab-\(tab.identifier)"
            button.translatesAutoresizingMaskIntoConstraints = false
            let badge = UILabel()
            badge.font = Fonts.ui(.sansSemibold, 11)
            badge.textColor = .white
            badge.textAlignment = .center
            badge.backgroundColor = .systemRed
            badge.layer.cornerRadius = 8
            badge.clipsToBounds = true
            badge.isUserInteractionEnabled = false
            badge.translatesAutoresizingMaskIntoConstraints = false
            button.addSubview(badge)
            NSLayoutConstraint.activate([
                button.widthAnchor.constraint(equalToConstant: Self.slot.width),
                button.heightAnchor.constraint(equalToConstant: Self.slot.height),
                badge.centerXAnchor.constraint(equalTo: button.centerXAnchor, constant: 14),
                badge.centerYAnchor.constraint(equalTo: button.centerYAnchor, constant: -10),
                badge.heightAnchor.constraint(equalToConstant: 16),
                badge.widthAnchor.constraint(greaterThanOrEqualToConstant: 16),
            ])
            row.addArrangedSubview(button)
            return (tab, button, badge)
        }
    }

    private func style(_ item: (tab: UITab, button: UIButton, badge: UILabel), animated: Bool) {
        let on = item.tab === selected
        var config = UIButton.Configuration.plain()
        if let names = Self.symbols[item.tab.identifier] {
            config.image = UIImage(systemName: on ? names.1 : names.0)
        } else if let image = item.tab.image {
            config.image = image.isSymbolImage || image.renderingMode == .alwaysTemplate ? image : image.withRenderingMode(.alwaysOriginal)
        }
        config.preferredSymbolConfigurationForImage = UIImage.SymbolConfiguration(pointSize: 20, weight: .medium)
        config.baseForegroundColor = on ? Palette.text : Palette.secondary
        config.contentInsets = .zero
        let button = item.button
        if animated, !UIAccessibility.isReduceMotionEnabled {
            UIView.transition(with: button, duration: 0.2, options: [.transitionCrossDissolve, .allowUserInteraction]) { button.configuration = config }
        } else {
            button.configuration = config
        }
        button.accessibilityLabel = item.tab.title
        button.accessibilityValue = item.tab.badgeValue
        if on { button.accessibilityTraits.insert(.selected) } else { button.accessibilityTraits.remove(.selected) }
        item.badge.text = item.tab.badgeValue
        item.badge.isHidden = item.tab.badgeValue == nil
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        if marker.layer.animationKeys()?.isEmpty ?? true { place(animated: false) }
    }

    private func place(animated: Bool) {
        guard let target = items.first(where: { $0.tab === selected })?.button else {
            marker.isHidden = true
            return
        }
        row.layoutIfNeeded()
        let center = convert(target.center, from: row)
        guard animated, !marker.isHidden, !UIAccessibility.isReduceMotionEnabled else {
            marker.isHidden = false
            marker.center = center
            return
        }
        settle?.cancel()
        fill.alpha = 0
        lens.effect = Glass.effect()
        UIView.animate(withDuration: 0.16, delay: 0, options: [.beginFromCurrentState, .curveEaseOut]) {
            self.marker.transform = CGAffineTransform(scaleX: 1.16, y: 1.22)
        }
        UIView.animate(withDuration: 0.46, delay: 0, usingSpringWithDamping: 0.8, initialSpringVelocity: 0.4, options: [.beginFromCurrentState, .allowUserInteraction]) {
            self.marker.center = center
        }
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            UIView.animate(withDuration: 0.28, delay: 0, options: [.beginFromCurrentState, .curveEaseInOut]) {
                self.marker.transform = .identity
                self.fill.alpha = 1
                self.lens.effect = nil
            }
        }
        settle = work
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.22, execute: work)
    }
}
