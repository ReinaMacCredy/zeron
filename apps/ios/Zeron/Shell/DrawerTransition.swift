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
        DrawerPresentation(presentedViewController: presented, presenting: presenting)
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
        }
        self.animator = animator
        return animator
    }

    func animationEnded(_ transitionCompleted: Bool) {
        animator = nil
    }
}
