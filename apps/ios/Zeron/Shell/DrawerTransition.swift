import UIKit

/// What a drawer is made of.
protocol DrawerContent: UIViewController {
    /// Slides in with the finger.
    var carried: [UIView] { get }
    /// The glass over it, which keeps its place and only fades.
    var fixed: [UIView] { get }
}

/// Opens and closes the sidebar from the left and the pane from the right. One value drives all of it, how far the
/// finger has gone: the page keeps its place and blurs from the edge that was pulled, and the drawer slides in over it.
/// A spring takes the value on once the finger lets go, and from the start when a button opens or closes it.
final class DrawerTransition: NSObject, UIViewControllerTransitioningDelegate {
    enum Side {
        case left, right
    }

    /// The finger's way from closed to open.
    static let reach: CGFloat = 174
    /// The drawer comes in once the finger is past the first and goes once it is back under the second.
    private static let comes: CGFloat = 78, goes: CGFloat = 71

    private let side: Side
    private weak var presentation: DrawerPresentation?
    private var pull: CGFloat = 0
    private var speed: CGFloat = 0
    private var goal: CGFloat = 0
    private var held = false
    /// UIKit waits for the end of a dismissal, so no drag may take it over.
    private var leaving = false
    private var grabbed: CGFloat = 0
    private var arrived: (() -> Void)?
    private var shown = false
    private var since: CFTimeInterval = 1
    private var list = Fade(), glass = Fade()
    private var link: CADisplayLink?
    private var last: CFTimeInterval = 0

    private struct Fade {
        var now: CGFloat = 0
        var from: CGFloat = 0
    }

    init(side: Side = .left) {
        self.side = side
    }

    private var way: CGFloat { side == .left ? 1 : -1 }

    /// On its way in or out, where a drag may catch it whichever way it goes.
    var moving: Bool { link != nil && !leaving && pull < Self.reach }

    /// Presents the drawer closed and springs it open; a pan can take it over at once with `follow`.
    func open(_ drawer: UIViewController, over page: UIViewController, then done: (() -> Void)? = nil) {
        pull = 0
        speed = 0
        leaving = false
        shown = false
        since = 1
        list = Fade()
        glass = Fade()
        page.present(drawer, animated: false)
        guard let presentation else { return }
        place(after: 0)
        presentation.veil.changed = { [weak self] in self?.run() }
        presentation.veil.take()
        settle(open: true) {
            UIAccessibility.post(notification: .screenChanged, argument: drawer.view)
            done?()
        }
    }

    /// Follows a pan that opens or closes the drawer, also one that catches it on its way.
    func follow(_ pan: UIPanGestureRecognizer) {
        switch pan.state {
        case .began:
            guard !leaving else { return }
            if pull >= Self.reach { presentation?.veil.take() }
            held = true
            speed = 0
            grabbed = pull
            pan.setTranslation(.zero, in: nil)
            run()
        case .changed:
            guard held else { return }
            let to = grabbed + pan.translation(in: nil).x * way
            let past = to - Self.reach
            pull = past > 0 ? Self.reach + (1 - 1 / (past * 0.55 / 120 + 1)) * 120 : max(0, to)
        case .ended, .cancelled, .failed:
            guard held else { return }
            let v = pan.state == .ended ? pan.velocity(in: nil).x * way : 0
            speed = min(1400, max(-1400, v)) * 0.7
            settle(open: pull + v * 0.16 > Self.reach / 2)
        default:
            break
        }
    }

    private func settle(open: Bool, then done: (() -> Void)? = nil) {
        held = false
        goal = open ? Self.reach : 0
        if !open { presentation?.presentedView?.endEditing(true) }
        arrived = done ?? (open ? nil : { [weak self] in self?.leave() })
        run()
    }

    private func leave() {
        guard let drawer = presentation?.presentedViewController else { return }
        // An alert that came meanwhile stands on the drawer, so the drawer stays with it.
        if drawer.presentedViewController == nil { drawer.dismiss(animated: false) } else { settle(open: true) }
    }

    private func run() {
        guard link == nil else { return }
        let link = CADisplayLink(target: LinkTarget(self), selector: #selector(LinkTarget.tick(_:)))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
        last = CACurrentMediaTime()
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    private func stop() {
        link?.invalidate()
        link = nil
    }

    fileprivate func tick(_ link: CADisplayLink) {
        guard let presentation else { return stop() }
        let now = link.targetTimestamp
        let dt = min(0.032, max(0, now - last))
        last = now
        if !held { spring(dt) }
        fade(dt)
        place(after: dt)
        guard !held, pull == goal, list.now == (shown ? 1 : 0), glass.now == (shown ? 1 : 0), presentation.veil.settled else { return }
        stop()
        let done = arrived
        arrived = nil
        done?()
    }

    private func spring(_ dt: CFTimeInterval) {
        guard !UIAccessibility.isReduceMotionEnabled else { return pull = goal }
        let omega = 2 * CGFloat.pi / 0.38, h = dt / 6
        for _ in 0..<6 {
            speed += (-omega * omega * (pull - goal) - 2 * 0.86 * omega * speed) * h
            pull += speed * h
        }
        if goal == 0 ? pull < 0.3 : abs(pull - goal) < 0.1 && abs(speed) < 4 {
            pull = goal
            speed = 0
        }
    }

    private func fade(_ dt: CFTimeInterval) {
        if shown ? pull < Self.goes : pull >= Self.comes {
            shown.toggle()
            since = 0
            list.from = list.now
            glass.from = glass.now
        }
        since += dt
        let reduce = UIAccessibility.isReduceMotionEnabled
        let part = { (length: CFTimeInterval) in min(1, self.since / (reduce ? 0.12 : length)) }
        let soft = { (t: CGFloat) in t * t * (3 - 2 * t) }
        list.now = shown ? list.from + (1 - list.from) * soft(part(0.25)) : list.from * (1 - part(0.14))
        glass.now = shown ? glass.from + (1 - glass.from) * soft(part(0.25)) : glass.from * (1 - soft(part(0.2)))
    }

    private func place(after dt: CFTimeInterval) {
        guard let presentation else { return }
        let nav = presentation.presentedViewController as? UINavigationController
        let content = nav?.viewControllers.first as? DrawerContent
        // A page pushed over the drawer's own moves as one.
        let own = content != nil && nav?.topViewController === content
        let reduce = UIAccessibility.isReduceMotionEnabled
        let slid = reduce ? .identity : CGAffineTransform(translationX: (pull - Self.reach) * way, y: 0)
        for view in content?.carried ?? [] {
            view.transform = own ? slid : .identity
            view.alpha = own ? list.now : 1
        }
        for view in content?.fixed ?? [] {
            view.alpha = own ? glass.now : 1
            // The second tap of a double tap on the button that opened it would land here.
            view.isUserInteractionEnabled = !own || glass.now == 1
        }
        presentation.presentedView?.transform = own ? .identity : slid
        presentation.presentedView?.alpha = own ? 1 : list.now
        if reduce { presentation.veil.alpha = list.now }
        presentation.veil.show(reduce ? Self.reach : pull, right: side == .right, after: dt)
    }

    func presentationController(forPresented presented: UIViewController, presenting: UIViewController?, source: UIViewController) -> UIPresentationController? {
        let presentation = DrawerPresentation(presentedViewController: presented, presenting: presenting)
        self.presentation = presentation
        return presentation
    }

    func animationController(forDismissed dismissed: UIViewController) -> UIViewControllerAnimatedTransitioning? { self }

    private final class LinkTarget: NSObject {
        weak var transition: DrawerTransition?

        init(_ transition: DrawerTransition) { self.transition = transition }

        @objc func tick(_ link: CADisplayLink) {
            guard let transition else { return link.invalidate() }
            transition.tick(link)
        }
    }
}

/// Only the way out: `open` presents without animation, so the drawer takes touches while it still moves.
extension DrawerTransition: UIViewControllerAnimatedTransitioning {
    func transitionDuration(using ctx: UIViewControllerContextTransitioning?) -> TimeInterval {
        UIAccessibility.isReduceMotionEnabled ? 0.12 : 0.33
    }

    func animateTransition(using ctx: UIViewControllerContextTransitioning) {
        leaving = true
        settle(open: false) { [weak self] in
            self?.leaving = false
            ctx.view(forKey: .from)?.removeFromSuperview()
            ctx.completeTransition(true)
        }
        // The page may have changed under the drawer, or be about to: whoever closes it often opens a chat first.
        DispatchQueue.main.async { [weak self] in self?.presentation?.veil.take(afterUpdates: true) }
    }
}

private final class DrawerPresentation: UIPresentationController {
    private(set) lazy var veil = PageVeil(over: presentingViewController.view)

    override var shouldRemovePresentersView: Bool { false }

    override func presentationTransitionWillBegin() {
        super.presentationTransitionWillBegin()
        presentedView?.accessibilityViewIsModal = true
        guard let containerView else { return }
        veil.frame = containerView.bounds
        containerView.insertSubview(veil, at: 0)
    }

    override func presentationTransitionDidEnd(_ completed: Bool) {
        super.presentationTransitionDidEnd(completed)
        presentingViewController.view.accessibilityElementsHidden = completed
    }

    override func dismissalTransitionWillBegin() {
        super.dismissalTransitionWillBegin()
        presentingViewController.view.accessibilityElementsHidden = false
    }

    override func dismissalTransitionDidEnd(_ completed: Bool) {
        super.dismissalTransitionDidEnd(completed)
        presentingViewController.view.accessibilityElementsHidden = !completed
    }

    override func containerViewWillLayoutSubviews() {
        super.containerViewWillLayoutSubviews()
        let frame = frameOfPresentedViewInContainerView
        presentedView?.bounds.size = frame.size
        presentedView?.center = CGPoint(x: frame.midX, y: frame.midY)
    }
}
