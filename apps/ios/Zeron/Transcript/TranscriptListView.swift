import SafariServices
import UIKit

enum MathSettings {
    static let didChange = Notification.Name("ZeronMathSettingsChanged")

    static var render: Bool {
        get { UserDefaults.standard.object(forKey: "mathRender") as? Bool ?? true }
        set {
            UserDefaults.standard.set(newValue, forKey: "mathRender")
            NotificationCenter.default.post(name: didChange, object: nil)
        }
    }

    static var face: MathFace {
        get {
            let stored = UserDefaults.standard.string(forKey: "mathFont")
            return allFaces.first { key($0) == stored } ?? .fira
        }
        set {
            UserDefaults.standard.set(key(newValue), forKey: "mathFont")
            NotificationCenter.default.post(name: didChange, object: nil)
        }
    }

    static let allFaces: [MathFace] = [.fira, .stixTwo, .computerModern, .libertinus, .pagella, .euler]

    private static func key(_ f: MathFace) -> String {
        switch f {
        case .fira: "fira"
        case .stixTwo: "stixTwo"
        case .computerModern: "computerModern"
        case .libertinus: "libertinus"
        case .pagella: "pagella"
        case .euler: "euler"
        }
    }

    static var size: Int {
        get { UserDefaults.standard.object(forKey: "mathSize") as? Int ?? 100 }
        set {
            UserDefaults.standard.set(newValue, forKey: "mathSize")
            NotificationCenter.default.post(name: didChange, object: nil)
        }
    }

    static let allSizes = [90, 100, 110, 120, 135, 150]

    static func label(_ f: MathFace) -> String {
        switch f {
        case .fira: "Fira Math"
        case .stixTwo: "STIX Two"
        case .computerModern: "Computer Modern"
        case .libertinus: "Libertinus"
        case .pagella: "Palatino"
        case .euler: "Euler"
        }
    }

    static func detail(_ f: MathFace) -> String {
        switch f {
        case .fira: "A sans that sits beside the interface font."
        case .stixTwo: "A serif with the Times-like TeX look."
        case .computerModern: "The classic LaTeX look."
        case .libertinus: "A warm book serif."
        case .pagella: "TeX Gyre Pagella, a Palatino serif."
        case .euler: "Zapf's upright, hand-drawn math."
        }
    }

    static func apply(to engine: TranscriptView) {
        engine.setMath(enabled: render, face: face, sizePercent: UInt16(clamping: size))
    }
}

final class TranscriptListView: UIScrollView, RowViewDelegate, UIScrollViewDelegate {
    let engine: TranscriptView
    let fonts = StyleFonts()
    private(set) var current: LayoutFrame?
    private var visible: [UInt64: RowView] = [:]
    private var pool: [RowView] = []
    private var cache: [ModelKey: RowModel] = [:]
    private var visuals: [String: VisualView] = [:]
    private var pages: [(id: String, view: HtmlPageView)] = []
    private let maxPages = 6
    private var runs: [String: ControlPictureView] = [:]
    var runPicture: ((_ turn: String, _ seq: UInt32) async -> UIImage?)?
    var onRunOpen: ((_ turn: String, _ source: UIView) -> Void)?
    var onRunHidden: ((Bool) -> Void)?
    var onRunStop: (() -> Void)?
    var htmlLoader: ((_ deviceId: String, _ path: String) -> FileLoad?)?
    var pagePicks: PagePicks?
    private var menuGestures: [UIGestureRecognizer] = []
    private var memoryObserver: NSObjectProtocol?
    private var mathObserver: NSObjectProtocol?

    deinit {
        if let memoryObserver { NotificationCenter.default.removeObserver(memoryObserver) }
        if let mathObserver { NotificationCenter.default.removeObserver(mathObserver) }
    }
    private var cacheOrder: [ModelKey] = []
    private var knownKeys = Set<UInt64>()
    private var inflight = Set<ModelKey>()
    private let prefetchQueue = DispatchQueue(label: "sh.zeron.transcript.prefetch", qos: .userInitiated)

    var overscan: CGFloat = 700

    var uploadProgress: Double? {
        didSet {
            guard uploadProgress != oldValue else { return }
            for v in visible.values { v.uploadProgress = uploadProgress }
        }
    }

    private(set) var following = true
    /// A document opens at its top and is never followed down.
    var startsAtTop = false {
        didSet { following = !startsAtTop }
    }
    var onFollowChange: ((Bool) -> Void)?
    var onAction: ((String) -> Void)?
    var onSubagent: ((String, String, Bool) -> Void)?
    var onOpenChat: ((String) -> Void)?
    var onDistanceFromBottom: ((CGFloat) -> Void)?
    var imageLoader: ((String, UIImageView) -> Void)?
    var onCardAction: ((CardAction) -> Void)?
    var branchBlocked: ((Bool) async -> String?)?
    var onBranch: ((BranchOffer) -> Void)?
    var onSkill: ((_ name: String, _ path: String?) -> Void)?
    var onLimit: ((_ chatId: String) -> Void)?
    var onPullRequest: ((_ url: String) -> Void)?
    var onQuote: ((Quote) -> Void)?
    private let marks = QuoteMarks()
    /// The quotes of the reply being written: each passage wears its number.
    var quotes: [Quote] {
        get { marks.quotes }
        set {
            marks.quotes = newValue
            setNeedsLayout()
        }
    }
    /// A message a visual's button, field or quiz sends; false when the chat didn't take it.
    var onVisualSend: ((String) -> Bool)?
    /// The visual's field that has the keyboard: it stays in view as the list's room changes.
    private var edited: (visual: VisualView, room: () -> CGRect)?
    var editsVisual: Bool { edited != nil }
    /// An attachment's picture, for an image chip opened full size.
    var imageFetcher: ((String) -> FileLoad?)?
    var onLink: ((URL) -> Bool)?
    var textFetcher: ((String) async -> String?)?
    var fileFetcher: ((String) -> FileLoad?)?

    private struct OwnTurn {
        var key: UInt64?
        var before: Set<UInt64>
    }
    private var ownTurn: OwnTurn?
    private var runwayHeight: CGFloat?
    private static let glideRetain: Double = 0.85

    private func recentUserKeys() -> Set<UInt64> {
        var keys = Set<UInt64>()
        if let frame = current {
            let n = frame.rowCount()
            for i in stride(from: Int(n) - 1, through: max(0, Int(n) - 24), by: -1) {
                if let p = frame.placement(index: UInt32(i)), p.kind == .user { keys.insert(p.key) }
            }
        }
        return keys
    }

    func beginOwnTurn() {
        heldKey = nil
        queuedTurn = nil
        ownTurn = OwnTurn(key: nil, before: recentUserKeys())
        setFollowing(true)
    }

    func expectQueuedTurn() {
        if queuedTurn == nil { queuedTurn = recentUserKeys() }
    }
    private var queuedTurn: Set<UInt64>?

    private func contentHeight(for frame: LayoutFrame) -> CGFloat {
        let natural = CGFloat(frame.totalHeight())
        if let before = queuedTurn {
            let n = Int(frame.rowCount())
            for i in stride(from: n - 1, through: max(0, n - 12), by: -1) {
                if let p = frame.placement(index: UInt32(i)), p.kind == .user, !before.contains(p.key) {
                    queuedTurn = nil
                    ownTurn = OwnTurn(key: p.key, before: before)
                    setFollowing(true)
                    break
                }
            }
        }
        guard var turn = ownTurn else {
            runwayHeight = nil
            return natural
        }
        if turn.key == nil {
            let n = Int(frame.rowCount())
            for i in stride(from: n - 1, through: max(0, n - 12), by: -1) {
                if let p = frame.placement(index: UInt32(i)), p.kind == .user, !turn.before.contains(p.key) {
                    turn.key = p.key
                    break
                }
            }
            ownTurn = turn
        }
        guard let key = turn.key, let i = frame.indexOf(key: key), let p = frame.placement(index: i) else {
            return max(natural, runwayHeight ?? 0)
        }
        let hold = CGFloat(p.y) - adjustedContentInset.top
        let minimum = hold + bounds.height - adjustedContentInset.bottom
        if natural >= minimum - 0.5 {
            runwayHeight = nil
            return natural
        }
        runwayHeight = minimum
        return minimum
    }

    override var contentInset: UIEdgeInsets {
        didSet {
            guard contentInset != oldValue else { return }
            refreshRunway()
            revealField()
        }
    }

    private func revealField() {
        guard let edited, case let room = edited.room(), !room.isNull else { return }
        let box = edited.visual.convert(room, to: self)
        let top = contentOffset.y + adjustedContentInset.top + 12
        let bottom = contentOffset.y + bounds.height - adjustedContentInset.bottom - 12
        let by = box.maxY > bottom ? box.maxY - bottom : min(0, box.minY - top)
        if by != 0 { setContentOffset(CGPoint(x: contentOffset.x, y: contentOffset.y + by), animated: false) }
    }

    private func refreshRunway() {
        guard ownTurn != nil, let frame = current else { return }
        let height = contentHeight(for: frame)
        if abs(contentSize.height - height) > 0.5 {
            contentSize = CGSize(width: layoutWidth, height: height)
            if following, !isTracking { startSpring() }
        }
    }

    private var pendingFold: UInt64?
    private var frameAnimation: UIViewPropertyAnimator?

    private var spring: CADisplayLink?
    private var lastSpringTick: CFTimeInterval = 0
    private var viewportWidth: CGFloat = 0
    private var textScale: CGFloat = 1

    private struct ModelKey: Hashable {
        let key: UInt64
        let version: UInt64
        let width: Float
    }

    init(engine: TranscriptView) {
        self.engine = engine
        super.init(frame: .zero)
        alwaysBounceVertical = true
        keyboardDismissMode = .interactive
        contentInsetAdjustmentBehavior = .always
        showsVerticalScrollIndicator = true
        backgroundColor = .clear
        let tap = UITapGestureRecognizer(target: self, action: #selector(tapped(_:)))
        tap.cancelsTouchesInView = false
        addGestureRecognizer(tap)
        let before = gestureRecognizers ?? []
        addInteraction(UIContextMenuInteraction(delegate: self))
        menuGestures = (gestureRecognizers ?? []).filter { g in !before.contains { $0 === g } }
        panGestureRecognizer.addTarget(self, action: #selector(panned(_:)))
        delegate = self
        memoryObserver = NotificationCenter.default.addObserver(forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: .main) { [weak self] _ in
            self?.cache.removeAll()
            self?.cacheOrder.removeAll()
            self?.pool.forEach { $0.removeFromSuperview() }
            self?.pool.removeAll()
        }
        engine.setVisualMenus(menus: true)
        MathSettings.apply(to: engine)
        mathObserver = NotificationCenter.default.addObserver(forName: MathSettings.didChange, object: nil, queue: .main) { [weak self] _ in
            guard let self else { return }
            MathSettings.apply(to: self.engine)
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    private var layoutWidth: CGFloat {
        max(0, bounds.width - adjustedContentInset.left - adjustedContentInset.right)
    }

    override func adjustedContentInsetDidChange() {
        super.adjustedContentInsetDidChange()
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let scale = UIFontMetrics(forTextStyle: .body).scaledValue(for: 17) / 17
        if layoutWidth != viewportWidth || scale != textScale {
            viewportWidth = layoutWidth
            textScale = scale
            engine.setViewport(width: Float(layoutWidth), textScale: Float(scale))
        }
        TranscriptPerf.time(.layout) { layoutRows() }
        refreshRunway()
        reportDistance()
    }

    var maxOffsetY: CGFloat {
        max(-adjustedContentInset.top, contentSize.height + adjustedContentInset.bottom - bounds.height)
    }

    var distanceFromBottom: CGFloat { maxOffsetY - contentOffset.y }

    private var lastReportedY: CGFloat = 0

    private func reportDistance() {
        let distance = distanceFromBottom
        onDistanceFromBottom?(distance)
        let movingDown = contentOffset.y > lastReportedY + 0.1
        lastReportedY = contentOffset.y
        if !following, !isTracking, isDecelerating, movingDown || distance <= 0, distance < 70 {
            setFollowing(true)
        }
    }

    private var heldForDetail = false
    private var refollows = false

    private func setFollowing(_ value: Bool) {
        guard following != value, !(value && startsAtTop) else { return }
        following = value
        heldForDetail = false
        onFollowChange?(value)
        if !value { stopSpring() }
    }

    @objc private func panned(_ pan: UIPanGestureRecognizer) {
        switch pan.state {
        case .began:
            heldKey = nil
            setFollowing(false)
        case .ended, .cancelled:
            if distanceFromBottom < 70, pan.velocity(in: self).y <= 50 { setFollowing(true) }
        default:
            break
        }
    }

    func scrollViewShouldScrollToTop(_ scrollView: UIScrollView) -> Bool {
        setFollowing(false)
        return true
    }

    func releaseFollow() { setFollowing(false) }

    func scrollToBottom(animated: Bool) {
        setFollowing(true)
        if animated {
            startSpring()
        } else {
            stopSpring()
            contentOffset.y = maxOffsetY
        }
    }

    func settleEdgeEffect() {
        guard current != nil else { return }
        let target = following ? maxOffsetY : contentOffset.y
        contentOffset.y = target - 1
        contentOffset.y = target
    }

    func apply(_ frame: LayoutFrame) {
        TranscriptPerf.time(.apply) { show(frame) }
    }

    private func show(_ frame: LayoutFrame) {
        let state = Signposts.transcript.beginInterval("apply-frame")
        let t0 = CACurrentMediaTime()
        defer {
            Signposts.transcript.endInterval("apply-frame", state)
            TranscriptPerf.maxApplyMs = max(TranscriptPerf.maxApplyMs, (CACurrentMediaTime() - t0) * 1000)
        }
        if frame.styleCount() != fonts.count { fonts.update(frame.styles()) }
        let first = current == nil || current?.rowCount() == 0
        var anchor: (key: UInt64, delta: CGFloat)?
        if !following, let old = current {
            let y = contentOffset.y + adjustedContentInset.top
            if let i = old.indexAt(y: Float(max(0, y))), let p = old.placement(index: i) {
                anchor = (p.key, contentOffset.y - CGFloat(p.y))
            }
        }
        let old = current
        current = frame
        if old == nil || old?.rowCount() == 0 {
            ToolRailView.quietUntil = CACurrentMediaTime() + 0.8
        }
        let pressed = pendingFold
        var animation = rowAnimation(old: old, new: frame)
        let folds = pressed != nil && pendingFold == nil
        let height = contentHeight(for: frame)
        let grown = height - contentSize.height
        if contentSize.height != height || contentSize.width != layoutWidth {
            contentSize = CGSize(width: layoutWidth, height: height)
        }
        if refollows {
            refollows = false
            if distanceFromBottom < 70 { setFollowing(true) }
        }
        let catchesUp = following && !isTracking && !folds && runwayHeight == nil
            && (frame.catchingUp() || old?.catchingUp() == true || grown > bounds.height)
        if first || catchesUp {
            for i in 0..<frame.rowCount() { if let p = frame.placement(index: i) { knownKeys.insert(p.key) } }
            stopSpring()
            animation = nil
            contentOffset.y = startsAtTop ? -adjustedContentInset.top : maxOffsetY
        } else if following {
            if let old, old.width() != frame.width() {
                stopSpring()
                contentOffset.y = maxOffsetY
            } else if !isTracking {
                startSpring()
            }
        } else if let anchor, let i = frame.indexOf(key: anchor.key), let p = frame.placement(index: i) {
            let target = CGFloat(p.y) + anchor.delta
            if abs(target - contentOffset.y) > 0.5 {
                bounds.origin.y = target
            }
        }
        layoutRows(animation: animation)
    }

    private func rowAnimation(old: LayoutFrame?, new: LayoutFrame) -> UIViewPropertyAnimator? {
        guard let old, !UIAccessibility.isReduceMotionEnabled else { return nil }
        func height(_ f: LayoutFrame, _ key: UInt64) -> Float? {
            f.indexOf(key: key).flatMap { f.placement(index: $0)?.height }
        }
        if let key = pendingFold, let a = height(old, key), let b = height(new, key), a != b {
            pendingFold = nil
            return UIViewPropertyAnimator(duration: Motion.fold, curve: .easeOut)
        }
        let folded = visible.contains { key, view in
            guard view.kind == .control, let a = height(old, key), let b = height(new, key) else { return false }
            return a != b
        }
        if folded { return UIViewPropertyAnimator(duration: Motion.card, timingParameters: Motion.cardCurve) }
        let grew = visible.contains { key, view in
            view.kind == .tools && (height(new, key) ?? 0) > (height(old, key) ?? .greatestFiniteMagnitude)
        }
        return grew ? UIViewPropertyAnimator(duration: Motion.rowReveal, timingParameters: Motion.expo) : nil
    }

    private func layoutRows(animation: UIViewPropertyAnimator? = nil) {
        guard let frame = current else { return }
        var moves: [(RowView, CGRect)] = []
        let state = Signposts.transcript.beginInterval("layout-rows")
        let t0 = CACurrentMediaTime()
        defer {
            Signposts.transcript.endInterval("layout-rows", state)
            TranscriptPerf.maxLayoutMs = max(TranscriptPerf.maxLayoutMs, (CACurrentMediaTime() - t0) * 1000)
        }
        let y0 = contentOffset.y - overscan
        let y1 = contentOffset.y + bounds.height + overscan
        let placements = rows(of: frame, Float(y0), Float(y1))
        var seen = Set<UInt64>(minimumCapacity: placements.count)
        let width = frame.width()
        for p in placements {
            seen.insert(p.key)
            let view: RowView
            if let v = visible[p.key] {
                view = v
            } else {
                view = pool.popLast() ?? { TranscriptPerf.viewsCreated += 1; return RowView() }()
                view.delegate = self
                visible[p.key] = view
                if view.superview !== self {
                    addSubview(view)
                    marks.raise = true
                }
                view.isHidden = false
            }
            let stale = view.model == nil || view.version != p.version || view.model?.display.width != width || view.key != p.key
            if stale, view.key == p.key, view.model?.display.width == width,
               cache[ModelKey(key: p.key, version: p.version, width: width)] == nil {
                upgradeAsync(p, frame: frame)
            } else if stale {
                let model = model(for: p, frame: frame)
                TranscriptPerf.time(.configure) { view.configure(model, kind: p.kind) }
                view.uploadProgress = uploadProgress
                if !knownKeys.contains(p.key) {
                    knownKeys.insert(p.key)
                    view.alpha = 0
                    UIView.animate(withDuration: 0.28, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) { view.alpha = 1 }
                }
            }
            let near = max(0, y0 - CGFloat(p.y))
            view.near = near...max(near, min(CGFloat(p.height), y1 - CGFloat(p.y)))
            let rect = CGRect(x: 0, y: CGFloat(p.y), width: layoutWidth, height: CGFloat(p.height))
            if view.frame != rect {
                if animation != nil, !view.frame.isEmpty, !stale || view.key == p.key {
                    moves.append((view, rect))
                } else {
                    view.frame = rect
                }
            }
        }
        for (key, view) in visible where !seen.contains(key) {
            visible[key] = nil
            view.isHidden = true
            view.lifted = false
            view.near = nil
            view.layer.removeAllAnimations()
            view.alpha = 1
            pool.append(view)
        }
        let badges = placeMarks(frame)
        if let animation, !moves.isEmpty {
            for (view, _) in moves where view.kind == .tools || view.kind == .control { view.clipsToBounds = true }
            animation.addAnimations {
                for (view, rect) in moves { view.frame = rect }
                for (badge, origin) in badges { badge.frame.origin = origin }
            }
            animation.addCompletion { _ in for (view, _) in moves { view.clipsToBounds = false } }
            animation.startAnimation()
        } else {
            for (view, rect) in moves { view.frame = rect }
            for (badge, origin) in badges { badge.frame.origin = origin }
        }
        prefetch(frame: frame, around: y0...y1)
    }

    /// The rows around the last look. A scroll asks for nearly the same ones at every frame, and each question to the core
    /// copies all of them.
    private var around: (frame: LayoutFrame, from: Float, to: Float, rows: [RowPlacement])?

    private func rows(of frame: LayoutFrame, _ y0: Float, _ y1: Float) -> ArraySlice<RowPlacement> {
        if around.map({ $0.frame !== frame || y0 < $0.from || y1 > $0.to }) ?? true {
            let room = Float(bounds.height) * 1.5 + 600
            around = (frame, y0 - room, y1 + room, TranscriptPerf.time(.rowsIn) { frame.rowsIn(y0: y0 - room, y1: y1 + room) })
        }
        guard let rows = around?.rows, let first = rows.firstIndex(where: { $0.y + $0.height > y0 }) else { return [] }
        return rows[first...].prefix { $0.y < y1 }
    }

    private func placeMarks(_ frame: LayoutFrame) -> [(badge: UIView, origin: CGPoint)] {
        guard !marks.quotes.isEmpty else { return [] }
        let width = CGFloat(frame.width())
        let text = min(width - 36 * textScale, 768 * textScale)
        return marks.place(in: self, column: min(width - 2, (width + text) / 2 + 16), fonts: fonts) { key in
            guard let display = self.visible[key]?.model?.display, let i = frame.indexOf(key: key), let p = frame.placement(index: i) else { return nil }
            return (display, CGFloat(p.y))
        }
    }

    /// The passage just quoted: it stays in view while the composer and the keyboard come up over the list.
    private var heldKey: UInt64?

    func hold(_ quote: Quote) { heldKey = quote.place?.key }

    func keepHeld() {
        guard let heldKey, let frame = current, let i = frame.indexOf(key: heldKey), let p = frame.placement(index: i) else { return }
        let top = CGFloat(p.y) - adjustedContentInset.top - QuoteMarks.side
        let bottom = CGFloat(p.y + p.height) + adjustedContentInset.bottom - bounds.height
        let y = max(-adjustedContentInset.top, min(top, max(bottom, contentOffset.y)))
        guard abs(y - contentOffset.y) > 0.5 else { return }
        releaseFollow()
        contentOffset.y = y
    }

    /// Scrolls to a quoted passage and flashes it once; one that is not in the chat any more does nothing.
    func reveal(_ quote: Quote) {
        guard let frame = current, let place = quote.place, let i = frame.indexOf(key: place.key), let p = frame.placement(index: i),
              let display = frame.display(index: i), quote.stands(in: display)
        else { return }
        go(to: p, display, still: UIAccessibility.isReduceMotionEnabled, flash: true)
    }

    enum Landing { case missing, opening, landed }
    private var openedFold: UInt64?

    /// Lands on a message a search found. Words folded away with the work open first, and the next frame has them.
    func land(on place: MessagePlace, flash: Bool) -> Landing {
        guard let frame = current, let i = frame.rowSaying(entryId: place.entry, words: place.words),
              let p = frame.placement(index: i), let display = frame.display(index: i) else { return .missing }
        if p.kind == .tools, display.widgets.contains(where: { $0.kind == .chevron(expanded: false) }) {
            if openedFold != p.key {
                openedFold = p.key
                engine.toggle(key: p.key)
            }
            return .opening
        }
        openedFold = nil
        go(to: p, display, still: true, flash: flash)
        return .landed
    }

    /// The soft edge under the title follows a scroll, and a jump is none: words stood crisp behind the clock.
    func stirEdgeEffect() {
        contentOffset.y -= 1
        // (Undone in the same frame, it would be no scroll either.)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in
            guard let self, !isDragging else { return }
            contentOffset.y += 1
        }
    }

    private func go(to p: RowPlacement, _ display: RowDisplay, still: Bool, flash: Bool) {
        heldKey = nil
        let top = adjustedContentInset.top
        let target = max(-top, min(maxOffsetY, CGFloat(p.y) - top - 58))
        let far = target - contentOffset.y
        if abs(far) > 1 {
            if target < maxOffsetY - 1 { releaseFollow() }
            // A long way off: start one screen short instead of racing past everything between.
            if abs(far) > bounds.height * 2, !still { contentOffset.y = target - (far > 0 ? bounds.height : -bounds.height) }
            setContentOffset(CGPoint(x: contentOffset.x, y: target), animated: !still)
        }
        guard flash else { return }
        marks.flash(CGRect(x: 0, y: CGFloat(p.y) + QuoteMarks.lineTop(display, fonts) - 5, width: layoutWidth, height: 0).insetBy(dx: 8, dy: 0), bottom: CGFloat(p.y + p.height) + 5, in: self, after: abs(far) > 1 && !still ? 0.25 : 0)
    }

    /// Puts an agent's page under the header; false while the transcript has no such row yet.
    func reveal(page card: String) -> Bool {
        guard let frame = current, let i = frame.indexOf(key: pageRowKey(card: card)), let p = frame.placement(index: i) else { return false }
        heldKey = nil
        let top = adjustedContentInset.top
        let target = max(-top, min(maxOffsetY, CGFloat(p.y) - top - 12))
        if target < maxOffsetY - 1 { releaseFollow() }
        contentOffset.y = target
        return true
    }

    private func model(for p: RowPlacement, frame: LayoutFrame) -> RowModel {
        let k = ModelKey(key: p.key, version: p.version, width: frame.width())
        if let m = cache[k] { return m }
        let state = Signposts.transcript.beginInterval("build-model-sync")
        let t0 = CACurrentMediaTime()
        TranscriptPerf.syncBuilds += 1
        defer {
            Signposts.transcript.endInterval("build-model-sync", state)
            TranscriptPerf.maxSyncBuildMs = max(TranscriptPerf.maxSyncBuildMs, (CACurrentMediaTime() - t0) * 1000)
        }
        let display = frame.display(index: p.index)!
        let m = RowModel(display: display, fonts: fonts)
        store(m, for: k)
        return m
    }

    private func store(_ m: RowModel, for k: ModelKey) {
        if cache[k] == nil { cacheOrder.append(k) }
        cache[k] = m
        if cacheOrder.count > 500 {
            for old in cacheOrder.prefix(100) { cache[old] = nil }
            cacheOrder.removeFirst(100)
        }
    }

    private func upgradeAsync(_ p: RowPlacement, frame: LayoutFrame) {
        let k = ModelKey(key: p.key, version: p.version, width: frame.width())
        guard !inflight.contains(k) else { return }
        inflight.insert(k)
        let fonts = self.fonts
        prefetchQueue.async { [weak self] in
            guard let d = frame.display(index: p.index) else { return }
            let model = RowModel(display: d, fonts: fonts)
            TranscriptPerf.asyncBuilds += 1
            DispatchQueue.main.async {
                guard let self else { return }
                self.inflight.remove(k)
                self.store(model, for: k)
                if let view = self.visible[p.key], let current = self.current, current.width() == k.width,
                   let i = current.indexOf(key: p.key), current.placement(index: i)?.version == p.version {
                    TranscriptPerf.time(.configure) { view.configure(model, kind: p.kind) }
                    view.uploadProgress = self.uploadProgress
                    if !self.quotes.isEmpty { self.setNeedsLayout() }
                }
            }
        }
    }

    private func prefetch(frame: LayoutFrame, around band: ClosedRange<CGFloat>) {
        let ahead = bounds.height * 1.5
        let down = panGestureRecognizer.velocity(in: self).y <= 0
        let ranges = down
            ? [(band.upperBound, band.upperBound + ahead), (band.lowerBound - ahead / 2, band.lowerBound)]
            : [(band.lowerBound - ahead, band.lowerBound), (band.upperBound, band.upperBound + ahead / 2)]
        var todo: [RowPlacement] = []
        let width = frame.width()
        for (a, b) in ranges where b > 0 {
            for p in rows(of: frame, Float(a), Float(b)) {
                let k = ModelKey(key: p.key, version: p.version, width: width)
                if cache[k] == nil, !inflight.contains(k) {
                    inflight.insert(k)
                    todo.append(p)
                }
            }
        }
        guard !todo.isEmpty else { return }
        let fonts = self.fonts
        prefetchQueue.async { [weak self] in
            let built = todo.compactMap { p -> (ModelKey, RowModel)? in
                guard let d = frame.display(index: p.index) else { return nil }
                return (ModelKey(key: p.key, version: p.version, width: frame.width()), RowModel(display: d, fonts: fonts))
            }
            DispatchQueue.main.async {
                guard let self else { return }
                for (k, m) in built {
                    self.inflight.remove(k)
                    self.store(m, for: k)
                }
            }
        }
    }

    private func startSpring() {
        guard spring == nil else { return }
        let link = CADisplayLink(target: self, selector: #selector(springTick(_:)))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
        link.add(to: .main, forMode: .common)
        lastSpringTick = CACurrentMediaTime()
        spring = link
    }

    private func stopSpring() {
        spring?.invalidate()
        spring = nil
    }

    @objc private func springTick(_ link: CADisplayLink) {
        let now = link.targetTimestamp
        let dt = min(1 / 30, max(0, now - lastSpringTick))
        lastSpringTick = now
        guard following, !isTracking else { return stopSpring() }
        let target = maxOffsetY
        let delta = target - contentOffset.y
        if abs(delta) < 0.5 {
            contentOffset.y = target
            return stopSpring()
        }
        if runwayHeight != nil {
            let frames = min(8, dt / (1.0 / 60))
            contentOffset.y += delta * CGFloat(1 - pow(Self.glideRetain, frames))
        } else {
            contentOffset.y += delta * CGFloat(1 - exp(-dt * 16))
        }
    }

    func firstUserBubble(in target: UIView) -> CGRect? {
        let rows = visible.values.filter { $0.kind == .user && !$0.isHidden }.sorted { $0.frame.minY < $1.frame.minY }
        for row in rows {
            guard let d = row.model?.display,
                  let box = d.boxes.first(where: { $0.color == .userBubble && $0.scroller == nil })
            else { continue }
            let r = CGRect(x: CGFloat(box.x), y: CGFloat(box.y), width: CGFloat(box.w), height: CGFloat(box.h))
            return row.convert(r, to: target)
        }
        return nil
    }

    @objc private func tapped(_ tap: UITapGestureRecognizer) {
        let point = tap.location(in: self)
        guard let row = visible.values.first(where: { !$0.isHidden && $0.frame.contains(point) }),
              let url = row.link(at: tap.location(in: row))
        else { return }
        rowView(row, open: url)
    }

    func rowView(_ view: RowView, toggle key: UInt64) {
        UISelectionFeedbackGenerator().selectionChanged()
        pendingFold = key
        engine.toggle(key: key)
    }

    func rowView(_ view: RowView, toggleDetail detail: UInt64, open: Bool) {
        pendingFold = view.key
        if open {
            refollows = heldForDetail
        } else if following {
            // Its result may land later and long: the pressed row stays under the finger.
            setFollowing(false)
            heldForDetail = true
        }
        engine.toggleDetail(row: view.key, detail: detail, open: open)
    }

    func rowView(_ view: RowView, perform action: String) {
        onAction?(action)
    }

    func rowView(_ view: RowView, openSubagent docId: String, title: String, running: Bool) {
        onSubagent?(docId, title, running)
    }

    func rowView(_ view: RowView, open url: URL) {
        guard let vc = findViewController(), onLink?(url) != true else { return }
        // An image chip opens its upload full size, as its thumbnail did.
        if url.scheme == "zeron-preview" {
            guard let reference = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                .queryItems?.first(where: { $0.name == "ref" })?.value
            else { return }
            if url.host == "text" {
                Task { @MainActor [weak self, weak vc] in
                    guard let vc else { return }
                    guard let text = await self?.textFetcher?(reference) else {
                        return Toast.show("Couldn't load the pasted text", in: vc.view.window)
                    }
                    PastedTextPreviewer.present(text: text, reference: reference, from: vc)
                }
                return
            }
            if let load = imageFetcher?(reference) {
                vc.present(ImageViewer(load: load, source: view), animated: true)
            }
            return
        }
        if url.scheme == "zeron-file-card" {
            FileOpenController.open(url, from: vc, source: view, load: fileFetcher)
            return
        }
        if url.scheme == "zeron-badge" {
            guard let i = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                .queryItems?.first(where: { $0.name == "i" })?.value.flatMap(UInt32.init),
                  let card = current?.badge(key: view.key, index: i)
            else { return }
            let sheet = UINavigationController(rootViewController: BadgeCardViewController(card: card))
            if let s = sheet.sheetPresentationController { s.detents = [.medium(), .large()]; s.prefersGrabberVisible = true }
            vc.present(sheet, animated: true)
            return
        }
        if url.scheme == "zeron-blob" {
            guard let ref = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                .queryItems?.first(where: { $0.name == "ref" })?.value
            else { return }
            engine.fetchBlob(blobRef: ref)
            return
        }
        if url.scheme == "zeron-limit" {
            guard let id = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                .queryItems?.first(where: { $0.name == "chat" })?.value
            else { return }
            onLimit?(id)
            return
        }
        if url.scheme == "zeron-skill" {
            let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
            guard let name = items.first(where: { $0.name == "name" })?.value else { return }
            onSkill?(name, items.first(where: { $0.name == "path" })?.value)
            return
        }
        if url.scheme == "zeron-agent" {
            let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
            guard let doc = items.first(where: { $0.name == "doc" })?.value else { return }
            onSubagent?(doc, items.first(where: { $0.name == "title" })?.value ?? "", items.first(where: { $0.name == "running" })?.value == "1")
            return
        }
        if url.scheme == "zeron-chat" {
            let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
            let value = { (name: String) in items.first { $0.name == name }?.value }
            guard let id = value("id") else { return }
            PageLanding.next = value("page").flatMap { page in value("entry").map { PageLanding(chatId: id, card: "\($0)#html-\(page)") } }
            if let onOpenChat {
                onOpenChat(id)
            } else {
                (window?.rootViewController as? AppRouter)?.openSession(id)
            }
            return
        }
        if let link = pullRequestLink(url: url.absoluteString), let onPullRequest {
            onPullRequest(link.url)
            return
        }
        if url.scheme == "http" || url.scheme == "https" {
            let safari = SFSafariViewController(url: url)
            safari.preferredControlTintColor = Palette.accent
            vc.present(safari, animated: true)
        } else {
            UIApplication.shared.open(url)
        }
    }

    func rowView(_ view: RowView, imageFor reference: String, into imageView: UIImageView) {
        imageLoader?(reference, imageView)
    }

    func rowView(_ view: RowView, openImage reference: String, from imageView: UIImageView) {
        let load = imageFetcher?(reference)
        guard imageView.image != nil || load != nil, let vc = findViewController() else { return }
        vc.present(ImageViewer(image: imageView.image, load: load, source: imageView), animated: true)
    }

    func rowView(_ view: RowView, perform action: CardAction) {
        onCardAction?(action)
    }

    func rowView(_ view: RowView, visualFor id: String) -> UIView? {
        if let live = visuals[id] { return live }
        guard let session = engine.visual(id: id) else { return nil }
        let live = VisualView(session: session, scale: traitCollection.displayScale)
        live.openURL = { [weak self, weak live] url in
            guard let self, let row = live?.superview as? RowView else { return }
            self.rowView(row, open: url)
        }
        if let onVisualSend { live.onSend = onVisualSend }
        live.onEditing = { [weak self, weak live] room in
            guard let self, let live else { return }
            self.setNeedsLayout()
            guard let room else { return self.edited = nil }
            self.edited = (live, room)
            self.heldKey = nil
            self.releaseFollow()
            self.revealField()
        }
        visuals[id] = live
        return live
    }

    func rowView(_ view: RowView, pageFor id: String, deviceId: String, path: String) -> UIView? {
        if let i = pages.firstIndex(where: { $0.id == id }) {
            let live = pages.remove(at: i)
            pages.append(live)
            return live.view
        }
        let page = HtmlPageView(load: htmlLoader?(deviceId, path))
        page.onHeight = { [weak self] height in self?.engine.setHtmlHeight(id: id, height: Float(height)) }
        page.openURL = { [weak self, weak page] url in
            guard let self, let row = page?.superview as? RowView else { return }
            self.rowView(row, open: url)
        }
        page.onQuote = pageQuote(row: view.key)
        pagePicks?.attach(page, card: id)
        pages.append((id, page))
        if pages.count > maxPages, let i = pages.firstIndex(where: { $0.view.superview == nil || $0.view.superview?.isHidden == true }) {
            pages.remove(at: i)
        }
        return page
    }

    func rowView(_ view: RowView, expandPage title: String, id: String, deviceId: String, path: String) {
        guard let vc = findViewController() else { return }
        let sheet = HtmlSheetViewController(title: title, load: htmlLoader?(deviceId, path)) { [weak self, weak view] url in
            guard let self, let view else { return }
            self.rowView(view, open: url)
        }
        sheet.attach(picks: pagePicks, card: id, onQuote: pageQuote(row: view.key))
        let nav = UINavigationController(rootViewController: sheet)
        nav.modalPresentationStyle = .pageSheet
        nav.sheetPresentationController?.prefersGrabberVisible = true
        vc.present(nav, animated: true)
    }

    func rowView(_ view: RowView, pictureFor stage: ControlStage) -> UIView {
        let turn = stage.turn
        let live = runs[turn] ?? {
            let live = ControlPictureView()
            live.load = { [weak self] seq in await self?.runPicture?(turn, seq) }
            live.addAction(UIAction { [weak self, weak live] _ in
                guard let live else { return }
                self?.onRunOpen?(turn, live)
            }, for: .touchUpInside)
            runs[turn] = live
            return live
        }()
        live.show(stage)
        return live
    }

    func rowView(_ view: RowView, foldRun open: Bool, live: Bool) {
        pendingFold = nil
        guard live else { return engine.toggle(key: view.key) }
        engine.setControlHidden(hidden: open)
        onRunHidden?(open)
    }

    func rowViewStopRun(_ view: RowView) { onRunStop?() }

    private func pageQuote(row key: UInt64) -> ((String) -> Void)? {
        onQuote.map { quote in { quote(Quote(text: $0, whole: false, place: .init(key: key, words: nil))) } }
    }

    // A page and a visual's field keep their own long press (text selection and its menu, "Quote in reply" among them):
    // the row's context menu, starting there, would cancel it.
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        if event?.type == .touches {
            var view = hit
            while let v = view, !(v is HtmlPageView || v is VisualFieldView) { view = v.superview }
            for g in menuGestures where g.isEnabled != (view == nil) { g.isEnabled = view == nil }
        }
        return hit
    }

    fileprivate func row(at point: CGPoint) -> RowView? {
        visible.values.first { !$0.isHidden && $0.frame.contains(point) }
    }
}

extension TranscriptListView: UIContextMenuInteractionDelegate {
    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, configurationForMenuAtLocation location: CGPoint) -> UIContextMenuConfiguration? {
        guard let row = row(at: location), let model = row.model, let frame = current,
              let index = frame.indexOf(key: model.display.key)
        else { return nil }
        let block = model.display.copyText
        return UIContextMenuConfiguration(identifier: NSNumber(value: model.display.key), previewProvider: nil) { _ in
            var actions: [UIMenuElement] = []
            if !block.isEmpty {
                actions.append(UIAction(title: "Copy", image: UIImage(systemName: "doc.on.doc")) { _ in
                    UIPasteboard.general.string = block
                })
            }
            let blocks = frame.messageBlocks(index: index)
            let message = blocks.isEmpty ? block : blocks.map(\.text).joined(separator: "\n\n")
            if message != block {
                actions.append(UIAction(title: "Copy Message", image: UIImage(systemName: "doc.on.clipboard")) { _ in
                    UIPasteboard.general.string = message
                })
            }
            let user = frame.placement(index: index)?.kind == .user
            if let onQuote = self.onQuote {
                let image = UIImage(systemName: "text.quote")
                if !block.isEmpty {
                    actions.append(UIAction(title: user ? "Quote message" : "Quote this paragraph", image: image) { _ in
                        onQuote(Quote(text: block, whole: false, place: .init(key: model.display.key, words: block)))
                    })
                }
                if message != block {
                    actions.append(UIAction(title: user ? "Quote whole message" : "Quote whole reply", image: image) { _ in
                        onQuote(Quote(text: message, whole: true, place: blocks.first.map { .init(key: $0.key, words: $0.text) }))
                    })
                }
            }
            if !message.isEmpty {
                actions.append(UIAction(title: "Select Text", image: UIImage(systemName: "character.cursor.ibeam")) { [weak self] _ in
                    self?.presentSelection(message, blocks: blocks)
                })
            }
            if let offer = frame.branch(index: index) {
                let blocked = self.branchBlocked
                let perform = self.onBranch
                let item = UIDeferredMenuElement.uncached { complete in
                    Task { @MainActor in
                        let reason = await blocked?(offer.rewind)
                        let action = UIAction(
                            title: offer.title,
                            subtitle: reason,
                            image: UIImage(systemName: offer.rewind ? "arrow.counterclockwise" : "arrow.triangle.branch"),
                            attributes: reason != nil ? .disabled : (offer.rewind ? .destructive : [])
                        ) { _ in perform?(offer) }
                        complete([action])
                    }
                }
                actions.append(UIMenu(options: .displayInline, children: [item]))
            }
            return actions.isEmpty ? nil : UIMenu(children: actions)
        }
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, previewForHighlightingMenuWithConfiguration configuration: UIContextMenuConfiguration) -> UITargetedPreview? {
        guard let key = (configuration.identifier as? NSNumber)?.uint64Value, let row = visible[key] else { return nil }
        let params = UIPreviewParameters()
        params.backgroundColor = Palette.background
        params.visiblePath = UIBezierPath(roundedRect: row.bounds.insetBy(dx: 8, dy: 0), cornerRadius: 16)
        row.lifted = true
        return UITargetedPreview(view: row, parameters: params)
    }

    func contextMenuInteraction(_ interaction: UIContextMenuInteraction, willEndFor configuration: UIContextMenuConfiguration, animator: (any UIContextMenuInteractionAnimating)?) {
        let lower: () -> Void = { [weak self] in self?.visible.values.forEach { $0.lifted = false } }
        if let animator { animator.addCompletion(lower) } else { lower() }
    }

    private func presentSelection(_ text: String, blocks: [MessageBlock]) {
        guard let vc = findViewController() else { return }
        let sheet = SelectTextViewController(text: text)
        if let onQuote {
            sheet.onQuote = { selected, at in
                var start = 0
                var place: Quote.Place?
                for block in blocks {
                    let length = (block.text as NSString).length
                    if at < start + length {
                        let from = max(0, at - start)
                        let count = min(length - from, at + (selected as NSString).length - start - from)
                        if count > 0 { place = .init(key: block.key, words: (block.text as NSString).substring(with: NSRange(location: from, length: count))) }
                        break
                    }
                    start += length + 2
                }
                onQuote(Quote(text: selected, whole: false, place: place))
            }
        }
        vc.present(UINavigationController(rootViewController: sheet), animated: true)
    }
}

extension UIView {
    func findViewController() -> UIViewController? {
        var r: UIResponder? = self
        while let next = r?.next {
            if let vc = next as? UIViewController { return vc }
            r = next
        }
        return nil
    }
}

/// Full-text selection for a message (the transcript itself is paint-only).
final class SelectTextViewController: UIViewController, UITextViewDelegate {
    private let text: String
    private let mono: Bool
    /// The words selected and where they start in the text.
    var onQuote: ((String, Int) -> Void)?

    init(text: String, title: String = "Select Text", subtitle: String? = nil, mono: Bool = false) {
        self.text = text
        self.mono = mono
        super.init(nibName: nil, bundle: nil)
        self.title = title
        navigationItem.subtitle = subtitle
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        let tv = UITextView()
        tv.text = text
        tv.isEditable = false
        tv.font = mono ? Fonts.ui(.mono, 14) : Fonts.ui(.sans, UIFontMetrics(forTextStyle: .body).scaledValue(for: 16.5))
        tv.textColor = Palette.text
        tv.backgroundColor = .clear
        tv.textContainerInset = UIEdgeInsets(top: 16, left: 14, bottom: 32, right: 14)
        tv.frame = view.bounds
        tv.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        tv.delegate = self
        view.addSubview(tv)
        navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak self] _ in
            self?.dismiss(animated: true)
        })
        if !mono { DispatchQueue.main.async { tv.selectAll(nil) } }
    }

    func textView(_ textView: UITextView, editMenuForTextIn range: NSRange, suggestedActions: [UIMenuElement]) -> UIMenu? {
        guard let onQuote, range.length > 0 else { return nil }
        let selected = (textView.text as NSString).substring(with: range)
        let quote = UIAction(title: "Quote in reply", image: UIImage(systemName: "text.quote")) { [weak self] _ in
            onQuote(selected, range.location)
            self?.dismiss(animated: true)
        }
        return UIMenu(children: [quote] + suggestedActions)
    }
}

enum PastedTextPreviewer {
    static func present(text: String, reference: String, from vc: UIViewController) {
        let info = pastedTextPreview(reference: reference, text: text)
        let sheet = SelectTextViewController(text: text, title: info.title, subtitle: info.subtitle, mono: true)
        vc.present(UINavigationController(rootViewController: sheet), animated: true)
    }
}

final class BadgeCardViewController: UIViewController {
    private let card: BadgeCard

    init(card: BadgeCard) {
        self.card = card
        super.init(nibName: nil, bundle: nil)
        title = card.title
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Palette.background
        let scroll = UIScrollView()
        scroll.frame = view.bounds
        scroll.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(scroll)
        let stack = UIStackView()
        stack.axis = .vertical
        stack.spacing = 8
        stack.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 12),
            stack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -24),
            stack.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor, constant: 14),
            stack.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor, constant: -14),
        ])
        for row in card.details { stack.addArrangedSubview(Self.row(row)) }
        navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak self] _ in
            self?.dismiss(animated: true)
        })
    }

    private static func row(_ row: BadgeCardRow) -> UIView {
        let box = UIView()
        box.backgroundColor = Palette.chip
        box.layer.cornerRadius = 8
        let rule = UIView()
        rule.backgroundColor = Palette.accent.withAlphaComponent(0.35)
        rule.layer.cornerRadius = 1
        let location = UILabel()
        location.font = Fonts.ui(.mono, 11)
        location.textColor = Palette.tertiary
        location.lineBreakMode = .byTruncatingMiddle
        location.text = row.tag.map { "\(row.location)  \($0)" } ?? row.location
        let body = UILabel()
        body.font = Fonts.ui(.sans, UIFontMetrics(forTextStyle: .body).scaledValue(for: 14))
        body.textColor = Palette.text
        body.numberOfLines = 0
        body.text = row.body
        for v in [rule, location, body] {
            v.translatesAutoresizingMaskIntoConstraints = false
            box.addSubview(v)
        }
        NSLayoutConstraint.activate([
            rule.leadingAnchor.constraint(equalTo: box.leadingAnchor, constant: 8),
            rule.topAnchor.constraint(equalTo: box.topAnchor, constant: 8),
            rule.bottomAnchor.constraint(equalTo: box.bottomAnchor, constant: -8),
            rule.widthAnchor.constraint(equalToConstant: 2),
            location.leadingAnchor.constraint(equalTo: rule.trailingAnchor, constant: 8),
            location.trailingAnchor.constraint(equalTo: box.trailingAnchor, constant: -10),
            location.topAnchor.constraint(equalTo: box.topAnchor, constant: 8),
            body.leadingAnchor.constraint(equalTo: location.leadingAnchor),
            body.trailingAnchor.constraint(equalTo: location.trailingAnchor),
            body.topAnchor.constraint(equalTo: location.bottomAnchor, constant: 4),
            body.bottomAnchor.constraint(equalTo: box.bottomAnchor, constant: -8),
        ])
        return box
    }
}
