import UIKit

struct SessionRowVM: Hashable {
    enum Status: Hashable {
        case idle
        case completed
        case working
        case awaiting
        case errored
        case woke
    }

    enum PR: Hashable {
        case open, draft, merged, closed
    }

    let id: String
    var title: String
    var projectName: String
    var hasProject: Bool
    var colorIndex: Int
    var harness: String?
    var marks: [String] = []
    var deviceId = ""
    var instanceId: String?
    var branch: String?
    var pr: PR?
    var prNumber: UInt64?
    var status: Status
    var timeLabel: String
    var backgroundRing: UInt32?
    var background: String?
    var unseen: Bool
    var pinned: Bool
    var sendFailed: Bool
    var settled = false
    /// 1 for a step thread or opened chat drawn under its lead.
    var depth = 0
    /// A row of a sidebar group, on the group's rail.
    var railed = false
    /// The row's place in the drawer's groups; nil elsewhere.
    var tree: TreePlace?
    var childCount = 0
    var childrenOpen = false
    /// Waiting on background work that will wake its agent (drawn as
    /// Working: `status` reads `.working`).
    var waiting = false
    var canStopWaiting = false
    var waitingOn: String?
    var waitingMore = 0
    var sleepUntil: Date?
    var wokeAt: Date?
    var lastActivity = Date(timeIntervalSince1970: 0)
}

extension SessionRowVM {
    /// With what only `other`'s own cell draws. What a list, a count or a cell's height goes by stays.
    func worded(like other: SessionRowVM) -> SessionRowVM {
        var row = self
        row.title = other.title
        row.projectName = other.projectName
        row.hasProject = other.hasProject
        row.colorIndex = other.colorIndex
        row.harness = other.harness
        row.marks = other.marks
        row.instanceId = other.instanceId
        row.branch = other.branch
        row.timeLabel = other.timeLabel
        row.backgroundRing = other.backgroundRing
        row.background = other.background
        row.canStopWaiting = other.canStopWaiting
        row.waitingOn = other.waitingOn
        row.waitingMore = other.waitingMore
        return row
    }

    /// A cell shows both the same: when it was last at work only orders lists.
    func draws(like other: SessionRowVM) -> Bool {
        var row = self
        row.lastActivity = other.lastActivity
        return row == other
    }
}

struct FolderRowVM: Hashable {
    let id: String
    var name: String
    var count: Int
    var symbol: String
    /// Synced fold state (user sections only).
    var collapsed = false
}

final class SessionCell: UICollectionViewListCell {
    static var height: CGFloat { (62 * TypeScale.factor).rounded() }
    /// Settled rows draw slim: the title line only.
    static var settledHeight: CGFloat { (40 * TypeScale.factor).rounded() }
    static let indent: CGFloat = 22
    static var slimHeight: CGFloat { (42 * TypeScale.factor).rounded() }

    private let harness = UIImageView()
    private let disclosure = UIButton(type: .system)
    /// Shows or hides a lead's step threads (local to this phone).
    var onToggleChildren: (() -> Void)?
    private let title = FadingLabel()
    private let meta = FadingLabel()
    private let time = UILabel()
    private let status = StatusGlyph()
    private let prBadge = PRBadgeView()
    private let more = UILabel()
    private let rail = UIView()
    private let tree = TreeLineView()
    private let chip = CountChip()
    private(set) var vm: SessionRowVM?
    private var instanceIcon: UIImage?
    private var draft = false
    private(set) var rowActions: RowActionsView?
    /// How far the row stands aside for its actions.
    private(set) var slid: CGFloat = 0
    var isCurrent = false { didSet { if isCurrent != oldValue { setNeedsUpdateConfiguration() } } }

    override init(frame: CGRect) {
        super.init(frame: frame)
        title.textColor = Palette.text
        time.textAlignment = .right
        harness.contentMode = .scaleAspectFit
        harness.tintColor = Palette.text
        disclosure.tintColor = Palette.tertiary
        disclosure.addAction(UIAction { [weak self] _ in self?.onToggleChildren?() }, for: .touchUpInside)
        more.textAlignment = .right
        rail.backgroundColor = Palette.tertiary.withAlphaComponent(0.35)
        chip.addAction(UIAction { [weak self] _ in self?.onToggleChildren?() }, for: .touchUpInside)
        for v in [rail, tree, harness, title, meta, time, status, prBadge, disclosure, more, chip] as [UIView] { contentView.addSubview(v) }
        var bg = UIBackgroundConfiguration.listCell()
        bg.backgroundColor = .clear
        backgroundConfiguration = bg
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (cell: SessionCell, _) in
            if let vm = cell.vm { cell.configure(vm, instanceIcon: cell.instanceIcon, draft: cell.draft) }
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    override func updateConfiguration(using state: UICellConfigurationState) {
        backgroundConfiguration = Self.background(state, current: isCurrent)
    }

    static func background(_ state: UICellConfigurationState, current: Bool) -> UIBackgroundConfiguration {
        var bg = UIBackgroundConfiguration.listCell().updated(for: state)
        bg.backgroundColor = state.isHighlighted || state.isSelected ? Palette.controlFill : current ? Palette.rowActive : .clear
        bg.cornerRadius = 16
        bg.backgroundInsets = NSDirectionalEdgeInsets(top: 1, leading: 8, bottom: 1, trailing: 8)
        return bg
    }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        if let tree = vm?.tree {
            attrs.size.height = treeHeight(tree)
        } else {
            attrs.size.height = vm?.settled == true ? Self.settledHeight : Self.height
        }
        return attrs
    }

    private func treeHeight(_ tree: TreePlace) -> CGFloat {
        slim(tree) ? Self.slimHeight : ((2 * metaMid(tree) - 25) * TypeScale.factor).rounded()
    }

    /// One line: a session under its lead, or a settled one.
    private func slim(_ tree: TreePlace) -> Bool { tree.slim || (vm?.settled == true && tree.group == nil) }

    /// A chip or badge makes the second line taller.
    private func metaMid(_ tree: TreePlace) -> CGFloat { tree.group != nil ? 45 : vm?.prNumber != nil ? 44 : 43 }

    typealias Corner = (word: String, color: UIColor, glyph: StatusGlyph.Kind)

    /// The drawer's words and tones for a row's state.
    static func treeCorner(_ vm: SessionRowVM) -> Corner? {
        guard let c = corner(vm) else { return nil }
        if vm.sendFailed || vm.backgroundRing != nil && vm.status != .working && !vm.unseen { return c }
        switch vm.status {
        case .working: return (c.word, Palette.accent, c.glyph)
        case .awaiting: return ("Needs you", Palette.ask, .dot(Palette.ask))
        case .errored: return (c.word, Palette.danger, .dot(Palette.danger))
        case .completed: return (c.word, Palette.success, vm.backgroundRing == nil ? .check(Palette.success) : c.glyph)
        case .woke, .idle: return c
        }
    }

    /// What a folded group says for the rows it hides.
    static func summary(_ g: TreePlace.Group) -> Corner? {
        if g.needs > 0 { return ("\(g.needs) \(g.needs == 1 ? "needs" : "need") you", Palette.ask, .dot(Palette.ask)) }
        if g.working > 0 { return ("\(g.working) working", Palette.accent, .spinner) }
        if g.done > 0 { return ("\(g.done) done", Palette.success, .check(Palette.success)) }
        return nil
    }

    static func show(_ corner: Corner?, in word: UILabel, _ glyph: StatusGlyph) {
        word.isHidden = corner == nil
        word.text = corner?.word
        word.textColor = corner?.color
        word.font = Fonts.ui(.sansMedium, TypeScale.size(13))
        glyph.kind = corner?.glyph ?? .none
        glyph.isHidden = corner == nil
    }

    /// Lays the word and its glyph out to end at `right`; returns their leading edge.
    static func place(_ word: UILabel, _ glyph: StatusGlyph, right: CGFloat, midY: CGFloat) -> CGFloat {
        guard !word.isHidden else { return right }
        let w = ceil(word.sizeThatFits(CGSize(width: 160, height: 40)).width)
        let h = (22 * TypeScale.factor).rounded()
        word.frame = CGRect(x: right - w, y: (midY - h / 2).rounded(), width: w, height: h)
        guard !glyph.isHidden else { return word.frame.minX }
        let side: CGFloat = switch glyph.kind {
        case .dot, .ring: 8
        case .spinner: 9
        default: 13
        }
        glyph.frame = CGRect(x: word.frame.minX - 6 - side, y: midY - 6.5, width: side, height: 13)
        return glyph.frame.minX
    }

    static func corner(_ vm: SessionRowVM) -> (word: String, color: UIColor, glyph: StatusGlyph.Kind)? {
        if vm.sendFailed { return ("Failed", Palette.danger, .dot(Palette.danger)) }
        if let ring = vm.backgroundRing {
            switch vm.status {
            case .working: return (vm.background ?? "Working", StatusTone.working, .ring(Palette.accent))
            case .completed where vm.unseen: return ("Done", StatusTone.done, .ring(Palette.accent))
            default: return (ring > 0 ? "\(ring) · \(vm.timeLabel)" : vm.timeLabel, StatusTone.time, .ring(Palette.accent))
            }
        }
        switch vm.status {
        case .working: return ("Working", StatusTone.working, .spinner)
        case .awaiting: return ("Input", StatusTone.input, .dot(StatusTone.input))
        case .errored: return ("Failed", StatusTone.failed, .dot(StatusTone.failed))
        case .completed: return vm.unseen ? ("Done", StatusTone.done, .check(StatusTone.done)) : nil
        case .woke: return ("Woke", StatusTone.input, .symbol("alarm", StatusTone.input))
        case .idle: return nil
        }
    }

    func configure(_ vm: SessionRowVM, instanceIcon: UIImage? = nil, draft: Bool = false) {
        let animated = self.vm?.id == vm.id && window != nil
        self.vm = vm
        self.instanceIcon = instanceIcon
        self.draft = draft
        harness.image = BrandMarks.stack(vm.marks.isEmpty ? [vm.harness ?? "claude-code"] : vm.marks, side: vm.tree?.slim == true ? 16 : Self.markSide, tint: Palette.text.resolvedColor(with: traitCollection), current: instanceIcon)
        title.text = vm.title
        title.font = Fonts.ui(vm.unseen ? .sansSemibold : .sansMedium, TypeScale.size(16.5))
        title.textColor = vm.unseen || vm.status != .idle ? Palette.text : Palette.text.withAlphaComponent(0.88)
        let metaFont = Fonts.ui(.sans, TypeScale.size(13.5))
        let tileSide = (14 * TypeScale.factor).rounded()
        let tile = NSTextAttachment(image: ProjectTile.image(name: vm.hasProject ? vm.projectName : "Home", colorIndex: vm.colorIndex, side: tileSide))
        tile.bounds = CGRect(x: 0, y: (metaFont.xHeight - tileSide) / 2, width: tileSide, height: tileSide)
        let metaText = NSMutableAttributedString()
        if draft, let mark = Self.draftMark(metaFont, traits: traitCollection) {
            metaText.append(NSAttributedString(attachment: mark))
            metaText.append(NSAttributedString(string: "  ", attributes: [.font: metaFont]))
        }
        metaText.append(NSAttributedString(attachment: tile))
        if let waitingOn = vm.waitingOn {
            metaText.append(NSAttributedString(string: "  Waiting on " + waitingOn, attributes: [.font: metaFont, .foregroundColor: Palette.secondary]))
        } else {
            metaText.append(NSAttributedString(string: "  " + vm.projectName, attributes: [.font: metaFont, .foregroundColor: Palette.secondary]))
        }
        if vm.waitingOn == nil, let b = vm.branch, !b.isEmpty, let icon = BranchIcon.image?.withTintColor(Palette.subline, renderingMode: .alwaysOriginal) {
            let font = Fonts.ui(.sans, TypeScale.size(12.5))
            let side = (12 * TypeScale.factor).rounded()
            let attach = NSTextAttachment(image: icon)
            attach.bounds = CGRect(x: 0, y: (font.capHeight - side) / 2, width: side, height: side)
            if metaText.length > 0 { metaText.append(NSAttributedString(string: "   ")) }
            metaText.append(NSAttributedString(attachment: attach))
            metaText.append(NSAttributedString(string: " " + b, attributes: [.font: font, .foregroundColor: Palette.subline]))
        }
        meta.attributedText = metaText
        meta.isHidden = vm.settled
        if vm.settled { title.textColor = Palette.secondary }
        disclosure.isHidden = vm.childCount == 0
        disclosure.setImage(UIImage(systemName: vm.childrenOpen ? "chevron.down" : "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10, weight: .semibold)), for: .normal)
        disclosure.accessibilityIdentifier = "session-children-\(vm.id)"
        disclosure.accessibilityLabel = vm.childrenOpen ? "Hide \(vm.childCount) steps" : "Show \(vm.childCount) steps"
        if let pr = vm.pr, let n = vm.prNumber {
            prBadge.isHidden = false
            prBadge.configure(number: n, state: pr, size: TypeScale.size(11))
        } else {
            prBadge.isHidden = true
        }
        more.isHidden = vm.waitingOn == nil || vm.waitingMore == 0 || !prBadge.isHidden
        more.text = "+\(vm.waitingMore) more"
        more.font = Fonts.ui(.sansMedium, TypeScale.size(12.5))
        more.textColor = StatusTone.time
        let corner = Self.corner(vm)
        if let corner {
            time.text = corner.word
            time.textColor = corner.color
            time.font = Fonts.ui(.sansMedium, TypeScale.size(13))
            status.kind = corner.glyph
            status.isHidden = false
        } else {
            time.text = vm.timeLabel
            time.textColor = StatusTone.time
            time.font = Fonts.ui(.sansMedium, TypeScale.size(13))
            status.kind = .none
            status.isHidden = true
        }
        clipsToBounds = vm.tree != nil
        if let place = vm.tree { configure(place, vm, draft: draft, animated: animated) } else { tree.isHidden = true; chip.isHidden = true }
        accessibilityLabel = [vm.title, vm.projectName, draft ? "Draft" : nil, corner == nil ? nil : time.text, prBadge.isHidden ? nil : prBadge.accessibilityLabel, vm.settled ? "Settled" : nil].compactMap { $0 }.joined(separator: ", ")
        accessibilityIdentifier = vm.tree?.repeated == true ? "member-\(vm.id)" : "session-\(vm.id)"
        setNeedsLayout()
    }

    private func configure(_ place: TreePlace, _ vm: SessionRowVM, draft: Bool, animated: Bool) {
        let slim = slim(place)
        let own = Self.treeCorner(vm)
        let quiet = own == nil && !vm.unseen && place.group == nil
        rail.isHidden = true
        disclosure.isHidden = true
        meta.isHidden = slim
        more.isHidden = more.isHidden || slim
        if slim {
            title.font = Fonts.ui(quiet ? .sans : .sansMedium, TypeScale.size(15))
            title.textColor = quiet ? Palette.secondary : Palette.text
        } else {
            title.font = Fonts.ui(quiet ? .sansMedium : .sansSemibold, TypeScale.size(16.5))
            title.textColor = Palette.text
        }
        let folded = place.group.flatMap { $0.open ? nil : Self.summary($0) }
        if let corner = folded ?? own {
            Self.show(corner, in: time, status)
        } else {
            time.textColor = Palette.secondary
        }
        if slim, draft { title.attributedText = Self.drafted(vm.title, font: title.font, traits: traitCollection) }
        chip.isHidden = place.group == nil
        if let group = place.group {
            chip.show(group.count, open: group.open, animated: animated)
            chip.accessibilityIdentifier = "session-children-\(vm.id)"
            chip.accessibilityLabel = group.open ? "Hide \(group.count) sessions" : "Show \(group.count) sessions"
        }
        tree.show(place, mid: slim ? Self.slimHeight / 2 : (20 * TypeScale.factor).rounded(), stemTop: ((slim ? 34 : 36) * TypeScale.factor).rounded(), animated: animated)
    }

    private static func drafted(_ title: String, font: UIFont, traits: UITraitCollection) -> NSAttributedString {
        let out = NSMutableAttributedString()
        if let pen = draftMark(font, traits: traits) {
            out.append(NSAttributedString(attachment: pen))
            out.append(NSAttributedString(string: " "))
        }
        out.append(NSAttributedString(string: title))
        out.addAttribute(.font, value: font, range: NSRange(location: 0, length: out.length))
        return out
    }

    private static func draftMark(_ font: UIFont, traits: UITraitCollection) -> NSTextAttachment? {
        guard let pen = UIImage(systemName: "square.and.pencil", withConfiguration: UIImage.SymbolConfiguration(pointSize: TypeScale.size(11.5), weight: .semibold))?.withTintColor(Palette.warning.resolvedColor(with: traits), renderingMode: .alwaysOriginal) else { return nil }
        let mark = NSTextAttachment(image: pen)
        mark.bounds = CGRect(x: 0, y: (font.capHeight - pen.size.height) / 2, width: pen.size.width, height: pen.size.height)
        return mark
    }

    override func prepareForReuse() {
        super.prepareForReuse()
        slide(to: 0, armed: false, animated: false)
    }

    func offer(_ actions: RowActionsView) {
        rowActions?.removeFromSuperview()
        rowActions = actions
        actions.frame = bounds
        actions.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(actions)
        actions.layoutIfNeeded()
    }

    /// Moves what the row draws and leaves its frame alone, so a list update cannot undo the slide.
    func slide(to x: CGFloat, armed: Bool, animated: Bool) {
        guard slid != x || rowActions != nil else { return }
        let layer = contentView.layer
        let shown = (layer.presentation() ?? layer).sublayerTransform
        slid = x
        layer.removeAnimation(forKey: "slide")
        layer.sublayerTransform = CATransform3DMakeTranslation(x, 0, 0)
        let actions = rowActions
        let clear = { [weak self] in
            guard x == 0, self?.rowActions === actions, self?.slid == 0 else { return }
            actions?.removeFromSuperview()
            self?.rowActions = nil
        }
        guard animated else {
            actions?.show(x, armed: armed)
            return clear()
        }
        let reduce = UIAccessibility.isReduceMotionEnabled
        let move = CABasicAnimation(keyPath: "sublayerTransform")
        move.fromValue = NSValue(caTransform3D: shown)
        move.duration = reduce ? 0.12 : 0.32
        move.timingFunction = CAMediaTimingFunction(controlPoints: 0.2, 0.85, 0.25, 1)
        layer.add(move, forKey: "slide")
        let settle = UIViewPropertyAnimator(duration: move.duration, controlPoint1: CGPoint(x: 0.2, y: 0.85), controlPoint2: CGPoint(x: 0.25, y: 1)) {
            actions?.show(x, armed: armed)
        }
        settle.addCompletion { _ in clear() }
        settle.startAnimation()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        if let rowActions, subviews.last !== rowActions { bringSubviewToFront(rowActions) }
        if let place = vm?.tree { return layout(place) }
        let b = contentView.bounds
        let railed = vm?.railed == true
        let left: CGFloat = 20 + CGFloat((vm?.depth ?? 0) + (railed ? 1 : 0)) * Self.indent
        rail.isHidden = !railed
        rail.frame = CGRect(x: 20 + Self.indent / 2 - 0.5, y: 0, width: 1, height: b.height)
        let right: CGFloat = 20
        let k = TypeScale.factor
        let titleY = vm?.settled == true ? (b.height - (22 * k).rounded()) / 2 : (10 * k).rounded()
        let titleH = (22 * k).rounded()
        let metaY = (35 * k).rounded()
        let metaH = (18 * k).rounded()
        let mark = Self.markSide
        let markWidth = max(mark, harness.image?.size.width ?? mark)
        let titleFont = title.font ?? Fonts.ui(.sansMedium, TypeScale.size(16.5))
        let baseline = titleY + (titleH - titleFont.lineHeight) / 2 + titleFont.ascender
        harness.frame = CGRect(x: left, y: (baseline - titleFont.xHeight / 2 - mark / 2).rounded(), width: markWidth, height: mark)
        disclosure.frame = CGRect(x: left - 18, y: harness.frame.midY - 18, width: 18 + mark, height: 36)
        disclosure.contentHorizontalAlignment = .leading
        let textX = left + markWidth + 14
        let tw = ceil(time.sizeThatFits(CGSize(width: 140, height: 40)).width)
        time.frame = CGRect(x: b.width - right - tw, y: titleY, width: tw, height: titleH)
        var trailing = time.frame.minX - 10
        if !status.isHidden {
            status.frame = CGRect(x: time.frame.minX - 5 - 12, y: titleY + titleH / 2 - 6, width: 12, height: 12)
            trailing = status.frame.minX - 10
        }
        title.frame = CGRect(x: textX, y: titleY, width: max(0, trailing - textX), height: titleH)
        let x = textX
        var metaRight = b.width - right
        if !prBadge.isHidden {
            let size = prBadge.intrinsicContentSize
            prBadge.frame = CGRect(x: b.width - right - size.width, y: metaY + (metaH - size.height) / 2, width: size.width, height: size.height)
            metaRight = prBadge.frame.minX - 10
        } else if !more.isHidden {
            let w = ceil(more.sizeThatFits(CGSize(width: 120, height: metaH)).width)
            more.frame = CGRect(x: b.width - right - w, y: metaY, width: w, height: metaH)
            metaRight = more.frame.minX - 10
        }
        meta.frame = CGRect(x: x, y: metaY, width: max(0, metaRight - x), height: metaH)
    }

    private func layout(_ place: TreePlace) {
        // Its full height even while a fold squeezes the cell.
        let b = CGRect(x: 0, y: 0, width: contentView.bounds.width, height: treeHeight(place))
        let k = TypeScale.factor
        tree.frame = b
        let slim = slim(place)
        let mid = slim ? b.height / 2 : (20 * k).rounded()
        let mark: CGFloat = place.slim ? 16 : 20
        let markWidth = max(mark, harness.image?.size.width ?? mark)
        harness.frame = CGRect(x: place.left, y: mid - mark / 2, width: markWidth, height: mark)
        let x = place.left + markWidth + (place.slim ? 11 : 13)
        let right = b.width - 18
        let chipSize = chip.isHidden ? .zero : chip.intrinsicContentSize
        var edge = right
        if slim, !chip.isHidden {
            chip.frame = CGRect(x: right - chipSize.width, y: (mid - chipSize.height / 2).rounded(), width: chipSize.width, height: chipSize.height)
            edge = chip.frame.minX - 9
        }
        edge = Self.place(time, status, right: edge, midY: mid)
        if slim, !prBadge.isHidden {
            let size = prBadge.intrinsicContentSize
            prBadge.frame = CGRect(x: edge - 9 - size.width, y: (mid - size.height / 2).rounded(), width: size.width, height: size.height)
            edge = prBadge.frame.minX
        }
        let h = (22 * k).rounded()
        title.frame = CGRect(x: x, y: (mid - h / 2).rounded(), width: max(0, edge - 9 - x), height: h)
        guard !slim else { return }
        let metaMid = (metaMid(place) * k).rounded()
        edge = right
        if !chip.isHidden {
            chip.frame = CGRect(x: right - chipSize.width, y: (metaMid - chipSize.height / 2).rounded(), width: chipSize.width, height: chipSize.height)
            edge = chip.frame.minX - 7
        }
        for (view, size) in [(prBadge as UIView, prBadge.intrinsicContentSize), (more, more.sizeThatFits(CGSize(width: 120, height: 30)))] where !view.isHidden {
            view.frame = CGRect(x: edge - ceil(size.width), y: (metaMid - size.height / 2).rounded(), width: ceil(size.width), height: size.height)
            edge = view.frame.minX - 7
        }
        let metaH = (18 * k).rounded()
        meta.frame = CGRect(x: x, y: metaMid - metaH / 2, width: max(0, edge - x), height: metaH)
    }

    static let markSide: CGFloat = 20
}

final class FolderCell: UICollectionViewListCell {
    static var height: CGFloat { (46 * TypeScale.factor).rounded() }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = Self.height
        return attrs
    }

    func configure(_ vm: FolderRowVM) {
        var c = UIListContentConfiguration.cell()
        c.image = UIImage(systemName: vm.symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 16, weight: .regular))
        c.imageProperties.tintColor = Palette.secondary
        c.imageToTextPadding = 18
        let text = NSMutableAttributedString(string: vm.name, attributes: [.font: Fonts.ui(.sansMedium, TypeScale.size(17)), .foregroundColor: Palette.secondary])
        text.append(NSAttributedString(string: "  \(vm.count)", attributes: [.font: Fonts.ui(.sans, TypeScale.size(17)), .foregroundColor: Palette.tertiary]))
        c.attributedText = text
        c.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 0, leading: 20, bottom: 0, trailing: 20)
        contentConfiguration = c
        var bg = UIBackgroundConfiguration.listCell()
        bg.backgroundColor = .clear
        backgroundConfiguration = bg
        accessories = [.disclosureIndicator(options: .init(tintColor: Palette.tertiary))]
        accessibilityIdentifier = "folder-\(vm.id)"
    }

    override func updateConfiguration(using state: UICellConfigurationState) {
        var bg = UIBackgroundConfiguration.listCell().updated(for: state)
        bg.backgroundColor = state.isHighlighted || state.isSelected ? Palette.controlFill : .clear
        bg.cornerRadius = 16
        bg.backgroundInsets = NSDirectionalEdgeInsets(top: 1, leading: 8, bottom: 1, trailing: 8)
        backgroundConfiguration = bg
    }
}

final class SectionHeaderCell: UICollectionViewListCell {
    struct State: Equatable {
        let id: String
        var title: String
        var count: Int
        var collapsed: Bool
        var live: StatusGlyph.Kind?
        /// Offers Archive all while its rows show.
        var clears = false
    }

    static var height: CGFloat { (40 * TypeScale.factor).rounded() }
    var onClear: (() -> Void)?
    private let title = FadingLabel()
    private let count = UILabel()
    private let chevron = UIImageView(image: UIImage(systemName: "chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold)))
    private let live = StatusGlyph()
    private lazy var clear = {
        var c = UIButton.Configuration.filled()
        c.title = "Archive all"
        c.image = UIImage(systemName: "archivebox", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold))
        c.imagePadding = 5
        c.baseBackgroundColor = Palette.text.withAlphaComponent(0.13)
        c.baseForegroundColor = Palette.text
        c.cornerStyle = .capsule
        c.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 11, bottom: 0, trailing: 12)
        c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { a in
            var a = a
            a.font = Fonts.ui(.sansSemibold, TypeScale.size(13))
            return a
        }
        let b = UIButton(configuration: c, primaryAction: UIAction { [weak self] _ in self?.onClear?() })
        b.accessibilityIdentifier = "clear-section"
        b.alpha = 0
        contentView.addSubview(b)
        return b
    }()
    private var offers = false
    private var shownCollapsed: Bool?

    override init(frame: CGRect) {
        super.init(frame: frame)
        title.textColor = Palette.secondary
        count.textColor = Palette.tertiary
        chevron.tintColor = Palette.tertiary
        chevron.contentMode = .center
        for v in [title, count, chevron, live] as [UIView] { contentView.addSubview(v) }
        accessibilityTraits = .button
    }

    required init?(coder: NSCoder) { fatalError() }

    override func preferredLayoutAttributesFitting(_ attrs: UICollectionViewLayoutAttributes) -> UICollectionViewLayoutAttributes {
        attrs.size.height = Self.height
        return attrs
    }

    override func updateConfiguration(using state: UICellConfigurationState) {
        var bg = UIBackgroundConfiguration.listCell().updated(for: state)
        bg.backgroundColor = state.isHighlighted ? Palette.controlFill : .clear
        bg.cornerRadius = 12
        bg.backgroundInsets = NSDirectionalEdgeInsets(top: 2, leading: 8, bottom: 2, trailing: 8)
        backgroundConfiguration = bg
    }

    func configure(_ s: State) {
        title.font = Fonts.ui(.sansSemibold, TypeScale.size(13.5))
        count.font = Fonts.ui(.sansMedium, TypeScale.size(13.5))
        title.text = s.title
        count.text = "\(s.count)"
        live.isHidden = s.live == nil
        if let kind = s.live { live.kind = kind }
        let rotate = { self.chevron.transform = s.collapsed ? CGAffineTransform(rotationAngle: -.pi / 2) : .identity }
        if shownCollapsed != nil, shownCollapsed != s.collapsed, window != nil {
            UIView.animate(withDuration: 0.3, delay: 0, usingSpringWithDamping: 0.85, initialSpringVelocity: 0, animations: rotate)
        } else {
            rotate()
        }
        if offers != (s.clears && !s.collapsed) {
            offers.toggle()
            UIView.animate(withDuration: window == nil || shownCollapsed == nil ? 0 : 0.2) { self.clear.alpha = self.offers ? 1 : 0 }
        }
        shownCollapsed = s.collapsed
        accessibilityIdentifier = "section-\(s.id)"
        accessibilityLabel = "\(s.title), \(s.count)"
        accessibilityValue = s.collapsed ? "Collapsed" : "Expanded"
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let b = contentView.bounds
        let h: CGFloat = 20
        let y = b.height - h - 6
        let tw = ceil(title.sizeThatFits(b.size).width)
        title.frame = CGRect(x: 20, y: y, width: min(tw, b.width - 120), height: h)
        let cw = ceil(count.sizeThatFits(b.size).width)
        count.frame = CGRect(x: title.frame.maxX + 7, y: y, width: cw, height: h)
        live.frame = CGRect(x: count.frame.maxX + 7, y: y + h / 2 - 6, width: 12, height: 12)
        chevron.frame = CGRect(x: b.width - 20 - 16, y: y, width: 16, height: h)
        guard offers else { return }
        let size = CGSize(width: ceil(clear.intrinsicContentSize.width), height: (28 * TypeScale.factor).rounded())
        clear.frame = CGRect(x: chevron.frame.minX - 8 - size.width, y: y + (h - size.height) / 2, width: size.width, height: size.height)
    }
}
