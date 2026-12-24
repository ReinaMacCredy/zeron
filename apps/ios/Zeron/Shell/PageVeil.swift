import UIKit

/// Over the page while a drawer is pulled in: the page's blur, drawn in step with the drawer's own views.
final class PageVeil: UIView {
    override class var layerClass: AnyClass { CAMetalLayer.self }
    private var metal: CAMetalLayer { layer as! CAMetalLayer }

    /// Something new to draw came in.
    var changed: (() -> Void)?
    private weak var page: UIView?
    /// Without it the page is only covered by its background.
    private var blur = UIAccessibility.isReduceTransparencyEnabled ? nil : PageBlur.shared
    private var levels: PageBlur.Levels?
    private var before: PageBlur.Levels?
    private var fresh: CGFloat = 1
    private var turn = 0
    private var drawn: (pull: CGFloat, fresh: CGFloat)?
    private var taken: (size: CGSize, style: UIUserInterfaceStyle)?
    var settled: Bool { fresh >= 1 }

    init(over page: UIView) {
        self.page = page
        super.init(frame: page.bounds)
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
        isUserInteractionEnabled = false
        metal.isOpaque = false
        if let blur {
            metal.device = blur.device
            metal.pixelFormat = .bgra8Unorm
            metal.colorspace = CGColorSpace(name: CGColorSpace.sRGB)
            metal.contentsScale = PageBlur.scale
            // Its frame lands together with the drawer's.
            metal.presentsWithTransaction = true
        }
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: PageVeil, _) in self.takeIfStale() }
        for name in [UIApplication.didBecomeActiveNotification, UIResponder.keyboardDidHideNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(pageMoved(_:)), name: name, object: nil)
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard blur != nil, bounds.width > 0 else { return }
        metal.drawableSize = CGSize(width: (bounds.width * PageBlur.scale).rounded(), height: (bounds.height * PageBlur.scale).rounded())
        takeIfStale()
    }

    @objc private func pageMoved(_ note: Notification) {
        if levels == nil || note.name == UIResponder.keyboardDidHideNotification { take() } else { takeIfStale() }
    }

    private func takeIfStale() {
        // (Later: this runs inside layout too, and a picture of the page lays the page out.)
        DispatchQueue.main.async { [weak self] in
            guard let self, let taken, let page, taken != (page.bounds.size, page.traitCollection.userInterfaceStyle) else { return }
            take(afterUpdates: true)
        }
    }

    /// Takes the page as it looks now. It fades in over the one before.
    func take(afterUpdates: Bool = false) {
        // (In the background the GPU takes no work, and the system turns the style over and back for its own pictures.)
        guard let blur, let page, page.bounds.width > 0, UIApplication.shared.applicationState != .background else { return }
        let size = page.bounds.size
        let format = UIGraphicsImageRendererFormat()
        format.scale = PageBlur.scale
        format.opaque = true
        format.preferredRange = .standard
        let picture = UIGraphicsImageRenderer(size: size, format: format).image { _ in page.drawHierarchy(in: page.bounds, afterScreenUpdates: afterUpdates) }
        guard let image = picture.cgImage else { return }
        taken = (size, page.traitCollection.userInterfaceStyle)
        let parts = Self.parts(of: page)
        let base = Palette.background.resolvedColor(with: page.traitCollection)
        turn += 1
        let turn = turn
        blur.levels(of: PageBlur.Still(page: image, ground: { context in
            UIGraphicsPushContext(context)
            base.setFill()
            context.fill(CGRect(origin: .zero, size: size))
            parts.wallpaper?(context)
            UIGraphicsPopContext()
        }, size: size, glass: parts.glass)) { [weak self] next in
            guard let self, turn == self.turn else { return }
            guard let next else {
                if levels == nil { self.blur = nil }
                return
            }
            before = levels
            levels = next
            fresh = 0
            changed?()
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

    /// `pull` is how far the finger has gone; `dt` the time since the last frame.
    func show(_ pull: CGFloat, right: Bool, after dt: CFTimeInterval) {
        guard let blur else {
            backgroundColor = Palette.background.withAlphaComponent(min(1, pull / DrawerTransition.reach))
            return
        }
        // A first still comes in quicker: until then the page is sharp under the finger.
        fresh = min(1, fresh + dt / (before == nil ? 0.05 : 0.1))
        if fresh >= 1 { before = nil }
        guard levels != nil, drawn?.pull != pull || drawn?.fresh != fresh, metal.drawableSize.width > 0,
              let drawable = metal.nextDrawable(), let buffer = blur.makeBuffer() else { return }
        let look = PageBlur.Look(pull: Float(pull), fresh: Float(fresh), right: right, dark: page?.traitCollection.userInterfaceStyle == .dark)
        blur.draw(look, levels, over: before, into: drawable.texture, with: buffer)
        buffer.commit()
        buffer.waitUntilScheduled()
        drawable.present()
        drawn = (pull, fresh)
    }
}
