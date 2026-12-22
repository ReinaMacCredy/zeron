import UIKit

struct RowAction {
    let title: String
    let symbol: String
    let color: UIColor
    let run: () -> Void
}

/// The buttons a drawer row uncovers as it slides right.
final class RowActionsView: UIView {
    static let size = CGSize(width: 62, height: 40)
    private static let left: CGFloat = 14
    private static let step: CGFloat = 69

    private let buttons: [UIButton]
    /// Where the row stops once open, and how far past that a release runs the first button.
    let rest: CGFloat
    var arms: CGFloat { rest + 60 }

    init(_ actions: [RowAction], done: @escaping () -> Void) {
        rest = Self.step * CGFloat(actions.count) + 1
        buttons = actions.map { action in
            let button = UIButton(type: .custom, primaryAction: UIAction { _ in
                done()
                action.run()
            })
            button.setImage(UIImage(systemName: action.symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 17, weight: .semibold)), for: .normal)
            button.tintColor = .white
            button.backgroundColor = action.color
            button.layer.cornerRadius = Self.size.height / 2
            button.accessibilityLabel = action.title
            button.accessibilityIdentifier = "row-\(action.title.lowercased())"
            return button
        }
        super.init(frame: .zero)
        buttons.forEach(addSubview)
        show(0, armed: false)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        for (i, button) in buttons.enumerated() {
            button.bounds.size.height = Self.size.height
            button.center.y = bounds.midY
            button.layer.anchorPoint.x = i == 0 ? 0 : 0.5
            button.center.x = Self.left + Self.step * CGFloat(i) + (i == 0 ? 0 : Self.size.width / 2)
        }
    }

    func show(_ x: CGFloat, armed: Bool) {
        for (i, button) in buttons.enumerated() {
            let p = min(1, max(0, (x - Self.left - Self.step * CGFloat(i) - 10) / 46))
            button.alpha = armed && i > 0 ? 0 : p
            button.transform = CGAffineTransform(scaleX: 0.4 + 0.6 * p, y: 0.4 + 0.6 * p)
            button.bounds.size.width = armed && i == 0 ? max(Self.size.width, x - 2 * Self.left) : Self.size.width
        }
    }

    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        return hit === self ? nil : hit
    }
}

/// One drawer row at a time slides right over its actions. The row that is open stays open until
/// something else is touched.
final class RowSwipe {
    private weak var cell: SessionCell?
    private var actions: [RowAction] = []
    private var from: CGFloat = 0
    private var armed = false
    private let tick = UIImpactFeedbackGenerator(style: .medium)
    var openChanged: ((Bool) -> Void)?

    var isOpen: Bool { cell?.slid ?? 0 > 0 }

    func holds(_ cell: UICollectionViewCell?) -> Bool { cell != nil && isOpen && self.cell === cell }

    func begin(_ next: SessionCell, _ actions: [RowAction]) {
        if next !== cell || !isOpen {
            close()
            cell = next
            self.actions = actions
            next.offer(RowActionsView(actions) { [weak self] in self?.close() })
        }
        from = next.slid
        armed = false
        tick.prepare()
    }

    func drag(_ dx: CGFloat) {
        guard let cell, let view = cell.rowActions else { return }
        let raw = max(0, from + dx)
        let arm = raw > view.arms
        if arm != armed {
            armed = arm
            tick.impactOccurred()
        }
        let x = raw > view.rest ? view.rest + (raw - view.rest) * 0.75 : raw
        cell.slide(to: x, armed: arm, animated: false)
    }

    func end(_ dx: CGFloat, velocity: CGFloat) {
        guard let cell, let view = cell.rowActions else { return }
        if armed, let first = actions.first {
            close()
            first.run()
            return
        }
        let x = from + dx
        guard x > view.rest * 0.44 && velocity > -300 || velocity > 500 else { return close() }
        cell.slide(to: view.rest, armed: false, animated: true)
        openChanged?(true)
    }

    func close(animated: Bool = true) {
        cell?.slide(to: 0, armed: false, animated: animated)
        cell = nil
        actions = []
        openChanged?(false)
    }
}
