import UIKit

final class DrawerTransition: NSObject, UIViewControllerTransitioningDelegate {
    enum Side {
        case left, right
    }

    private let side: Side
    var interaction: UIPercentDrivenInteractiveTransition?

    init(side: Side = .left) {
        self.side = side
    }

    func settle(finish: Bool) {
        guard let interaction else { return }
        self.interaction = nil
        if finish { interaction.finish() } else { interaction.cancel() }
    }

    func presentationController(forPresented presented: UIViewController, presenting: UIViewController?, source: UIViewController) -> UIPresentationController? {
        let presentation = DrawerPresentation(presentedViewController: presented, presenting: presenting)
        self.presentation = presentation
        return presentation
    }

    private weak var presentation: DrawerPresentation?
    private var unblur: UIViewPropertyAnimator?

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

    override var shouldRemovePresentersView: Bool { false }

    override func presentationTransitionWillBegin() {
        super.presentationTransitionWillBegin()
        guard let containerView else { return }
        shade.backgroundColor = Palette.background
        shade.alpha = 0
        for v in [blur, shade] {
            v.frame = containerView.bounds
            v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            v.isUserInteractionEnabled = false
        }
        containerView.insertSubview(blur, at: 0)
        containerView.insertSubview(shade, aboveSubview: blur)
        presentedView?.accessibilityViewIsModal = true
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
        presentedView?.frame = frameOfPresentedViewInContainerView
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
        UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.36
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
        let slid = CGAffineTransform(translationX: -44 * away, y: 0)
        let pushed = CGAffineTransform(translationX: 36 * away, y: 0)
        let opening = presenting
        if opening, let drawer, let drawerVC {
            drawer.frame = ctx.finalFrame(for: drawerVC)
            ctx.containerView.addSubview(drawer)
            drawer.alpha = 0
            drawer.transform = reduce ? .identity : slid
        } else if !reduce {
            page?.transform = pushed
        }
        let animator = UIViewPropertyAnimator(duration: duration, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            drawer?.alpha = opening ? 1 : 0
            if !reduce {
                drawer?.transform = opening ? .identity : slid
                page?.transform = opening ? pushed : .identity
            }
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
