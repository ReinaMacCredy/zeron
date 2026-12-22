import UIKit

/// The quotes a reply carries, over its words: a card each, and from the third on the first one and a count.
final class QuoteCards: UIView {
    var onOpen: ((Quote) -> Void)?
    var onRemove: ((Quote) -> Void)?
    var onResize: (() -> Void)?

    private let scroll = UIScrollView()
    private let stack = UIStackView()
    private let more = UIButton(type: .system)
    private var cards: [UUID: QuoteCard] = [:]
    private var quotes: [Quote] = []
    private var speaker = ""
    private var open = false
    private static let tallest: CGFloat = 236

    override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        stack.axis = .vertical
        stack.spacing = 6
        scroll.showsVerticalScrollIndicator = false
        scroll.contentInsetAdjustmentBehavior = .never
        for v in [scroll, stack] as [UIView] { v.translatesAutoresizingMaskIntoConstraints = false }
        addSubview(scroll)
        scroll.addSubview(stack)
        var c = UIButton.Configuration.plain()
        c.baseForegroundColor = Palette.secondary
        c.contentInsets = NSDirectionalEdgeInsets(top: 2, leading: 10, bottom: 4, trailing: 10)
        more.configuration = c
        more.contentHorizontalAlignment = .leading
        more.accessibilityIdentifier = "composer-quotes-more"
        more.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            self.open.toggle()
            self.sync()
            self.onResize?()
        }, for: .touchUpInside)
        NSLayoutConstraint.activate([
            scroll.topAnchor.constraint(equalTo: topAnchor),
            scroll.bottomAnchor.constraint(equalTo: bottomAnchor),
            scroll.leadingAnchor.constraint(equalTo: leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 10),
            stack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            stack.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor, constant: 10),
            stack.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor, constant: -10),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ quotes: [Quote], speaker: String) {
        guard quotes != self.quotes || speaker != self.speaker else { return }
        self.quotes = quotes
        self.speaker = speaker
        if quotes.count < 3 { open = false }
        sync()
    }

    func height(width: CGFloat) -> CGFloat {
        guard !quotes.isEmpty else { return 0 }
        let content = stack.systemLayoutSizeFitting(CGSize(width: max(80, width - 20), height: 0), withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel).height
        return min(Self.tallest, ceil(content) + 10)
    }

    private func sync() {
        let folds = quotes.count > 2
        let shown = folds && !open ? Array(quotes.prefix(1)) : quotes
        let ids = Set(shown.map(\.id))
        for (id, card) in cards where !ids.contains(id) {
            cards[id] = nil
            card.removeFromSuperview()
        }
        var arriving: [QuoteCard] = []
        for (i, quote) in shown.enumerated() {
            let card = cards[quote.id] ?? {
                let card = QuoteCard()
                card.onOpen = { [weak self] in self?.onOpen?(quote) }
                card.onRemove = { [weak self] in self?.onRemove?(quote) }
                cards[quote.id] = card
                arriving.append(card)
                return card
            }()
            card.show(quote, number: i + 1, speaker: speaker)
            if stack.arrangedSubviews.firstIndex(of: card) != i { stack.insertArrangedSubview(card, at: i) }
        }
        more.removeFromSuperview()
        if folds {
            var title = AttributedString(open ? "Show less" : "\(quotes.count - 1) more quotes")
            title.font = Fonts.ui(.sansMedium, TypeScale.size(13))
            more.configuration?.attributedTitle = title
            stack.addArrangedSubview(more)
        }
        guard window != nil else { return }
        for card in arriving { card.arrive() }
    }
}

final class QuoteCard: UIView {
    var onOpen: (() -> Void)?
    var onRemove: (() -> Void)?

    private let badge = QuoteBadge(edge: 0, tail: 3, size: 10.5)
    private let who = UILabel()
    private let words = UILabel()
    private let tap = PressableControl()
    private let remove = UIButton(type: .system)

    init() {
        super.init(frame: .zero)
        backgroundColor = Palette.controlFill
        layer.cornerRadius = 14
        layer.cornerCurve = .continuous
        let bar = UIView()
        bar.backgroundColor = Palette.accent
        bar.layer.cornerRadius = 1.5
        who.textColor = Palette.secondary
        words.textColor = Palette.text
        words.numberOfLines = 2
        words.lineBreakMode = .byTruncatingTail
        let line = UIStackView(arrangedSubviews: [badge, who])
        line.spacing = 6
        line.alignment = .center
        let text = UIStackView(arrangedSubviews: [line, words])
        text.axis = .vertical
        text.spacing = 2
        text.isUserInteractionEnabled = false
        var x = UIButton.Configuration.plain()
        x.image = UIImage(systemName: "xmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold))
        x.baseForegroundColor = Palette.secondary
        x.contentInsets = .zero
        remove.configuration = x
        remove.accessibilityIdentifier = "composer-quote-remove"
        remove.addAction(UIAction { [weak self] _ in self?.onRemove?() }, for: .touchUpInside)
        tap.isAccessibilityElement = true
        tap.accessibilityTraits = .button
        tap.accessibilityHint = "Shows it in the chat"
        tap.accessibilityIdentifier = "composer-quote"
        tap.addAction(UIAction { [weak self] _ in self?.onOpen?() }, for: .touchUpInside)
        for v in [bar, text] as [UIView] { tap.addSubview(v) }
        for v in [tap, remove] as [UIView] { addSubview(v) }
        for v in [bar, text, tap, remove, badge] as [UIView] { v.translatesAutoresizingMaskIntoConstraints = false }
        NSLayoutConstraint.activate([
            tap.topAnchor.constraint(equalTo: topAnchor),
            tap.bottomAnchor.constraint(equalTo: bottomAnchor),
            tap.leadingAnchor.constraint(equalTo: leadingAnchor),
            tap.trailingAnchor.constraint(equalTo: remove.leadingAnchor),
            bar.leadingAnchor.constraint(equalTo: tap.leadingAnchor, constant: 10),
            bar.topAnchor.constraint(equalTo: tap.topAnchor, constant: 8),
            bar.bottomAnchor.constraint(equalTo: tap.bottomAnchor, constant: -8),
            bar.widthAnchor.constraint(equalToConstant: 3),
            text.leadingAnchor.constraint(equalTo: bar.trailingAnchor, constant: 10),
            text.trailingAnchor.constraint(equalTo: tap.trailingAnchor, constant: -4),
            text.topAnchor.constraint(equalTo: tap.topAnchor, constant: 8),
            text.bottomAnchor.constraint(equalTo: tap.bottomAnchor, constant: -8),
            badge.widthAnchor.constraint(equalToConstant: 17),
            badge.heightAnchor.constraint(equalToConstant: 17),
            remove.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4),
            remove.centerYAnchor.constraint(equalTo: centerYAnchor),
            remove.widthAnchor.constraint(equalToConstant: 36),
            remove.heightAnchor.constraint(equalToConstant: 36),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ quote: Quote, number: Int, speaker: String) {
        badge.number = number
        who.font = Fonts.ui(.sansMedium, TypeScale.size(11.5))
        words.font = Fonts.ui(.sans, TypeScale.size(14))
        let name = quote.user ? "You" : speaker
        who.text = quote.whole ? "\(name), whole \(quote.user ? "message" : "reply")" : name
        words.text = quote.user ? Self.line(quote.text) : Self.plain(quote.text)
        tap.accessibilityLabel = "Quote \(number), \(who.text ?? ""): \(words.text ?? "")"
        remove.accessibilityLabel = "Remove quote \(number)"
    }

    private static func line(_ text: String) -> String {
        text.split(whereSeparator: \.isNewline).joined(separator: " ")
    }

    /// A reply is quoted as its Markdown; the card shows its words.
    private static func plain(_ text: String) -> String {
        let bare = text.split(whereSeparator: \.isNewline).map { $0.replacing(/^\s*(#{1,6}|>|[-*+])\s+/, with: "") }.joined(separator: " ")
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        return (try? AttributedString(markdown: bare, options: options)).map { String($0.characters) } ?? bare
    }

    func arrive() {
        let still = UIAccessibility.isReduceMotionEnabled
        UIView.performWithoutAnimation {
            alpha = 0
            if !still { transform = CGAffineTransform(translationX: 0, y: 10).scaledBy(x: 0.97, y: 0.97) }
        }
        Ease.run(still ? Ease.reduced : 0.3) {
            self.alpha = 1
            self.transform = .identity
        }
    }
}
