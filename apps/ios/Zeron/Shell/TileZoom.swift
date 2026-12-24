import UIKit

/// How a page opens from its tile: UIKit's zoom, with the page in the tile's colour while it is a card in the air.
/// (In the dark the page is nearly the grid's own black, so its edge would be lost.)
@MainActor
enum TileZoom {
    /// The page's own colour, over the tile's that UIKit takes from the page as the flight starts and holds until it
    /// ends, long after the page looks landed.
    private final class Ground: CALayer {}

    static func prepare(_ page: UIViewController, from tile: UIView) {
        guard !UIAccessibility.isReduceMotionEnabled else { return page.preferredTransition = .crossDissolve }
        let options = UIViewController.Transition.ZoomOptions()
        options.dimmingColor = Palette.dual(UIColor(white: 0, alpha: 0.175), UIColor(white: 0, alpha: 0.5))
        // Pulled down, the page scrolls or refreshes; only a swipe across carries it.
        options.interactiveDismissShouldBegin = { $0.willBegin && $0.velocity.dx > abs($0.velocity.dy) }
        page.preferredTransition = .zoom(options: options) { [weak tile] _ in tile }
        page.view.backgroundColor = Palette.elevated
        (page as? SettingsListViewController)?.aloft = true
    }

    /// Once the page is pushed. The zoom has covered nearly all its way by the time its own colour comes in.
    static func land(_ page: UIViewController) {
        guard !UIAccessibility.isReduceMotionEnabled else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { [weak page] in
            guard let page, page.navigationController?.topViewController === page else { return }
            let ground = Ground()
            ground.frame = page.view.bounds
            ground.backgroundColor = Palette.background.resolvedColor(with: page.view.traitCollection).cgColor
            // (A layer, not a view: the title bar looks for the page's list in its first view.)
            page.view.layer.insertSublayer(ground, at: 0)
            page.view.backgroundColor = Palette.background
            CATransaction.begin()
            CATransaction.setCompletionBlock {
                guard ground.superlayer != nil else { return }
                (page as? SettingsListViewController)?.aloft = false
            }
            let rise = CABasicAnimation(keyPath: "opacity")
            rise.fromValue = 0
            rise.duration = 0.2
            ground.add(rise, forKey: "rise")
            CATransaction.commit()
            // By then the flight is over, and the page's own colour shows by itself.
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { ground.removeFromSuperlayer() }
        }
    }

    static func lift(_ page: UIViewController, with coordinator: UIViewControllerTransitionCoordinator) {
        guard !UIAccessibility.isReduceMotionEnabled else { return }
        let list = page as? SettingsListViewController
        // (In step with the page they would turn slower than it, and stand out as bands.)
        UIView.performWithoutAnimation { list?.aloft = true }
        page.view.layer.sublayers?.first { $0 is Ground }?.removeFromSuperlayer()
        coordinator.animate { _ in
            page.view.backgroundColor = Palette.elevated
        } completion: { _ in
            page.view.backgroundColor = Palette.background
            list?.aloft = false
        }
    }
}
