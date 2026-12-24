import UIKit

/// How a page opens from its tile: UIKit's zoom, with the page in the tile's colour while it is a card in the air.
/// (In the dark the page is nearly the grid's own black, so its edge would be lost.)
@MainActor
enum TileZoom {
    static func prepare(_ page: UIViewController, from tile: UIView) {
        guard !UIAccessibility.isReduceMotionEnabled else { return page.preferredTransition = .crossDissolve }
        let options = UIViewController.Transition.ZoomOptions()
        options.dimmingColor = Palette.dual(UIColor(white: 0, alpha: 0.175), UIColor(white: 0, alpha: 0.5))
        // Pulled down, the page scrolls or refreshes; only a swipe across carries it.
        options.interactiveDismissShouldBegin = { $0.willBegin && $0.velocity.dx > abs($0.velocity.dy) }
        page.preferredTransition = .zoom(options: options) { [weak tile] _ in tile }
    }

    static func tint(_ page: UIViewController, with coordinator: UIViewControllerTransitionCoordinator, opening: Bool) {
        guard !UIAccessibility.isReduceMotionEnabled, let view = page.viewIfLoaded ?? page.view else { return }
        if opening { view.backgroundColor = Palette.elevated }
        coordinator.animate { _ in
            view.backgroundColor = opening ? Palette.background : Palette.elevated
        } completion: { context in
            view.backgroundColor = opening && context.isCancelled ? Palette.elevated : Palette.background
        }
    }
}
