import UIKit

final class DrawerTransition: NSObject, UIViewControllerTransitioningDelegate {
    enum Side {
        case left, right
    }

    /// The left drawer slides under the finger with the page attached to its edge; the right pane fades in place.
    fileprivate static let curve = UICubicTimingParameters(controlPoint1: CGPoint(x: 0.2, y: 0.85), controlPoint2: CGPoint(x: 0.25, y: 1))
    fileprivate static let slide = 0.32

    private let side: Side
    var interaction: UIPercentDrivenInteractiveTransition?

    init(side: Side = .left) {
        self.side = side
    }

    func settle(finish: Bool) {
        guard let interaction else { return }
        self.interaction = nil
        if side == .left { interaction.timingCurve = Self.curve }
        if finish { interaction.finish() } else { interaction.cancel() }
    }

    func presentationController(forPresented presented: UIViewController, presenting: UIViewController?, source: UIViewController) -> UIPresentationController? {
        let presentation = DrawerPresentation(presentedViewController: presented, presenting: presenting)
        presentation.fades = side == .right
        self.presentation = presentation
        return presentation
    }

    private weak var presentation: DrawerPresentation?
    private var unblur: UIViewPropertyAnimator?

    /// Whether a drag that let go here, moving on this way, takes the left drawer the whole way.
    static func passes(_ moved: CGFloat, _ velocity: CGFloat, width: CGFloat) -> Bool {
        moved > 0.3 * width && velocity > -450 || moved > 14 && velocity > 450
    }

    private var closing: UIViewPropertyAnimator?

    /// Takes hold of the left drawer, also while it is still settling; returns where it stands.
    func grab() -> CGFloat {
        closing?.stopAnimation(true)
        closing = nil
        return presentation?.presentedView?.transform.tx ?? 0
    }

    /// Puts the left drawer's edge `x` points left of where it rests, the page right behind it.
    func slide(to x: CGFloat) {
        guard let presentation, let drawer = presentation.presentedView else { return }
        drawer.transform = CGAffineTransform(translationX: x, y: 0)
        presentation.presentingViewController.view.transform = CGAffineTransform(translationX: drawer.bounds.width + x, y: 0)
    }

    func release(close: Bool) {
        guard let presentation, let drawer = presentation.presentedView else { return }
        let settle = UIViewPropertyAnimator(duration: UIAccessibility.isReduceMotionEnabled ? 0.12 : Self.slide, timingParameters: Self.curve)
        settle.addAnimations { self.slide(to: close ? -drawer.bounds.width : 0) }
        settle.addCompletion { [weak self] _ in
            self?.closing = nil
            if close {
                presentation.presentedViewController.dismiss(animated: false)
            } else {
                presentation.presentingViewController.view.transform = .identity
            }
        }
        closing = settle
        settle.startAnimation()
    }

    /// A close drag follows the finger by hand and dismisses only once it lets go past the line:
    /// a cancelled interactive dismissal leaves every glass view in the window unlit.
    func drag(closing progress: CGFloat) {
        guard let presentation, let drawer = presentation.presentedView else { return }
        let p = min(max(progress, 0), 1)
        let away: CGFloat = side == .left ? 1 : -1
        let reduce = UIAccessibility.isReduceMotionEnabled
        if unblur == nil, !reduce {
            let unblur = UIViewPropertyAnimator(duration: 1, curve: .linear) { presentation.blur.effect = nil }
            unblur.pausesOnCompletion = true
            unblur.pauseAnimation()
            self.unblur = unblur
        }
        unblur?.fractionComplete = p
        drawer.alpha = 1 - p
        presentation.shade.alpha = 1 - min(1, p / (0.28 / 0.36))
        guard !reduce else { return }
        drawer.transform = CGAffineTransform(translationX: -44 * away * p, y: 0)
        presentation.presentingViewController.view.transform = CGAffineTransform(translationX: 36 * away * (1 - p), y: 0)
    }

    func endDrag(close: Bool) {
        guard let presentation, let drawer = presentation.presentedView else { return }
        let unblur = self.unblur
        self.unblur = nil
        let reduce = UIAccessibility.isReduceMotionEnabled
        let page = presentation.presentingViewController.view
        let settle = UIViewPropertyAnimator(duration: reduce ? 0.12 : 0.28, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            drawer.alpha = close ? 0 : 1
            presentation.shade.alpha = close ? 0 : 1
            if !reduce {
                let away: CGFloat = self.side == .left ? 1 : -1
                drawer.transform = close ? CGAffineTransform(translationX: -44 * away, y: 0) : .identity
                page?.transform = close ? .identity : CGAffineTransform(translationX: 36 * away, y: 0)
            }
        }
        if let unblur {
            unblur.isReversed = !close
            unblur.continueAnimation(withTimingParameters: UICubicTimingParameters(controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)), durationFactor: 0.28)
        }
        settle.addCompletion { _ in
            unblur?.stopAnimation(true)
            presentation.blur.effect = close || reduce ? nil : UIBlurEffect(style: .regular)
            if close {
                presentation.presentedViewController.dismiss(animated: false)
            } else {
                page?.transform = .identity
            }
        }
        settle.startAnimation()
    }

    func animationController(forPresented presented: UIViewController, presenting: UIViewController, source: UIViewController) -> UIViewControllerAnimatedTransitioning? {
        DrawerAnimator(presenting: true, side: side)
    }

    func animationController(forDismissed dismissed: UIViewController) -> UIViewControllerAnimatedTransitioning? {
        DrawerAnimator(presenting: false, side: side)
    }

    func interactionControllerForPresentation(using animator: UIViewControllerAnimatedTransitioning) -> UIViewControllerInteractiveTransitioning? {
        interaction
    }

    func interactionControllerForDismissal(using animator: UIViewControllerAnimatedTransitioning) -> UIViewControllerInteractiveTransitioning? {
        interaction
    }
}

private final class DrawerPresentation: UIPresentationController {
    let blur = UIVisualEffectView(effect: nil)
    let shade = UIView()
    var fades = true

    override var shouldRemovePresentersView: Bool { false }

    override func presentationTransitionWillBegin() {
        super.presentationTransitionWillBegin()
        presentedView?.accessibilityViewIsModal = true
        guard fades, let containerView else { return }
        shade.backgroundColor = Palette.background
        shade.alpha = 0
        for v in [blur, shade] {
            v.frame = containerView.bounds
            v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            v.isUserInteractionEnabled = false
        }
        containerView.insertSubview(blur, at: 0)
        containerView.insertSubview(shade, aboveSubview: blur)
    }

    override func presentationTransitionDidEnd(_ completed: Bool) {
        super.presentationTransitionDidEnd(completed)
        presentingViewController.view.transform = .identity
        presentingViewController.view.accessibilityElementsHidden = completed
    }

    override func dismissalTransitionWillBegin() {
        super.dismissalTransitionWillBegin()
        presentingViewController.view.accessibilityElementsHidden = false
    }

    override func dismissalTransitionDidEnd(_ completed: Bool) {
        super.dismissalTransitionDidEnd(completed)
        presentingViewController.view.transform = .identity
        presentingViewController.view.accessibilityElementsHidden = !completed
    }

    override func containerViewWillLayoutSubviews() {
        super.containerViewWillLayoutSubviews()
        let frame = frameOfPresentedViewInContainerView
        presentedView?.bounds.size = frame.size
        presentedView?.center = CGPoint(x: frame.midX, y: frame.midY)
    }
}

private final class DrawerAnimator: NSObject, UIViewControllerAnimatedTransitioning {
    private let presenting: Bool
    private let side: DrawerTransition.Side
    private var animator: UIViewPropertyAnimator?

    init(presenting: Bool, side: DrawerTransition.Side) {
        self.presenting = presenting
        self.side = side
    }

    func transitionDuration(using transitionContext: UIViewControllerContextTransitioning?) -> TimeInterval {
        UIAccessibility.isReduceMotionEnabled ? 0.12 : side == .left ? DrawerTransition.slide : 0.36
    }

    func animateTransition(using transitionContext: UIViewControllerContextTransitioning) {
        interruptibleAnimator(using: transitionContext).startAnimation()
    }

    func interruptibleAnimator(using ctx: UIViewControllerContextTransitioning) -> UIViewImplicitlyAnimating {
        if let animator { return animator }
        let reduce = UIAccessibility.isReduceMotionEnabled
        let duration = transitionDuration(using: ctx)
        let drawerVC = ctx.viewController(forKey: presenting ? .to : .from)
        let drawer = ctx.view(forKey: presenting ? .to : .from)
        let page = ctx.viewController(forKey: presenting ? .from : .to)?.view
        let presentation = drawerVC?.presentationController as? DrawerPresentation
        let away: CGFloat = side == .left ? 1 : -1
        let slides = side == .left
        let width = ctx.containerView.bounds.width
        let slid = CGAffineTransform(translationX: slides ? -width : -44 * away, y: 0)
        let pushed = CGAffineTransform(translationX: slides ? width : 36 * away, y: 0)
        let opening = presenting
        if opening, let drawer, let drawerVC {
            drawer.transform = .identity
            drawer.frame = ctx.finalFrame(for: drawerVC)
            ctx.containerView.addSubview(drawer)
            drawer.alpha = slides && !reduce ? 1 : 0
            drawer.transform = reduce ? .identity : slid
        } else if !reduce {
            page?.transform = pushed
        }
        let curve = slides ? DrawerTransition.curve : UICubicTimingParameters(controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1))
        let animator = UIViewPropertyAnimator(duration: duration, timingParameters: curve)
        animator.addAnimations {
            if !slides || reduce { drawer?.alpha = opening ? 1 : 0 }
            if !reduce {
                drawer?.transform = opening ? .identity : slid
                page?.transform = opening ? pushed : .identity
            }
            guard !slides else { return }
            presentation?.blur.effect = opening && !reduce ? UIBlurEffect(style: .regular) : nil
            UIView.animateKeyframes(withDuration: duration, delay: 0) {
                UIView.addKeyframe(withRelativeStartTime: 0, relativeDuration: reduce ? 1 : 0.28 / 0.36) {
                    presentation?.shade.alpha = opening ? 1 : 0
                }
            }
        }
        animator.addCompletion { _ in
            let done = !ctx.transitionWasCancelled
            if !opening, done { drawer?.removeFromSuperview() }
            ctx.completeTransition(done)
            if !opening, !done { drawer.map(Self.relight) }
        }
        self.animator = animator
        return animator
    }

    /// Glass that faded with the drawer stays gone after a cancelled close until its effect is set anew.
    private static func relight(_ drawer: UIView) {
        var lit: [(UIVisualEffectView, UIVisualEffect)] = []
        func collect(_ view: UIView) {
            if let glass = view as? UIVisualEffectView, let effect = glass.effect { lit.append((glass, effect)) }
            view.subviews.forEach(collect)
        }
        collect(drawer)
        lit.forEach { $0.0.effect = nil }
        DispatchQueue.main.async { lit.forEach { $0.0.effect = $0.1 } }
    }

    func animationEnded(_ transitionCompleted: Bool) {
        animator = nil
    }
}
