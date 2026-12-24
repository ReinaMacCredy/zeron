import UIKit

struct NeedsYouAsk: Equatable {
    let chatId: String
    let requestId: String?
    let questions: [UserInputQuestion]
    let approval: ApprovalOptions?
    let destructive: Bool
    let hostName: String
    let atMs: Int64

    var symbol: String { questions.isEmpty || approval != nil ? "exclamationmark.circle" : "questionmark.circle" }

    var kindLabel: String { questions.isEmpty ? "Waiting for you" : "Question" }

    /// False: it can only be read here, and is answered in its thread.
    var answerable: Bool { !questions.isEmpty && !destructive }

    func title(_ app: AppModel) -> String { app.row(chatId)?.title ?? "Thread" }

    var panelAsk: SessionChrome.Ask {
        guard !questions.isEmpty else {
            let words = "Open the thread to see what it needs."
            return .init(id: requestId ?? "", questions: [.init(id: "", header: kindLabel, text: words, options: [], multiSelect: false)])
        }
        return .init(id: requestId ?? "", questions: questions.map(SessionChrome.Question.init), approval: approval)
    }

    var age: String { relativeTimeLabel(atMs: atMs, nowMs: Int64(Date().timeIntervalSince1970 * 1000)) }

    func meta(_ app: AppModel) -> String {
        [app.row(chatId)?.project?.name ?? "", hostName, age].filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

enum NeedsYou {
    /// What was picked and typed for a request still open, for when its card is opened again.
    static var drafts: [String: QuestionPanel.Draft] = [:]

    /// The card grows out of `source` and goes back into it; `confirm` says there what became of the last answer.
    static func present(app: AppModel, from host: UIViewController, excluding chatId: String?, source: UIView? = nil, confirm: ((String) -> Void)? = nil, onClose: (() -> Void)? = nil) {
        let asks = waiting(app, excluding: chatId)
        guard !asks.isEmpty else { return }
        drafts = drafts.filter { id, _ in app.needsYou.contains { $0.requestId == id } }
        let card = NeedsYouCard(app: app, asks: asks, excluding: chatId, source: source, confirm: confirm)
        card.onClose = onClose
        host.present(card, animated: false)
    }

    static func waiting(_ app: AppModel, excluding chatId: String?) -> [NeedsYouAsk] {
        app.needsYou.filter { $0.chatId != chatId }
    }

    static func threads(_ app: AppModel) -> [SessionRowVM] {
        app.needsYou.compactMap { ask in app.row(ask.chatId).map(AppModel.vm) }
    }
}

final class NeedsYouPill: UIControl {
    private let glyph = UIImageView()
    private let name = UILabel()
    private let kind = UILabel()
    private let more = UILabel()
    private let moreWell = UIView()

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = Palette.elevated.withAlphaComponent(0.96)
        layer.cornerRadius = 16
        layer.cornerCurve = .continuous
        layer.borderWidth = 1
        layer.borderColor = Palette.ask.cgColor
        layer.shadowColor = UIColor.black.cgColor
        layer.shadowOpacity = 0.12
        layer.shadowRadius = 8
        layer.shadowOffset = CGSize(width: 0, height: 3)
        glyph.tintColor = Palette.ask
        glyph.contentMode = .center
        name.font = Fonts.ui(.sansSemibold, 13)
        name.textColor = Palette.text
        name.lineBreakMode = .byTruncatingTail
        kind.font = Fonts.ui(.sansMedium, 13)
        kind.textColor = Palette.secondary
        more.font = Fonts.ui(.sansSemibold, 11)
        more.textColor = Palette.ask
        moreWell.backgroundColor = Palette.ask.withAlphaComponent(0.14)
        moreWell.layer.cornerRadius = 9
        moreWell.addSubview(more)
        let stack = UIStackView(arrangedSubviews: [glyph, name, kind, moreWell])
        stack.spacing = 6
        stack.alignment = .center
        stack.isUserInteractionEnabled = false
        stack.translatesAutoresizingMaskIntoConstraints = false
        more.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        name.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        for v in [kind, moreWell] as [UIView] { v.setContentCompressionResistancePriority(.required, for: .horizontal) }
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 32),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            stack.centerYAnchor.constraint(equalTo: centerYAnchor),
            glyph.widthAnchor.constraint(equalToConstant: 17),
            more.leadingAnchor.constraint(equalTo: moreWell.leadingAnchor, constant: 6),
            more.trailingAnchor.constraint(equalTo: moreWell.trailingAnchor, constant: -6),
            more.centerYAnchor.constraint(equalTo: moreWell.centerYAnchor),
            moreWell.heightAnchor.constraint(equalToConstant: 18),
        ])
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityIdentifier = "needs-you-pill"
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: NeedsYouPill, _) in
            self.layer.borderColor = Palette.ask.resolvedColor(with: self.traitCollection).cgColor
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    override var isHighlighted: Bool {
        didSet { UIView.animate(withDuration: 0.15) { self.alpha = self.isHighlighted ? 0.7 : 1 } }
    }

    func configure(_ waiting: [NeedsYouAsk], app: AppModel) {
        guard let first = waiting.first else { return }
        let title = first.title(app)
        glyph.image = UIImage(systemName: first.symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 14, weight: .semibold))
        name.text = title
        kind.text = "· \(first.kindLabel)"
        more.text = "+\(waiting.count - 1)"
        moreWell.isHidden = waiting.count < 2
        accessibilityLabel = "\(title), \(first.kindLabel)" + (waiting.count > 1 ? ", \(waiting.count - 1) more waiting" : "")
    }
}

final class NeedsYouChip: UIControl {
    var count = 0 { didSet { if count != oldValue { render() } } }
    /// What became of the last answer, in place of the count.
    var note: String? { didSet { if note != oldValue { render() } } }
    private let label = UILabel()
    private let dot = UIView()
    private let check = UIImageView(image: UIImage(systemName: "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 9.5, weight: .bold)))
    private var labelLeading: NSLayoutConstraint!

    private func render() {
        let sent = note == Self.sent
        let tint = note == nil ? Palette.ask : sent ? Palette.success : Palette.secondary
        label.text = note ?? "\(count) need\(count == 1 ? "s" : "") you"
        label.textColor = tint
        backgroundColor = note != nil && !sent ? Palette.controlFillStrong : tint.withAlphaComponent(0.14)
        dot.isHidden = note != nil
        check.isHidden = !sent
        labelLeading.constant = note == nil || sent ? 23 : 10
        accessibilityLabel = label.text
        invalidateIntrinsicContentSize()
    }

    static let sent = "Sent"

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = Palette.ask.withAlphaComponent(0.14)
        layer.cornerRadius = 13
        layer.cornerCurve = .continuous
        label.font = Fonts.ui(.sansSemibold, 12.5)
        label.textColor = Palette.ask
        dot.backgroundColor = Palette.ask
        dot.layer.cornerRadius = 4
        check.tintColor = Palette.success
        check.isHidden = true
        labelLeading = label.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 23)
        for v in [dot, check, label] {
            v.translatesAutoresizingMaskIntoConstraints = false
            v.isUserInteractionEnabled = false
            addSubview(v)
        }
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 26),
            dot.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 9),
            dot.centerYAnchor.constraint(equalTo: centerYAnchor),
            dot.widthAnchor.constraint(equalToConstant: 8),
            dot.heightAnchor.constraint(equalToConstant: 8),
            check.centerXAnchor.constraint(equalTo: dot.centerXAnchor),
            check.centerYAnchor.constraint(equalTo: centerYAnchor),
            labelLeading,
            label.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            label.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityIdentifier = "needs-you-chip"
    }

    required init?(coder: NSCoder) { fatalError() }

    override var intrinsicContentSize: CGSize {
        CGSize(width: labelLeading.constant + ceil(label.intrinsicContentSize.width) + 10, height: 26)
    }

    override var isHighlighted: Bool {
        didSet { UIView.animate(withDuration: 0.15) { self.alpha = self.isHighlighted ? 0.6 : 1 } }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        dot.layer.removeAnimation(forKey: "pulse")
        guard window != nil, !UIAccessibility.isReduceMotionEnabled else { return }
        let pulse = CABasicAnimation(keyPath: "opacity")
        pulse.fromValue = 1
        pulse.toValue = 0.35
        pulse.duration = 0.6
        pulse.autoreverses = true
        pulse.repeatCount = .infinity
        pulse.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        dot.layer.add(pulse, forKey: "pulse")
    }
}