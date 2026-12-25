import UIKit

/// Pull requests kept at hand on this phone.
enum PrStars {
    private static let key = "pr.stars"

    static var all: [String] { UserDefaults.standard.stringArray(forKey: key) ?? [] }

    static func toggle(_ star: String) {
        var next = all
        if let i = next.firstIndex(of: star) { next.remove(at: i) } else { next.append(star) }
        UserDefaults.standard.set(next, forKey: key)
    }
}

extension PrTone {
    /// The mark in front of a list of checks.
    var checkSymbol: String? {
        switch self {
        case .positive: "checkmark.circle"
        case .danger: "xmark.circle"
        case .warning: "clock"
        case .muted, .merged: nil
        }
    }
}

enum PrText {
    static func label(_ font: UIFont, _ color: UIColor, lines: Int = 1) -> UILabel {
        let label = UILabel()
        label.font = font
        label.textColor = color
        label.numberOfLines = lines
        return label
    }

    static func icon(_ symbol: String?, _ size: CGFloat, _ weight: UIImage.SymbolWeight = .medium, tint: UIColor) -> UIImageView {
        let view = UIImageView(image: symbol.flatMap { UIImage(systemName: $0, withConfiguration: UIImage.SymbolConfiguration(pointSize: size, weight: weight)) })
        view.tintColor = tint
        view.contentMode = .center
        view.setContentHuggingPriority(.required, for: .horizontal)
        view.setContentCompressionResistancePriority(.required, for: .horizontal)
        return view
    }

    /// Text whose links open.
    static func reader() -> UITextView {
        let text = UITextView()
        text.isEditable = false
        text.isScrollEnabled = false
        text.backgroundColor = .clear
        text.textContainerInset = .zero
        text.textContainer.lineFragmentPadding = 0
        text.linkTextAttributes = [.foregroundColor: Palette.accent]
        return text
    }

    static func mark(_ side: CGFloat, tint: UIColor) -> UIImageView {
        let view = icon(nil, 0, tint: tint)
        view.image = PRIcon.image(side: side)
        return view
    }

    /// A pull request's own words: headings, lists, code and links, read line by line.
    static func body(_ text: String, size: CGFloat) -> NSAttributedString {
        // Comments go, but not the ones shown as code.
        let clean = text.replacingOccurrences(of: "(```[\\s\\S]*?```|`[^`\\n]*`)|<!--[\\s\\S]*?-->", with: "$1", options: .regularExpression)
            .replacingOccurrences(of: "\r\n", with: "\n")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let out = NSMutableAttributedString()
        var fenced = false
        for line in clean.components(separatedBy: "\n") {
            let bare = line.trimmingCharacters(in: .whitespaces)
            if bare.hasPrefix("```") {
                fenced.toggle()
                continue
            }
            if out.length > 0 { out.append(NSAttributedString(string: "\n")) }
            if fenced {
                out.append(NSAttributedString(string: line, attributes: [.font: Fonts.ui(.mono, size - 2), .foregroundColor: Palette.text]))
            } else if let heading = bare.range(of: "^#{1,6} +", options: .regularExpression) {
                out.append(inline(String(bare[heading.upperBound...]), Fonts.ui(.sansSemibold, size), size))
            } else {
                var shown = line
                for (mark, sign) in [("[-*+] \\[ \\] ", "\u{2610} "), ("[-*+] \\[[xX]\\] ", "\u{2611} "), ("[-*+] ", "\u{2022} ")] {
                    guard let at = shown.range(of: "^\\s*" + mark, options: .regularExpression) else { continue }
                    let indent = shown[at].prefix { $0 == " " }
                    shown.replaceSubrange(at, with: indent + sign)
                    break
                }
                out.append(inline(shown, Fonts.ui(.sans, size), size))
            }
        }
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineSpacing = 3
        out.addAttribute(.paragraphStyle, value: paragraph, range: NSRange(location: 0, length: out.length))
        return out
    }

    private static func inline(_ line: String, _ font: UIFont, _ size: CGFloat) -> NSAttributedString {
        let parsed = (try? AttributedString(markdown: line, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(line)
        let out = NSMutableAttributedString()
        for run in parsed.runs {
            var attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: Palette.text]
            let intent = run.inlinePresentationIntent ?? []
            if intent.contains(.code) {
                attrs[.font] = Fonts.ui(.mono, size - 2)
                attrs[.backgroundColor] = Palette.controlFill
            } else if intent.contains(.stronglyEmphasized) {
                attrs[.font] = Fonts.ui(.sansSemibold, size)
            }
            // Anyone can write a pull request: no link may start another app.
            if let link = run.link, ["http", "https", "mailto"].contains(link.scheme?.lowercased() ?? "") { attrs[.link] = link }
            out.append(NSAttributedString(string: String(parsed[run.range].characters), attributes: attrs))
        }
        return out
    }
}

/// A person by their first letter: the host sends no pictures.
final class PrAvatar: UILabel {
    private let side: CGFloat

    init(side: CGFloat) {
        self.side = side
        super.init(frame: .zero)
        textAlignment = .center
        font = Fonts.ui(.sansSemibold, (side * 0.48).rounded())
        layer.cornerRadius = side / 2
        clipsToBounds = true
        isAccessibilityElement = false
        setContentHuggingPriority(.required, for: .horizontal)
        setContentCompressionResistancePriority(.required, for: .horizontal)
    }

    convenience init(_ name: String, side: CGFloat) {
        self.init(side: side)
        show(name)
    }

    required init?(coder: NSCoder) { fatalError() }

    override var intrinsicContentSize: CGSize { CGSize(width: side, height: side) }

    func show(_ name: String) {
        text = name.first.map { String($0).uppercased() } ?? "?"
        let color = Palette.projectDots[name.utf8.reduce(0) { ($0 &* 31 &+ Int($1)) & 0xFFFF } % Palette.projectDots.count]
        textColor = color
        backgroundColor = color.withAlphaComponent(0.2)
    }
}

final class PrFilterChip: UIButton {
    private let row = UIStackView()
    private let label = PrText.label(Fonts.ui(.sansMedium, 13), Palette.secondary)
    private let lead = PrText.icon("line.3.horizontal.decrease", 12, .semibold, tint: Palette.secondary)
    private let chevron = PrText.icon("chevron.down", 9, .bold, tint: Palette.secondary)

    init(identifier: String, filters: Bool = false) {
        super.init(frame: .zero)
        accessibilityIdentifier = identifier
        showsMenuAsPrimaryAction = true
        layer.cornerRadius = 16
        layer.borderWidth = 0.75
        lead.isHidden = !filters
        chevron.isHidden = filters
        label.lineBreakMode = .byTruncatingTail
        row.spacing = 6
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        for v in [lead, label, chevron] as [UIView] { row.addArrangedSubview(v) }
        addSubview(row)
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 32),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),
            row.centerYAnchor.constraint(equalTo: centerYAnchor),
            label.widthAnchor.constraint(lessThanOrEqualToConstant: 220),
        ])
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: PrFilterChip, _) in self.paint() }
    }

    required init?(coder: NSCoder) { fatalError() }

    private var on = false

    func show(_ title: String, on: Bool, menu: UIMenu) {
        label.text = title
        accessibilityLabel = title
        accessibilityTraits = on ? [.button, .selected] : .button
        self.menu = menu
        self.on = on
        guard window != nil else { return paint() }
        UIView.animate(withDuration: 0.16, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) { self.paint() }
    }

    private func paint() {
        backgroundColor = on ? Palette.text : Palette.controlFill
        layer.borderColor = (on ? UIColor.clear : Palette.controlFill).resolvedColor(with: traitCollection).cgColor
        for v in [label] { v.textColor = on ? Palette.background : Palette.secondary }
        for v in [lead, chevron] { v.tintColor = on ? Palette.background : Palette.secondary }
    }

    override var isHighlighted: Bool { didSet { alpha = isHighlighted ? 0.6 : 1 } }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool { bounds.insetBy(dx: -4, dy: -6).contains(point) }
}

final class PrListCell: UITableViewCell {
    static let id = "pr-list"
    private let glyph = PrText.mark(18, tint: Palette.success)
    private let avatar = PrAvatar(side: 16)
    private let place = PrText.label(Fonts.ui(.sans, 12), Palette.secondary)
    private let star = PrText.icon("star.fill", 9, tint: Palette.warning)
    private let age = PrText.label(Fonts.ui(.sans, 11.5), Palette.tertiary)
    private let title = PrText.label(Fonts.ui(.sansMedium, 16), Palette.text, lines: 2)
    private let status = PrText.label(Fonts.ui(.sansMedium, 12), Palette.secondary)
    private let ci = PrText.icon(nil, 12, tint: Palette.success)
    private let changes = PrText.label(Fonts.ui(.sansMedium, 12), Palette.secondary)
    private let line = UIView()

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        backgroundColor = .clear
        place.lineBreakMode = .byTruncatingMiddle
        place.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        status.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        for v in [age, changes] { v.setContentCompressionResistancePriority(.required, for: .horizontal) }
        let head = UIStackView(arrangedSubviews: [avatar, place, star, UIView(), age])
        head.spacing = 6
        head.alignment = .center
        let foot = UIStackView(arrangedSubviews: [status, UIView(), ci, changes])
        foot.spacing = 7
        foot.alignment = .center
        let stack = UIStackView(arrangedSubviews: [head, title, foot])
        stack.axis = .vertical
        stack.setCustomSpacing(4, after: head)
        stack.setCustomSpacing(5, after: title)
        line.backgroundColor = Palette.hairline
        for v in [glyph, stack, line] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(v)
        }
        NSLayoutConstraint.activate([
            glyph.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 16),
            glyph.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 11),
            glyph.widthAnchor.constraint(equalToConstant: 20),
            glyph.heightAnchor.constraint(equalToConstant: 20),
            stack.leadingAnchor.constraint(equalTo: glyph.trailingAnchor, constant: 12),
            stack.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -16),
            stack.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 10),
            stack.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -11),
            foot.heightAnchor.constraint(greaterThanOrEqualToConstant: 20),
            line.leadingAnchor.constraint(equalTo: stack.leadingAnchor),
            line.trailingAnchor.constraint(equalTo: stack.trailingAnchor),
            line.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
            line.heightAnchor.constraint(equalToConstant: 1),
        ])
        let picked = UIView()
        picked.backgroundColor = Palette.controlFill
        selectedBackgroundView = picked
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ row: PrRow, in group: PrGroup) {
        avatar.show(row.author)
        let where_ = NSMutableAttributedString(string: row.repository)
        where_.append(NSAttributedString(string: "  #\(row.number)", attributes: [.foregroundColor: Palette.tertiary]))
        place.attributedText = where_
        star.isHidden = !row.starred
        age.text = row.updated.components(separatedBy: " ").first
        title.text = row.title
        glyph.tintColor = switch row.glyphTone {
        case .muted: Palette.tertiary
        case .danger: Palette.danger
        default: Palette.success
        }
        (status.text, status.textColor) = if !row.status.isEmpty {
            (row.status, group.key == "approved" ? Palette.success : row.statusTone.color)
        } else if row.ciTone == .danger {
            ("Checks failing", Palette.danger)
        } else {
            (group.label, Palette.secondary)
        }
        let symbol = row.ciTone.checkSymbol
        ci.isHidden = symbol == nil
        ci.image = symbol.flatMap { UIImage(systemName: $0, withConfiguration: UIImage.SymbolConfiguration(pointSize: 12, weight: .semibold)) }
        ci.tintColor = row.ciTone.color
        changes.attributedText = GitText.changes(row.changes, font: Fonts.ui(.sansMedium, 12))
        accessibilityIdentifier = "pr-row-\(row.number)"
        accessibilityLabel = row.accessibility
        isAccessibilityElement = true
        accessibilityTraits = .button
    }
}

/// A row that has not arrived.
final class PrSkeletonCell: UITableViewCell {
    static let id = "pr-skeleton"
    private let title = UIView()
    private var width: NSLayoutConstraint!

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        backgroundColor = .clear
        selectionStyle = .none
        let glyph = UIView(), place = UIView(), foot = UIView()
        for (v, radius) in [(glyph, 10.0), (place, 5), (title, 6), (foot, 5)] {
            v.backgroundColor = Palette.controlFill
            v.layer.cornerRadius = radius
            v.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(v)
        }
        width = title.widthAnchor.constraint(equalToConstant: 250)
        NSLayoutConstraint.activate([
            glyph.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 16),
            glyph.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 12),
            glyph.widthAnchor.constraint(equalToConstant: 20),
            glyph.heightAnchor.constraint(equalToConstant: 20),
            place.leadingAnchor.constraint(equalTo: glyph.trailingAnchor, constant: 12),
            place.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 17),
            place.widthAnchor.constraint(equalToConstant: 120),
            place.heightAnchor.constraint(equalToConstant: 10),
            title.leadingAnchor.constraint(equalTo: place.leadingAnchor),
            title.topAnchor.constraint(equalTo: place.bottomAnchor, constant: 11),
            title.heightAnchor.constraint(equalToConstant: 14),
            width,
            foot.leadingAnchor.constraint(equalTo: place.leadingAnchor),
            foot.topAnchor.constraint(equalTo: title.bottomAnchor, constant: 10),
            foot.widthAnchor.constraint(equalToConstant: 80),
            foot.heightAnchor.constraint(equalToConstant: 10),
            foot.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -12),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ index: Int) {
        width.constant = [250, 200, 270, 210, 180][index % 5]
        accessibilityIdentifier = "pr-loading"
        contentView.breathe()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil, let at = [250, 200, 270, 210, 180].firstIndex(of: Int(width.constant)) { show(at) }
    }
}

/// What the page says when it has nothing to list, with one way on.
final class PrEmptyCell: UITableViewCell {
    static let id = "pr-empty"
    private let title = PrText.label(Fonts.ui(.sansSemibold, 17), Palette.text, lines: 0)
    private let body = PrText.label(Fonts.ui(.sans, 14.5), Palette.secondary, lines: 0)
    private let button = UIButton(configuration: .filled())
    private var act: (() -> Void)?

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        backgroundColor = .clear
        selectionStyle = .none
        title.textAlignment = .center
        title.accessibilityIdentifier = "pr-notice"
        body.textAlignment = .center
        button.configuration?.cornerStyle = .capsule
        button.configuration?.baseBackgroundColor = Palette.text
        button.configuration?.baseForegroundColor = Palette.background
        button.configuration?.contentInsets = .init(top: 0, leading: 14, bottom: 0, trailing: 14)
        button.configuration?.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(.sansMedium, 13)
            return a
        }
        button.accessibilityIdentifier = "pr-notice-action"
        button.addAction(UIAction { [weak self] _ in self?.act?() }, for: .primaryActionTriggered)
        let stack = UIStackView(arrangedSubviews: [PrText.mark(34, tint: Palette.tertiary), title, body, button])
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 5
        stack.setCustomSpacing(12, after: stack.arrangedSubviews[0])
        stack.setCustomSpacing(18, after: body)
        stack.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 70),
            stack.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 40),
            stack.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -40),
            stack.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -40),
            button.heightAnchor.constraint(equalToConstant: 32),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ title: String, _ body: String, action: String? = nil, menu: UIMenu? = nil, act: (() -> Void)? = nil) {
        self.title.text = title
        self.body.text = body
        self.body.isHidden = body.isEmpty
        self.act = act
        button.isHidden = action == nil
        button.configuration?.title = action
        button.menu = menu
        button.showsMenuAsPrimaryAction = menu != nil
    }
}

final class PrSegments: UIView {
    private let thumb = UIView()
    private let titles: [String]
    private var counts: [Int: Int] = [:]
    private var buttons: [UIButton] = []
    private(set) var selected = 0
    var onSelect: ((Int) -> Void)?

    init(_ titles: [String], name: String = "pr") {
        self.titles = titles
        super.init(frame: .zero)
        backgroundColor = Palette.controlFill
        layer.cornerRadius = 18
        accessibilityIdentifier = name + "-tabs"
        thumb.backgroundColor = PaneChip.fill
        thumb.layer.cornerRadius = 15
        thumb.isUserInteractionEnabled = false
        addSubview(thumb)
        for (i, title) in titles.enumerated() {
            let button = UIButton(type: .custom)
            button.accessibilityIdentifier = "\(name)-tab-\(title.lowercased())"
            button.addAction(UIAction { [weak self] _ in self?.select(i) }, for: .touchUpInside)
            buttons.append(button)
            addSubview(button)
        }
        paint()
        heightAnchor.constraint(equalToConstant: 36).isActive = true
    }

    required init?(coder: NSCoder) { fatalError() }

    func select(_ i: Int) {
        guard i != selected else { return }
        selected = i
        UISelectionFeedbackGenerator().selectionChanged()
        paint()
        UIViewPropertyAnimator(duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.26, controlPoint1: CGPoint(x: 0.2, y: 0.85), controlPoint2: CGPoint(x: 0.25, y: 1)) {
            self.place()
        }.startAnimation()
        onSelect?(i)
    }

    /// How many there are behind a tab, after its name.
    func count(_ i: Int, _ n: Int?) {
        guard counts[i] != n else { return }
        counts[i] = n
        paint()
    }

    private func paint() {
        for (i, button) in buttons.enumerated() {
            let on = i == selected
            let words = NSMutableAttributedString(string: titles[i], attributes: [.font: Fonts.ui(on ? .sansSemibold : .sansMedium, 14), .foregroundColor: on ? Palette.text : Palette.secondary])
            if let n = counts[i] { words.append(NSAttributedString(string: "  \(n)", attributes: [.font: Fonts.ui(.sansMedium, 12), .foregroundColor: Palette.tertiary])) }
            button.setAttributedTitle(words, for: .normal)
            button.accessibilityTraits = on ? [.button, .selected] : .button
        }
    }

    private func place() {
        let w = (bounds.width - 6) / CGFloat(max(1, buttons.count))
        thumb.frame = CGRect(x: 3 + w * CGFloat(selected), y: 3, width: w, height: bounds.height - 6)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        place()
        let w = (bounds.width - 6) / CGFloat(max(1, buttons.count))
        for (i, button) in buttons.enumerated() { button.frame = CGRect(x: 3 + w * CGFloat(i), y: 0, width: w, height: bounds.height) }
    }
}

final class PrCard: UIStackView {
    init() {
        super.init(frame: .zero)
        axis = .vertical
        backgroundColor = Palette.elevated
        layer.cornerRadius = 20
        layer.borderWidth = 0.75
        clipsToBounds = true
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: PrCard, _) in self.edge() }
        edge()
    }

    required init(coder: NSCoder) { fatalError() }

    private func edge() { layer.borderColor = Palette.hairline.resolvedColor(with: traitCollection).cgColor }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        edge()
    }

    func add(_ view: UIView) {
        if !arrangedSubviews.isEmpty {
            let line = UIView()
            line.backgroundColor = Palette.hairline
            line.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(line)
            NSLayoutConstraint.activate([
                line.topAnchor.constraint(equalTo: view.topAnchor),
                line.leadingAnchor.constraint(equalTo: view.leadingAnchor),
                line.trailingAnchor.constraint(equalTo: view.trailingAnchor),
                line.heightAnchor.constraint(equalToConstant: 0.75),
            ])
        }
        addArrangedSubview(view)
    }
}

final class PrCardRow: UIControl {
    private let chevron = PrText.icon("chevron.right", 11, .semibold, tint: Palette.tertiary)
    var open = false {
        didSet { chevron.transform = open ? CGAffineTransform(rotationAngle: .pi / 2) : .identity }
    }

    /// `inner`: a row inside a fold, under its head's text.
    init(icon: UIView?, title: String, detail: String? = nil, value: String? = nil, tone: UIColor = Palette.secondary, inner: Bool = false, folds: Bool = false, identifier: String? = nil, tap: (() -> Void)? = nil) {
        super.init(frame: .zero)
        accessibilityIdentifier = identifier
        let text = UIStackView(arrangedSubviews: [PrText.label(Fonts.ui(inner ? .sans : .sansMedium, inner ? 14 : 15), Palette.text, lines: inner ? 1 : 2)])
        (text.arrangedSubviews[0] as? UILabel)?.text = title
        text.axis = .vertical
        text.spacing = 1
        if let detail {
            let small = PrText.label(Fonts.ui(.sans, 12.5), Palette.secondary, lines: 2)
            small.text = detail
            text.addArrangedSubview(small)
        }
        let end = PrText.label(Fonts.ui(.sans, 13), tone)
        end.text = value
        end.isHidden = value == nil
        end.setContentCompressionResistancePriority(.required, for: .horizontal)
        end.setContentHuggingPriority(.required, for: .horizontal)
        text.setContentHuggingPriority(.defaultLow, for: .horizontal)
        chevron.isHidden = !folds
        let row = UIStackView(arrangedSubviews: [icon, text, end, chevron].compactMap { $0 })
        row.spacing = 12
        row.alignment = .center
        row.isUserInteractionEnabled = false
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        if let icon, !(icon is PrAvatar) { icon.widthAnchor.constraint(equalToConstant: inner ? 16 : 20).isActive = true }
        NSLayoutConstraint.activate([
            heightAnchor.constraint(greaterThanOrEqualToConstant: inner ? 42 : 50),
            row.topAnchor.constraint(equalTo: topAnchor, constant: 8),
            row.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -8),
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: inner ? 46 : 14),
            row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14),
        ])
        isAccessibilityElement = true
        accessibilityLabel = [title, detail, value].compactMap { $0 }.joined(separator: ", ")
        isUserInteractionEnabled = tap != nil
        guard let tap else { return }
        accessibilityTraits = .button
        addAction(UIAction { _ in tap() }, for: .touchUpInside)
    }

    required init?(coder: NSCoder) { fatalError() }

    override var isHighlighted: Bool { didSet { backgroundColor = isHighlighted ? Palette.controlFill : .clear } }
}
