import UIKit

/// Over the page while a drawer is pulled in: the system blurs the live page, more towards the edge that was pulled,
/// and the page's own background comes up over its words and glass. Nothing is copied from the page, so a pull starts at once.
final class PageVeil: UIView {
    /// Something new to show came in.
    var changed: (() -> Void)?
    private weak var page: UIView?
    private let far = Blur(), near = Blur()
    private let nearMask = Fade()
    private let cover = UIView()
    private let words = CALayer(), wordsMask = CAGradientLayer()
    private let glass = CALayer(), glassMask = CALayer(), shade = CAGradientLayer()
    private var rects: [CGRect] = []
    private var right: Bool?
    private var turn = 0
    private let plain = UIAccessibility.isReduceTransparencyEnabled
    private static let work = DispatchQueue(label: "sh.zeron.veil-ground", qos: .userInteractive)
    private static let stops: [CGFloat] = (0...8).map { CGFloat($0) / 8 }

    init(over page: UIView) {
        self.page = page
        super.init(frame: page.bounds)
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
        isUserInteractionEnabled = false
        guard !plain else { return }
        for view in [far, near, cover] as [UIView] {
            view.frame = bounds
            view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            addSubview(view)
        }
        nearMask.frame = bounds
        nearMask.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        near.mask = nearMask
        words.mask = wordsMask
        glass.mask = glassMask
        for part in [words, glass, shade] { cover.layer.addSublayer(part) }
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: PageVeil, _) in
            self.right = nil
            self.far.renew()
            self.near.renew()
            self.take()
        }
        // (The composer stands lower then.)
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardWent), name: UIResponder.keyboardDidHideNotification, object: nil)
    }

    required init?(coder: NSCoder) { fatalError() }

    @objc private func keyboardWent() { take() }

    override func layoutSubviews() {
        super.layoutSubviews()
        for part in [words, wordsMask, glass, glassMask, shade] { part.frame = bounds }
    }

    /// The page's glass and its background, as they are now.
    func take() {
        guard !plain, let page, page.bounds.width > 0 else { return }
        let size = page.bounds.size
        let parts = Self.parts(of: page)
        rects = parts.glass
        let base = Palette.background.resolvedColor(with: page.traitCollection)
        turn += 1
        let turn = turn
        Self.work.async {
            // Whole pixels: a page that ends inside one (393 pt is 589.5) leaves half of it black, a dark line down the edge.
            let pixels = CGSize(width: (size.width * 1.5).rounded(.up), height: (size.height * 1.5).rounded(.up))
            let format = UIGraphicsImageRendererFormat()
            format.scale = 1
            format.opaque = true
            format.preferredRange = .standard
            let ground = UIGraphicsImageRenderer(size: pixels, format: format).image { context in
                base.setFill()
                context.fill(CGRect(origin: .zero, size: pixels))
                context.cgContext.scaleBy(x: pixels.width / size.width, y: pixels.height / size.height)
                parts.wallpaper?(context.cgContext)
            }.cgImage
            DispatchQueue.main.async { [weak self] in
                guard let self, turn == self.turn else { return }
                CATransaction.begin()
                CATransaction.setDisableActions(true)
                self.words.contents = ground
                self.glass.contents = ground
                CATransaction.commit()
                self.changed?()
            }
        }
    }

    /// The glass that stands over the page, and its wallpaper.
    private static func parts(of page: UIView) -> (glass: [CGRect], wallpaper: ((CGContext) -> Void)?) {
        var glass: [CGRect] = []
        var wallpaper: ((CGContext) -> Void)?
        func walk(_ view: UIView) {
            guard !view.isHidden, view.alpha > 0.01 else { return }
            if let found = view as? WallpaperView {
                wallpaper = found.still(in: page)
            } else if view is UINavigationBar || view is ComposerBar || view is ShellBar || view is UIControl || (view as? UIVisualEffectView)?.effect is UIGlassEffect {
                glass.append(view.convert(view.bounds, to: page).insetBy(dx: -6, dy: -6))
            } else if !(view is UIScrollView) {
                view.subviews.forEach(walk)
            }
        }
        walk(page)
        return (glass, wallpaper)
    }

    /// `pull` is how far the finger has gone.
    func show(_ pull: CGFloat, right: Bool) {
        guard !plain else {
            backgroundColor = Palette.background.withAlphaComponent(min(1, pull / DrawerTransition.reach))
            return
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        if self.right != right {
            self.right = right
            nearMask.set([1, 0.86, 0.5, 0.14, 0], right: right)
            let dark = page?.traitCollection.userInterfaceStyle == .dark
            let ink = { (a: CGFloat) in (dark ? UIColor(red: 8 / 255, green: 8 / 255, blue: 10 / 255, alpha: a) : UIColor(white: 0, alpha: a)).cgColor }
            aim(shade, right: right)
            shade.colors = dark ? [ink(0.5), ink(0.24), ink(0.16)] : [ink(0.12), ink(0), ink(0)]
            shade.locations = dark ? [0, 0.7, 1] : [0, 0.62, 1]
        }
        let edge = 0.258 * pull
        far.sigma = edge * 0.35
        near.sigma = edge * 0.94
        let kept = { (x: CGFloat, by: CGFloat) in exp(-pow(edge * (1 - 0.65 * x) / by, 2)) }
        aim(wordsMask, right: right)
        wordsMask.colors = Self.stops.map { UIColor(white: 0, alpha: 1 - kept($0, 14)).cgColor }
        while (glassMask.sublayers?.count ?? 0) < rects.count { glassMask.addSublayer(CAGradientLayer()) }
        for (i, part) in (glassMask.sublayers ?? []).enumerated() {
            guard let part = part as? CAGradientLayer else { continue }
            part.isHidden = i >= rects.count
            guard i < rects.count else { continue }
            let rect = rects[i], w = max(1, bounds.width)
            part.frame = rect
            part.startPoint = CGPoint(x: 0, y: 0.5)
            part.endPoint = CGPoint(x: 1, y: 0.5)
            part.colors = [rect.minX, rect.midX, rect.maxX].map { at in
                let x = right ? 1 - at / w : at / w
                return UIColor(white: 0, alpha: 1 - kept(x, 6) / max(0.0001, kept(x, 14))).cgColor
            }
        }
        shade.opacity = Float(min(1, max(0, pull / DrawerTransition.reach)))
    }

    /// Nothing moves any more.
    func rest() {
        far.rest()
        near.rest()
    }

    private func aim(_ layer: CAGradientLayer, right: Bool) {
        layer.startPoint = CGPoint(x: right ? 1 : 0, y: 0.5)
        layer.endPoint = CGPoint(x: right ? 0 : 1, y: 0.5)
    }

    private final class Fade: UIView {
        override class var layerClass: AnyClass { CAGradientLayer.self }

        func set(_ alphas: [CGFloat], right: Bool) {
            let fade = self.layer as! CAGradientLayer
            fade.startPoint = CGPoint(x: right ? 1 : 0, y: 0.5)
            fade.endPoint = CGPoint(x: right ? 0 : 1, y: 0.5)
            fade.colors = alphas.map { UIColor(white: 0, alpha: $0).cgColor }
        }
    }

    /// A system blur held part of the way in.
    private final class Blur: UIVisualEffectView {
        /// What the whole effect blurs by.
        private static let full: CGFloat = 30
        private var hold: UIViewPropertyAnimator?
        var sigma: CGFloat = 0 { didSet { if sigma != oldValue { apply() } } }

        init() {
            super.init(effect: nil)
            isUserInteractionEnabled = false
            NotificationCenter.default.addObserver(self, selector: #selector(letGo), name: UIApplication.didEnterBackgroundNotification, object: nil)
            NotificationCenter.default.addObserver(self, selector: #selector(renew), name: UIApplication.willEnterForegroundNotification, object: nil)
        }

        required init?(coder: NSCoder) { fatalError() }

        deinit { MainActor.assumeIsolated { hold?.stopAnimation(true) } }

        /// (iOS runs a held animation to its end when the app leaves the screen.)
        @objc private func letGo() {
            hold?.stopAnimation(true)
            hold = nil
        }

        /// The system sets the effect anew when the app comes back or the look changes.
        @objc func renew() {
            let rested = hold == nil
            apply()
            if rested { rest() }
        }

        /// Keeps the blur as it stands, with no animation left running.
        func rest() {
            hold?.stopAnimation(false)
            hold?.finishAnimation(at: .current)
            hold = nil
        }

        private func apply() {
            guard sigma > 0.05 else {
                letGo()
                effect = nil
                return
            }
            if hold == nil {
                effect = nil
                // Where layer actions are off, the effect would jump to its end instead of being held.
                CATransaction.begin()
                CATransaction.setDisableActions(false)
                let next = UIViewPropertyAnimator(duration: 1, curve: .linear) { self.effect = UIBlurEffect(style: .regular) }
                next.pausesOnCompletion = true
                next.pauseAnimation()
                CATransaction.commit()
                hold = next
                // Only the blur is wanted: the effect's own tint would light the page up.
                for view in subviews where String(describing: type(of: view)).hasSuffix("EffectSubview") { view.isHidden = true }
            }
            hold?.fractionComplete = min(0.999, sigma / Self.full)
        }
    }
}
