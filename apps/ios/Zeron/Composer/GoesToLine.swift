import UIKit

/// Over the words: the threads a message goes to, its picks being on pages of theirs, and a way to keep it here.
final class GoesToLine: UIView {
    struct Thread: Equatable {
        var id: String
        var title: String
        var harness: String?
    }

    var onOpen: ((String) -> Void)?
    var onClear: (() -> Void)?
    static var height: CGFloat { TypeScale.size(26) + 4 }

    private let lead = UILabel()
    private let names = UIStackView()
    private let clear = UIButton(type: .system)

    override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        alpha = 0
        accessibilityIdentifier = "composer-goes-to"
        lead.text = "Goes to"
        lead.textColor = Palette.secondary
        lead.setContentCompressionResistancePriority(.required, for: .horizontal)
        names.spacing = 8
        var x = UIButton.Configuration.plain()
        x.image = UIImage(systemName: "xmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10, weight: .semibold))
        x.baseForegroundColor = Palette.tertiary
        x.contentInsets = NSDirectionalEdgeInsets(top: 8, leading: 14, bottom: 8, trailing: 14)
        clear.configuration = x
        clear.accessibilityLabel = "Clear these picks"
        clear.accessibilityIdentifier = "composer-goes-to-clear"
        clear.addAction(UIAction { [weak self] _ in self?.onClear?() }, for: .touchUpInside)
        clear.setContentCompressionResistancePriority(.required, for: .horizontal)
        for v in [lead, names, clear] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
        }
        NSLayoutConstraint.activate([
            lead.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 20),
            lead.centerYAnchor.constraint(equalTo: bottomAnchor, constant: -Self.height / 2 + 2),
            names.leadingAnchor.constraint(equalTo: lead.trailingAnchor, constant: 7),
            names.centerYAnchor.constraint(equalTo: lead.centerYAnchor),
            names.trailingAnchor.constraint(lessThanOrEqualTo: clear.leadingAnchor),
            clear.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4),
            clear.centerYAnchor.constraint(equalTo: lead.centerYAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ threads: [Thread]) {
        lead.font = Fonts.ui(.sans, TypeScale.size(13.5))
        names.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for thread in threads {
            var c = UIButton.Configuration.plain()
            c.title = thread.title
            c.titleLineBreakMode = .byTruncatingTail
            c.image = BrandMarks.image(for: thread.harness, side: TypeScale.size(14))
            c.imagePadding = 5
            c.baseForegroundColor = Palette.text
            c.contentInsets = .zero
            c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
                var a = attrs
                a.font = Fonts.ui(.sansMedium, TypeScale.size(13.5))
                return a
            }
            let button = UIButton(configuration: c, primaryAction: UIAction { [weak self] _ in self?.onOpen?(thread.id) })
            button.accessibilityIdentifier = "composer-goes-to-thread"
            button.accessibilityLabel = "Goes to \(thread.title)"
            names.addArrangedSubview(button)
        }
    }
}
