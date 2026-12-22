import CoreImage.CIFilterBuiltins
import UIKit

/// Home, the Bot and More: large rows over the head of the list that gather into a pill as it scrolls.
/// They keep to the scroll offset frame by frame, so the list never runs over them; a spring carries only a jump.
final class DrawerNavView: UIView {
    struct Entry: Equatable {
        let id: String
        let title: String
        let image: UIImage?
        let badge: String?
        let on: Bool
    }

    /// The scroll distance the change takes.
    static let travel: CGFloat = 154
    /// From the pill's top to the list's first row.
    static let room: CGFloat = 205
    private static let pitch: CGFloat = 44
    private static let first: CGFloat = 50
    private static let omega: CGFloat = 17
    private static let damping: CGFloat = 0.88

    var onSelect: ((String) -> Void)?
    /// The place along the travel, for whatever else moves with it.
    var onMove: ((CGFloat) -> Void)?
    var top: CGFloat = 0 { didSet { if top != oldValue { place() } } }

    private let pill = Glass.surface()
    private var entries: [Entry] = []
    private var items: [DrawerNavItem] = []
    private var goal: CGFloat = 0
    /// What a jump still has to cover, and its speed.
    private var off: CGFloat = 0
    private var v: CGFloat = 0
    private var x: CGFloat { goal + off }
    private var link: CADisplayLink?
    private var last: CFTimeInterval = 0
    private var docked = false

    override init(frame: CGRect) {
        super.init(frame: frame)
        pill.isUserInteractionEnabled = false
        pill.alpha = 0
        pill.layer.anchorPoint = CGPoint(x: 0, y: 0.5)
        addSubview(pill)
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: DrawerNavView, _) in self.items.forEach { $0.soften() } }
    }

    required init?(coder: NSCoder) { fatalError() }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        items.contains { $0.point(inside: convert(point, to: $0), with: event) }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil { land() }
    }

    func show(_ next: [Entry]) {
        guard next != entries else { return }
        entries = next
        items.forEach { $0.removeFromSuperview() }
        items = next.map { entry in
            let item = DrawerNavItem(entry) { [weak self] in self?.onSelect?(entry.id) }
            addSubview(item)
            return item
        }
        place()
    }

    /// `s` is how far the list has scrolled from its top.
    func follow(_ s: CGFloat) {
        let next = min(s, Self.travel)
        if UIAccessibility.isReduceMotionEnabled { return step(to: s) }
        guard next != goal else { return }
        goal = next
        if link == nil { place() }
    }

    func jump(to s: CGFloat, animated: Bool) {
        let from = x
        goal = min(s, Self.travel)
        if UIAccessibility.isReduceMotionEnabled { return step(to: s) }
        guard animated, window != nil else { return land() }
        off = from - goal
        guard link == nil, off != 0 else { return }
        let link = CADisplayLink(target: LinkTarget(self), selector: #selector(LinkTarget.tick(_:)))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
        last = CACurrentMediaTime()
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    private func land() {
        link?.invalidate()
        link = nil
        off = 0
        v = 0
        place()
    }

    /// Reduce Motion: the rows keep to the list, then the pill takes their place in a crossfade.
    private func step(to s: CGFloat) {
        link?.invalidate()
        link = nil
        off = 0
        v = 0
        let on = s > 40
        goal = on ? Self.travel : min(0, s)
        guard on != docked, window != nil else {
            docked = on
            return place()
        }
        docked = on
        UIView.transition(with: self, duration: 0.12, options: [.transitionCrossDissolve, .allowUserInteraction]) { self.place() }
    }

    fileprivate func tick(_ link: CADisplayLink) {
        let now = link.targetTimestamp
        let h = min(0.04, max(0, now - last)) / 4
        last = now
        for _ in 0..<4 {
            v += (-Self.omega * Self.omega * off - 2 * Self.damping * Self.omega * v) * h
            off += v * h
        }
        if abs(off) < 0.15, abs(v) < 3 { return land() }
        place()
    }

    private static func ease(_ t: CGFloat) -> CGFloat {
        let t = min(1, max(0, t))
        return t * t * (3 - 2 * t)
    }

    private static func mix(_ a: CGFloat, _ b: CGFloat, _ p: CGFloat) -> CGFloat { a + (b - a) * p }

    private func place() {
        let s = x
        let ease = Self.ease, mix = Self.mix
        let fin = 1 - ease((s - 118) / 36)
        UIView.performWithoutAnimation {
            var slot: CGFloat = 20
            var width: CGFloat = 8
            for (i, item) in items.enumerated() {
                let d = Self.first + Self.pitch * CGFloat(i) - s
                let y = d > 60 ? d : 7 * log(1 + exp(d / 7)) * (d > 30 ? 1 : fin)
                let p = ease(1 - (d - 3) / (i == 0 ? 50 : 96))
                item.show(p, large: mix(14, slot, p), y: top + 4 + y)
                let caught = i == 0 ? 1 : ease(1 - (d - 2) / 34)
                width += (item.docked + (i == 0 ? 0 : 2)) * caught
                slot += item.docked + 2
            }
            let o = ease((s - 26) / 46)
            pill.alpha = o
            pill.bounds = CGRect(x: 0, y: 0, width: width, height: 44)
            pill.center = CGPoint(x: 16, y: top + 22)
            let k = mix(0.94, 1, o)
            pill.transform = CGAffineTransform(scaleX: k, y: k)
        }
        onMove?(s)
    }

    private final class LinkTarget: NSObject {
        weak var view: DrawerNavView?

        init(_ view: DrawerNavView) { self.view = view }

        @objc func tick(_ link: CADisplayLink) {
            guard let view else { return link.invalidate() }
            view.tick(link)
        }
    }
}

/// A plain view: the list's pan never takes a touch back from a control, and a drag from a row must scroll.
private final class DrawerNavItem: UIView {
    /// Its width in the pill.
    let docked: CGFloat
    private let wide: CGFloat
    private let labelled: Bool
    private let back = UIView()
    private let icon = UIImageView()
    private let label = FadingLabel()
    private let soft = UIImageView()
    private let badge = UILabel()
    private let words: CGFloat
    private let badgeWidth: CGFloat
    private let onSelect: () -> Void
    private static let halo: CGFloat = 12

    init(_ entry: DrawerNavView.Entry, onSelect: @escaping () -> Void) {
        self.onSelect = onSelect
        labelled = entry.on
        label.font = Fonts.ui(.sansMedium, 17)
        label.text = entry.title
        words = min(ceil(label.sizeThatFits(CGSize(width: 1000, height: 40)).width), 230)
        badge.font = Fonts.ui(.sansSemibold, 11)
        badge.text = entry.badge
        badgeWidth = entry.badge == nil ? 0 : max(16, ceil(badge.intrinsicContentSize.width) + 8)
        let tail = entry.on && entry.badge != nil ? badgeWidth + 1 : 0
        wide = 49 + words + 26 + tail
        docked = entry.on ? 36 + min(words, 118) * 0.853 + 17 + tail : 46
        super.init(frame: .zero)
        back.backgroundColor = entry.on ? Palette.text.withAlphaComponent(0.13) : .clear
        back.layer.cornerRadius = 18
        back.layer.cornerCurve = .continuous
        icon.image = entry.image?.applyingSymbolConfiguration(UIImage.SymbolConfiguration(pointSize: 18, weight: .regular)) ?? entry.image
        icon.contentMode = entry.image?.isSymbolImage == true ? .center : .scaleAspectFit
        icon.tintColor = Palette.text
        label.textColor = Palette.text
        soft.isHidden = entry.on
        badge.textColor = Palette.background
        badge.backgroundColor = Palette.ask
        badge.textAlignment = .center
        badge.isHidden = entry.badge == nil
        badge.layer.cornerRadius = 8
        badge.clipsToBounds = true
        for v in [back, label, soft, icon, badge] as [UIView] {
            v.isUserInteractionEnabled = false
            addSubview(v)
        }
        label.layer.anchorPoint = CGPoint(x: 0, y: 0.5)
        soft.layer.anchorPoint = CGPoint(x: 0, y: 0.5)
        isAccessibilityElement = true
        accessibilityIdentifier = "drawer-nav-\(entry.id)"
        accessibilityLabel = entry.title
        accessibilityValue = entry.badge
        accessibilityTraits = entry.on ? [.button, .selected] : .button
        soften()
    }

    required init?(coder: NSCoder) { fatalError() }

    private func press(_ on: Bool) {
        UIView.animate(withDuration: 0.12, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) { self.alpha = on ? 0.55 : 1 }
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) { press(true) }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { press(false) }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        press(false)
        if let touch = touches.first, bounds.insetBy(dx: -20, dy: -20).contains(touch.location(in: self)) { onSelect() }
    }

    override func accessibilityActivate() -> Bool {
        onSelect()
        return true
    }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.insetBy(dx: -1, dy: -4).contains(point)
    }

    func soften() {
        guard !labelled else { return }
        let halo = Self.halo
        let size = CGSize(width: words + halo * 2, height: 22 + halo * 2)
        let sharp = UIGraphicsImageRenderer(size: size).image { _ in
            (label.text! as NSString).draw(at: CGPoint(x: halo, y: halo + (22 - label.font.lineHeight) / 2), withAttributes: [.font: label.font!, .foregroundColor: Palette.text.resolvedColor(with: traitCollection)])
        }
        guard let input = CIImage(image: sharp) else { return }
        let blur = CIFilter.gaussianBlur()
        blur.inputImage = input
        blur.radius = Float(3 * sharp.scale)
        guard let out = blur.outputImage, let cg = Self.context.createCGImage(out, from: input.extent) else { return }
        soft.image = UIImage(cgImage: cg, scale: sharp.scale, orientation: .up)
    }

    private static let context = CIContext()

    /// `p` runs from the large row to its place in the pill.
    func show(_ p: CGFloat, large x: CGFloat, y: CGFloat) {
        let mix = { (a: CGFloat, b: CGFloat) in a + (b - a) * p }
        let h = mix(42, 36)
        frame = CGRect(x: x, y: y, width: mix(wide, docked), height: h)
        back.frame = bounds
        icon.bounds = CGRect(x: 0, y: 0, width: 24, height: 24)
        icon.center = CGPoint(x: mix(14, labelled ? 9 : 11.5) + 11.5, y: h / 2)
        let k = mix(1, 0.87)
        icon.transform = CGAffineTransform(scaleX: k, y: k)
        let t = min(1, max(0, (p - 0.06) / 0.6))
        let gone = labelled ? 0 : t * t * (3 - 2 * t)
        let blurred = min(1, gone * 2.2)
        let shrink = CGAffineTransform(scaleX: mix(1, 0.853), y: mix(1, 0.853))
        label.bounds = CGRect(x: 0, y: 0, width: mix(words, labelled ? min(words, 118) : words), height: 22)
        label.center = CGPoint(x: mix(49, labelled ? 36 : 40), y: h / 2)
        label.transform = shrink
        label.alpha = (1 - gone) * (1 - blurred)
        soft.bounds = CGRect(x: 0, y: 0, width: words + Self.halo * 2, height: 22 + Self.halo * 2)
        soft.center = CGPoint(x: label.center.x - Self.halo * shrink.a, y: h / 2)
        soft.transform = shrink
        soft.alpha = (1 - gone) * blurred
        badge.frame = labelled
            ? CGRect(x: label.center.x + label.bounds.width * shrink.a + 7, y: h / 2 - 8, width: badgeWidth, height: 16)
            : CGRect(x: icon.center.x + 5, y: h / 2 - 17, width: badgeWidth, height: 16)
    }
}
