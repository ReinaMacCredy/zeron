import UIKit

class ComposerCard: UIViewController, UIPopoverPresentationControllerDelegate {
    var onClose: (() -> Void)?
    var returnFocus: (() -> Void)?
    private var width: CGFloat = 360
    private var room: CGFloat = .greatestFiniteMagnitude
    private(set) var isSheet = false

    init() {
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .popover
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    var fittingHeight: CGFloat { 0 }

    /// A card with a height here is a bottom sheet on iPhone; the others are popovers there too.
    var sheetHeight: CGFloat? { nil }

    var contentWidth: CGFloat { width }

    func fit() {
        guard isViewLoaded, !isSheet else { return }
        let size = CGSize(width: width, height: min(room, ceil(fittingHeight)))
        if preferredContentSize != size { preferredContentSize = size }
    }

    func present(from anchor: UIView, width: CGFloat) {
        guard var host = anchor.findViewController(), let window = anchor.window else { return }
        while let next = host.presentedViewController, !next.isBeingDismissed { host = next }
        if let sheetHeight, host.traitCollection.horizontalSizeClass == .compact || host.traitCollection.verticalSizeClass == .compact {
            return presentSheet(on: host, height: sheetHeight)
        }
        self.width = width
        room = max(160, anchor.convert(anchor.bounds, to: window).minY - window.safeAreaInsets.top - 24)
        loadViewIfNeeded()
        fit()
        if let popover = popoverPresentationController {
            popover.sourceView = anchor
            popover.sourceRect = anchor.bounds
            popover.permittedArrowDirections = .down
            popover.delegate = self
        }
        host.present(self, animated: false)
    }

    private func presentSheet(on host: UIViewController, height: CGFloat) {
        isSheet = true
        modalPresentationStyle = .pageSheet
        if let sheet = sheetPresentationController {
            sheet.detents = [.custom { min($0.maximumDetentValue, height) }]
            sheet.preferredCornerRadius = 46
        }
        host.present(self, animated: !UIAccessibility.isReduceMotionEnabled)
    }

    func adaptivePresentationStyle(for controller: UIPresentationController, traitCollection: UITraitCollection) -> UIModalPresentationStyle {
        .none
    }

    override func viewIsAppearing(_ animated: Bool) {
        super.viewIsAppearing(animated)
        guard isBeingPresented, !isSheet || UIAccessibility.isReduceMotionEnabled else { return }
        let box: UIView = presentationController?.presentedView ?? view
        if UIAccessibility.isReduceMotionEnabled {
            box.alpha = 0
            UIView.animate(withDuration: 0.12, delay: 0, options: [.allowUserInteraction]) { box.alpha = 1 }
            return
        }
        box.alpha = 0
        box.transform = CGAffineTransform(translationX: 0, y: 10).scaledBy(x: 0.94, y: 0.94)
        UIViewPropertyAnimator(duration: 0.34, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            box.transform = .identity
        }.startAnimation()
        UIView.animate(withDuration: 0.2, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) { box.alpha = 1 }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if isBeingDismissed || presentingViewController == nil { onClose?() }
    }

    func close(then next: (() -> Void)? = nil) {
        guard isSheet, UIAccessibility.isReduceMotionEnabled, let box = presentationController?.presentedView else {
            return dismiss(animated: true, completion: next)
        }
        UIView.animate(withDuration: 0.12) { box.alpha = 0 } completion: { _ in
            self.dismiss(animated: false, completion: next)
        }
    }

    static func pill(_ title: String, tint: UIColor, fill: UIColor) -> UIButton.Configuration {
        var c = UIButton.Configuration.filled()
        c.title = title
        c.baseForegroundColor = tint
        c.baseBackgroundColor = fill
        c.cornerStyle = .capsule
        c.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 13, bottom: 0, trailing: 13)
        c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attrs in
            var a = attrs
            a.font = Fonts.ui(.sansSemibold, 13)
            return a
        }
        return c
    }
}

final class StopSlider: UIControl {
    var rail = Palette.chip { didSet { track.backgroundColor = rail } }
    var onChange: ((Int) -> Void)?
    var onCommit: ((Int) -> Void)?
    var names: [String] = []
    private(set) var count = 0
    private(set) var current: Int?
    private var captions: [UILabel] = []
    private var moved = false
    private var dots: [UIView] = []
    private let track = UIView()
    private let fill = UIView()
    private let thumb = UIView()
    private static let height: CGFloat = 36

    override init(frame: CGRect) {
        super.init(frame: frame)
        track.backgroundColor = Palette.chip
        track.layer.cornerRadius = Self.height / 2
        track.isUserInteractionEnabled = false
        fill.backgroundColor = Palette.accent
        fill.layer.cornerRadius = Self.height / 2
        fill.isUserInteractionEnabled = false
        thumb.backgroundColor = .white
        thumb.layer.cornerRadius = 19
        thumb.layer.shadowColor = UIColor.black.cgColor
        thumb.layer.shadowOpacity = 0.2
        thumb.layer.shadowRadius = 5
        thumb.layer.shadowOffset = CGSize(width: 0, height: 2)
        thumb.isUserInteractionEnabled = false
        addSubview(track)
        track.addSubview(fill)
        addSubview(thumb)
        isAccessibilityElement = true
        accessibilityTraits = .adjustable
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override var intrinsicContentSize: CGSize {
        CGSize(width: UIView.noIntrinsicMetric, height: Self.height + (captions.isEmpty ? 0 : 19))
    }

    func configure(count: Int, current: Int?, captions: [String]? = nil) {
        if count != self.count || (captions?.count ?? 0) != self.captions.count {
            self.count = count
            dots.forEach { $0.removeFromSuperview() }
            dots = (0..<count).map { _ in
                let dot = UIView()
                dot.layer.cornerRadius = 2.5
                dot.isUserInteractionEnabled = false
                track.addSubview(dot)
                return dot
            }
            bringSubviewToFront(thumb)
            self.captions.forEach { $0.removeFromSuperview() }
            self.captions = (captions ?? []).map { _ in
                let label = UILabel()
                label.textAlignment = .center
                label.isUserInteractionEnabled = false
                addSubview(label)
                return label
            }
            invalidateIntrinsicContentSize()
        }
        for (label, text) in zip(self.captions, captions ?? []) { label.text = text }
        guard !isTracking else { return }
        set(current, animated: window != nil)
    }

    private func set(_ index: Int?, animated: Bool) {
        current = index
        accessibilityValue = index.flatMap { names.indices.contains($0) ? names[$0] : nil }
        guard animated, !UIAccessibility.isReduceMotionEnabled else {
            setNeedsLayout()
            return layoutIfNeeded()
        }
        UIViewPropertyAnimator(duration: 0.34, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) {
            self.setNeedsLayout()
            self.layoutIfNeeded()
        }.startAnimation()
    }

    private var stop: CGFloat { count > 0 ? min(52, bounds.width / CGFloat(count)) : 52 }

    private func center(_ i: Int) -> CGFloat {
        guard count > 1 else { return stop / 2 }
        return stop / 2 + CGFloat(i) / CGFloat(count - 1) * (bounds.width - stop)
    }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.insetBy(dx: 0, dy: -4).contains(point)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let h = Self.height
        track.frame = CGRect(x: 0, y: 0, width: bounds.width, height: h)
        for (i, dot) in dots.enumerated() {
            dot.frame = CGRect(x: center(i) - 2.5, y: h / 2 - 2.5, width: 5, height: 5)
            let on = current.map { i <= $0 } ?? false
            dot.backgroundColor = on ? UIColor.white.withAlphaComponent(0.7) : Palette.tertiary.withAlphaComponent(0.6)
        }
        let x = center(current ?? 0)
        thumb.frame = CGRect(x: x - stop / 2, y: -1, width: stop, height: h + 2)
        thumb.layer.cornerRadius = min(19, stop / 2)
        fill.frame = CGRect(x: 0, y: 0, width: x + stop / 2, height: h)
        thumb.alpha = current == nil ? 0 : 1
        fill.alpha = current == nil ? 0 : 1
        for (i, label) in captions.enumerated() {
            let me = i == current
            label.font = me ? Fonts.ui(.sansSemibold, 11) : Fonts.ui(.sans, 11)
            label.textColor = me ? Palette.text : Palette.tertiary
            label.frame = CGRect(x: center(i) - 30, y: h + 5, width: 60, height: 14)
        }
    }

    private func index(at x: CGFloat) -> Int {
        guard count > 1, bounds.width > stop else { return 0 }
        let f = (x - stop / 2) / (bounds.width - stop)
        return min(count - 1, max(0, Int((f * CGFloat(count - 1)).rounded())))
    }

    private func track(_ touch: UITouch) {
        let i = index(at: touch.location(in: self).x)
        guard i != current else { return }
        moved = true
        UISelectionFeedbackGenerator().selectionChanged()
        set(i, animated: true)
        onChange?(i)
    }

    override func beginTracking(_ touch: UITouch, with event: UIEvent?) -> Bool {
        guard count > 0 else { return false }
        moved = false
        track(touch)
        return true
    }

    override func continueTracking(_ touch: UITouch, with event: UIEvent?) -> Bool {
        track(touch)
        return true
    }

    override func endTracking(_ touch: UITouch?, with event: UIEvent?) {
        super.endTracking(touch, with: event)
        if moved, let current { onCommit?(current) }
    }

    override func accessibilityIncrement() { step(1) }
    override func accessibilityDecrement() { step(-1) }

    private func step(_ delta: Int) {
        guard count > 0 else { return }
        let i = min(count - 1, max(0, (current ?? -1) + delta))
        guard i != current else { return }
        set(i, animated: false)
        onChange?(i)
        onCommit?(i)
    }
}
