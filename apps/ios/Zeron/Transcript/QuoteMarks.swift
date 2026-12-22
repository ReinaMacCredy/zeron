import UIKit

/// A passage quoted into the reply being written, and where in the transcript it stands.
struct Quote: Equatable {
    struct Place: Equatable {
        let key: UInt64
        /// Words the row still has to hold for the mark to be on the right passage. A page's row holds none of its own.
        let words: String?
    }

    let id = UUID()
    let text: String
    let user: Bool
    let whole: Bool
    let place: Place?

    func same(as other: Quote) -> Bool { text == other.text && whole == other.whole && place == other.place }

    func stands(in display: RowDisplay) -> Bool {
        guard let place, place.key == display.key else { return false }
        return place.words.map(display.copyText.contains) ?? true
    }
}

/// The numbers over the quoted passages, as the desktop app draws them: they live in the list's own
/// coordinates, so they scroll with the rows and outlive a row view's reuse.
final class QuoteMarks {
    static let side: CGFloat = 30
    private static let overLine: CGFloat = 28.5
    private static let step: CGFloat = 32

    var quotes: [Quote] = [] {
        didSet {
            let kept = Set(quotes.map(\.id))
            for (id, badge) in badges where !kept.contains(id) {
                badges[id] = nil
                UIView.animate(withDuration: Ease.reduced, animations: { badge.alpha = 0 }) { _ in badge.removeFromSuperview() }
            }
            fresh.formIntersection(kept)
            fresh.formUnion(quotes.filter { q in !oldValue.contains { $0.id == q.id } }.map(\.id))
        }
    }
    private var badges: [UUID: QuoteBadge] = [:]
    private var fresh = Set<UUID>()
    /// A row was added over the badges.
    var raise = false

    /// Where each badge goes now; a quote whose passage is not laid out, or not there any more, gets none.
    func place(in list: UIScrollView, column: CGFloat, fonts: StyleFonts, row: (UInt64) -> (display: RowDisplay, y: CGFloat)?) -> [(badge: UIView, origin: CGPoint)] {
        var taken: [CGPoint] = []
        var out: [(UIView, CGPoint)] = []
        for (i, quote) in quotes.enumerated() {
            guard let place = quote.place, let row = row(place.key), quote.stands(in: row.display) else {
                badges[quote.id]?.isHidden = true
                continue
            }
            var origin = CGPoint(x: column - Self.side, y: row.y + Self.lineTop(row.display, fonts) - Self.overLine)
            while taken.contains(where: { abs($0.x - origin.x) < 1 && abs($0.y - origin.y) < Self.side / 2 }) { origin.x -= Self.step }
            taken.append(origin)
            let badge = badges[quote.id] ?? QuoteBadge()
            let first = badge.superview == nil
            badge.number = i + 1
            if first || badge.isHidden {
                badges[quote.id] = badge
                // (This runs inside the keyboard's animation too, which would fly it in from the corner.)
                UIView.performWithoutAnimation {
                    badge.bounds.size = CGSize(width: Self.side, height: Self.side)
                    badge.frame.origin = origin
                    list.addSubview(badge)
                    badge.layoutIfNeeded()
                }
            } else if badge.frame.origin != origin {
                out.append((badge, origin))
            }
            badge.isHidden = false
            // Over the rows by order, not zPosition: that would lift it over the bar's blur too.
            if raise || first { list.bringSubviewToFront(badge) }
            if fresh.remove(quote.id) != nil { badge.arrive() }
        }
        raise = false
        return out
    }

    func flash(_ line: CGRect, bottom: CGFloat, in list: UIScrollView, after delay: TimeInterval) {
        let glow = UIView(frame: CGRect(x: line.minX, y: line.minY, width: line.width, height: bottom - line.minY))
        glow.backgroundColor = Palette.accent.withAlphaComponent(0.34)
        glow.layer.cornerRadius = 12
        glow.layer.cornerCurve = .continuous
        glow.isUserInteractionEnabled = false
        glow.alpha = 0
        list.insertSubview(glow, at: 0)
        UIView.animate(withDuration: 0.08, delay: delay) { glow.alpha = 1 }
        UIView.animate(withDuration: 0.6, delay: delay + 0.4, options: [.curveEaseOut, .beginFromCurrentState]) { glow.alpha = 0 } completion: { _ in glow.removeFromSuperview() }
    }

    static func lineTop(_ d: RowDisplay, _ fonts: StyleFonts) -> CGFloat {
        let first = d.runs.filter { $0.scroller == nil }.min { $0.baseline < $1.baseline } ?? d.runs.min { $0.baseline < $1.baseline }
        guard let first else { return 0 }
        let font = fonts.font(first.style)?.font
        return CGFloat(first.baseline) - (font.map { CTFontGetAscent($0) + CTFontGetDescent($0) * 0.25 } ?? 16)
    }
}

/// Round but for its tail at the bottom left, in the accent deepened until a white number reads on it.
final class QuoteBadge: UIView {
    // The accent held to the desktop's 55% saturation and 56% lightness.
    static let fill = UIColor(hex: 0x6051CD)

    private let shape = CAShapeLayer()
    private let label = UILabel()
    private let tail: CGFloat

    init(edge: CGFloat = 1, tail: CGFloat = 4, size: CGFloat = 13) {
        self.tail = tail
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        shape.fillColor = Self.fill.cgColor
        shape.strokeColor = UIColor.white.cgColor
        shape.lineWidth = edge
        layer.addSublayer(shape)
        label.font = Fonts.ui(.sansSemibold, size)
        label.textColor = .white
        label.textAlignment = .center
        addSubview(label)
        accessibilityIdentifier = "quote-badge"
    }

    required init?(coder: NSCoder) { fatalError() }

    var number = 0 {
        didSet {
            label.text = "\(number)"
            accessibilityLabel = "Quote \(number)"
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        label.frame = bounds
        shape.frame = bounds
        let r = bounds.insetBy(dx: shape.lineWidth / 2, dy: shape.lineWidth / 2)
        let round = r.width / 2
        let path = UIBezierPath()
        path.move(to: CGPoint(x: r.midX, y: r.minY))
        path.addArc(withCenter: CGPoint(x: r.maxX - round, y: r.minY + round), radius: round, startAngle: -.pi / 2, endAngle: 0, clockwise: true)
        path.addArc(withCenter: CGPoint(x: r.maxX - round, y: r.maxY - round), radius: round, startAngle: 0, endAngle: .pi / 2, clockwise: true)
        path.addLine(to: CGPoint(x: r.minX + tail, y: r.maxY))
        path.addArc(withCenter: CGPoint(x: r.minX + tail, y: r.maxY - tail), radius: tail, startAngle: .pi / 2, endAngle: .pi, clockwise: true)
        path.addArc(withCenter: CGPoint(x: r.minX + round, y: r.minY + round), radius: round, startAngle: .pi, endAngle: .pi * 1.5, clockwise: true)
        path.close()
        shape.path = path.cgPath
    }

    func arrive() {
        let still = UIAccessibility.isReduceMotionEnabled
        // Grows out of its tail.
        let shift = bounds.width * 0.35
        UIView.performWithoutAnimation {
            alpha = 0
            if !still { transform = CGAffineTransform(translationX: -shift, y: shift).scaledBy(x: 0.3, y: 0.3) }
        }
        Ease.run(still ? Ease.reduced : 0.3, still ? Ease.soft : Ease.pop) {
            self.alpha = 1
            self.transform = .identity
        }
    }
}
