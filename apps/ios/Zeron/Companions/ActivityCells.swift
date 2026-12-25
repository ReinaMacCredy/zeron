import UIKit

struct ActivityRow: Equatable {
    enum Icon: Equatable {
        case harness(String?)
        case symbol(String)
    }

    enum Badge: Equatable {
        case none, ask, working, done, failed, stopped, unseen
    }

    enum Trail: Equatable {
        case none, chevron
        case unfolds(open: Bool)
        case stop(id: String)
        case more(id: String)
    }

    var id: String
    var icon: Icon
    var badge: Badge = .none
    var title: String
    var count = 0
    var mono = false
    var alarm: String?
    var detail: String
    var time = ""
    var trail = Trail.none
    var depth = 0
    var opens = true

    var spoken: String? {
        if case let .unfolds(open) = trail { return "\(count), \(open ? "expanded" : "collapsed")" }
        return switch badge {
        case .none: nil
        case .ask: "Needs you"
        case .working: "Working"
        case .done: "Done"
        case .failed: "Failed"
        case .stopped: "Stopped"
        case .unseen: "New"
        }
    }

    static func elapsed(_ seconds: Int) -> String {
        let s = max(0, seconds)
        return s < 60 ? "\(s)s" : s < 3600 ? "\(s / 60)m" : "\(s / 3600)h"
    }
}

struct ActivityAsk: Equatable {
    var row: ActivityRow
    var ask: DelegatedAsk?
    var preview: String
    var held: Bool
}

struct ActivityCounts: Equatable {
    var asking = 0
    var working = 0
    var shells = 0
    var failed = 0
    var done = 0

    enum Kind: String {
        case asking, working, shells, failed, done
    }

    /// Where a thread counts; the person's own count only when they ask.
    static func kind(of line: ThreadLine) -> Kind? {
        switch line.mark {
        case .asks: .asking
        case _ where line.yours: nil
        case .working: .working
        case .failed: .failed
        case .done: .done
        case .planned, .unseen, .quiet: nil
        }
    }

    struct Part: Equatable {
        let kind: Kind
        let count: Int

        var word: String {
            switch kind {
            case .asking: count == 1 ? "needs you" : "need you"
            case .shells: count == 1 ? "shell" : "shells"
            case .working, .failed, .done: kind.rawValue
            }
        }
    }

    var parts: [Part] {
        [Part(kind: .asking, count: asking), Part(kind: .working, count: working), Part(kind: .shells, count: shells), Part(kind: .failed, count: failed), Part(kind: .done, count: done)].filter { $0.count > 0 }
    }
}

private enum Metrics {
    static func font(_ face: FaceRole, _ size: CGFloat) -> UIFont { Fonts.ui(face, size * TypeScale.factor) }
    static func line(_ size: CGFloat) -> CGFloat { (size * 1.3 * TypeScale.factor).rounded(.up) }
    static func symbol(_ name: String, _ size: CGFloat, _ weight: UIImage.SymbolWeight = .semibold) -> UIImage? {
        UIImage(systemName: name, withConfiguration: UIImage.SymbolConfiguration(pointSize: size, weight: weight))
    }

    static func press(_ view: UIView, _ down: Bool) {
        let target = down && !UIAccessibility.isReduceMotionEnabled ? CGAffineTransform(scaleX: 0.95, y: 0.95) : .identity
        guard view.transform != target else { return }
        UIView.animate(withDuration: 0.12, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) { view.transform = target }
    }
}

final class ActivityPillButton: UIButton {
    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.insetBy(dx: min(0, (bounds.width - 44) / 2), dy: min(0, (bounds.height - 44) / 2)).contains(point)
    }

    override var isHighlighted: Bool { didSet { Metrics.press(self, isHighlighted) } }
}

final class ActivityTile: UIView {
    static let side: CGFloat = 34
    private let mark = UIImageView()
    private let ring = UIView()
    private let spinner = StatusGlyph()
    private let symbol = UIImageView()
    private let dot = UIView()

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        backgroundColor = Palette.controlFill
        layer.cornerRadius = 11
        layer.cornerCurve = .continuous
        mark.contentMode = .center
        ring.backgroundColor = Palette.background
        ring.layer.cornerRadius = 10
        symbol.contentMode = .center
        dot.layer.cornerRadius = 4.5
        spinner.transform = CGAffineTransform(scaleX: 0.72, y: 0.72)
        for v in [mark, ring] as [UIView] { addSubview(v) }
        for v in [spinner, symbol, dot] as [UIView] { ring.addSubview(v) }
        mark.frame = CGRect(x: 0, y: 0, width: Self.side, height: Self.side)
        ring.frame = CGRect(x: Self.side - 14, y: Self.side - 14, width: 20, height: 20)
        symbol.frame = ring.bounds
        spinner.bounds = CGRect(x: 0, y: 0, width: 14, height: 18)
        spinner.center = CGPoint(x: 10, y: 10)
        dot.frame = CGRect(x: 5.5, y: 5.5, width: 9, height: 9)
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(_ icon: ActivityRow.Icon, badge: ActivityRow.Badge) {
        switch icon {
        case let .harness(id):
            mark.image = BrandMarks.image(for: id ?? "claude-code", side: 18)
            mark.tintColor = Palette.text
        case let .symbol(name):
            mark.image = Metrics.symbol(name, 14)
            mark.tintColor = Palette.secondary
        }
        ring.isHidden = badge == .none
        dot.isHidden = badge != .ask && badge != .unseen
        dot.backgroundColor = badge == .unseen ? Palette.success : Palette.ask
        spinner.kind = badge == .working ? .spinner : .none
        let glyph: (String, UIColor)? = switch badge {
        case .done: ("checkmark", Palette.success)
        case .failed: ("xmark", Palette.danger)
        case .stopped: ("stop.fill", Palette.secondary)
        case .none, .ask, .working, .unseen: nil
        }
        symbol.image = glyph.flatMap { Metrics.symbol($0.0, badge == .stopped ? 8 : 9, .bold) }
        symbol.tintColor = glyph?.1
    }
}

final class ActivityRowView: UIView {
    static var height: CGFloat { max(58, Metrics.line(15.5) + 1 + Metrics.line(13) + 14) }
    static let indent: CGFloat = 22

    var onStop: (() -> Void)?
    /// What the row's "..." lists, read as it opens.
    var menu: (() -> [UIMenuElement])?
    private let tile = ActivityTile()
    private let title = FadingLabel()
    private let detail = FadingLabel()
    private let time = UILabel()
    private let stop = ActivityPillButton(type: .custom)
    private let more = UIButton(type: .system)
    private let chevron = UIImageView(image: Metrics.symbol("chevron.right", 12))
    private let inset: UIEdgeInsets
    private var depth = 0
    private var unfolded: Bool?

    init(inset: UIEdgeInsets) {
        self.inset = inset
        super.init(frame: .zero)
        time.textColor = Palette.secondary
        time.textAlignment = .right
        chevron.tintColor = Palette.tertiary
        chevron.contentMode = .center
        stop.setTitle("Stop", for: .normal)
        stop.setTitleColor(Palette.text, for: .normal)
        stop.backgroundColor = Palette.controlFill
        stop.addAction(UIAction { [weak self] _ in
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            self?.onStop?()
        }, for: .touchUpInside)
        more.setImage(Metrics.symbol("ellipsis", 15), for: .normal)
        more.tintColor = Palette.secondary
        more.showsMenuAsPrimaryAction = true
        more.menu = UIMenu(children: [UIDeferredMenuElement.uncached { [weak self] done in done(self?.menu?() ?? []) }])
        for v in [tile, title, detail, time, stop, more, chevron] as [UIView] { addSubview(v) }
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(_ row: ActivityRow) {
        depth = row.depth
        tile.configure(row.icon, badge: row.badge)
        let titleFont = row.mono ? Metrics.font(.mono, 14) : Metrics.font(.sansMedium, 15.5)
        let text = NSMutableAttributedString(string: row.title, attributes: [.font: titleFont, .foregroundColor: Palette.text])
        if row.count > 1 {
            text.append(NSAttributedString(string: " \u{00D7}\(row.count)", attributes: [.font: Metrics.font(.sans, 15.5), .foregroundColor: Palette.secondary]))
        }
        title.attributedText = text
        let small = Metrics.font(.sans, 13)
        let line = NSMutableAttributedString()
        if let alarm = row.alarm { line.append(NSAttributedString(string: alarm, attributes: [.font: small, .foregroundColor: Palette.danger])) }
        if !row.detail.isEmpty {
            line.append(NSAttributedString(string: (row.alarm == nil ? "" : " \u{00B7} ") + row.detail, attributes: [.font: small, .foregroundColor: Palette.secondary]))
        }
        detail.attributedText = line
        time.font = Metrics.font(.sans, 12.5)
        time.text = row.time
        if case let .stop(id) = row.trail {
            stop.isHidden = false
            stop.titleLabel?.font = Metrics.font(.sansMedium, 13.5)
            stop.accessibilityIdentifier = id
            stop.accessibilityLabel = "Stop \(row.title)"
        } else {
            stop.isHidden = true
        }
        if case let .more(id) = row.trail {
            more.isHidden = false
            more.accessibilityIdentifier = id
            more.accessibilityLabel = "More for \(row.title)"
        } else {
            more.isHidden = true
        }
        turnChevron(row.trail)
        title.accessibilityIdentifier = "\(row.id)-title"
        title.accessibilityValue = row.spoken
        title.accessibilityHint = row.opens ? "Opens it" : nil
        detail.accessibilityIdentifier = "\(row.id)-line"
        setNeedsLayout()
    }

    private func turnChevron(_ trail: ActivityRow.Trail) {
        let open: Bool? = if case let .unfolds(open) = trail { open } else { nil }
        chevron.isHidden = open == nil && trail != .chevron
        let turn = { self.chevron.transform = open == true ? CGAffineTransform(rotationAngle: .pi / 2) : .identity }
        if window != nil, let open, let unfolded, open != unfolded { ActivityMotion.run(0.24, turn) } else { turn() }
        unfolded = open
    }

    func forget() { unfolded = nil }

    override func layoutSubviews() {
        super.layoutSubviews()
        let h = bounds.height
        let left = inset.left + Self.indent * CGFloat(depth)
        tile.frame = CGRect(x: left, y: (h - ActivityTile.side) / 2, width: ActivityTile.side, height: ActivityTile.side)
        var right = bounds.width - inset.right
        if !stop.isHidden {
            let size = CGSize(width: ceil(stop.titleLabel?.intrinsicContentSize.width ?? 30) + 26, height: max(32, Metrics.line(13.5) + 10))
            stop.bounds = CGRect(origin: .zero, size: size)
            stop.center = CGPoint(x: right - size.width / 2, y: h / 2)
            stop.layer.cornerRadius = size.height / 2
            right -= size.width + 13
        }
        if !more.isHidden {
            more.bounds = CGRect(x: 0, y: 0, width: 44, height: h)
            more.center = CGPoint(x: right - 9, y: h / 2)
            right -= 18 + 13
        }
        if !chevron.isHidden {
            chevron.bounds = CGRect(x: 0, y: 0, width: 15, height: 15)
            chevron.center = CGPoint(x: right - 7.5, y: h / 2)
            right -= 15 + 13
        }
        let tw = ceil(time.intrinsicContentSize.width)
        time.frame = CGRect(x: right - tw, y: 0, width: tw, height: h)
        if tw > 0 { right -= tw + 13 }
        let x = left + ActivityTile.side + 13
        let th = Metrics.line(15.5), dh = Metrics.line(13)
        let single = detail.attributedText?.length ?? 0 == 0
        let top = (h - th - (single ? 0 : dh + 1)) / 2
        title.frame = CGRect(x: x, y: top, width: max(0, right - x), height: th)
        detail.frame = single ? .zero : CGRect(x: x, y: top + th + 1, width: max(0, right - x), height: dh)
    }
}

enum ActivityMotion {
    static func run(_ duration: TimeInterval, after delay: TimeInterval = 0, _ body: @escaping () -> Void, completion: (() -> Void)? = nil) {
        let animator = UIViewPropertyAnimator(duration: UIAccessibility.isReduceMotionEnabled ? min(duration, 0.12) : duration, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1), animations: body)
        if let completion { animator.addCompletion { _ in completion() } }
        if delay > 0 { animator.startAnimation(afterDelay: delay) } else { animator.startAnimation() }
    }
}

class ActivityCell: UICollectionViewListCell {
    var height: CGFloat { 0 }
    var pressable: UIView? { nil }

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundConfiguration = .clear()
    }

    required init?(coder: NSCoder) { fatalError() }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = height
        return attrs
    }

    override func updateConfiguration(using state: UICellConfigurationState) {
        super.updateConfiguration(using: state)
        backgroundConfiguration = .clear()
        if let pressable { Metrics.press(pressable, state.isHighlighted) }
    }
}

final class ActivityRowCell: ActivityCell {
    let row = ActivityRowView(inset: UIEdgeInsets(top: 0, left: 18, bottom: 0, right: 16))
    override var height: CGFloat { ActivityRowView.height }
    override var pressable: UIView? { row }

    override init(frame: CGRect) {
        super.init(frame: frame)
        contentView.addSubview(row)
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(_ value: ActivityRow) {
        row.configure(value)
        accessibilityIdentifier = value.id
    }

    override func prepareForReuse() {
        super.prepareForReuse()
        row.forget()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        row.bounds = contentView.bounds
        row.center = CGPoint(x: contentView.bounds.midX, y: contentView.bounds.midY)
    }
}

final class ActivityAskCell: ActivityCell {
    /// False: it could not be sent.
    var onAnswer: ((DelegatedAsk.Answer) -> Bool)?
    private let card = UIView()
    private let row = ActivityRowView(inset: UIEdgeInsets(top: 0, left: 14, bottom: 0, right: 14))
    private let question = UILabel()
    private let code = UILabel()
    private let codeWash = UIView()
    private var buttons: [AskButton] = []
    private var sent: AskButton?
    private var sentAt: CFTimeInterval = 0
    private var quiet: ActivityPillButton?
    private var shown: ActivityAsk?

    override init(frame: CGRect) {
        super.init(frame: frame)
        card.backgroundColor = Palette.ask.withAlphaComponent(0.15)
        card.layer.cornerRadius = 22
        card.layer.cornerCurve = .continuous
        question.numberOfLines = 0
        code.numberOfLines = 0
        code.lineBreakMode = .byCharWrapping
        code.textColor = Palette.color(.codeText)
        codeWash.backgroundColor = Palette.controlFill
        codeWash.layer.cornerRadius = 12
        codeWash.layer.cornerCurve = .continuous
        codeWash.addSubview(code)
        contentView.addSubview(card)
        for v in [row, question, codeWash] as [UIView] { card.addSubview(v) }
    }

    required init?(coder: NSCoder) { fatalError() }

    override var pressable: UIView? { row }

    override func prepareForReuse() {
        super.prepareForReuse()
        card.alpha = 1
        card.transform = .identity
    }

    /// Fades the card, after the check on a button just pressed has been seen. Returns how long that takes.
    func vanish() -> TimeInterval {
        let wait = sent == nil ? 0 : max(0, sentAt + 0.34 - CACurrentMediaTime())
        // (Not the content view: the cell lays that one out by its frame, which a transform makes larger.)
        ActivityMotion.run(0.14, after: wait) {
            self.card.alpha = 0
            if !UIAccessibility.isReduceMotionEnabled { self.card.transform = CGAffineTransform(scaleX: 0.97, y: 0.97) }
        }
        return wait + 0.15
    }

    func configure(_ value: ActivityAsk) {
        row.configure(value.row)
        accessibilityIdentifier = value.row.id
        let words = value.ask.map { $0.words ?? ($0.code == nil ? value.preview : "Run this command?") } ?? value.preview
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = (21 * TypeScale.factor).rounded()
        style.maximumLineHeight = style.minimumLineHeight
        question.attributedText = NSAttributedString(string: words, attributes: [.font: Metrics.font(.sans, 15), .foregroundColor: Palette.text, .paragraphStyle: style])
        code.font = Metrics.font(.mono, 13)
        code.text = value.ask?.code
        codeWash.isHidden = value.ask?.code == nil
        if shown == nil || shown?.ask != value.ask || shown?.row.id != value.row.id || sent != nil && !value.held { rebuild(value.ask) }
        for b in buttons {
            b.isUserInteractionEnabled = !value.held
            b.alpha = value.held && b !== sent ? 0.5 : 1
        }
        shown = value
        setNeedsLayout()
    }

    private func rebuild(_ ask: DelegatedAsk?) {
        buttons.forEach { $0.removeFromSuperview() }
        quiet?.removeFromSuperview()
        quiet = nil
        sent = nil
        if let ask, ask.isApproval, !ask.destructive {
            buttons = [
                button("Deny", id: "delegated-deny", .soft, .deny),
                button("Allow", id: "delegated-allow", .solid, .allow),
            ]
        } else {
            buttons = (ask?.options ?? []).map { button($0, id: "delegated-option", .soft, .option($0)) }
            if buttons.isEmpty { buttons = [button("Open thread", id: "delegated-open", .solid, .openChat)] } else { quiet = openThread() }
        }
        (buttons + [quiet].compactMap { $0 }).forEach(card.addSubview)
    }

    private func button(_ title: String, id: String, _ look: AskButton.Look, _ answer: DelegatedAsk.Answer) -> AskButton {
        weak var pressed: AskButton?
        let b = AskButton(look, radius: 14) { [weak self] in self?.send(answer, from: pressed) }
        pressed = b
        b.setTitle(title, size: 15)
        b.configuration?.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 12, bottom: 0, trailing: 12)
        b.accessibilityIdentifier = id
        return b
    }

    private func openThread() -> ActivityPillButton {
        let b = ActivityPillButton(type: .custom)
        b.setTitle("Open thread", for: .normal)
        b.titleLabel?.font = Metrics.font(.sansMedium, 14.5)
        b.setTitleColor(Palette.secondary, for: .normal)
        b.accessibilityIdentifier = "delegated-open"
        b.addAction(UIAction { [weak self] _ in _ = self?.onAnswer?(.openChat) }, for: .touchUpInside)
        return b
    }

    private func send(_ answer: DelegatedAsk.Answer, from button: AskButton?) {
        if case .openChat = answer { _ = onAnswer?(answer); return }
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        sent = button
        sentAt = CACurrentMediaTime()
        guard onAnswer?(answer) == true else {
            sent = nil
            UINotificationFeedbackGenerator().notificationOccurred(.error)
            button?.shake()
            return
        }
        button?.confirm()
    }

    @discardableResult
    private func arrange(width: CGFloat, apply: Bool) -> CGFloat {
        let w = width - 28
        var y: CGFloat = 4
        if apply {
            row.bounds = CGRect(x: 0, y: 0, width: w, height: ActivityRowView.height)
            row.center = CGPoint(x: w / 2, y: y + ActivityRowView.height / 2)
        }
        y += ActivityRowView.height
        let qh = ceil(question.sizeThatFits(CGSize(width: w - 32, height: .greatestFiniteMagnitude)).height)
        if qh > 0 {
            if apply { question.frame = CGRect(x: 16, y: y, width: w - 32, height: qh) }
            y += qh + 12
        }
        if !codeWash.isHidden {
            let ch = ceil(code.sizeThatFits(CGSize(width: w - 28 - 24, height: .greatestFiniteMagnitude)).height)
            if apply {
                codeWash.frame = CGRect(x: 14, y: y, width: w - 28, height: ch + 20)
                code.frame = CGRect(x: 12, y: 10, width: w - 28 - 24, height: ch)
            }
            y += ch + 20 + 12
        }
        let inner = w - 28
        let bh: CGFloat = max(46, Metrics.line(15) + 14)
        let across = CGFloat(max(1, buttons.count))
        let share = (inner - 8 * (across - 1)) / across
        let side = buttons.count <= 3 && buttons.allSatisfy { ceil($0.intrinsicContentSize.width) <= share }
        for (i, b) in buttons.enumerated() where apply {
            b.bounds = CGRect(x: 0, y: 0, width: side ? share : inner, height: bh)
            b.center = side
                ? CGPoint(x: 14 + share / 2 + CGFloat(i) * (share + 8), y: y + bh / 2)
                : CGPoint(x: w / 2, y: y + bh / 2 + CGFloat(i) * (bh + 8))
        }
        y += side ? bh : CGFloat(buttons.count) * (bh + 8) - 8
        if let quiet {
            if apply {
                quiet.bounds = CGRect(x: 0, y: 0, width: inner, height: bh)
                quiet.center = CGPoint(x: w / 2, y: y + 4 + bh / 2)
            }
            y += 4 + bh - 8
        }
        y += 14
        if apply {
            card.bounds = CGRect(x: 0, y: 0, width: w, height: y)
            card.center = CGPoint(x: 14 + w / 2, y: 10 + y / 2)
        }
        return y + 12
    }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = arrange(width: attrs.size.width, apply: false)
        return attrs
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        arrange(width: contentView.bounds.width, apply: true)
    }
}

final class ActivityCountChip: UIControl {
    static var height: CGFloat { max(34, Metrics.line(13) + 16) }

    private let glyph = StatusGlyph()
    private let label = UILabel()
    private var part = ActivityCounts.Part(kind: .working, count: 0)
    private var on = false

    init(_ kind: ActivityCounts.Kind) {
        super.init(frame: .zero)
        layer.cornerCurve = .continuous
        glyph.kind = switch kind {
        case .asking: .dot(Palette.ask)
        case .working: .spinner
        case .shells: .symbol("apple.terminal", Palette.accent)
        case .failed: .symbol("xmark", Palette.danger)
        case .done: .check(Palette.success)
        }
        label.isUserInteractionEnabled = false
        for v in [glyph, label] as [UIView] { addSubview(v) }
        isAccessibilityElement = true
        accessibilityIdentifier = "activity-count-\(kind)"
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ next: ActivityCounts.Part, on: Bool, animated: Bool) {
        let recounted = part != next
        part = next
        self.on = on
        accessibilityLabel = "\(next.count) \(next.word)"
        accessibilityTraits = on ? [.button, .selected] : .button
        let paint = {
            let text = NSMutableAttributedString(string: "\(next.count)", attributes: [.font: Metrics.font(.sansSemibold, 13), .foregroundColor: on ? Palette.background : Palette.text])
            text.append(NSAttributedString(string: " \(next.word)", attributes: [.font: Metrics.font(.sansMedium, 13), .foregroundColor: on ? Palette.background : Palette.secondary]))
            self.label.attributedText = text
        }
        let fill = { self.backgroundColor = on ? Palette.text : Palette.controlFill }
        guard animated else {
            fill()
            return paint()
        }
        UIView.animate(withDuration: 0.16, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction], animations: fill)
        UIView.transition(with: label, duration: recounted ? 0.2 : 0.16, options: [.transitionCrossDissolve, .allowUserInteraction], animations: paint)
    }

    var width: CGFloat { 9 + 13 + 6 + ceil(label.attributedText?.size().width ?? 0) + 11 }

    override func layoutSubviews() {
        super.layoutSubviews()
        layer.cornerRadius = bounds.height / 2
        glyph.frame = CGRect(x: 9, y: bounds.midY - 6.5, width: 13, height: 13)
        label.frame = CGRect(x: 28, y: 0, width: max(0, bounds.width - 28 - 9), height: bounds.height)
    }

    override var isHighlighted: Bool { didSet { Metrics.press(self, isHighlighted) } }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool { bounds.insetBy(dx: -3, dy: -5).contains(point) }
}

/// How much of each kind there is; a press leaves only that kind on the page.
final class ActivitySummaryCell: ActivityCell {
    var onPick: ((ActivityCounts.Kind) -> Void)?
    private let scroll = FadingScrollView()
    private var chips: [ActivityCounts.Kind: ActivityCountChip] = [:]
    private var parts: [ActivityCounts.Part] = []
    override var height: CGFloat { 2 + ActivityCountChip.height + 8 }

    override init(frame: CGRect) {
        super.init(frame: frame)
        scroll.showsHorizontalScrollIndicator = false
        scroll.contentInset = UIEdgeInsets(top: 0, left: 14, bottom: 0, right: 14)
        scroll.clipsToBounds = false
        scroll.accessibilityIdentifier = "activity-summary"
        contentView.addSubview(scroll)
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(_ counts: ActivityCounts, picked: ActivityCounts.Kind?) {
        let live = window != nil && !parts.isEmpty
        let next = counts.parts
        let gone = parts.filter { old in !next.contains { $0.kind == old.kind } }.compactMap { chips.removeValue(forKey: $0.kind) }
        var came: [ActivityCountChip] = []
        for part in next {
            let known = chips[part.kind]
            let chip = known ?? ActivityCountChip(part.kind)
            if known == nil {
                chip.addAction(UIAction { [weak self] _ in self?.onPick?(part.kind) }, for: .touchUpInside)
                chips[part.kind] = chip
                scroll.addSubview(chip)
                came.append(chip)
            }
            chip.show(part, on: picked == part.kind, animated: live && known != nil)
        }
        let moves = next != parts
        parts = next
        guard live, moves else {
            gone.forEach { $0.removeFromSuperview() }
            return setNeedsLayout()
        }
        UIView.performWithoutAnimation {
            for chip in came { chip.alpha = 0 }
            placeChips(came)
        }
        ActivityMotion.run(0.28, { self.placeChips(Array(self.chips.values)); came.forEach { $0.alpha = 1 }; gone.forEach { $0.alpha = 0 } }) { gone.forEach { $0.removeFromSuperview() } }
    }

    private func placeChips(_ which: [ActivityCountChip]) {
        var x: CGFloat = 0
        for part in parts {
            guard let chip = chips[part.kind] else { continue }
            let w = chip.width
            if which.contains(chip) {
                // Not `frame`: a pressed chip is scaled down.
                chip.bounds.size = CGSize(width: w, height: ActivityCountChip.height)
                chip.center = CGPoint(x: x + w / 2, y: ActivityCountChip.height / 2)
                chip.layoutIfNeeded()
            }
            x += w + 6
        }
        scroll.contentSize = CGSize(width: max(0, x - 6), height: ActivityCountChip.height)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        scroll.frame = CGRect(x: 0, y: 2, width: contentView.bounds.width, height: ActivityCountChip.height)
        placeChips(Array(chips.values))
    }
}

final class ActivityHeadingCell: ActivityCell {
    private let row = UIView()
    private let title = UILabel()
    private let chevron = UIImageView(image: Metrics.symbol("chevron.right", 10))
    private var open: Bool?
    private var add: UIButton?
    override var height: CGFloat { 20 + Metrics.line(13.5) }
    override var pressable: UIView? { open == nil ? nil : row }

    override init(frame: CGRect) {
        super.init(frame: frame)
        title.textColor = Palette.secondary
        chevron.contentMode = .center
        chevron.tintColor = Palette.tertiary
        contentView.addSubview(row)
        for v in [title, chevron] { row.addSubview(v) }
    }

    required init?(coder: NSCoder) { fatalError() }

    override func prepareForReuse() {
        super.prepareForReuse()
        open = nil
    }

    func configure(_ text: String, id: String, open next: Bool?, add button: UIButton?) {
        title.font = Metrics.font(.sansSemibold, 13.5)
        title.text = text
        title.accessibilityTraits = next == nil ? .header : [.header, .button]
        title.accessibilityValue = next.map { $0 ? "Expanded" : "Collapsed" }
        accessibilityIdentifier = id
        let turn = { self.chevron.transform = next == true ? CGAffineTransform(rotationAngle: .pi / 2) : .identity }
        if window != nil, let open, open != next { ActivityMotion.run(0.24, turn) } else { turn() }
        open = next
        chevron.isHidden = next == nil
        add?.removeFromSuperview()
        add = button
        if let button { contentView.addSubview(button) }
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let h = Metrics.line(13.5), w = contentView.bounds.width
        let room = w - 80 - 18, wide = min(room, ceil(title.sizeThatFits(CGSize(width: room, height: h)).width))
        row.bounds = CGRect(x: 0, y: 0, width: wide + 18, height: h)
        row.center = CGPoint(x: 18 + row.bounds.midX, y: 16 + h / 2)
        title.frame = CGRect(x: 0, y: 0, width: wide, height: h)
        chevron.bounds = CGRect(x: 0, y: 0, width: 12, height: 12)
        chevron.center = CGPoint(x: wide + 11, y: h / 2)
        add?.frame = CGRect(x: w - 14 - 44, y: 16 + h / 2 - 20, width: 44, height: 40)
    }
}

final class ActivityFoldCell: ActivityCell {
    private let row = UIView()
    private let tile = UIView()
    private let icon = UIImageView()
    private let title = UILabel()
    private let chevron = UIImageView(image: Metrics.symbol("chevron.right", 13))
    private var open: Bool?
    private var gap: CGFloat = 0
    override var height: CGFloat { max(54, Metrics.line(15.5) + 20) + gap }
    override var pressable: UIView? { row }

    override init(frame: CGRect) {
        super.init(frame: frame)
        tile.layer.cornerRadius = 11
        tile.layer.cornerCurve = .continuous
        icon.contentMode = .center
        chevron.contentMode = .center
        chevron.tintColor = Palette.tertiary
        contentView.addSubview(row)
        tile.addSubview(icon)
        for v in [tile, title, chevron] as [UIView] { row.addSubview(v) }
        isAccessibilityElement = true
        accessibilityTraits = .button
    }

    required init?(coder: NSCoder) { fatalError() }

    override func prepareForReuse() {
        super.prepareForReuse()
        open = nil
    }

    func configure(_ fold: CompanionsViewController.Fold, count: Int, open next: Bool, gap: CGFloat) {
        self.gap = gap
        let failed = fold == .failed
        icon.image = Metrics.symbol(failed ? "xmark" : "checkmark", 13, .bold)
        icon.tintColor = failed ? Palette.danger : Palette.success
        tile.backgroundColor = Palette.color(failed ? .dangerWash : .successTile)
        let text = NSMutableAttributedString(string: fold.title, attributes: [.font: Metrics.font(.sansMedium, 15.5), .foregroundColor: Palette.text, .kern: 0])
        text.append(NSAttributedString(string: " ", attributes: [.font: Metrics.font(.sans, 15.5), .kern: 9]))
        text.append(NSAttributedString(string: "\(count)", attributes: [.font: Metrics.font(.sans, 15.5), .foregroundColor: Palette.secondary]))
        title.attributedText = text
        let turn = { self.chevron.transform = next ? CGAffineTransform(rotationAngle: .pi / 2) : .identity }
        if window != nil, let open, open != next { ActivityMotion.run(0.24, turn) } else { turn() }
        open = next
        accessibilityIdentifier = "activity-fold-\(fold.rawValue)"
        accessibilityLabel = "\(fold.title), \(count)"
        accessibilityValue = next ? "Expanded" : "Collapsed"
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let b = CGRect(x: 0, y: 0, width: contentView.bounds.width, height: contentView.bounds.height - gap)
        row.bounds = b
        row.center = CGPoint(x: b.midX, y: gap + b.midY)
        tile.frame = CGRect(x: 18, y: (b.height - 34) / 2, width: 34, height: 34)
        icon.frame = tile.bounds
        title.frame = CGRect(x: 65, y: 0, width: b.width - 65 - 47, height: b.height)
        chevron.bounds = CGRect(x: 0, y: 0, width: 16, height: 16)
        chevron.center = CGPoint(x: b.width - 26, y: b.midY)
    }
}

final class ActivitySearchCell: ActivityCell {
    var onChange: ((String) -> Void)?
    private let well = UIView()
    private let glass = UIImageView(image: Metrics.symbol("magnifyingglass", 14, .medium))
    private let field = UITextField()
    override var height: CGFloat { 52 }
    var typing: Bool { field.isFirstResponder }

    override init(frame: CGRect) {
        super.init(frame: frame)
        well.backgroundColor = Palette.controlFill
        well.layer.cornerRadius = 21
        glass.tintColor = Palette.tertiary
        glass.contentMode = .center
        field.textColor = Palette.text
        field.tintColor = Palette.accent
        field.clearButtonMode = .whileEditing
        field.autocorrectionType = .no
        field.autocapitalizationType = .none
        field.returnKeyType = .search
        field.accessibilityIdentifier = "activity-search"
        field.addAction(UIAction { [weak self] _ in self?.onChange?(self?.field.text ?? "") }, for: .editingChanged)
        field.addAction(UIAction { [weak self] _ in self?.field.resignFirstResponder() }, for: .editingDidEndOnExit)
        contentView.addSubview(well)
        well.addSubview(glass)
        well.addSubview(field)
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(count: Int, query: String) {
        field.font = Metrics.font(.sans, 15)
        field.attributedPlaceholder = NSAttributedString(string: "Search \(count) finished", attributes: [.font: Metrics.font(.sans, 15), .foregroundColor: Palette.tertiary])
        if field.text != query { field.text = query }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        well.frame = CGRect(x: 14, y: 4, width: contentView.bounds.width - 28, height: 42)
        glass.frame = CGRect(x: 14, y: 0, width: 17, height: 42)
        field.frame = CGRect(x: 40, y: 0, width: well.bounds.width - 40 - 10, height: 42)
    }
}

final class ActivityYoursCard: ActivityCell {
    private let card = UIView()
    private let icon = UIImageView(image: Metrics.symbol("bubble.left", 13, .medium))
    private let title = UILabel()
    private let detail = FadingLabel()
    private var add: UIButton?
    override var height: CGFloat { 12 + 24 + Metrics.line(14) + 5 + Metrics.line(12.5) + 12 }
    override var pressable: UIView? { card }

    override init(frame: CGRect) {
        super.init(frame: frame)
        card.backgroundColor = Palette.controlFill
        card.layer.cornerRadius = 18
        card.layer.cornerCurve = .continuous
        icon.tintColor = Palette.text
        icon.contentMode = .center
        title.textColor = Palette.text
        title.text = "Your threads"
        detail.textColor = Palette.secondary
        contentView.addSubview(card)
        for v in [icon, title, detail] as [UIView] { card.addSubview(v) }
        accessibilityIdentifier = "companion-new-thread"
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(busy: Bool, add button: UIButton?) {
        title.font = Metrics.font(.sansSemibold, 14)
        detail.font = Metrics.font(.sans, 12.5)
        detail.text = busy ? "Forking\u{2026}" : "Ask something without derailing this chat"
        add?.removeFromSuperview()
        add = button
        if let button { card.addSubview(button) }
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let b = contentView.bounds
        let th = Metrics.line(14), dh = Metrics.line(12.5)
        card.bounds = CGRect(x: 0, y: 0, width: b.width - 28, height: 24 + th + 5 + dh)
        card.center = CGPoint(x: b.midX, y: 12 + card.bounds.height / 2)
        icon.frame = CGRect(x: 14, y: 12, width: 16, height: th)
        title.frame = CGRect(x: 38, y: 12, width: card.bounds.width - 38 - 50, height: th)
        detail.frame = CGRect(x: 14, y: 12 + th + 5, width: card.bounds.width - 28 - 30, height: dh)
        add?.frame = CGRect(x: card.bounds.width - 14 - 8.5 - 22, y: 12 + th / 2 - 22, width: 44, height: 44)
    }
}

final class ActivityRoomCell: ActivityCell {
    var room: CGFloat = 0
    override var height: CGFloat { room }
}

final class ActivityMoreCell: ActivityCell {
    private let label = UILabel()
    override var height: CGFloat { 42 }
    override var pressable: UIView? { label }

    override init(frame: CGRect) {
        super.init(frame: frame)
        label.textColor = Palette.accent
        label.textAlignment = .center
        contentView.addSubview(label)
        isAccessibilityElement = true
        accessibilityTraits = .button
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(_ text: String, id: String) {
        label.font = Metrics.font(.sansMedium, 14.5)
        label.text = text
        accessibilityLabel = text
        accessibilityIdentifier = id
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        label.bounds = contentView.bounds
        label.center = CGPoint(x: contentView.bounds.midX, y: contentView.bounds.midY)
    }
}

final class ActivityNoteCell: ActivityCell {
    private let title = UILabel()
    private let detail = UILabel()
    private var roomy = false

    override init(frame: CGRect) {
        super.init(frame: frame)
        title.textColor = Palette.text
        detail.textColor = Palette.secondary
        for l in [title, detail] {
            l.textAlignment = .center
            l.numberOfLines = 0
            contentView.addSubview(l)
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(title text: String?, detail words: String) {
        roomy = text != nil
        title.font = Metrics.font(.sansMedium, 15.5)
        title.text = text
        detail.font = Metrics.font(.sans, 13.5)
        detail.text = words
        setNeedsLayout()
    }

    @discardableResult
    private func arrange(width: CGFloat, apply: Bool) -> CGFloat {
        let w = width - 100
        var y: CGFloat = roomy ? 48 : 14
        if roomy {
            if apply { title.frame = CGRect(x: 50, y: y, width: w, height: Metrics.line(15.5)) }
            y += Metrics.line(15.5) + 5
        }
        let h = ceil(detail.sizeThatFits(CGSize(width: w, height: .greatestFiniteMagnitude)).height)
        if apply { detail.frame = CGRect(x: 50, y: y, width: w, height: h) }
        return y + h + (roomy ? 36 : 14)
    }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = arrange(width: attrs.size.width, apply: false)
        return attrs
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        arrange(width: contentView.bounds.width, apply: true)
    }
}
