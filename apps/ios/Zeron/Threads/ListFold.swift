import UIKit

/// A fold in a list, moved as one piece: the rows below slide as far as the visible run opens or closes,
/// and the run is cut at that same edge. The collection view's own update starts rows from their place in
/// the whole run, so a long group flies past in one frame and leaves a hole behind it.
final class ListFold {
    typealias Source = UICollectionViewDiffableDataSource<String, SessionListController.Item>

    private struct Row {
        let item: SessionListController.Item
        let frame: CGRect
        let still: UIView?
    }

    private static let key = "fold"

    private let list: UICollectionView
    private let source: Source
    private let head: SessionListController.Item
    private let headFoot: CGFloat
    private let rows: [Row]
    private let old: Set<SessionListController.Item>
    private let oldEnd: CGFloat
    private var stills: [UIView] = []
    private var cells: [UICollectionViewCell] = []

    /// Reads the list before the change; nil when the row that folds is not on screen.
    init?(_ list: UICollectionView, _ source: Source, head: SessionListController.Item) {
        guard let path = source.indexPath(for: head), let cell = list.cellForItem(at: path) else { return nil }
        self.list = list
        self.source = source
        self.head = head
        let top = list.contentOffset.y
        headFoot = cell.frame.maxY - top
        rows = list.indexPathsForVisibleItems.filter { $0 > path }.sorted().compactMap { path in
            guard let item = source.itemIdentifier(for: path), let cell = list.cellForItem(at: path) else { return nil }
            return Row(item: item, frame: cell.frame.offsetBy(dx: 0, dy: -top), still: cell.snapshotView(afterScreenUpdates: false))
        }
        old = Set(source.snapshot().itemIdentifiers)
        oldEnd = list.contentSize.height - top
    }

    /// Moves everything from where it was to where the list now has it.
    func play() {
        let snapshot = source.snapshot()
        let now = Set(snapshot.itemIdentifiers)
        guard let path = source.indexPath(for: head), let frame = list.layoutAttributesForItem(at: path)?.frame else { return }
        let top = list.contentOffset.y
        let floor = list.bounds.height
        let foot = frame.maxY - top
        let below = snapshot.itemIdentifiers.drop { $0 != head }.dropFirst().first { old.contains($0) }
        let newEdge = below.flatMap { source.indexPath(for: $0) }.flatMap { list.layoutAttributesForItem(at: $0) }.map { $0.frame.minY - top } ?? list.contentSize.height - top
        let oldEdge = rows.first { now.contains($0.item) }?.frame.minY ?? oldEnd
        let from = max(0, min(floor, oldEdge) - headFoot)
        let to = max(0, min(floor, newEdge) - foot)
        let lift = headFoot - foot
        let shift = lift + from - to

        CATransaction.begin()
        CATransaction.setCompletionBlock { self.finish() }
        var shown = Set<SessionListController.Item>()
        for at in list.indexPathsForVisibleItems {
            guard let item = source.itemIdentifier(for: at), let cell = list.cellForItem(at: at) else { continue }
            shown.insert(item)
            cells.append(cell)
            guard at > path else {
                slide(cell.layer, lift)
                continue
            }
            guard !old.contains(item), cell.frame.minY - top < foot + to else {
                slide(cell.layer, shift)
                continue
            }
            slide(cell.layer, lift)
            let cut = CALayer()
            cut.backgroundColor = UIColor.black.cgColor
            cut.anchorPoint = .zero
            cut.position = CGPoint(x: 0, y: frame.maxY - cell.frame.minY)
            cut.bounds = CGRect(x: 0, y: 0, width: cell.bounds.width, height: to)
            cell.layer.mask = cut
            stretch(cut, from - to)
        }

        let run = UIView(frame: CGRect(x: 0, y: frame.maxY, width: list.bounds.width, height: 0))
        run.clipsToBounds = true
        for row in rows where !shown.contains(row.item) {
            guard let still = row.still else { continue }
            if now.contains(row.item) {
                still.frame = row.frame.offsetBy(dx: 0, dy: top - shift)
                slide(still.layer, shift)
                add(still)
            } else {
                still.frame = row.frame.offsetBy(dx: 0, dy: -headFoot)
                run.addSubview(still)
            }
        }
        if !run.subviews.isEmpty {
            run.layer.anchorPoint = CGPoint(x: 0.5, y: 0)
            run.layer.position = CGPoint(x: list.bounds.width / 2, y: frame.maxY)
            run.layer.bounds.size.height = to
            slide(run.layer, lift)
            stretch(run.layer, from - to)
            add(run)
        }
        CATransaction.commit()
    }

    func finish() {
        for view in stills { view.removeFromSuperview() }
        for cell in cells {
            cell.layer.removeAnimation(forKey: Self.key)
            cell.layer.mask = nil
        }
        stills = []
        cells = []
    }

    private func add(_ view: UIView) {
        view.isUserInteractionEnabled = false
        list.insertSubview(view, at: 0)
        stills.append(view)
    }

    private func slide(_ layer: CALayer, _ from: CGFloat) { move(layer, "transform.translation.y", from) }

    private func stretch(_ layer: CALayer, _ from: CGFloat) { move(layer, "bounds.size.height", from) }

    /// Additive over the layer's own place, so a layout pass on the way changes nothing.
    private func move(_ layer: CALayer, _ path: String, _ from: CGFloat) {
        guard abs(from) > 0.01 else { return }
        let motion = CASpringAnimation(perceptualDuration: 0.28, bounce: 0)
        motion.keyPath = path
        motion.isAdditive = true
        motion.fromValue = from
        motion.toValue = 0
        motion.duration = motion.settlingDuration
        motion.preferredFrameRateRange = CAFrameRateRange(minimum: 80, maximum: 120, preferred: 120)
        layer.add(motion, forKey: path == "transform.translation.y" ? Self.key : "stretch")
    }
}
