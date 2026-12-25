import UIKit

/// A change of a list's rows, played over the list as it already is: cells slide from where they were, and
/// rows that are gone are drawn by stills.
class ListMotion<Section: Hashable, Item: Hashable> {
    typealias Source = UICollectionViewDiffableDataSource<Section, Item>

    struct Row {
        let item: Item
        let frame: CGRect
        let still: UIView?
    }

    private static var key: String { "fold" }

    let list: UICollectionView
    let source: Source
    private var stills: [UIView] = []
    private var cells: [UICollectionViewCell] = []

    init(_ list: UICollectionView, _ source: Source) {
        self.list = list
        self.source = source
    }

    /// Sets the views into motion.
    func play() {}

    func finish() {
        for view in stills { view.removeFromSuperview() }
        for cell in cells {
            cell.layer.removeAnimation(forKey: Self.key)
            cell.layer.removeAnimation(forKey: "fade")
            cell.layer.mask = nil
        }
        stills = []
        cells = []
    }

    func add(_ view: UIView) {
        view.isUserInteractionEnabled = false
        list.insertSubview(view, at: 0)
        stills.append(view)
    }

    func hold(_ cell: UICollectionViewCell) { cells.append(cell) }

    func slide(_ layer: CALayer, _ from: CGFloat) { move(layer, "transform.translation.y", from) }

    func stretch(_ layer: CALayer, _ from: CGFloat) { move(layer, "bounds.size.height", from) }

    /// Additive over the layer's own place, so a layout pass on the way changes nothing.
    func move(_ layer: CALayer, _ path: String, _ from: CGFloat) {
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

    /// From `opacity` to the layer's own.
    func fade(_ layer: CALayer, from opacity: Float, over duration: CFTimeInterval, after delay: CFTimeInterval = 0) {
        let motion = CABasicAnimation(keyPath: "opacity")
        motion.fromValue = opacity
        motion.toValue = layer.opacity
        motion.duration = duration
        motion.beginTime = layer.convertTime(CACurrentMediaTime(), from: nil) + delay
        motion.fillMode = .backwards
        layer.add(motion, forKey: "fade")
    }
}

/// A fold in a list, moved as one piece: the rows below slide as far as the visible run opens or closes,
/// and the run is cut at that same edge. The collection view's own update starts rows from their place in
/// the whole run, so a long group flies past in one frame and leaves a hole behind it.
final class ListFold<Section: Hashable, Item: Hashable>: ListMotion<Section, Item> {
    private let head: Item
    private let headFoot: CGFloat
    private let rows: [Row]
    private let old: Set<Item>
    private let oldEnd: CGFloat

    /// Reads the list before the change; nil when the row that folds is not on screen.
    init?(_ list: UICollectionView, _ source: Source, head: Item) {
        guard let path = source.indexPath(for: head), let cell = list.cellForItem(at: path) else { return nil }
        self.head = head
        let top = list.contentOffset.y
        headFoot = cell.frame.maxY - top
        rows = list.indexPathsForVisibleItems.filter { $0 > path }.sorted().compactMap { path in
            guard let item = source.itemIdentifier(for: path), let cell = list.cellForItem(at: path) else { return nil }
            return Row(item: item, frame: cell.frame.offsetBy(dx: 0, dy: -top), still: cell.snapshotView(afterScreenUpdates: false))
        }
        old = Set(source.snapshot().itemIdentifiers)
        oldEnd = list.contentSize.height - top
        super.init(list, source)
    }

    /// Moves everything from where it was to where the list now has it.
    override func play() {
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
        var shown = Set<Item>()
        for at in list.indexPathsForVisibleItems {
            guard let item = source.itemIdentifier(for: at), let cell = list.cellForItem(at: at) else { continue }
            shown.insert(item)
            hold(cell)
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
}

/// Rows that leave their place, come to one or make room. A row that moves past others fades out where it was
/// and in where it goes: the collection view's own move flies it there over the rows between, from a place it
/// has to guess when the way leads off the screen.
final class ListMove<Section: Hashable, Item: Hashable>: ListMotion<Section, Item> {
    private let rows: [Row]
    private let left: Set<Item>
    private let came: Set<Item>

    /// Reads the list before the change; nil when no row changes place.
    init?(_ list: UICollectionView, _ source: Source, to next: [Item]) {
        let old = source.snapshot().itemIdentifiers
        guard old != next else { return nil }
        var left = Set<Item>()
        var came = Set<Item>()
        for change in next.difference(from: old) {
            switch change {
            case let .remove(_, item, _): left.insert(item)
            case let .insert(_, item, _): came.insert(item)
            }
        }
        self.left = left
        self.came = came
        let top = list.contentOffset.y
        let cells = list.indexPathsForVisibleItems.sorted().compactMap { path -> (item: Item, cell: UICollectionViewCell)? in
            guard let item = source.itemIdentifier(for: path), let cell = list.cellForItem(at: path) else { return nil }
            return (item, cell)
        }
        let same = zip(old, next).prefix { $0 == $1 }.count
        if let last = cells.last?.item, old.prefix(same).contains(last) {
            // It all happens below: nothing on the screen moves.
            rows = []
        } else {
            // A still takes longer than all the rest: only for a row that goes, or that the others can push off the screen.
            let reach = (cells.map(\.cell.frame.height).max() ?? 0) * CGFloat(max(left.count, came.count))
            rows = cells.map { item, cell in
                let goes = left.contains(item) || cell.frame.maxY - top <= reach || cell.frame.minY - top >= list.bounds.height - reach
                let shown = cell.layer.presentation()?.frame ?? cell.frame
                return Row(item: item, frame: shown.offsetBy(dx: 0, dy: -top), still: goes ? cell.snapshotView(afterScreenUpdates: false) : nil)
            }
        }
        super.init(list, source)
    }

    override func play() {
        let top = list.contentOffset.y
        let shown = list.indexPathsForVisibleItems.sorted().compactMap { path -> (item: Item, cell: UICollectionViewCell)? in
            guard let item = source.itemIdentifier(for: path), let cell = list.cellForItem(at: path) else { return nil }
            return (item, cell)
        }
        let kept = Dictionary(uniqueKeysWithValues: rows.filter { !left.contains($0.item) }.map { ($0.item, $0.frame) })
        let now = Dictionary(uniqueKeysWithValues: shown.map { ($0.item, $0.cell.frame.offsetBy(dx: 0, dy: -top)) })
        func way(_ item: Item) -> CGFloat? {
            guard let from = kept[item], let to = now[item] else { return nil }
            return from.minY - to.minY
        }

        CATransaction.begin()
        CATransaction.setCompletionBlock { self.finish() }
        // A row that was off the screen, or is new here, comes the way of the one above it.
        var lift = shown.lazy.compactMap { way($0.item) }.first ?? 0
        for (item, cell) in shown {
            lift = way(item) ?? lift
            hold(cell)
            slide(cell.layer, lift)
            if came.contains(item) { fade(cell.layer, from: 0, over: 0.2, after: 0.08) }
        }
        lift = 0
        var gone: [Row] = []
        for row in rows {
            if left.contains(row.item) {
                gone.append(row)
                continue
            }
            close(gone, lift, top)
            gone = []
            lift = way(row.item) ?? lift
            guard now[row.item] == nil, let still = row.still else { continue }
            still.frame = row.frame.offsetBy(dx: 0, dy: top - lift)
            slide(still.layer, lift)
            add(still)
        }
        close(gone, lift, top)
        CATransaction.commit()
    }

    /// Rows that left together: they fade, cut at the edge the rows below come up with.
    private func close(_ run: [Row], _ lift: CGFloat, _ top: CGFloat) {
        guard let first = run.first, let last = run.last else { return }
        let hole = UIView(frame: CGRect(x: 0, y: 0, width: list.bounds.width, height: 0))
        hole.clipsToBounds = true
        for row in run {
            guard let still = row.still else { continue }
            still.frame = row.frame.offsetBy(dx: 0, dy: -first.frame.minY)
            still.alpha = 0
            fade(still.layer, from: 1, over: 0.18)
            hole.addSubview(still)
        }
        hole.layer.anchorPoint = CGPoint(x: 0.5, y: 0)
        hole.layer.position = CGPoint(x: list.bounds.width / 2, y: top + first.frame.minY - lift)
        slide(hole.layer, lift)
        stretch(hole.layer, last.frame.maxY - first.frame.minY)
        add(hole)
    }
}