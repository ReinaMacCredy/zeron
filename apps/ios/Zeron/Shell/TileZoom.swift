import UIKit

/// How a page opens from its tile: UIKit's zoom, with the page in the tile's colour while it is a card in the air.
/// (In the dark the page is nearly the grid's own black, so its edge would be lost.)
@MainActor
enum TileZoom {
    static func prepare(_ page: UIViewController, from tile: UIView) {
        guard !UIAccessibility.isReduceMotionEnabled else { return page.preferredTransition = .crossDissolve }
        paint(page, Palette.elevated)
        let options = UIViewController.Transition.ZoomOptions()
        options.dimmingColor = Palette.dual(UIColor(white: 0, alpha: 0.175), UIColor(white: 0, alpha: 0.5))
        // Pulled down, the page scrolls or refreshes; only a swipe across carries it.
        options.interactiveDismissShouldBegin = { $0.willBegin && $0.velocity.dx > abs($0.velocity.dy) }
        page.preferredTransition = .zoom(options: options) { [weak tile] _ in tile }
    }

    /// The page takes its own colour as it lands: the zoom has covered nearly all its way by then.
    /// (Animated with the push itself, the page is not on screen yet, and the tile's colour never showed.)
    static func land(_ page: UIViewController) {
        guard !UIAccessibility.isReduceMotionEnabled else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { [weak page] in
            guard let page, page.navigationController?.topViewController === page else { return }
            UIView.animate(withDuration: 0.2, delay: 0, options: .allowUserInteraction) { paint(page, Palette.background) }
        }
    }

    static func lift(_ page: UIViewController, with coordinator: UIViewControllerTransitionCoordinator) {
        guard !UIAccessibility.isReduceMotionEnabled else { return }
        coordinator.animate { _ in
            paint(page, Palette.elevated)
        } completion: { _ in
            paint(page, Palette.background)
        }
    }

    private static func paint(_ page: UIViewController, _ color: UIColor) {
        if let page = page as? SettingsListViewController { page.paint(color) } else { page.view.backgroundColor = color }
    }
}
