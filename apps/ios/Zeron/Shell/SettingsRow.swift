import UIKit

enum SettingsStyle {
    /// 17 at the default text size and 14 at the smallest, where a base of 17 would stop at 15.
    static var rowSize: CGFloat { TypeScale.size(16.5) }
    static var rowFont: UIFont { Fonts.ui(.sans, rowSize) }
    static var noteFont: UIFont { Fonts.ui(.sans, TypeScale.size(14)) }
    static var headerFont: UIFont { Fonts.ui(.sansSemibold, rowSize) }

    static let inset: CGFloat = 20
    static let trailing: CGFloat = 19
    static let rowHeight: CGFloat = 54
    static let radius: CGFloat = 26
    static var iconCenter: CGFloat { 18 + 0.57 * rowSize }
    static var iconInset: CGFloat { 19 + 2 * rowSize }

    static let separator = Palette.dynamic(0xC7C7CC, 0x38383C)
    static let pressed = Palette.dynamic(0xEFEFF1, 0x212123)

    static func note(_ text: String) -> NSAttributedString {
        let style = NSMutableParagraphStyle()
        style.lineSpacing = 2
        return NSAttributedString(string: text, attributes: [.font: noteFont, .foregroundColor: Palette.secondary, .paragraphStyle: style])
    }
}

struct SettingsRow: Hashable {
    let id: String
    let title: String
    var subtitle: String?
    var subtitleLines = 0
    var value: String?
    var valueColor = Palette.secondary
    var online: Bool?
    var symbol: String?
    var image: UIImage?
    var symbolTint: UIColor?
    var tint = Palette.text
    var accessory: Accessory = .disclosure
    /// A chevron after a switch, button or spinner: the row still opens a page.
    var disclosure = false
    var destructive = false
    var disabled = false
    /// The switch can't move, though the row reads as usual.
    var locked = false
    /// What a page's own cell draws, so a change in it redraws the row.
    var payload: AnyHashable?

    enum Accessory: Hashable {
        case disclosure
        case none
        case action
        case check(Bool)
        case toggle(Bool)
        case menu([Option], Int)
        case slider(Slider)
        case button(String)
        case busy
    }

    struct Option: Hashable, ExpressibleByStringLiteral {
        let title: String
        var note: String?
        var symbol: String?

        init(_ title: String, note: String? = nil, symbol: String? = nil) {
            self.title = title
            self.note = note
            self.symbol = symbol
        }

        init(stringLiteral value: String) { self.init(value) }
    }

    struct Slider: Hashable {
        var value: Double
        var max: Double
        var step: Double
        var scale: Double
        var unit: String

        func text(_ v: Double) -> String { "\(Int((v * scale).rounded()))\(unit)" }
    }

    var opens: Bool {
        guard !disabled else { return false }
        return switch accessory {
        case .disclosure, .action, .check, .busy: true
        default: disclosure
        }
    }

    var spoken: String { [title, subtitle, shownValue].compactMap { $0 }.joined(separator: ", ") }

    private var shownValue: String? {
        if case let .menu(options, selected) = accessory, value == nil { return options.indices.contains(selected) ? options[selected].title : nil }
        return value
    }

    /// Beside a subtitle the value stands apart; otherwise it shares the title's line, or goes under it when both don't fit.
    var apartValue: String? { subtitle == nil ? nil : shownValue }

    var hasIcon: Bool { symbol != nil || image != nil }

    var content: UIListContentConfiguration {
        var c: UIListContentConfiguration = subtitle == nil ? .valueCell() : .subtitleCell()
        let size = SettingsStyle.rowSize
        let color = disabled ? Palette.tertiary : destructive ? Palette.danger : tint
        c.text = title
        c.textProperties.font = SettingsStyle.rowFont
        c.textProperties.color = color
        c.textToSecondaryTextVerticalPadding = 3
        c.textToSecondaryTextHorizontalPadding = 14
        if let subtitle {
            c.secondaryText = subtitle
            c.secondaryTextProperties.font = SettingsStyle.noteFont
            c.secondaryTextProperties.color = Palette.secondary
            c.secondaryTextProperties.numberOfLines = subtitleLines
        } else if let value = shownValue {
            c.secondaryAttributedText = valueText(value)
        }
        if let image = image ?? symbol.flatMap({ UIImage(systemName: $0) }) {
            c.image = image
            c.imageProperties.preferredSymbolConfiguration = UIImage.SymbolConfiguration(pointSize: size + 1)
            c.imageProperties.tintColor = symbolTint ?? color
            c.imageProperties.reservedLayoutSize = CGSize(width: 1.7 * size, height: 0)
            c.imageToTextPadding = SettingsStyle.iconInset - SettingsStyle.iconCenter - 0.85 * size
        }
        let margin: CGFloat = subtitle == nil ? 12 : 15
        c.axesPreservingSuperviewLayoutMargins = []
        c.directionalLayoutMargins = NSDirectionalEdgeInsets(
            top: margin, leading: hasIcon ? SettingsStyle.iconCenter - 0.85 * size : SettingsStyle.inset, bottom: margin, trailing: 0
        )
        return c
    }

    private func valueText(_ value: String) -> NSAttributedString {
        let font = SettingsStyle.rowFont
        let text = NSMutableAttributedString()
        if let online, let dot = UIImage(systemName: "circle.fill") {
            let mark = NSTextAttachment(image: dot)
            mark.bounds = CGRect(x: 0, y: (font.capHeight - 8) / 2, width: 8, height: 8)
            text.append(NSAttributedString(attachment: mark))
            text.append(NSAttributedString(string: "  "))
            text.addAttribute(.foregroundColor, value: online ? Palette.success : Palette.tertiary, range: NSRange(location: 0, length: text.length))
        }
        text.append(NSAttributedString(string: value, attributes: [.foregroundColor: disabled ? Palette.tertiary : valueColor]))
        text.addAttribute(.font, value: font, range: NSRange(location: 0, length: text.length))
        return text
    }
}

/// A row of a card. The list's own separators are a point thick, so the row draws a pixel instead.
class SettingsCardCell: UICollectionViewListCell {
    private let line = UIView()
    private let edge = CardEdge()
    var lineInset = SettingsStyle.inset { didSet { setNeedsLayout() } }

    func place(first: Bool, last: Bool) {
        line.isHidden = last
        edge.show(first: first, last: last)
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        line.backgroundColor = SettingsStyle.separator
        line.isUserInteractionEnabled = false
        addSubview(line)
        addSubview(edge)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        let pixel = 1 / traitCollection.displayScale
        line.frame = CGRect(x: lineInset, y: bounds.maxY - pixel, width: bounds.width - lineInset, height: pixel)
        bringSubviewToFront(line)
        edge.frame = bounds
        bringSubviewToFront(edge)
    }

    override func updateConfiguration(using state: UICellConfigurationState) {
        super.updateConfiguration(using: state)
        var background = UIBackgroundConfiguration.listCell()
        background.backgroundColor = state.isHighlighted || isPressed ? SettingsStyle.pressed : Palette.elevated
        backgroundConfiguration = background
    }

    var isPressed: Bool { false }
}

/// The part of a card's hairline round one row, so it moves and fades with the row.
private final class CardEdge: UIView {
    private let border = CardBorder()
    private var first = true
    private var last = true

    init() {
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        clipsToBounds = true
        addSubview(border)
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(first: Bool, last: Bool) {
        guard first != self.first || last != self.last else { return }
        self.first = first
        self.last = last
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let past = 2 * SettingsStyle.radius
        border.frame = bounds.inset(by: UIEdgeInsets(top: first ? 0 : -past, left: 0, bottom: last ? 0 : -past, right: 0))
    }
}

/// The hairline round a card. A list cell can only stroke itself, which would double the line between rows.
final class CardBorder: UIView {
    init() {
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        layer.cornerRadius = SettingsStyle.radius
        layer.cornerCurve = .continuous
        layer.borderWidth = 1
        paint()
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (border: CardBorder, _) in border.paint() }
    }

    required init?(coder: NSCoder) { fatalError() }

    private func paint() { layer.borderColor = Palette.hairline.resolvedColor(with: traitCollection).cgColor }
}

final class SettingsCell: SettingsCardCell {
    private let text = UIListContentView(configuration: .valueCell())
    private let trailing = UIStackView()
    private let chevron = SettingsCell.icon()
    private let mark = SettingsCell.icon()
    private let apart = UILabel()
    private let toggle = UISwitch()
    private let slider = UISlider()
    private let sliderText = UILabel()
    private lazy var sliderStack = UIStackView(arrangedSubviews: [slider, sliderText])
    private lazy var spinner = UIActivityIndicatorView(style: .medium)
    private var button: (title: String, view: UIButton)?
    private let menu = RowMenuButton()
    private var textToEdge: NSLayoutConstraint!
    private var textToTrailing: NSLayoutConstraint!
    private var sliderTextWidth: NSLayoutConstraint!
    private var row: SettingsRow?
    private weak var page: SettingsListViewController?

    private static func icon() -> UIImageView {
        let view = UIImageView()
        view.setContentHuggingPriority(.required, for: .horizontal)
        view.setContentCompressionResistancePriority(.required, for: .horizontal)
        return view
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        trailing.alignment = .center
        trailing.spacing = 11
        text.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        text.setContentHuggingPriority(.defaultLow, for: .horizontal)
        for view in [text, trailing, menu] as [UIView] {
            view.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(view)
        }
        menu.showsMenuAsPrimaryAction = true
        menu.isAccessibilityElement = false
        menu.pressed = { [weak self] _ in self?.setNeedsUpdateConfiguration() }
        apart.textAlignment = .right
        apart.setContentCompressionResistancePriority(.defaultHigh, for: .horizontal)
        toggle.onTintColor = Palette.accent
        toggle.setContentCompressionResistancePriority(.required, for: .horizontal)
        toggle.addAction(UIAction { [weak self] _ in
            guard let self, let row = self.row else { return }
            self.page?.toggled(row.id, self.toggle.isOn)
        }, for: .valueChanged)
        slider.minimumTrackTintColor = Palette.accent
        slider.addAction(UIAction { [weak self] _ in self?.slid() }, for: .valueChanged)
        sliderText.textColor = Palette.secondary
        sliderText.textAlignment = .right
        sliderStack.spacing = 8
        sliderStack.alignment = .center

        textToEdge = text.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -SettingsStyle.trailing)
        textToTrailing = text.trailingAnchor.constraint(equalTo: trailing.leadingAnchor, constant: -11)
        sliderTextWidth = sliderText.widthAnchor.constraint(equalToConstant: 42)
        let height = contentView.heightAnchor.constraint(greaterThanOrEqualToConstant: SettingsStyle.rowHeight)
        height.priority = UILayoutPriority(999)
        NSLayoutConstraint.activate([
            height, sliderTextWidth,
            slider.widthAnchor.constraint(equalToConstant: 150),
            text.topAnchor.constraint(equalTo: contentView.topAnchor),
            text.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
            text.leadingAnchor.constraint(equalTo: contentView.leadingAnchor),
            trailing.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -SettingsStyle.trailing),
            trailing.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            menu.topAnchor.constraint(equalTo: contentView.topAnchor),
            menu.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
            menu.leadingAnchor.constraint(equalTo: contentView.leadingAnchor),
            menu.trailingAnchor.constraint(equalTo: contentView.trailingAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    override var isPressed: Bool { menu.isHighlighted }

    func show(_ row: SettingsRow, on page: SettingsListViewController) {
        let live = self.row?.id == row.id && window != nil
        self.row = row
        self.page = page
        text.configuration = row.content
        lineInset = row.hasIcon ? SettingsStyle.iconInset : SettingsStyle.inset
        let views = trailingViews(row, live: live)
        if views != trailing.arrangedSubviews {
            trailing.arrangedSubviews.forEach { $0.removeFromSuperview() }
            views.forEach(trailing.addArrangedSubview)
        }
        textToEdge.isActive = false
        textToTrailing.isActive = false
        (views.isEmpty ? textToEdge : textToTrailing)?.isActive = true
        showMenu(row)

        accessibilityIdentifier = "\(page.rowPrefix)-\(row.id)"
        accessibilityLabel = row.spoken
        accessibilityTraits = row.disabled ? .notEnabled : row.opens || !menu.isHidden ? .button : []
        if row.accessory == .check(true) { accessibilityTraits.insert(.selected) }
    }

    private func trailingViews(_ row: SettingsRow, live: Bool) -> [UIView] {
        var views: [UIView] = []
        if let value = row.apartValue {
            apart.text = value
            apart.font = SettingsStyle.rowFont
            apart.textColor = row.disabled ? Palette.tertiary : row.valueColor
            views.append(apart)
        }
        switch row.accessory {
        case .disclosure:
            views.append(showing("chevron.forward", in: chevron))
        case .none, .action, .check(false):
            break
        case .check(true):
            views.append(showing("checkmark", in: mark, size: 1, tint: row.disabled ? Palette.tertiary : Palette.accent))
        case let .toggle(on):
            if toggle.isOn != on { toggle.setOn(on, animated: live) }
            toggle.isEnabled = !row.disabled && !row.locked
            toggle.accessibilityIdentifier = "toggle-\(row.id)"
            toggle.accessibilityLabel = row.title
            views.append(toggle)
        case .menu:
            views.append(showing("chevron.up.chevron.down", in: mark, tint: row.disabled ? Palette.tertiary : Palette.secondary))
        case let .slider(spec):
            slider.maximumValue = Float(spec.max)
            if !slider.isTracking {
                slider.value = Float(spec.value)
                sliderText.text = spec.text(spec.value)
            }
            slider.isEnabled = !row.disabled
            slider.accessibilityIdentifier = "slider-\(row.id)"
            slider.accessibilityLabel = row.title
            sliderText.font = SettingsStyle.noteFont
            sliderText.accessibilityIdentifier = "value-\(row.id)"
            sliderTextWidth.constant = 3 * TypeScale.size(14)
            views.append(sliderStack)
        case let .button(title):
            if button?.title != title {
                button = (title, CloudRow.rowButton(title) { [weak self] in
                    guard let self, let row = self.row else { return }
                    self.page?.pressed(row.id)
                })
            }
            button?.view.accessibilityIdentifier = "button-\(row.id)"
            views += [button?.view].compactMap { $0 }
        case .busy:
            spinner.startAnimating()
            views.append(spinner)
        }
        if row.disclosure { views.append(showing("chevron.forward", in: chevron)) }
        return views
    }

    private func showing(_ symbol: String, in view: UIImageView, size: CGFloat = 0.82, tint: UIColor = Palette.tertiary) -> UIImageView {
        view.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: size * SettingsStyle.rowSize, weight: .medium))
        view.tintColor = tint
        return view
    }

    private func showMenu(_ row: SettingsRow) {
        guard case let .menu(options, selected) = row.accessory, !row.disabled else {
            menu.isHidden = true
            menu.menu = nil
            return
        }
        menu.isHidden = false
        menu.menu = UIMenu(options: .singleSelection, children: options.enumerated().map { index, option in
            UIAction(title: option.title, subtitle: option.note, image: option.symbol.flatMap { UIImage(systemName: $0) }, state: index == selected ? .on : .off) { [weak self] _ in
                self?.page?.picked(row.id, index)
            }
        })
    }

    private func slid() {
        guard let row, case let .slider(spec) = row.accessory else { return }
        let value = (Double(slider.value) / spec.step).rounded() * spec.step
        sliderText.text = spec.text(value)
        page?.slid(row.id, value)
    }
}

/// Over the whole row, so a tap anywhere on it opens the menu by its arrows.
private final class RowMenuButton: UIButton {
    var pressed: ((Bool) -> Void)?

    override var isHighlighted: Bool {
        didSet { if isHighlighted != oldValue { pressed?(isHighlighted) } }
    }

    override func menuAttachmentPoint(for configuration: UIContextMenuConfiguration) -> CGPoint {
        CGPoint(x: bounds.maxX - SettingsStyle.trailing, y: bounds.maxY - 8)
    }
}
