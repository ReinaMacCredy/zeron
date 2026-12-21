import UIKit

/// Whether a sideways drag may open or close a side pane from where it began.
enum PaneSwipe {
    enum Direction {
        case left, right
    }

    static func mayBegin(_ pan: UIPanGestureRecognizer, in view: UIView, toward direction: Direction, blocked: (UIView) -> Bool = { _ in false }) -> Bool {
        let v = pan.velocity(in: view)
        let along = direction == .right ? v.x : -v.x
        guard along > 0, along > abs(v.y) * 1.5 else { return false }
        var hit = view.hitTest(pan.location(in: view), with: nil)
        while let current = hit, current !== view {
            if current is UISlider || current is StopSlider || current is VisualView || current is HtmlPageView || blocked(current) { return false }
            if let scroll = current as? UIScrollView, scroll.contentSize.width > scroll.bounds.width + 1 {
                let inset = scroll.adjustedContentInset
                let room = direction == .right
                    ? scroll.contentOffset.x + inset.left
                    : scroll.contentSize.width + inset.right - scroll.bounds.width - scroll.contentOffset.x
                if room > 0.5 { return false }
            }
            hit = current.superview
        }
        return true
    }
}
