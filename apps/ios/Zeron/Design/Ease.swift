import UIKit

enum Ease {
    static let out = UICubicTimingParameters(controlPoint1: CGPoint(x: 0.2, y: 0.85), controlPoint2: CGPoint(x: 0.25, y: 1))
    static let pop = UICubicTimingParameters(controlPoint1: CGPoint(x: 0.3, y: 1.4), controlPoint2: CGPoint(x: 0.5, y: 1))
    static let soft = UICubicTimingParameters(controlPoint1: CGPoint(x: 0.25, y: 0.1), controlPoint2: CGPoint(x: 0.25, y: 1))
    static let reduced: TimeInterval = 0.12

    static func run(_ duration: TimeInterval, _ curve: UICubicTimingParameters = out, after delay: TimeInterval = 0, _ animations: @escaping () -> Void, completion: (() -> Void)? = nil) {
        let animator = UIViewPropertyAnimator(duration: duration, timingParameters: curve)
        animator.addAnimations(animations)
        if let completion { animator.addCompletion { _ in completion() } }
        if delay > 0 { animator.startAnimation(afterDelay: delay) } else { animator.startAnimation() }
    }
}
