import UIKit

/// What a search lists, told the words as they are typed.
protocol SearchList: UIView {
    func search(_ text: String)
}

/// The one search of More and the sidebar: the control that opens it grows into the field, which then rides the keyboard.
final class SearchDeck: UIView, UITextFieldDelegate {
    /// The closed control: the field starts from it and goes back to it.
    struct Rest {
        let view: UIView
        /// Its magnifier's middle, from its leading edge, and its other glyph's from its trailing one.
        let inset: CGFloat
        var tail: UIImage?
        /// The other glyph gives its place to the close button.
        var pair = false
        /// It reads "Search" already.
        var worded = false
    }

    /// What it searches: everything, unless a page has a list of its own.
    struct Subject {
        let list: any SearchList
        /// In the field while it is empty.
        let words: String
        /// In the middle until something is typed.
        let hint: String
    }

    private let everything: Subject
    private var results: any SearchList
    private let hint = UILabel()
    /// The results and the prompt, and the glass over them.
    let panel = UIView()
    var glass: [UIView] { [bar, close] }
    private(set) var isOpen = false { didSet { onToggle?(isOpen) } }
    var onToggle: ((Bool) -> Void)?

    private let rest: () -> Rest
    private let covers: () -> [UIView]
    private let bar = Glass.surface()
    private let close = Glass.surface(interactive: true)
    private let mark = SearchDeck.glyph("magnifyingglass")
    private let tail = SearchDeck.glyph(nil)
    private let word = UILabel()
    /// (UISearchTextField starts its text 38 points in, room for a magnifier it does not draw.)
    private let field = UITextField()
    private let clear = UIButton(type: .system)
    private let prompt = UIStackView()
    private let fades = FadeMask()
    /// Stands on the keyboard, or on the screen's edge while there is none.
    private let ground = UIView()
    private var turn = 0

    private static let side: CGFloat = 48
    private static let gap: CGFloat = 12

    init(results: SearchResults, rest: @escaping () -> Rest, covers: @escaping () -> [UIView]) {
        everything = Subject(list: results, words: "Search", hint: "Search threads, files, and projects")
        self.results = results
        self.rest = rest
        self.covers = covers
        super.init(frame: .zero)
        isHidden = true
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
        accessibilityIdentifier = "search-deck"

        let magnifier = Self.glyph("magnifyingglass", size: 21)
        magnifier.tintColor = Palette.secondary
        hint.text = everything.hint
        hint.font = Fonts.ui(.sansMedium, TypeScale.size(16.5))
        hint.textColor = Palette.text
        hint.textAlignment = .center
        hint.numberOfLines = 0
        for v in [magnifier, hint] as [UIView] { prompt.addArrangedSubview(v) }
        prompt.axis = .vertical
        prompt.alignment = .center
        prompt.spacing = 12
        prompt.alpha = 0
        prompt.isUserInteractionEnabled = false
        results.mask = fades
        for v in [results, prompt] as [UIView] { panel.addSubview(v) }

        word.text = everything.words
        word.font = Fonts.ui(.sansMedium, 16)
        word.textColor = Palette.tertiary
        word.isAccessibilityElement = false
        field.font = Fonts.ui(.sansMedium, 16)
        field.textColor = Palette.text
        field.tintColor = Palette.accent
        field.returnKeyType = .search
        field.autocorrectionType = .no
        field.autocapitalizationType = .none
        field.delegate = self
        field.accessibilityLabel = "Search"
        field.accessibilityIdentifier = "drawer-search-field"
        field.accessibilityTraits.insert(.searchField)
        field.addAction(UIAction { [weak self] _ in self?.typed() }, for: .editingChanged)
        clear.setImage(UIImage(systemName: "xmark.circle.fill", withConfiguration: UIImage.SymbolConfiguration(pointSize: 17, weight: .medium)), for: .normal)
        clear.tintColor = Palette.tertiary
        clear.isHidden = true
        clear.accessibilityLabel = "Clear text"
        clear.accessibilityIdentifier = "drawer-search-clear"
        clear.addAction(UIAction { [weak self] _ in
            self?.field.text = ""
            self?.typed()
        }, for: .touchUpInside)
        for v in [word, field, mark, clear] as [UIView] { bar.contentView.addSubview(v) }
        bar.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(barTapped)))

        let cross = UIButton(type: .system, primaryAction: UIAction(image: UIImage(systemName: "xmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 16, weight: .medium))) { [weak self] _ in
            self?.close(animated: true)
        })
        cross.tintColor = Palette.text
        cross.frame = CGRect(x: 0, y: 0, width: Self.side, height: Self.side)
        cross.accessibilityLabel = "Close"
        cross.accessibilityIdentifier = "drawer-search-close"
        close.contentView.addSubview(cross)
        close.bounds.size = cross.bounds.size

        ground.isHidden = true
        ground.translatesAutoresizingMaskIntoConstraints = false
        for v in [ground, panel, bar, close, tail] as [UIView] { addSubview(v) }
        keyboardLayoutGuide.usesBottomSafeArea = false
        keyboardLayoutGuide.keyboardDismissPadding = Self.gap + Self.side
        NSLayoutConstraint.activate([
            ground.leadingAnchor.constraint(equalTo: leadingAnchor),
            ground.trailingAnchor.constraint(equalTo: trailingAnchor),
            ground.heightAnchor.constraint(equalToConstant: 1),
            ground.topAnchor.constraint(equalTo: keyboardLayoutGuide.topAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    private static func glyph(_ symbol: String?, size: CGFloat = 17) -> UIImageView {
        let view = UIImageView(image: symbol.flatMap { UIImage(systemName: $0, withConfiguration: UIImage.SymbolConfiguration(pointSize: size, weight: .medium)) })
        view.tintColor = Palette.text
        view.contentMode = .center
        view.bounds.size = CGSize(width: 30, height: 30)
        return view
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds.width > 0 else { return }
        let rest = rest()
        let home = rest.view.convert(rest.view.bounds, to: self)
        let side = Self.side
        let y = isOpen ? min(home.midY, ground.frame.minY - Self.gap - side / 2) : home.midY
        // How far the keyboard has lifted it: it widens on the way.
        let up = min(1, (home.midY - y) / 120)
        let left = isOpen ? 20 - 8 * up : home.minX
        let right = isOpen ? bounds.width - 80 + 8 * up : home.maxX
        let cross = CGPoint(x: bounds.width - 44 + 8 * up, y: y)
        bar.frame = CGRect(x: left, y: y - side / 2, width: right - left, height: side)
        close.center = cross
        tail.center = rest.pair && isOpen ? cross : CGPoint(x: right - (isOpen ? side / 2 : rest.inset), y: y)
        mark.center = CGPoint(x: isOpen ? side / 2 : rest.inset, y: side / 2)
        clear.frame = CGRect(x: right - left - 44, y: 0, width: 44, height: side)
        let lead: CGFloat = 47
        field.frame = CGRect(x: lead, y: 0, width: max(0, right - left - lead - 44), height: side)
        let wide = ceil(word.intrinsicContentSize.width)
        let middle = (right - left - wide) / 2
        // (A keyboard of its own, as on an iPad, lifts nothing, and the caret still stands at the lead.)
        word.frame = CGRect(x: middle + (lead - middle) * (field.isFirstResponder ? 1 : up), y: 0, width: wide, height: side)

        let top = safeAreaInsets.top
        panel.frame = CGRect(x: 0, y: top, width: bounds.width, height: max(0, y - side / 2 - 6 - top))
        results.frame = panel.bounds
        fades.frame = results.bounds
        let room = CGSize(width: panel.bounds.width - 60, height: panel.bounds.height)
        prompt.bounds.size = prompt.systemLayoutSizeFitting(room, withHorizontalFittingPriority: .defaultLow, verticalFittingPriority: .fittingSizeLevel)
        prompt.center = CGPoint(x: panel.bounds.midX, y: panel.bounds.midY + 8)
    }

    /// Only the search's own parts take touches: a tab bar under it still works while the keyboard is down.
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        return hit === self ? nil : hit
    }

    /// Searches a page's own list, or everything again.
    func turn(to subject: Subject?) {
        let next = subject ?? everything
        guard next.list !== results else { return }
        close(animated: false)
        results.search("")
        results.mask = nil
        results.removeFromSuperview()
        results = next.list
        results.mask = fades
        panel.insertSubview(results, at: 0)
        word.text = next.words
        hint.text = next.hint
        setNeedsLayout()
    }

    // MARK: Opening and closing

    func open(focus: Bool = true, animated: Bool = true) {
        guard !isOpen else {
            if focus { field.becomeFirstResponder() }
            return
        }
        turn += 1
        let rest = rest()
        let animated = animated && window != nil
        let still = !animated || UIAccessibility.isReduceMotionEnabled
        UIView.performWithoutAnimation {
            results.alpha = 1
            results.search("")
            prompt.isHidden = false
            if isHidden {
                isHidden = false
                tail.image = rest.tail
                tail.alpha = 1
                word.alpha = rest.worded ? 1 : 0
                close.alpha = 0
                for part in glass + [panel] { part.isUserInteractionEnabled = true }
                for part in [bar, panel] as [UIView] { part.alpha = 1 }
                if !still { close.transform = CGAffineTransform(scaleX: 0.7, y: 0.7) }
                setNeedsLayout()
                layoutIfNeeded()
            }
            rest.view.isHidden = true
        }
        isOpen = true
        accessibilityViewIsModal = true
        setNeedsLayout()
        if still { UIView.performWithoutAnimation { layoutIfNeeded() } }
        let covered = covers()
        fade(animated ? 0.12 : 0, after: 0.03) {
            for page in covered { page.alpha = 0 }
            self.tail.alpha = 0
        }
        fade(animated ? 0.13 : 0, after: 0.04) {
            self.prompt.alpha = 1
            self.close.alpha = 1
            self.word.alpha = 1
        }
        // The keyboard lays the field out in its own animation; the spring takes what that leaves.
        if focus { field.becomeFirstResponder() }
        if !still { spring() }
        if animated { UIAccessibility.post(notification: .screenChanged, argument: field) }
    }

    func close(animated: Bool) {
        guard isOpen else { return }
        turn += 1
        isOpen = false
        accessibilityViewIsModal = false
        let found = prompt.isHidden
        field.text = ""
        word.isHidden = false
        let animated = animated && window != nil
        let still = !animated || UIAccessibility.isReduceMotionEnabled
        let covered = covers()
        setNeedsLayout()
        if still { UIView.performWithoutAnimation { layoutIfNeeded() } }
        field.resignFirstResponder()
        clear.isHidden = true
        guard animated else {
            for page in covered { page.alpha = 1 }
            return settle()
        }
        if !still { spring(shrinks: true) }
        fade(0.12, after: found ? 0 : 0.05) {
            for page in covered { page.alpha = 1 }
            self.results.alpha = 0
        }
        let worded = rest().worded
        fade(0.1, after: found ? 0 : 0.07) {
            self.prompt.alpha = 0
            self.close.alpha = 0
            self.tail.alpha = 1
            if !worded { self.word.alpha = 0 }
        }
        let turn = turn
        DispatchQueue.main.asyncAfter(deadline: .now() + (still ? 0.18 : 0.45)) { [weak self] in
            if let self, self.turn == turn { self.settle() }
        }
    }

    /// The closed control takes over from its picture.
    private func settle() {
        isHidden = true
        rest().view.isHidden = false
        close.transform = .identity
        prompt.alpha = 0
        results.search("")
    }

    private func spring(shrinks: Bool = false) {
        UIView.animate(springDuration: 0.29, bounce: 0, options: [.beginFromCurrentState, .allowUserInteraction]) {
            self.close.transform = shrinks ? CGAffineTransform(scaleX: 0.7, y: 0.7) : .identity
            self.layoutIfNeeded()
        }
    }

    private func fade(_ length: TimeInterval, after delay: TimeInterval, _ change: @escaping () -> Void) {
        guard length > 0 else { return change() }
        UIView.animate(withDuration: length, delay: UIAccessibility.isReduceMotionEnabled ? 0 : delay, options: [.beginFromCurrentState, .allowUserInteraction], animations: change)
    }

    @objc private func barTapped() { open() }

    private func typed() {
        let text = field.text ?? ""
        word.isHidden = !text.isEmpty
        clear.isHidden = text.isEmpty
        prompt.isHidden = !text.trimmingCharacters(in: .whitespaces).isEmpty
        results.search(text)
    }

    func textFieldDidBeginEditing(_ textField: UITextField) { setNeedsLayout() }
    func textFieldDidEndEditing(_ textField: UITextField) { setNeedsLayout() }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        textField.resignFirstResponder()
        return true
    }

    override func accessibilityPerformEscape() -> Bool {
        guard isOpen else { return false }
        close(animated: true)
        return true
    }
}

/// Rows go soft at the top and just over the field. Views, so it keeps step with the keyboard.
private final class FadeMask: UIView {
    private final class Edge: UIView {
        override class var layerClass: AnyClass { CAGradientLayer.self }

        init(from: CGFloat, to: CGFloat) {
            super.init(frame: .zero)
            (layer as! CAGradientLayer).colors = [UIColor(white: 0, alpha: from).cgColor, UIColor(white: 0, alpha: to).cgColor]
        }

        required init?(coder: NSCoder) { fatalError() }
    }

    private let top = Edge(from: 0, to: 1)
    private let middle = UIView()
    private let bottom = Edge(from: 1, to: 0)

    init() {
        super.init(frame: .zero)
        middle.backgroundColor = .black
        for v in [top, middle, bottom] as [UIView] { addSubview(v) }
    }

    required init?(coder: NSCoder) { fatalError() }

    override var frame: CGRect { didSet { place() } }

    private func place() {
        let w = bounds.width, h = bounds.height
        top.frame = CGRect(x: 0, y: 0, width: w, height: 14)
        bottom.frame = CGRect(x: 0, y: h - 26, width: w, height: 26)
        middle.frame = CGRect(x: 0, y: 14, width: w, height: max(0, h - 40))
    }
}
