import UIKit

final class Toast: UIView {
    private static weak var current: Toast?
    private let glass = Glass.surface()
    private var dismissWork: DispatchWorkItem?

    static func show(_ text: String, action: String? = nil, in window: UIWindow?, atTop: Bool = false, above bar: UIView? = nil, lasting: TimeInterval = 4, handler: (() -> Void)? = nil) {
        guard let window else { return }
        current?.dismiss(animated: false)
        let toast = Toast(text: text, action: action, width: window.bounds.width, handler: handler)
        toast.translatesAutoresizingMaskIntoConstraints = false
        window.addSubview(toast)
        let gap: CGFloat = 12
        let rest: NSLayoutConstraint
        if atTop {
            rest = toast.topAnchor.constraint(equalTo: window.safeAreaLayoutGuide.topAnchor, constant: gap)
        } else if let bar, bar.window == window {
            rest = toast.bottomAnchor.constraint(equalTo: bar.topAnchor, constant: -gap)
        } else {
            rest = toast.bottomAnchor.constraint(equalTo: window.topAnchor, constant: chromeTop(in: window) - gap)
            rest.priority = .defaultHigh
        }
        NSLayoutConstraint.activate([
            toast.centerXAnchor.constraint(equalTo: window.centerXAnchor),
            rest,
            toast.bottomAnchor.constraint(lessThanOrEqualTo: window.keyboardLayoutGuide.topAnchor, constant: -gap),
            toast.widthAnchor.constraint(lessThanOrEqualTo: window.widthAnchor, constant: -48),
        ])
        current = toast
        toast.present(for: lasting)
    }

    private static func chromeTop(in window: UIWindow) -> CGFloat {
        var top = window.bounds.height - window.safeAreaInsets.bottom
        var tabs: UITabBarController? = window.rootViewController as? UITabBarController
        if tabs == nil, let split = window.rootViewController as? UISplitViewController, split.isCollapsed {
            tabs = split.viewController(for: .compact) as? UITabBarController
        }
        if let shell = tabs as? MainTabController, shell.bar.window != nil {
            top = min(top, shell.bar.convert(shell.bar.bounds, to: window).minY)
            if let accessory = shell.accessoryFrame(in: window) {
                top = min(top, accessory.minY)
            }
        }
        return top
    }

    private init(text: String, action: String?, width: CGFloat, handler: (() -> Void)?) {
        super.init(frame: .zero)
        glass.translatesAutoresizingMaskIntoConstraints = false
        addSubview(glass)
        let label = UILabel()
        label.text = text
        label.font = Fonts.ui(.sansMedium, 15)
        label.textColor = Palette.text
        label.numberOfLines = 0
        let stack = UIStackView(arrangedSubviews: [label])
        stack.spacing = 14
        stack.alignment = .center
        // Left to itself, Auto Layout wraps a two-line label at the width of the button beside it.
        var room = width - 48 - 20 - (action == nil ? 20 : 10)
        if let action {
            var c = UIButton.Configuration.filled()
            c.title = action
            c.baseBackgroundColor = Palette.text
            c.baseForegroundColor = Palette.background
            c.cornerStyle = .capsule
            c.contentInsets = NSDirectionalEdgeInsets(top: 6, leading: 12, bottom: 6, trailing: 12)
            c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { a in
                var a = a
                a.font = Fonts.ui(.sansSemibold, 14)
                return a
            }
            let b = UIButton(configuration: c, primaryAction: UIAction { [weak self] _ in
                handler?()
                self?.dismiss(animated: true)
            })
            b.accessibilityIdentifier = "toast-action"
            b.setContentHuggingPriority(.required, for: .horizontal)
            b.setContentCompressionResistancePriority(.required, for: .horizontal)
            stack.addArrangedSubview(b)
            room -= stack.spacing + b.intrinsicContentSize.width
        }
        label.preferredMaxLayoutWidth = room
        stack.translatesAutoresizingMaskIntoConstraints = false
        glass.contentView.addSubview(stack)
        NSLayoutConstraint.activate([
            glass.topAnchor.constraint(equalTo: topAnchor),
            glass.bottomAnchor.constraint(equalTo: bottomAnchor),
            glass.leadingAnchor.constraint(equalTo: leadingAnchor),
            glass.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.topAnchor.constraint(equalTo: glass.contentView.topAnchor, constant: 12),
            stack.bottomAnchor.constraint(equalTo: glass.contentView.bottomAnchor, constant: -12),
            stack.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor, constant: action == nil ? -20 : -10),
        ])
        accessibilityIdentifier = "toast"
    }

    required init?(coder: NSCoder) { fatalError() }

    private func present(for time: TimeInterval) {
        Glass.setVisible(glass, false, animated: false)
        transform = CGAffineTransform(translationX: 0, y: 16)
        UIView.animate(withDuration: 0.4, delay: 0, usingSpringWithDamping: 0.85, initialSpringVelocity: 0) {
            self.transform = .identity
        }
        Glass.setVisible(glass, true)
        UIAccessibility.post(notification: .announcement, argument: (glass.contentView.subviews.first?.subviews.first as? UILabel)?.text)
        let work = DispatchWorkItem { [weak self] in self?.dismiss(animated: true) }
        dismissWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + time, execute: work)
    }

    func dismiss(animated: Bool) {
        dismissWork?.cancel()
        guard animated else { return removeFromSuperview() }
        Glass.setVisible(glass, false)
        UIView.animate(withDuration: 0.25, animations: {
            self.transform = CGAffineTransform(translationX: 0, y: 12)
        }, completion: { _ in self.removeFromSuperview() })
    }
}
