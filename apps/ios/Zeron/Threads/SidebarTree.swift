import UIKit

/// Where a row stands in the drawer's groups.
struct TreePlace: Hashable {
    struct Group: Hashable {
        let key: String
        var count = 0
        var open = true
        var needs = 0
        var working = 0
        var done = 0
    }

    var depth = 0
    /// One line, under the session that opened it.
    var slim = false
    /// The parent's trunk, where this row hangs off one.
    var trunk: CGFloat?
    var last = false
    /// Trunks further out that run on past this row.
    var through: [CGFloat] = []
    var group: Group?
    /// Also listed under Needs you.
    var repeated = false

    var left: CGFloat { 20 + 33 * CGFloat(min(depth, 3)) }
    var ownTrunk: CGFloat { left + (slim ? 8 : 10) - 1 / 3 }
}

struct SettledFold: Hashable {
    let key: String
    var count: Int
    var open: Bool
    var place: TreePlace
}

struct SidebarTree {
    enum Line {
        case row(SessionRowVM)
        case settled(SettledFold)
    }

    private static let prefix = "opened:"

    private let nested: [String: [SessionRowVM]]
    private let members: [String: [SessionRowVM]]
    private let nests: Bool
    /// Groups drawn under the session that opened them, by group id.
    private(set) var hosted = Set<String>()
    var asking = Set<String>()
    var folded: (String) -> Bool = { _ in false }
    var closedLeads = Set<String>()
    var openSettled = Set<String>()
    var shows: (SessionRowVM) -> Bool = { _ in true }

    /// Activity lists every chat on its own, as before: nothing hangs under a loose row there.
    init(_ page: AppModel.FrontPage, nests: Bool = true) {
        self.nests = nests
        nested = page.nested
        members = page.sectionSessions
        var home: [String: String] = [:]
        for (section, rows) in members { for row in rows { home[row.id] = section } }
        let loose = Set((page.sessions + page.groups.flatMap(\.sessions)).map(\.id))
        var leadOf: [String: String] = [:]
        for (lead, rows) in nested { for row in rows { leadOf[row.id] = lead } }

        func rooted(_ id: String, _ seen: Set<String> = []) -> Bool {
            guard !seen.contains(id) else { return false }
            if loose.contains(id) { return true }
            let seen = seen.union([id])
            if let lead = leadOf[id] { return rooted(lead, seen) }
            guard let section = home[id] else { return false }
            guard let lead = Self.lead(section), lead != id, home[lead] != section else { return true }
            return rooted(lead, seen)
        }

        for folder in page.folders where nests {
            guard let lead = Self.lead(folder.id), folder.symbol != "pin" || home[lead] == folder.id else { continue }
            if home[lead] == folder.id || rooted(lead) { hosted.insert(folder.id) }
        }
    }

    static func lead(_ section: String) -> String? {
        section.hasPrefix(prefix) ? String(section.dropFirst(prefix.count)) : nil
    }

    /// The group `id` opened, where it has one.
    func section(of id: String) -> String? {
        hosted.contains(Self.prefix + id) ? Self.prefix + id : nil
    }

    /// The section's own session heads it, so it draws no header.
    func headed(_ section: String) -> Bool {
        guard hosted.contains(section), let lead = Self.lead(section) else { return false }
        return members[section]?.contains { $0.id == lead } == true
    }

    /// The group stands under a session listed elsewhere.
    func elsewhere(_ section: String) -> Bool { hosted.contains(section) && !headed(section) }

    static func solo(_ row: SessionRowVM) -> SessionRowVM {
        var row = row
        row.tree = TreePlace()
        return row
    }

    func loose(_ rows: [SessionRowVM]) -> [Line] {
        rows.flatMap { row -> [Line] in
            if !nests { return [.row(Self.solo(row))] }
            return asking.contains(row.id) && kids(row.id).isEmpty ? [] : lines(row, TreePlace())
        }
    }

    func headed(_ section: String, _ rows: [SessionRowVM]) -> [Line] {
        rows.first { $0.id == Self.lead(section) }.map { lines($0, TreePlace()) } ?? []
    }

    func grouped(_ section: String, _ rows: [SessionRowVM]) -> [Line] {
        hang(rows, key: section, from: TreePlace(), slim: false)
    }

    /// A header's group, its members' own sessions heard too.
    func group(_ section: String, _ rows: [SessionRowVM]) -> TreePlace.Group {
        var g = summary(section, rows + rows.flatMap { kids($0.id) }, open: !folded(section))
        g.count = rows.count
        return g
    }

    private func summary(_ key: String, _ rows: [SessionRowVM], open: Bool) -> TreePlace.Group {
        var g = TreePlace.Group(key: key, count: rows.count, open: open)
        for row in rows {
            switch row.status {
            case .awaiting: g.needs += 1
            case .working: g.working += 1
            case .completed where row.unseen: g.done += 1
            default: break
            }
        }
        return g
    }

    private func kids(_ id: String) -> [SessionRowVM] {
        ((nested[id] ?? []) + (section(of: id).flatMap { members[$0] } ?? [])).filter { $0.id != id && shows($0) }
    }

    private func lines(_ row: SessionRowVM, _ place: TreePlace) -> [Line] {
        var row = row
        var place = place
        place.repeated = asking.contains(row.id)
        let kids = kids(row.id)
        if !kids.isEmpty {
            let key = section(of: row.id) ?? row.id
            let open = key == row.id ? !closedLeads.contains(key) : !folded(key)
            place.group = summary(key, kids, open: open)
            if row.status == .working { place.group?.working += 1 }
        }
        row.tree = place
        guard let group = place.group, group.open else { return [.row(row)] }
        return [.row(row)] + hang(kids, key: group.key, from: place, slim: true)
    }

    private func hang(_ rows: [SessionRowVM], key: String, from parent: TreePlace, slim: Bool) -> [Line] {
        let live = rows.filter { !$0.settled }
        let settled = rows.filter(\.settled)
        let open = openSettled.contains(key)
        var place = TreePlace(depth: parent.depth + 1, slim: slim, trunk: parent.ownTrunk)
        place.through = parent.through + (parent.last ? [] : [parent.trunk].compactMap { $0 })
        var out: [Line] = []
        for (i, row) in live.enumerated() {
            place.last = settled.isEmpty && i == live.count - 1
            out += lines(row, place)
        }
        guard !settled.isEmpty else { return out }
        place.last = !open
        out.append(.settled(SettledFold(key: key, count: settled.count, open: open, place: place)))
        guard open else { return out }
        for (i, row) in settled.enumerated() {
            place.last = i == settled.count - 1
            out += lines(row, place)
        }
        return out
    }
}

/// Folds rows into the edge they hang from, so a trunk stays whole and nothing shows through what moves up.
final class FoldingListLayout: UICollectionViewCompositionalLayout {
    var folding = false
    private var gone = Set<IndexPath>()
    private var new = Set<IndexPath>()

    override func prepare(forCollectionViewUpdates updates: [UICollectionViewUpdateItem]) {
        super.prepare(forCollectionViewUpdates: updates)
        finish()
        guard folding, !UIAccessibility.isReduceMotionEnabled else { return }
        gone = Set(updates.filter { $0.updateAction == .delete }.compactMap(\.indexPathBeforeUpdate))
        new = Set(updates.filter { $0.updateAction == .insert }.compactMap(\.indexPathAfterUpdate))
    }

    /// The rows sized after the update still start from the fold, so it lasts as long as the motion.
    func finish() {
        gone = []
        new = []
    }

    override func initialLayoutAttributesForAppearingItem(at path: IndexPath) -> UICollectionViewLayoutAttributes? {
        guard new.contains(path) else { return super.initialLayoutAttributesForAppearingItem(at: path) }
        // A cell sized on its way in keeps its own frame and takes only the transform from here.
        guard let next = layoutAttributesForItem(at: path)?.copy() as? UICollectionViewLayoutAttributes, let head = layoutAttributesForItem(at: head(path, new)) else { return nil }
        next.transform = CGAffineTransform(translationX: 0, y: head.frame.minY - next.center.y).scaledBy(x: 1, y: 0.001)
        next.alpha = 0
        return next
    }

    override func finalLayoutAttributesForDisappearingItem(at path: IndexPath) -> UICollectionViewLayoutAttributes? {
        let own = super.finalLayoutAttributesForDisappearingItem(at: path)
        guard gone.contains(path) else { return own }
        return folded(own, into: super.finalLayoutAttributesForDisappearingItem(at: head(path, gone)))
    }

    private func head(_ path: IndexPath, _ run: Set<IndexPath>) -> IndexPath {
        var first = path
        while first.item > 0, run.contains(IndexPath(item: first.item - 1, section: first.section)) { first.item -= 1 }
        return first
    }

    private func folded(_ own: UICollectionViewLayoutAttributes?, into head: UICollectionViewLayoutAttributes?) -> UICollectionViewLayoutAttributes? {
        guard let next = own?.copy() as? UICollectionViewLayoutAttributes, let head else { return own }
        next.frame = CGRect(x: next.frame.minX, y: head.frame.minY, width: next.frame.width, height: 0)
        next.alpha = 0
        return next
    }
}

/// A group's 1 pt trunk and the rounded branch into each row, one segment per cell.
final class TreeLineView: UIView {
    private static let bend: CGFloat = 9
    private static let reach: CGFloat = 19

    private let branch = CAShapeLayer()
    private let tail = CALayer()
    private let stem = CALayer()
    private var through: [CALayer] = []
    private var place: TreePlace?
    private var mid: CGFloat = 0
    private var stemTop: CGFloat = 0

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        branch.fillColor = nil
        branch.lineWidth = 1
        for line in [tail, stem] { line.anchorPoint = CGPoint(x: 0.5, y: 0) }
        for line in [branch, tail, stem] { layer.addSublayer(line) }
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (self: TreeLineView, _) in self.tint() }
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ place: TreePlace?, mid: CGFloat, stemTop: CGFloat, animated: Bool) {
        let old = self.place
        self.place = place
        self.mid = mid
        self.stemTop = stemTop
        isHidden = place == nil
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let need = place?.through.count ?? 0
        while through.count > need { through.removeLast().removeFromSuperlayer() }
        while through.count < need {
            let line = CALayer()
            layer.addSublayer(line)
            through.append(line)
        }
        CATransaction.commit()
        tint()
        setNeedsLayout()
        let move = animated && !UIAccessibility.isReduceMotionEnabled && old != nil
        stretch(tail, place?.trunk != nil && place?.last == false, over: move && old?.trunk != nil ? 0.28 : 0)
        stretch(stem, place?.group?.open == true, over: move ? 0.22 : 0)
    }

    private func stretch(_ line: CALayer, _ on: Bool, over duration: TimeInterval) {
        let to: CGFloat = on ? 1 : 0
        guard line.transform.m22 != to else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        if duration > 0 {
            let grow = CABasicAnimation(keyPath: "transform.scale.y")
            grow.fromValue = line.presentation()?.transform.m22 ?? line.transform.m22
            grow.toValue = to
            grow.duration = duration
            grow.timingFunction = CAMediaTimingFunction(controlPoints: 0.2, 0.8, 0.2, 1)
            line.add(grow, forKey: "grow")
        }
        line.transform = CATransform3DMakeScale(1, to, 1)
        CATransaction.commit()
    }

    private func tint() {
        let color = Palette.text.withAlphaComponent(0.2).resolvedColor(with: traitCollection).cgColor
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        branch.strokeColor = color
        for line in [tail, stem] + through { line.backgroundColor = color }
        CATransaction.commit()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard let place else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let h = bounds.height
        branch.isHidden = place.trunk == nil
        tail.isHidden = place.trunk == nil
        if let x = place.trunk {
            let path = CGMutablePath()
            path.move(to: CGPoint(x: x + 0.5, y: 0))
            path.addLine(to: CGPoint(x: x + 0.5, y: mid - Self.bend))
            path.addArc(tangent1End: CGPoint(x: x + 0.5, y: mid - 0.5), tangent2End: CGPoint(x: x + Self.reach, y: mid - 0.5), radius: Self.bend - 0.5)
            path.addLine(to: CGPoint(x: x + Self.reach, y: mid - 0.5))
            branch.path = path
            tail.position = CGPoint(x: x + 0.5, y: mid - Self.bend)
            tail.bounds = CGRect(x: 0, y: 0, width: 1, height: max(0, h - mid + Self.bend))
        }
        stem.position = CGPoint(x: place.ownTrunk + 0.5, y: stemTop)
        stem.bounds = CGRect(x: 0, y: 0, width: 1, height: max(0, h - stemTop))
        for (line, x) in zip(through, place.through) { line.frame = CGRect(x: x, y: 0, width: 1, height: h) }
        CATransaction.commit()
    }
}

/// A group's size, folding it on a tap.
final class CountChip: UIControl {
    private let label = UILabel()
    private let chevron = UIImageView()
    private var open: Bool?

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = Palette.text.withAlphaComponent(0.13)
        layer.cornerRadius = 10
        layer.cornerCurve = .continuous
        label.textColor = Palette.secondary
        chevron.tintColor = Palette.secondary
        chevron.contentMode = .center
        chevron.image = UIImage(systemName: "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 8.5, weight: .bold))
        addSubview(label)
        addSubview(chevron)
        isAccessibilityElement = true
        accessibilityTraits = .button
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(_ count: Int, open: Bool, animated: Bool) {
        label.text = "\(count)"
        label.font = Fonts.ui(.sansSemibold, TypeScale.size(12))
        turn(chevron, open: open, animated: animated && self.open != nil && self.open != open)
        self.open = open
        invalidateIntrinsicContentSize()
        setNeedsLayout()
    }

    override var intrinsicContentSize: CGSize {
        CGSize(width: 7 + ceil(label.intrinsicContentSize.width) + 3 + 11 + 7, height: (22 * TypeScale.factor).rounded())
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let w = ceil(label.intrinsicContentSize.width)
        label.frame = CGRect(x: 7, y: 0, width: w, height: bounds.height)
        chevron.bounds = CGRect(x: 0, y: 0, width: 11, height: 11)
        chevron.center = CGPoint(x: 7 + w + 3 + 5.5, y: bounds.midY)
    }

    override var isHighlighted: Bool { didSet { alpha = isHighlighted ? 0.6 : 1 } }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bounds.inset(by: UIEdgeInsets(top: -12, left: -16, bottom: -10, right: -14)).contains(point)
    }
}

/// Turns a right chevron down where its rows show.
func turn(_ chevron: UIView, open: Bool, animated: Bool) {
    let to = open ? CGAffineTransform(rotationAngle: .pi / 2) : .identity
    guard animated, chevron.window != nil, !UIAccessibility.isReduceMotionEnabled else {
        chevron.transform = to
        return
    }
    UIViewPropertyAnimator(duration: 0.24, controlPoint1: CGPoint(x: 0.2, y: 0.8), controlPoint2: CGPoint(x: 0.2, y: 1)) { chevron.transform = to }.startAnimation()
}

enum GroupIcon {
    static let list = UIGraphicsImageRenderer(size: CGSize(width: 15, height: 15)).image { context in
        context.cgContext.scaleBy(x: 15 / 24, y: 15 / 24)
        let p = UIBezierPath()
        for (x, y) in [(13.0, 12.0), (8, 6), (13, 18)] {
            p.move(to: CGPoint(x: x, y: y))
            p.addLine(to: CGPoint(x: 21, y: y))
        }
        for (top, foot) in [(6.0, 12.0), (10, 18)] {
            p.move(to: CGPoint(x: 3, y: top))
            p.addLine(to: CGPoint(x: 3, y: foot - 2))
            p.addArc(withCenter: CGPoint(x: 5, y: foot - 2), radius: 2, startAngle: .pi, endAngle: .pi / 2, clockwise: false)
            p.addLine(to: CGPoint(x: 8, y: foot))
        }
        p.lineWidth = 1.9
        p.lineCapStyle = .round
        p.lineJoinStyle = .round
        p.stroke()
    }.withRenderingMode(.alwaysTemplate)
}

/// The header of a group the person made.
final class GroupHeadCell: UICollectionViewListCell {
    static var height: CGFloat { (38 * TypeScale.factor).rounded() }

    private let tree = TreeLineView()
    private let tile = UIImageView()
    private let title = FadingLabel()
    private let word = UILabel()
    private let glyph = StatusGlyph()
    private let chip = CountChip()
    private var key: String?

    override init(frame: CGRect) {
        super.init(frame: frame)
        tile.backgroundColor = Palette.text.withAlphaComponent(0.13)
        tile.tintColor = Palette.secondary
        tile.contentMode = .center
        tile.layer.cornerRadius = 8
        tile.layer.cornerCurve = .continuous
        title.textColor = Palette.text
        chip.isUserInteractionEnabled = false
        chip.isAccessibilityElement = false
        for v in [tree, tile, title, word, glyph, chip] as [UIView] { contentView.addSubview(v) }
        accessibilityTraits = .button
    }

    required init?(coder: NSCoder) { fatalError() }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = Self.height
        return attrs
    }

    override func updateConfiguration(using state: UICellConfigurationState) {
        backgroundConfiguration = SessionCell.background(state, current: false)
    }

    func configure(id: String, title name: String, pinned: Bool, group: TreePlace.Group) {
        let animated = key == id && window != nil
        key = id
        title.text = name
        title.font = Fonts.ui(.sansSemibold, TypeScale.size(16.5))
        tile.image = pinned ? UIImage(systemName: "pin", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11.5, weight: .semibold)) : GroupIcon.list
        let note = group.open ? nil : SessionCell.summary(group)
        SessionCell.show(note, in: word, glyph)
        chip.show(group.count, open: group.open, animated: animated)
        var place = TreePlace()
        place.group = group
        place.group?.open = group.open && group.count > 0
        tree.show(place, mid: 0, stemTop: 35, animated: animated)
        accessibilityIdentifier = "section-\(id)"
        accessibilityLabel = ["\(name), \(group.count)", note?.word].compactMap { $0 }.joined(separator: ", ")
        accessibilityValue = group.open ? "Expanded" : "Collapsed"
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let b = contentView.bounds
        tree.frame = b
        let mid = b.height / 2 + 0.5
        tile.frame = CGRect(x: 18, y: mid - 12.5, width: 24, height: 24)
        let size = chip.intrinsicContentSize
        chip.frame = CGRect(x: b.width - 18 - size.width, y: (mid - size.height / 2).rounded(), width: size.width, height: size.height)
        let trailing = SessionCell.place(word, glyph, right: chip.frame.minX - 9, midY: mid)
        let h = (22 * TypeScale.factor).rounded()
        title.frame = CGRect(x: 53, y: (mid - h / 2).rounded(), width: max(0, trailing - 9 - 53), height: h)
    }
}

final class SettledFoldCell: UICollectionViewListCell {
    private let tree = TreeLineView()
    private let mark = UIImageView()
    private let title = UILabel()
    private let chevron = UIImageView()
    private var fold: SettledFold?

    override init(frame: CGRect) {
        super.init(frame: frame)
        mark.tintColor = Palette.tertiary
        mark.contentMode = .center
        mark.image = UIImage(systemName: "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold))
        title.textColor = Palette.secondary
        chevron.tintColor = Palette.tertiary
        chevron.contentMode = .center
        chevron.image = UIImage(systemName: "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold))
        clipsToBounds = true
        for v in [tree, mark, title, chevron] as [UIView] { contentView.addSubview(v) }
        accessibilityTraits = .button
    }

    required init?(coder: NSCoder) { fatalError() }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = SessionCell.slimHeight
        return attrs
    }

    override func updateConfiguration(using state: UICellConfigurationState) {
        backgroundConfiguration = SessionCell.background(state, current: false)
    }

    func configure(_ next: SettledFold) {
        let animated = fold?.key == next.key && window != nil
        turn(chevron, open: next.open, animated: animated && fold?.open != next.open)
        fold = next
        title.text = "\(next.count) settled"
        title.font = Fonts.ui(.sans, TypeScale.size(15))
        tree.show(next.place, mid: SessionCell.slimHeight / 2, stemTop: 0, animated: animated)
        accessibilityIdentifier = "settled-\(next.key)"
        accessibilityLabel = title.text
        accessibilityValue = next.open ? "Expanded" : "Collapsed"
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let b = CGRect(x: 0, y: 0, width: contentView.bounds.width, height: SessionCell.slimHeight)
        tree.frame = b
        let left = (fold?.place.left ?? 53)
        mark.frame = CGRect(x: left, y: b.midY - 8, width: 16, height: 16)
        chevron.bounds = CGRect(x: 0, y: 0, width: 14, height: 14)
        chevron.center = CGPoint(x: b.width - 18 - 6.5, y: b.midY)
        title.frame = CGRect(x: left + 27, y: 0, width: max(0, b.width - 40 - left - 27), height: b.height)
    }
}

/// Today in one sentence, opening its page.
final class TodayLineCell: UICollectionViewListCell {
    private let line = UILabel()

    override init(frame: CGRect) {
        super.init(frame: frame)
        accessibilityIdentifier = "today-card"
        accessibilityTraits = .button
        line.numberOfLines = 0
        line.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(line)
        NSLayoutConstraint.activate([
            line.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 4),
            line.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 20),
            line.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -20),
            line.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -14),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    override func updateConfiguration(using state: UICellConfigurationState) {
        backgroundConfiguration = .clear()
        let pressed = state.isHighlighted && !UIAccessibility.isReduceMotionEnabled
        UIView.animate(withDuration: 0.12, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) {
            self.contentView.transform = pressed ? CGAffineTransform(scaleX: 0.95, y: 0.95) : .identity
        }
    }

    func configure(_ page: TodayPage) {
        let size = TypeScale.size(18)
        let text = NSMutableAttributedString(attributedString: TodayText.headline(page, size: size, summary: .sansMedium))
        let paragraph = NSMutableParagraphStyle()
        paragraph.minimumLineHeight = (size * 1.38).rounded()
        text.addAttribute(.paragraphStyle, value: paragraph, range: NSRange(location: 0, length: text.length))
        line.attributedText = text
        accessibilityLabel = "Today. \(page.greeting). \(page.summary)"
    }
}

/// The drawer's device filter, scrolling with the list.
final class DeviceChipsCell: UICollectionViewListCell {
    static let height: CGFloat = 40

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = Self.height
        return attrs
    }

    override func updateConfiguration(using state: UICellConfigurationState) {
        backgroundConfiguration = .clear()
    }

    func host(_ chips: UIView) {
        guard chips.superview !== contentView else { return }
        contentView.addSubview(chips)
        chips.frame = CGRect(x: 0, y: 0, width: contentView.bounds.width, height: 32)
        chips.autoresizingMask = .flexibleWidth
    }
}
