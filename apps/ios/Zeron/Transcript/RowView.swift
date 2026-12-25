import UIKit

/// A sheet of a `RowPaper`: one band of one layer.
final class RowCanvas: UIView {
    var model: RowModel?
    var place = (layer: 0, band: 0)
    var pass: RowModel.Pass = .all
    var phase: CGFloat = 0

    override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false
        backgroundColor = .clear
        contentMode = .topLeft
        layer.drawsAsynchronously = true
        isUserInteractionEnabled = false
    }

    required init?(coder: NSCoder) { fatalError() }

    override func draw(_ rect: CGRect) {
        guard let model, let ctx = UIGraphicsGetCurrentContext() else { return }
        let state = Signposts.transcript.beginInterval("draw-row")
        defer { Signposts.transcript.endInterval("draw-row", state) }
        TranscriptPerf.time(.draw, amount: Double(bounds.width * bounds.height)) {
            ctx.translateBy(x: 0, y: -frame.minY - phase)
            model.draw(layer: place.layer, band: place.band, in: ctx, traits: traitCollection, hairline: 1 / max(1, traitCollection.displayScale), pass: pass)
        }
    }

    override func traitCollectionDidChange(_ previous: UITraitCollection?) {
        super.traitCollectionDidChange(previous)
        if model != nil, previous?.userInterfaceStyle != traitCollection.userInterfaceStyle { setNeedsDisplay() }
    }
}

protocol RowViewDelegate: AnyObject {
    func rowView(_ view: RowView, toggle key: UInt64)
    func rowView(_ view: RowView, toggleDetail detail: UInt64, open: Bool)
    func rowView(_ view: RowView, open url: URL)
    func rowView(_ view: RowView, imageFor reference: String, into imageView: UIImageView)
    func rowView(_ view: RowView, openImage reference: String, from imageView: UIImageView)
    func rowView(_ view: RowView, perform action: CardAction)
    /// The live view for an agent visual (kept across row reuse).
    func rowView(_ view: RowView, visualFor id: String) -> UIView?
    func rowView(_ view: RowView, perform action: String)
    func rowView(_ view: RowView, pageFor id: String, deviceId: String, path: String) -> UIView?
    func rowView(_ view: RowView, expandPage title: String, id: String, deviceId: String, path: String)
    /// The live picture of a run (kept across row reuse).
    func rowView(_ view: RowView, pictureFor stage: ControlStage) -> UIView
    func rowView(_ view: RowView, foldRun open: Bool, live: Bool)
    func rowViewStopRun(_ view: RowView)
    /// A subagent card was tapped: its transcript doc, title, and whether it
    /// still runs.
    func rowView(_ view: RowView, openSubagent docId: String, title: String, running: Bool)
}

final class RowView: UIView {
    private(set) var model: RowModel?
    private let canvas = RowPaper()
    private let fresh = RowPaper()
    private var scrollers: [UIScrollView] = []
    private var papers: [RowPaper] = []
    private var widgetViews: [UIView] = []
    private var textElement: UIAccessibilityElement?
    private lazy var stopRun: UIControl = {
        let b = ToolToggleControl()
        b.accessibilityTraits = .button
        b.accessibilityLabel = "Stop"
        b.accessibilityIdentifier = "control-stop"
        b.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            UIImpactFeedbackGenerator(style: .medium).impactOccurred()
            self.delegate?.rowViewStopRun(self)
        }, for: .touchUpInside)
        return b
    }()

    override var accessibilityElements: [Any]? {
        get {
            textElement?.accessibilityFrameInContainerSpace = bounds
            // Controls and links first: accessibility hit-testing takes the
            // first match, and the row's text element spans the whole row.
            return widgetViews.filter { $0 is UIControl || $0 is VisualView || $0 is HtmlPageView || $0.gestureRecognizers?.isEmpty == false }
                + positionedLinkElements()
                + (textElement.map { [$0] } ?? [])
        }
        set {}
    }

    private var linkElements: [(element: UIAccessibilityElement, hit: LinkHit)] = []

    private func rebuildLinkElements(_ d: RowDisplay) {
        linkElements = d.links.map { l in
            let e = UIAccessibilityElement(accessibilityContainer: self)
            let url = URL(string: l.url)
            // A caption over a message between chats opens the other chat.
            let file = url?.scheme == "zeron-file-card" ? URLComponents(string: l.url)?.queryItems?.first(where: { $0.name == "name" })?.value : nil
            e.accessibilityLabel = file ?? (url?.scheme == "zeron-chat" ? "Open chat" : url?.scheme == "zeron-agent" ? "Open subagent" : url?.host() ?? l.url)
            e.accessibilityValue = l.url
            e.accessibilityTraits = .link
            e.accessibilityIdentifier = "transcript-link"
            return (e, l)
        }
    }

    private func positionedLinkElements() -> [UIAccessibilityElement] {
        linkElements.compactMap { e, l in
            var r = CGRect(x: CGFloat(l.x), y: CGFloat(l.y), width: CGFloat(l.w), height: CGFloat(l.h))
            if let s = l.scroller {
                guard Int(s) < scrollers.count else { return nil }
                let sv = scrollers[Int(s)]
                r = r.offsetBy(dx: sv.frame.minX - sv.contentOffset.x, dy: sv.frame.minY)
            }
            e.accessibilityFrameInContainerSpace = r
            return e
        }
    }
    weak var delegate: RowViewDelegate?
    private var uploadRings: [UploadRingView] = []
    var uploadProgress: Double? {
        didSet { if uploadProgress != oldValue { uploadRings.forEach { $0.progress = uploadProgress } } }
    }
    override var isHidden: Bool {
        didSet { if isHidden != oldValue { updateVisuals() } }
    }
    /// The part of the row near the screen, in its own points. A row out of the list has none and holds no picture.
    var near: ClosedRange<CGFloat>? {
        didSet { if near != oldValue { layNear() } }
    }
    /// While its menu lifts it off the list, it shows itself whole.
    var lifted = false {
        didSet { if lifted != oldValue { layNear() } }
    }

    private func layNear() {
        let near = lifted ? 0...CGFloat(model?.display.height ?? 0) : near
        canvas.near = near
        fresh.near = near
        for (scroller, paper) in zip(scrollers, papers) {
            paper.near = near.map { ($0.lowerBound - scroller.frame.minY)...($0.upperBound - scroller.frame.minY) }
        }
    }

    private func updateVisuals() {
        for case let visual as VisualView in widgetViews where visual.superview === self {
            visual.active = !isHidden
        }
    }

    var key: UInt64 { model?.display.key ?? 0 }
    var version: UInt64 { model?.display.version ?? 0 }
    var kind: RowKind = .markdown

    override init(frame: CGRect) {
        super.init(frame: frame)
        addSubview(canvas)
        addSubview(fresh)
        fresh.isHidden = true
        clipsToBounds = false
    }

    required init?(coder: NSCoder) { fatalError() }

    func configure(_ model: RowModel, kind: RowKind) {
        let previous = self.model?.display
        let grew = previous.map { $0.key == model.display.key && model.display.text.hasPrefix($0.text) && model.display.text.count > $0.text.count } ?? false
        let veilFrom = grew ? UInt32((previous?.text ?? "").utf16.count) : 0
        self.model = model
        self.kind = kind
        let d = model.display
        let bounds = CGRect(x: 0, y: 0, width: CGFloat(d.width), height: CGFloat(d.height))
        canvas.frame = bounds
        if previous?.key != d.key {
            canvas.ends = bounds.height
            fresh.ends = bounds.height
        }
        if grew, !UIAccessibility.isReduceMotionEnabled {
            canvas.show(model, layer: 0, pass: .settled(veilFrom: veilFrom))
            fresh.frame = bounds
            fresh.show(model, layer: 0, pass: .fresh(veilFrom: veilFrom))
            fresh.isHidden = false
            fresh.layer.removeAllAnimations()
            fresh.alpha = 0
            UIView.animate(withDuration: 0.22, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) {
                self.fresh.alpha = 1
            } completion: { [weak self] done in
                guard done, let self, self.model === model else { return }
                self.canvas.show(model, layer: 0, pass: .all)
                self.fresh.isHidden = true
                self.fresh.clear()
            }
        } else {
            canvas.show(model, layer: 0, pass: .all)
            fresh.isHidden = true
            fresh.clear()
        }
        let element = UIAccessibilityElement(accessibilityContainer: self)
        element.accessibilityLabel = kind == .user ? "You: \(d.copyText)" : (d.copyText.isEmpty ? d.text : d.copyText)
        element.accessibilityIdentifier = switch kind {
        case .user: "row-user"
        case .markdown: "row-markdown"
        case .tools: "row-tools"
        case .chip: "row-chip"
        case .notice: "row-notice"
        case .image: "row-image"
        case .working: "row-working"
        case .card: "row-card"
        case .visual: "row-visual"
        case .html: "row-html"
        case .control: "row-control"
        }
        element.accessibilityTraits = .staticText
        element.accessibilityFrameInContainerSpace = bounds
        textElement = element
        rebuildLinkElements(d)
        while scrollers.count < d.scrollers.count {
            let s = FadingScrollView()
            s.showsHorizontalScrollIndicator = false
            s.showsVerticalScrollIndicator = false
            s.alwaysBounceHorizontal = false
            s.alwaysBounceVertical = false
            s.contentInsetAdjustmentBehavior = .never
            s.scrollsToTop = false
            s.clipsToBounds = true
            let paper = RowPaper()
            s.addSubview(paper)
            insertSubview(s, aboveSubview: scrollers.last ?? fresh)
            scrollers.append(s)
            papers.append(paper)
        }
        for (i, s) in scrollers.enumerated() {
            guard i < d.scrollers.count else {
                s.isHidden = true
                papers[i].clear()
                continue
            }
            let info = d.scrollers[i]
            s.isHidden = false
            s.frame = CGRect(x: CGFloat(info.x), y: CGFloat(info.y), width: CGFloat(info.w), height: CGFloat(info.h))
            s.contentSize = CGSize(width: CGFloat(info.contentWidth), height: CGFloat(info.h))
            let was = previous.flatMap { $0.key == d.key && i < $0.scrollers.count ? $0.scrollers[i] : nil }
            // The same block, or that block with more in it, stays where the person moved it.
            if was.map({ $0.y != info.y || $0.w != info.w || $0.contentWidth > info.contentWidth }) ?? true { s.contentOffset = .zero }
            s.layer.cornerRadius = 0
            papers[i].frame = CGRect(x: 0, y: 0, width: CGFloat(info.contentWidth), height: CGFloat(info.h))
            if was == nil { papers[i].ends = CGFloat(info.h) }
            papers[i].show(model, layer: i + 1, pass: .all)
        }
        layNear()
        TranscriptPerf.time(.widgets, amount: Double(widgetsBuilt)) { layoutWidgets(d) }
    }

    private(set) var widgetsBuilt = 0
    /// What `widgetViews` were laid out for.
    private var laid: (key: UInt64, textSize: UIContentSizeCategory, height: Float, widgets: [Widget]) = (0, .unspecified, 0, [])

    private func host(_ w: Widget) -> UIView {
        w.scroller.flatMap { Int($0) < scrollers.count ? scrollers[Int($0)] : nil } ?? self
    }

    /// Whether the live `view` of `old` can stand for `new` in the same row: it shows what `new` says, and its press,
    /// its menu and its motion go on.
    private func carry(_ view: UIView, _ old: Widget, to new: Widget, _ d: RowDisplay) -> Bool {
        guard view.superview === host(new), old.scroller == new.scroller else { return false }
        switch (old.kind, new.kind) {
        case let (.visual(was), .visual(id)):
            return was == id && delegate?.rowView(self, visualFor: id) === view
        case let (.htmlRender(was, _, _, _), .htmlRender(id, deviceId, path, scrolls)):
            guard was == id, delegate?.rowView(self, pageFor: id, deviceId: deviceId, path: path) === view else { return false }
            (view as? HtmlPageView)?.scrolls = scrolls
            return true
        case let (.controlPicture(was), .controlPicture(stage)):
            return was.turn == stage.turn && delegate?.rowView(self, pictureFor: stage) === view
        case (.copyCode, .copyCode):
            (view as? CopyButton)?.payload = new.payload ?? ""
            return true
        case (.shimmer, .shimmer):
            guard view.isHidden == UIAccessibility.isReduceMotionEnabled else { return false }
            (view as? ShimmerView)?.show(model!, at: Self.rect(new))
            return true
        case let (.working(_, _, _, was), .working(sinceMs, word, rate, divider)):
            guard was == divider else { return false }
            (view as? WorkingIndicatorView)?.show(since: sinceMs.map { Date(timeIntervalSince1970: Double($0) / 1000) }, word: word, rate: rate)
            return true
        case (.toolToggle, .toolToggle) where old.kind == new.kind:
            view.accessibilityValue = new.payload
            return true
        case let (.toolRail, .toolRail(trunkX, bend, branchEnd, rowMid, tops, heights)):
            guard old.payload == new.payload, let rail = view as? ToolRailView else { return false }
            return old.kind == new.kind || rail.grow(trunkX: trunkX, bend: bend, branchEnd: branchEnd, rowMid: rowMid, tops: tops, heights: heights)
        case let (.image(was), .image(reference)):
            guard was == reference, old.w == new.w, old.h == new.h, let image = view as? UIImageView else { return false }
            if image.image == nil { delegate?.rowView(self, imageFor: reference, into: image) }
            uploadRings += image.subviews.compactMap { $0 as? UploadRingView }
            return true
        case (.icon, .icon):
            return old.kind == new.kind && old.h == new.h
        default:
            return old.kind == new.kind && old.payload == new.payload
        }
    }

    private static func rect(_ w: Widget) -> CGRect {
        CGRect(x: CGFloat(w.x), y: CGFloat(w.y), width: CGFloat(w.w), height: CGFloat(w.h))
    }

    /// The live views that stay, by their place among the new widgets. A batch adds calls at the end of a group or changes
    /// one of them, so the views before and after that keep their order.
    private func carried(_ d: RowDisplay) -> [UIView?] {
        var kept = [UIView?](repeating: nil, count: d.widgets.count)
        guard laid.key == d.key, laid.textSize == traitCollection.preferredContentSizeCategory, laid.widgets.count == widgetViews.count else { return kept }
        func carry(_ i: Int, _ j: Int) -> Bool {
            guard self.carry(widgetViews[i], laid.widgets[i], to: d.widgets[j], d) else { return false }
            kept[j] = widgetViews[i]
            let rect = Self.rect(d.widgets[j])
            if Self.rect(laid.widgets[i]) != rect { widgetViews[i].frame = rect }
            return true
        }
        var head = 0
        while head < min(widgetViews.count, kept.count), carry(head, head) { head += 1 }
        var tail = 1
        while tail <= min(widgetViews.count, kept.count) - head, carry(widgetViews.count - tail, kept.count - tail) { tail += 1 }
        return kept
    }

    private func layoutWidgets(_ d: RowDisplay) {
        widgetsBuilt = 0
        uploadRings.removeAll()
        let kept = carried(d)
        let stay = Set(kept.compactMap { $0.map(ObjectIdentifier.init) })
        for v in widgetViews where !stay.contains(ObjectIdentifier(v)) && (v.superview === self || scrollers.contains(where: { $0 === v.superview })) {
            v.removeFromSuperview()
        }
        widgetViews.removeAll(keepingCapacity: true)
        let resized = laid.key != d.key || laid.height != d.height
        laid = (d.key, traitCollection.preferredContentSizeCategory, d.height, d.widgets)
        for (i, w) in d.widgets.enumerated() {
            let rect = Self.rect(w)
            let host = host(w)
            if let view = kept[i] {
                widgetViews.append(view)
                continue
            }
            let view: UIView
            switch w.kind {
            case .copyCode:
                let b = CopyButton(payload: w.payload ?? "")
                view = b
            case let .disclosure(expanded):
                let b = DisclosureControl(expanded: expanded, chevron: false)
                b.addAction(UIAction { [weak self] _ in
                    guard let self else { return }
                    self.delegate?.rowView(self, toggle: d.key)
                }, for: .touchUpInside)
                view = b
            case let .toolStatus(running, failed):
                view = ToolStatusView(running: running, failed: failed)
            case let .image(reference):
                let iv = UIImageView()
                iv.contentMode = .scaleAspectFill
                iv.clipsToBounds = true
                iv.layer.cornerRadius = min(rect.width, rect.height) > 120 ? 14 : 12
                iv.layer.cornerCurve = .continuous
                iv.isUserInteractionEnabled = true
                iv.accessibilityTraits = .image
                iv.accessibilityIdentifier = reference
                iv.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(openImage(_:))))
                delegate?.rowView(self, imageFor: reference, into: iv)
                if reference.hasPrefix("pending://") {
                    iv.frame = rect
                    let ring = UploadRingView(frame: CGRect(origin: .zero, size: rect.size))
                    ring.autoresizingMask = [.flexibleWidth, .flexibleHeight]
                    ring.progress = uploadProgress
                    iv.addSubview(ring)
                    uploadRings.append(ring)
                }
                view = iv
            case .spinner:
                view = StatusGlyph(.spinner)
            case let .working(sinceMs, word, rate, divider):
                view = WorkingIndicatorView(since: sinceMs.map { Date(timeIntervalSince1970: Double($0) / 1000) }, word: word, rate: rate, divider: divider)
            case let .detail(title):
                let b = UIControl()
                b.accessibilityLabel = "\(title) details"
                b.accessibilityTraits = .button
                let payload = w.payload ?? ""
                b.addAction(UIAction { [weak self] _ in
                    guard let vc = self?.findViewController() else { return }
                    let sheet = UINavigationController(rootViewController: SelectTextViewController(text: payload, title: title, mono: true))
                    if let s = sheet.sheetPresentationController { s.detents = [.medium(), .large()]; s.prefersGrabberVisible = true }
                    vc.present(sheet, animated: true)
                }, for: .touchUpInside)
                view = b
            case let .icon(name, color):
                let iv: UIImageView
                if name.hasPrefix("mark-") {
                    iv = UIImageView(image: BrandMarks.image(for: String(name.dropFirst(5)), side: rect.height))
                    iv.contentMode = .scaleAspectFit
                } else if let asset = RowView.asset(name) {
                    iv = UIImageView(image: asset)
                    iv.contentMode = .scaleAspectFit
                } else {
                    iv = UIImageView(image: UIImage(systemName: name, withConfiguration: UIImage.SymbolConfiguration(pointSize: rect.height * 0.8, weight: .medium)))
                    iv.contentMode = .center
                }
                iv.tintColor = Palette.color(color)
                view = iv
            case let .chevron(expanded):
                view = ToolChevronView(key: d.key, expanded: expanded)
            case let .toolRail(trunkX, bend, branchEnd, rowMid, tops, heights):
                let live = d.widgets.contains { if case .shimmer = $0.kind { return true } else { return false } }
                let nested = w.payload.flatMap { UInt64($0) }
                let rail = ToolRailView(key: nested ?? d.key, trunkX: trunkX, bend: bend, branchEnd: branchEnd, rowMid: rowMid, tops: tops, heights: heights, rowWidth: CGFloat(d.width) - rect.minX, live: live)
                view = rail
            case let .toolToggle(detail, open):
                let b = ToolToggleControl()
                b.accessibilityTraits = .button
                b.accessibilityLabel = open ? "Hide details" : "Show details"
                b.accessibilityValue = w.payload
                b.addAction(UIAction { [weak self] _ in
                    guard let self else { return }
                    UISelectionFeedbackGenerator().selectionChanged()
                    self.delegate?.rowView(self, toggleDetail: detail, open: open)
                }, for: .touchUpInside)
                view = b
            case let .open(url, label):
                let b = ToolToggleControl()
                b.accessibilityTraits = .button
                b.accessibilityLabel = label
                b.accessibilityIdentifier = "transcript-open-file"
                b.addAction(UIAction { [weak self] _ in
                    guard let self, let url = URL(string: url) else { return }
                    self.delegate?.rowView(self, open: url)
                }, for: .touchUpInside)
                view = b
            case let .action(action, label):
                var c = UIButton.Configuration.filled()
                c.title = label
                c.cornerStyle = .capsule
                c.baseBackgroundColor = Palette.color(.dangerSoft)
                c.baseForegroundColor = Palette.background
                c.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 12, bottom: 0, trailing: 12)
                c.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { a in
                    var a = a
                    a.font = Fonts.ui(.sansSemibold, 14)
                    return a
                }
                let b = UIButton(configuration: c, primaryAction: UIAction { [weak self] _ in
                    guard let self else { return }
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    self.delegate?.rowView(self, perform: action)
                })
                b.accessibilityIdentifier = "transcript-action-\(action)"
                view = b
            case let .subagent(docId, title, running, failed):
                let card = SubagentCardControl()
                card.accessibilityTraits = .button
                card.accessibilityLabel = "Subagent: \(title)"
                card.accessibilityValue = running ? "Working" : failed ? "Failed" : "Done"
                card.accessibilityIdentifier = "subagent-card"
                card.isEnabled = docId != nil
                if let docId {
                    card.addAction(UIAction { [weak self] _ in
                        guard let self else { return }
                        UIImpactFeedbackGenerator(style: .light).impactOccurred()
                        self.delegate?.rowView(self, openSubagent: docId, title: title, running: running)
                    }, for: .touchUpInside)
                }
                view = card
            case .shimmer:
                view = ShimmerView(model: model!, rect: rect)
            case let .cardButton(action):
                let b = CardButtonControl(action: action, label: w.payload ?? "")
                b.addAction(UIAction { [weak self, weak b] _ in
                    guard let self else { return }
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    if case .copyText = action { b?.flashCopied() }
                    self.delegate?.rowView(self, perform: action)
                }, for: .touchUpInside)
                view = b
            case let .visual(id):
                view = delegate?.rowView(self, visualFor: id) ?? UIView()
                (view as? VisualView)?.active = !isHidden
            case let .htmlRender(id, deviceId, path, scrolls):
                view = delegate?.rowView(self, pageFor: id, deviceId: deviceId, path: path) ?? UIView()
                (view as? HtmlPageView)?.scrolls = scrolls
            case let .controlPicture(stage):
                view = delegate?.rowView(self, pictureFor: stage) ?? UIView()
            case let .controlFold(open, live):
                let b = ToolToggleControl()
                b.accessibilityTraits = .button
                b.accessibilityLabel = open ? "Hide" : "Show"
                b.accessibilityIdentifier = "control-fold"
                b.addAction(UIAction { [weak self] _ in
                    guard let self else { return }
                    UISelectionFeedbackGenerator().selectionChanged()
                    self.delegate?.rowView(self, foldRun: open, live: live)
                }, for: .touchUpInside)
                view = b
            case .controlStop:
                view = stopRun
            case let .htmlExpand(id, deviceId, path, title):
                let b = UIButton(type: .system)
                b.setImage(TaskGlyph.asset("tool-expand-arrows", side: 13), for: .normal)
                b.tintColor = Palette.tertiary
                b.accessibilityLabel = "Expand page"
                b.accessibilityIdentifier = "html-render-expand"
                b.addAction(UIAction { [weak self] _ in
                    guard let self else { return }
                    self.delegate?.rowView(self, expandPage: title, id: id, deviceId: deviceId, path: path)
                }, for: .touchUpInside)
                view = b
            }
            widgetsBuilt += 1
            view.frame = rect
            if let above = kept[i...].first(where: { $0?.superview === host }) ?? nil {
                host.insertSubview(view, belowSubview: above)
            } else {
                host.addSubview(view)
            }
            widgetViews.append(view)
        }
        // The outer rail's mask covers the whole row; a script's own would replace it.
        let rail = zip(d.widgets, widgetViews).lazy.compactMap { w, v in w.payload == nil ? v as? ToolRailView : nil }.first
        guard resized || rail?.revealed != true else { return }
        rail?.revealed = true
        let reveal = rail.flatMap { $0.revealMask(origin: $0.frame.origin, bounds: CGRect(x: 0, y: 0, width: CGFloat(d.width), height: CGFloat(d.height))) }
        layer.mask = reveal?.mask
        if let reveal {
            DispatchQueue.main.asyncAfter(deadline: .now() + max(0, reveal.ends - CACurrentMediaTime()) + 0.05) { [weak self] in
                if self?.layer.mask === reveal.mask { self?.layer.mask = nil }
            }
        }
    }

    private static var assets: [String: UIImage?] = [:]

    static func asset(_ name: String) -> UIImage? {
        if let hit = assets[name] { return hit }
        if name.hasPrefix("brand:") {
            let image = BrandMarks.image(for: String(name.dropFirst("brand:".count)), side: 32)
            assets[name] = image
            return image
        }
        let image = (name.hasPrefix("tool-") || name.hasPrefix("fileicon-")) ? UIImage(named: name) : nil
        assets[name] = image
        return image
    }

    @objc private func openImage(_ tap: UITapGestureRecognizer) {
        guard let iv = tap.view as? UIImageView, let reference = iv.accessibilityIdentifier else { return }
        delegate?.rowView(self, openImage: reference, from: iv)
    }

    func link(at point: CGPoint) -> URL? {
        guard let d = model?.display else { return nil }
        for l in d.links {
            var p = point
            if let s = l.scroller, Int(s) < scrollers.count {
                let sv = scrollers[Int(s)]
                p = CGPoint(x: point.x - sv.frame.minX + sv.contentOffset.x, y: point.y - sv.frame.minY)
            }
            let r = CGRect(x: CGFloat(l.x), y: CGFloat(l.y), width: CGFloat(l.w), height: CGFloat(l.h)).insetBy(dx: -4, dy: -2)
            if r.contains(p) { return URL(string: l.url) }
        }
        return nil
    }
}

final class CopyButton: UIButton {
    var payload: String

    init(payload: String) {
        self.payload = payload
        super.init(frame: .zero)
        let config = UIImage.SymbolConfiguration(pointSize: 13, weight: .medium)
        setImage(UIImage(systemName: "square.on.square", withConfiguration: config), for: .normal)
        tintColor = Palette.tertiary
        accessibilityLabel = "Copy code"
        addAction(UIAction { [weak self] _ in self?.copy() }, for: .touchUpInside)
    }

    required init?(coder: NSCoder) { fatalError() }

    private func copy() {
        UIPasteboard.general.string = payload
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        let config = UIImage.SymbolConfiguration(pointSize: 13, weight: .semibold)
        setImage(UIImage(systemName: "checkmark", withConfiguration: config), for: .normal)
        tintColor = Palette.accent
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) { [weak self] in
            self?.setImage(UIImage(systemName: "square.on.square", withConfiguration: UIImage.SymbolConfiguration(pointSize: 13, weight: .medium)), for: .normal)
            self?.tintColor = Palette.tertiary
        }
    }
}

final class DisclosureControl: UIControl {
    init(expanded: Bool, chevron: Bool) {
        super.init(frame: .zero)
        accessibilityTraits = .button
        accessibilityLabel = expanded ? "Collapse" : "Expand"
        guard chevron else { return }
        let iv = UIImageView(image: UIImage(systemName: "chevron.right", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10, weight: .semibold)))
        iv.tintColor = Palette.tertiary
        iv.transform = expanded ? CGAffineTransform(rotationAngle: .pi / 2) : .identity
        iv.tag = 1
        addSubview(iv)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        if let iv = viewWithTag(1) {
            iv.sizeToFit()
            iv.center = CGPoint(x: bounds.width - 12, y: bounds.midY)
        }
    }

    override var isHighlighted: Bool {
        didSet { alpha = isHighlighted ? 0.5 : 1 }
    }
}

final class CardButtonControl: UIControl {
    private let label: String
    private var copied: UIView?

    init(action: CardAction, label: String) {
        self.label = label
        super.init(frame: .zero)
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityLabel = label
        accessibilityIdentifier = Self.identifier(action)
        layer.cornerCurve = .continuous
    }

    // The label is painted by the row canvas, so the check covers it instead of replacing it.
    func flashCopied() {
        copied?.removeFromSuperview()
        let cover = UIView(frame: bounds)
        cover.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        cover.isUserInteractionEnabled = false
        cover.backgroundColor = Palette.background
        cover.layer.cornerRadius = bounds.height / 2
        cover.clipsToBounds = true
        let wash = UIView(frame: cover.bounds)
        wash.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        wash.backgroundColor = Palette.color(.accentWash)
        cover.addSubview(wash)
        cover.layer.cornerCurve = .continuous
        cover.layer.borderWidth = 1
        cover.layer.borderColor = Palette.accent.cgColor
        let check = UIImageView(image: UIImage(systemName: "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 13, weight: .semibold)))
        check.tintColor = Palette.accent
        check.contentMode = .center
        check.frame = cover.bounds
        check.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        cover.addSubview(check)
        addSubview(cover)
        copied = cover
        accessibilityLabel = "Copied"
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { [weak self, weak cover] in
            guard let self, let cover, self.copied === cover else { return }
            UIView.animate(withDuration: 0.2, animations: { cover.alpha = 0 }) { _ in cover.removeFromSuperview() }
            self.copied = nil
            self.accessibilityLabel = self.label
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    static func identifier(_ action: CardAction) -> String {
        switch action {
        case let .consent(_, _, _, identifier): identifier
        case .enableComputer: "computer-denied-enable"
        case .openClaudeConfig: "card-open-claude-config"
        case .openClaudeStatus: "card-open-claude-status"
        case .openClaudePermissions: "card-open-claude-permissions"
        case .openUsage: "card-open-usage"
        case .openSettings: "card-open-settings"
        case .openDocs: "card-open-docs"
        case .compact: "card-compact"
        case let .pickModel(id, _): "card-model-\(id)"
        case .copyText: "card-copy"
        case .retryCard: "card-retry"
        case .openClaudeHooks: "card-open-claude-hooks"
        case .exportChat: "card-export-chat"
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        layer.cornerRadius = bounds.height / 2
    }

    override var isHighlighted: Bool {
        didSet { backgroundColor = isHighlighted ? Palette.text.withAlphaComponent(0.12) : nil }
    }
}

/// Tool state glyph: running mini spinner, failed cross, or a quiet check.
final class ToolStatusView: UIView {
    init(running: Bool, failed: Bool) {
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        if running {
            let grid = StatusGlyph(.spinner)
            grid.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            addSubview(grid)
        } else {
            let iv = UIImageView(image: UIImage(systemName: failed ? "xmark" : "checkmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 10, weight: .bold)))
            iv.tintColor = failed ? Palette.danger : Palette.tertiary
            iv.contentMode = .center
            iv.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            addSubview(iv)
        }
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        subviews.forEach { $0.frame = bounds }
    }
}

final class WorkingIndicatorView: UIView {
    private let grid: StatusGlyph
    private let label = UILabel()
    private let rules = [UIView(), UIView()]
    private var since: Date?
    private var word: String
    private var rate: String?
    private let divider: Bool
    private var timer: Timer?

    init(since: Date?, word: String, rate: String?, divider: Bool) {
        self.since = since
        self.word = word
        self.rate = rate
        self.divider = divider
        grid = StatusGlyph(divider ? .spinner : .trailer)
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        label.font = Fonts.ui(divider ? .sans : .sansMedium, UIFontMetrics(forTextStyle: .body).scaledValue(for: divider ? 11.5 : 13.5))
        label.textColor = Palette.secondary
        label.lineBreakMode = .byTruncatingTail
        addSubview(grid)
        addSubview(label)
        if divider {
            for rule in rules {
                rule.backgroundColor = Palette.hairline
                addSubview(rule)
            }
        }
        tick()
    }

    required init?(coder: NSCoder) { fatalError() }

    func show(since: Date?, word: String, rate: String?) {
        guard (since, word, rate) != (self.since, self.word, self.rate) else { return }
        (self.since, self.word, self.rate) = (since, word, rate)
        tick()
    }

    private func tick() {
        let secs = since.map { max(0, Int(Date().timeIntervalSince($0))) } ?? 0
        let text = NSMutableAttributedString(string: divider ? word : "\(word)…", attributes: [.font: label.font as Any, .foregroundColor: Palette.secondary])
        if divider, since != nil {
            text.append(NSAttributedString(string: " · \(NoticeLine.elapsed(secs))", attributes: [.font: label.font as Any, .foregroundColor: Palette.tertiary]))
        } else if secs > 0 {
            text.append(NSAttributedString(string: "  \(NoticeLine.elapsed(secs))", attributes: [.font: label.font as Any, .foregroundColor: Palette.tertiary]))
        }
        if let rate {
            let small = Fonts.ui(.sans, UIFontMetrics(forTextStyle: .body).scaledValue(for: 11))
            text.append(NSAttributedString(string: "  \(rate)", attributes: [.font: small, .foregroundColor: Palette.tertiary.withAlphaComponent(0.8)]))
        }
        label.attributedText = text
        label.sizeToFit()
        setNeedsLayout()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        timer?.invalidate()
        guard window != nil else { return }
        tick()
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in self?.tick() }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard divider else {
            grid.frame = CGRect(x: 0, y: (bounds.height - 14) / 2, width: 14, height: 14)
            label.frame = CGRect(x: 22, y: (bounds.height - label.bounds.height) / 2, width: label.bounds.width, height: label.bounds.height)
            return
        }
        let side: CGFloat = 12, gap: CGFloat = 10, glyph: CGFloat = 12
        let textW = min(label.bounds.width, bounds.width * 0.9 - glyph - 6)
        let content = glyph + 6 + textW
        let x = (bounds.width - content) / 2
        let mid = bounds.height / 2
        grid.frame = CGRect(x: x, y: mid - glyph / 2, width: glyph, height: glyph)
        label.frame = CGRect(x: x + glyph + 6, y: mid - label.bounds.height / 2, width: textW, height: label.bounds.height)
        rules[0].frame = CGRect(x: 0, y: mid, width: max(side, x - gap), height: 1)
        rules[1].frame = CGRect(x: min(bounds.width - side, x + content + gap), y: mid, width: max(side, bounds.width - x - content - gap), height: 1)
    }
}

final class UploadRingView: UIView {
    private let track = CAShapeLayer()
    private let arc = CAShapeLayer()
    private let label = UILabel()

    var progress: Double? {
        didSet {
            guard let p = progress else {
                UIView.animate(withDuration: 0.25) { self.alpha = 0 }
                return
            }
            if alpha < 1 { UIView.animate(withDuration: 0.2) { self.alpha = 1 } }
            arc.strokeEnd = CGFloat(max(0.02, min(1, p)))
            label.text = "\(Int((min(1, max(0, p)) * 100).rounded()))%"
            accessibilityValue = label.text
        }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        backgroundColor = UIColor.black.withAlphaComponent(0.38)
        alpha = 0
        for l in [track, arc] {
            l.fillColor = nil
            l.lineWidth = 3
            l.lineCap = .round
            layer.addSublayer(l)
        }
        track.strokeColor = UIColor.white.withAlphaComponent(0.3).cgColor
        arc.strokeColor = UIColor.white.cgColor
        arc.strokeEnd = 0
        label.font = Fonts.ui(.sansSemibold, 11)
        label.textColor = .white
        label.textAlignment = .center
        addSubview(label)
        isAccessibilityElement = true
        accessibilityLabel = "Uploading"
        accessibilityIdentifier = "upload-progress"
    }

    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        super.layoutSubviews()
        let d = min(34, min(bounds.width, bounds.height) * 0.55)
        let r = CGRect(x: bounds.midX - d / 2, y: bounds.midY - d / 2, width: d, height: d)
        let path = UIBezierPath(arcCenter: CGPoint(x: r.midX, y: r.midY), radius: d / 2, startAngle: -.pi / 2, endAngle: 1.5 * .pi, clockwise: true).cgPath
        track.path = path
        arc.path = path
        label.frame = r
        label.font = Fonts.ui(.sansSemibold, d < 30 ? 9 : 10.5)
    }
}
