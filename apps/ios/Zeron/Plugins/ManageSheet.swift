import UIKit

/// A sheet about one plugin, server or skill, as tall as what it says.
final class ManageSheet: UIViewController {
    struct Head: Equatable {
        var art: ManageArt
        var title: String
        var detail: String
        var detailColor = Palette.secondary
        /// A switch at its end.
        var on: Bool?
    }

    struct Content {
        /// What it is drawn from: the sheet is built again only when this changes.
        var key: AnyHashable
        var head: Head
        var body: [UIView]
    }

    var onToggle: ((Bool) -> Void)?
    /// It left the screen, by a button or by a swipe.
    var onClose: (() -> Void)?
    /// What takes the keyboard as it opens.
    var firstField: UITextField?
    /// What it is about is being changed by its own button: it stays as it is until it goes.
    var settling = false
    private let make: (ManageSheet) -> Content?
    private let scroll = UIScrollView()
    private let stack = UIStackView()
    private let tile = ManageTile(side: 54, on: ManageSheet.ground)
    private let name = UILabel()
    private let line = UILabel()
    private let toggle = UISwitch()
    private var key: AnyHashable?
    /// Keeps its words above the keyboard while it stands.
    private lazy var clearsKeyboard = scroll.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor)
    static let ground = Palette.dynamic(0xFBFBFC, 0x1D1D20)

    /// `make` gives nil once what it was about is gone, and the sheet goes too.
    init(_ make: @escaping (ManageSheet) -> Content?) {
        self.make = make
        super.init(nibName: nil, bundle: nil)
        guard let sheet = sheetPresentationController else { return }
        sheet.detents = [.custom(identifier: .init("content")) { [weak self] context in
            min(self?.height ?? 300, context.maximumDetentValue)
        }]
        sheet.prefersGrabberVisible = true
        sheet.preferredCornerRadius = 38
    }

    required init?(coder: NSCoder) { fatalError() }

    private var height: CGFloat {
        loadViewIfNeeded()
        let width = (view.bounds.width > 0 ? view.bounds.width : 393) - 44
        return ceil(stack.systemLayoutSizeFitting(CGSize(width: width, height: 0), withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel).height) + 26 + 12
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Self.ground
        view.accessibilityIdentifier = "plugins-sheet"
        name.font = Fonts.ui(.sansSemibold, TypeScale.size(20.5))
        name.textColor = Palette.text
        name.numberOfLines = 2
        line.font = PaneFont.ui(.sans, 15)
        line.numberOfLines = 2
        toggle.onTintColor = Palette.accent
        toggle.accessibilityIdentifier = "plugins-sheet-toggle"
        toggle.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            self.onToggle?(self.toggle.isOn)
        }, for: .valueChanged)
        toggle.setContentCompressionResistancePriority(.required, for: .horizontal)
        let words = UIStackView(arrangedSubviews: [name, line])
        words.axis = .vertical
        words.spacing = 3
        words.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let head = UIStackView(arrangedSubviews: [tile, words, toggle])
        head.alignment = .center
        head.spacing = 14
        stack.axis = .vertical
        stack.addArrangedSubview(head)
        scroll.alwaysBounceVertical = false
        scroll.keyboardDismissMode = .interactive
        for v in [scroll, stack] as [UIView] { v.translatesAutoresizingMaskIntoConstraints = false }
        view.addSubview(scroll)
        scroll.addSubview(stack)
        let rest = scroll.bottomAnchor.constraint(equalTo: view.bottomAnchor)
        rest.priority = .defaultHigh
        NSLayoutConstraint.activate([
            rest,
            scroll.topAnchor.constraint(equalTo: view.topAnchor),
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            stack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 26),
            stack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -12),
            stack.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor, constant: 22),
            stack.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor, constant: -22),
        ])
        refresh()
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        clearsKeyboard.isActive = true
    }

    override func viewIsAppearing(_ animated: Bool) {
        super.viewIsAppearing(animated)
        sheetPresentationController?.invalidateDetents()
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        // (The guide runs up the sheet as it leaves the screen, and would take the words with it.)
        clearsKeyboard.isActive = false
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        firstField?.becomeFirstResponder()
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if isBeingDismissed { onClose?() }
    }

    /// Reads what it is about again.
    func refresh() {
        guard isViewLoaded, !settling else { return }
        guard let content = make(self) else {
            if presentingViewController != nil, !isBeingDismissed { dismiss(animated: true) }
            return
        }
        tile.show(content.head.art, faded: content.head.on == false)
        name.text = content.head.title
        line.text = content.head.detail
        line.textColor = content.head.detailColor
        line.numberOfLines = 2
        line.isHidden = content.head.detail.isEmpty
        toggle.isHidden = content.head.on == nil
        if let on = content.head.on, toggle.isOn != on { toggle.setOn(on, animated: view.window != nil) }
        guard key != content.key else { return }
        key = content.key
        stack.arrangedSubviews.dropFirst().forEach { $0.removeFromSuperview() }
        content.body.forEach(stack.addArrangedSubview)
        // (Each piece says what it needs above it.)
        for (before, view) in zip(stack.arrangedSubviews, content.body) { stack.setCustomSpacing(ManagePiece.gap(view), after: before) }
        resize()
    }

    func resize() {
        guard let sheet = sheetPresentationController, view.window != nil else { return }
        sheet.animateChanges { sheet.invalidateDetents() }
    }

    /// Shows the switch as it was before the finger.
    func putBack(_ on: Bool) { toggle.setOn(on, animated: true) }

    /// Says under its name what went wrong: a toast would stand behind the keyboard.
    func complain(_ text: String) {
        line.text = text
        line.textColor = Palette.danger
        line.numberOfLines = 0
        line.isHidden = false
        resize()
        UIAccessibility.post(notification: .announcement, argument: text)
    }
}

/// The parts of a sheet. Each carries the room it wants above itself.
enum ManagePiece {
    fileprivate static func gap(_ view: UIView) -> CGFloat { (view as? Spaced)?.above ?? 0 }

    private class Spaced: UIView {
        let above: CGFloat

        init(_ view: UIView, above: CGFloat) {
            self.above = above
            super.init(frame: .zero)
            view.translatesAutoresizingMaskIntoConstraints = false
            addSubview(view)
            NSLayoutConstraint.activate([
                view.topAnchor.constraint(equalTo: topAnchor),
                view.bottomAnchor.constraint(equalTo: bottomAnchor),
                view.leadingAnchor.constraint(equalTo: leadingAnchor),
                view.trailingAnchor.constraint(equalTo: trailingAnchor),
            ])
        }

        required init?(coder: NSCoder) { fatalError() }
    }

    static func label(_ text: String, _ font: UIFont, _ color: UIColor, spacing: CGFloat = 0) -> UILabel {
        let label = UILabel()
        let style = NSMutableParagraphStyle()
        style.lineSpacing = spacing
        label.attributedText = NSAttributedString(string: text, attributes: [.font: font, .foregroundColor: color, .paragraphStyle: style])
        label.numberOfLines = 0
        return label
    }

    static func text(_ text: String, color: UIColor = Palette.secondary, above: CGFloat = 14) -> UIView {
        Spaced(label(text, Fonts.ui(.sans, TypeScale.size(16.5)), color, spacing: 2), above: above)
    }

    static func note(_ words: String) -> UIView {
        Spaced(label(words, PaneFont.ui(.sans, 14.5), Palette.secondary, spacing: 1), above: 14)
    }

    static func heading(_ words: String) -> UIView {
        let view = Spaced(label(words, Fonts.ui(.sansSemibold, TypeScale.size(15)), Palette.secondary), above: 20)
        view.subviews.first?.accessibilityTraits = .header
        return view
    }

    /// What a plugin asks for, or may do.
    static func asks(_ asks: [PluginAsk]) -> UIView {
        let list = UIStackView(arrangedSubviews: asks.map { ask in
            let mark = UIImageView(image: UIImage(systemName: "checkmark.circle.fill", withConfiguration: UIImage.SymbolConfiguration(pointSize: TypeScale.size(16), weight: .medium)))
            mark.tintColor = Palette.tertiary
            mark.setContentHuggingPriority(.required, for: .horizontal)
            mark.setContentCompressionResistancePriority(.required, for: .horizontal)
            let words = UIStackView(arrangedSubviews: [label(ask.title, Fonts.ui(.sans, TypeScale.size(16.5)), Palette.text)])
            words.axis = .vertical
            words.spacing = 2
            if let detail = ask.detail { words.addArrangedSubview(label(detail, PaneFont.ui(.sans, 14.5), Palette.secondary)) }
            let row = UIStackView(arrangedSubviews: [mark, words])
            row.alignment = .top
            row.spacing = 10
            return row
        })
        list.axis = .vertical
        list.spacing = 9
        return Spaced(list, above: 6)
    }

    /// A few words in a card of their own.
    static func card(_ title: String, _ detail: String) -> UIView {
        let words = UIStackView(arrangedSubviews: [
            label(title, Fonts.ui(.sansMedium, TypeScale.size(16.5)), Palette.text),
            label(detail, PaneFont.ui(.sans, 14.5), Palette.secondary, spacing: 1),
        ])
        words.axis = .vertical
        words.spacing = 4
        words.translatesAutoresizingMaskIntoConstraints = false
        let card = ManageCard(radius: 22)
        card.addSubview(words)
        NSLayoutConstraint.activate([
            words.topAnchor.constraint(equalTo: card.topAnchor, constant: 16),
            words.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -16),
            words.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 18),
            words.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -18),
        ])
        return Spaced(card, above: 18)
    }

    /// The agents a skill belongs to.
    static func badges(_ agents: [(id: String, name: String)]) -> UIView {
        let row = UIStackView(arrangedSubviews: agents.map { agent in
            var c = UIButton.Configuration.plain()
            c.contentInsets = .init(top: 0, leading: 10, bottom: 0, trailing: 10)
            c.background.backgroundColor = Palette.controlFill
            c.background.cornerRadius = 13
            c.image = BrandMarks.image(for: agent.id, side: 13)
            c.imagePadding = 6
            c.baseForegroundColor = Palette.secondary
            c.titleLineBreakMode = .byClipping
            c.attributedTitle = AttributedString(agent.name, attributes: AttributeContainer([.font: PaneFont.ui(.sans, 14.5), .foregroundColor: Palette.secondary]))
            let badge = UIButton(configuration: c)
            badge.isUserInteractionEnabled = false
            badge.accessibilityTraits = .staticText
            badge.heightAnchor.constraint(equalToConstant: 26).isActive = true
            return badge
        })
        row.spacing = 6
        let scroll = FadingScrollView()
        scroll.showsHorizontalScrollIndicator = false
        row.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(row)
        NSLayoutConstraint.activate([
            scroll.heightAnchor.constraint(equalToConstant: 26),
            row.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            row.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            row.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor),
            row.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
        ])
        return Spaced(scroll, above: 12)
    }

    static func field(_ field: UITextField) -> UIView {
        field.backgroundColor = Palette.controlFill
        field.layer.cornerRadius = 16
        field.layer.cornerCurve = .continuous
        field.font = Fonts.ui(.sans, TypeScale.size(17))
        field.textColor = Palette.text
        field.tintColor = Palette.accent
        for side in [\UITextField.leftView, \.rightView] { field[keyPath: side] = UIView(frame: CGRect(x: 0, y: 0, width: 16, height: 1)) }
        field.leftViewMode = .always
        field.rightViewMode = .always
        field.autocorrectionType = .no
        field.heightAnchor.constraint(equalToConstant: 48).isActive = true
        return Spaced(field, above: 16)
    }

    static func toggle(_ title: String, _ toggle: UISwitch) -> UIView {
        toggle.onTintColor = Palette.accent
        toggle.accessibilityLabel = title
        toggle.setContentCompressionResistancePriority(.required, for: .horizontal)
        let row = UIStackView(arrangedSubviews: [label(title, Fonts.ui(.sans, TypeScale.size(16.5)), Palette.text), toggle])
        row.alignment = .center
        row.spacing = 12
        return Spaced(row, above: 16)
    }

    static func view(_ view: UIView, above: CGFloat) -> UIView { Spaced(view, above: above) }

    static func button(_ title: String, _ kind: SheetButton.Kind, id: String, press: @escaping (SheetButton) -> Void) -> UIView {
        let button = SheetButton(title, kind, press: press)
        button.accessibilityIdentifier = "plugins-" + id
        return Spaced(button, above: kind == .main ? 20 : kind == .danger ? 6 : 10)
    }
}

final class SheetButton: UIButton {
    enum Kind { case main, plain, danger }
    private let words: String
    private let kind: Kind

    /// It waits for the computer.
    var busy = false {
        didSet {
            isUserInteractionEnabled = !busy
            draw()
        }
    }

    init(_ title: String, _ kind: Kind, press: @escaping (SheetButton) -> Void) {
        words = title
        self.kind = kind
        super.init(frame: .zero)
        addAction(UIAction { [weak self] _ in if let self { press(self) } }, for: .touchUpInside)
        heightAnchor.constraint(equalToConstant: 48).isActive = true
        accessibilityLabel = title
        draw()
    }

    required init?(coder: NSCoder) { fatalError() }

    private func draw() {
        let ink = kind == .main ? Palette.background : kind == .danger ? Palette.danger : Palette.text
        var c = UIButton.Configuration.plain()
        c.background.backgroundColor = kind == .main ? Palette.text : kind == .danger ? .clear : Palette.controlFillStrong
        c.background.cornerRadius = 24
        c.baseForegroundColor = ink
        c.showsActivityIndicator = busy
        c.imagePadding = 8
        c.titleLineBreakMode = .byTruncatingMiddle
        c.attributedTitle = AttributedString(words, attributes: AttributeContainer([.font: Fonts.ui(.sansSemibold, TypeScale.size(17)), .foregroundColor: ink]))
        configuration = c
    }
}

/// A SKILL.md in its card, read from the computer.
final class SkillText: ManageCard {
    private lazy var relay = FrameRelay { [weak self] in self?.applyFrame() }
    private lazy var engine = TranscriptView(text: TextEngine.shared, listener: relay)
    private lazy var list = TranscriptListView(engine: engine)
    private let waiting = UIStackView()
    private var tall: NSLayoutConstraint!
    var onResize: (() -> Void)?
    private static let most: CGFloat = 290

    init() {
        super.init(radius: 20)
        clipsToBounds = true
        list.startsAtTop = true
        list.contentInsetAdjustmentBehavior = .never
        list.contentInset = UIEdgeInsets(top: 8, left: 0, bottom: 12, right: 0)
        list.alwaysBounceVertical = false
        list.showsVerticalScrollIndicator = false
        list.accessibilityIdentifier = "plugins-skill-text"
        list.alpha = 0
        for width in [0.5, 0.86, 0.78, 0.9, 0.62] {
            let bar = UIView()
            bar.backgroundColor = Palette.controlFill
            bar.layer.cornerRadius = 4.5
            waiting.addArrangedSubview(bar)
            bar.heightAnchor.constraint(equalToConstant: 9).isActive = true
            bar.widthAnchor.constraint(equalTo: waiting.widthAnchor, multiplier: width).isActive = true
        }
        waiting.axis = .vertical
        waiting.alignment = .leading
        waiting.spacing = 14
        for v in [list, waiting] as [UIView] {
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
        }
        tall = heightAnchor.constraint(equalToConstant: Self.most)
        NSLayoutConstraint.activate([
            tall,
            list.topAnchor.constraint(equalTo: topAnchor),
            list.bottomAnchor.constraint(equalTo: bottomAnchor),
            list.leadingAnchor.constraint(equalTo: leadingAnchor),
            list.trailingAnchor.constraint(equalTo: trailingAnchor),
            waiting.topAnchor.constraint(equalTo: topAnchor, constant: 20),
            waiting.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 17),
            waiting.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -17),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil, !waiting.isHidden { waiting.breathe() }
    }

    func show(_ text: String) {
        MathSettings.apply(to: engine)
        engine.setDocument(path: "SKILL.md", text: text, source: false)
    }

    private func applyFrame() {
        let frame = engine.frame()
        list.apply(frame)
        guard frame.rowCount() > 0 else { return }
        let height = min(Self.most, CGFloat(frame.totalHeight()) + 20)
        if abs(height - tall.constant) > 0.5 {
            tall.constant = height
            onResize?()
        }
        guard !waiting.isHidden else { return }
        waiting.isHidden = true
        UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.2) { self.list.alpha = 1 }
    }
}
