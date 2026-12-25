import UIKit

/// The question that waits, in a card that grows out of the button that says so and goes back into it.
/// The card is laid out in the window before it moves: what grows is a finished picture of it.
final class NeedsYouCard: UIViewController, UIGestureRecognizerDelegate {
    var onClose: (() -> Void)?
    private let app: AppModel
    private let excluding: String?
    private weak var source: UIView?
    private let confirm: ((String) -> Void)?
    private var asks: [NeedsYouAsk]
    private var page: NeedsYouPage!
    private let dim = UIControl()
    private let holder = PassthroughView()
    private let peek = UIView()
    private let card = Glass.surface(radius: 26)
    private var token: AnyObject?
    private var keyboardTop = CGFloat.infinity
    private var shown = false
    private var rose = false
    private var sending = false
    private var closing = false
    private var swapping = false
    private var laidOut = CGSize.zero

    init(app: AppModel, asks: [NeedsYouAsk], excluding: String?, source: UIView?, confirm: ((String) -> Void)?) {
        self.app = app
        self.asks = asks
        self.excluding = excluding
        self.source = source
        self.confirm = confirm
        super.init(nibName: nil, bundle: nil)
        modalPresentationStyle = .overFullScreen
        modalTransitionStyle = .crossDissolve
    }

    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.accessibilityViewIsModal = true
        dim.backgroundColor = Palette.dual(UIColor(hex: 0x14141A, alpha: 0.26), UIColor(white: 0, alpha: 0.5))
        dim.alpha = 0
        dim.isAccessibilityElement = true
        dim.accessibilityLabel = "Close"
        dim.accessibilityTraits = .button
        dim.addAction(UIAction { [weak self] _ in self?.tappedOutside() }, for: .touchUpInside)
        peek.backgroundColor = Palette.dual(UIColor(white: 1, alpha: 0.6), UIColor(hex: 0x3C3C42, alpha: 0.55))
        peek.layer.cornerRadius = 22
        peek.layer.cornerCurve = .continuous
        peek.layer.maskedCorners = [.layerMinXMinYCorner, .layerMaxXMinYCorner]
        peek.isUserInteractionEnabled = false
        peek.alpha = 0
        card.clipsToBounds = true
        card.accessibilityIdentifier = "needs-you-card"
        for v in [dim, holder] as [UIView] {
            v.frame = view.bounds
            v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            view.addSubview(v)
        }
        holder.addSubview(peek)
        holder.addSubview(card)
        let pull = UIPanGestureRecognizer(target: self, action: #selector(pulled))
        pull.delegate = self
        card.addGestureRecognizer(pull)
        UIView.performWithoutAnimation {
            page = question(asks[0])
            card.contentView.addSubview(page)
        }
        token = app.observeNeedsYou { [weak self] in self?.changed() }
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardMoves), name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
    }

    override func viewIsAppearing(_ animated: Bool) {
        super.viewIsAppearing(animated)
        guard !shown else { return }
        shown = true
        view.layoutIfNeeded()
        grow()
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        UIAccessibility.post(notification: .screenChanged, argument: page)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        guard laidOut != view.bounds.size else { return }
        laidOut = view.bounds.size
        if shown, !closing { UIView.performWithoutAnimation { lay(rest(page)) } }
    }

    override func accessibilityPerformEscape() -> Bool {
        close()
        return true
    }

    // MARK: Pages

    private func question(_ ask: NeedsYouAsk) -> NeedsYouQuestion {
        let next = NeedsYouQuestion(ask, app: app, draft: ask.requestId.flatMap { NeedsYou.drafts[$0] })
        next.setWaiting(asks.count)
        next.onClose = { [weak self] in self?.close() }
        next.onList = { [weak self] in
            guard let self, !self.sending else { return }
            self.show(self.list(), from: 14)
        }
        next.onOpenThread = { [weak self] in self?.openThread(ask.chatId) }
        next.panel.onResize = { [weak self] in self?.refit() }
        next.panel.onSubmit = { [weak self] answers in self?.send(ask, answers) ?? false }
        return next
    }

    private func list() -> NeedsYouList {
        let next = NeedsYouList(asks, app: app)
        next.onClose = { [weak self] in self?.close() }
        next.onPick = { [weak self] ask in
            guard let self else { return }
            if ask.questions.isEmpty { self.openThread(ask.chatId) } else { self.show(self.question(ask), from: 14) }
        }
        return next
    }

    private func changed() {
        guard shown, !closing, !sending else { return }
        let was = asks
        asks = NeedsYou.waiting(app, excluding: excluding)
        guard !asks.isEmpty else { return close() }
        guard let current = page as? NeedsYouQuestion else {
            if was.map(\.chatId) != asks.map(\.chatId) { show(list(), from: 0) }
            return
        }
        guard let same = asks.first(where: { $0.chatId == current.ask.chatId }) else {
            return show(question(follower(of: current.ask, in: was)), from: 26)
        }
        guard same.panelAsk == current.ask.panelAsk else { return show(question(same), from: 18) }
        current.setWaiting(asks.count)
        syncPeek()
    }

    /// The one that takes the place of a question no longer asked.
    private func follower(of gone: NeedsYouAsk, in before: [NeedsYouAsk]) -> NeedsYouAsk {
        asks[min(before.firstIndex { $0.chatId == gone.chatId } ?? 0, asks.count - 1)]
    }

    // MARK: Answering

    private func send(_ ask: NeedsYouAsk, _ answers: QuestionPanel.Answers) -> Bool {
        guard !sending, !closing, let requestId = ask.requestId, let current = page as? NeedsYouQuestion else { return false }
        sending = true
        guard app.answer(chatId: ask.chatId, requestId: requestId, answers) else {
            sending = false
            current.panel.refuse()
            Toast.show("Couldn't send. Try again.", in: view.window, atTop: true)
            return false
        }
        NeedsYou.drafts[requestId] = nil
        current.isUserInteractionEnabled = false
        current.panel.confirm()
        let word = answers.isEmpty ? "Skipped" : NeedsYouChip.sent
        DispatchQueue.main.asyncAfter(deadline: .now() + (answers.isEmpty ? 0 : 0.34)) { [weak self] in self?.follow(ask, word) }
        return true
    }

    private func follow(_ ask: NeedsYouAsk, _ word: String) {
        sending = false
        let was = asks
        asks = NeedsYou.waiting(app, excluding: excluding)
        let said = word == NeedsYouChip.sent ? "Sent to \(ask.title(app))" : "Skipped \(ask.title(app))"
        guard !asks.isEmpty else { return close(word, said) }
        Toast.show(said, in: view.window, atTop: true)
        show(question(follower(of: ask, in: was)), from: 26)
    }

    private func openThread(_ chatId: String) {
        guard !closing else { return }
        keepDraft()
        closing = true
        source?.alpha = 1
        view.endEditing(true)
        // It would lie over the thread's own title.
        view.window?.subviews.forEach { ($0 as? Toast)?.dismiss(animated: true) }
        (view.window?.rootViewController as? AppRouter)?.openSession(chatId)
    }

    private func keepDraft() {
        guard let current = page as? NeedsYouQuestion, let id = current.ask.requestId, current.ask.answerable,
              app.needsYou.contains(where: { $0.requestId == id }) else { return }
        NeedsYou.drafts[id] = current.panel.draft
    }

    // MARK: Place

    private func rest(_ page: UIView) -> CGRect {
        let b = view.bounds
        let width = min(b.width - 24, 440)
        let bottom = min(b.height - 28, keyboardTop - 8)
        let tall = traitCollection.verticalSizeClass == .compact ? b.height : b.height * 0.635
        let room = min(bottom - view.safeAreaInsets.top - 8, tall)
        if page.bounds.width != width {
            page.bounds.size = CGSize(width: width, height: 1000)
            page.layoutIfNeeded()
        }
        let fit = page.systemLayoutSizeFitting(CGSize(width: width, height: 0), withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel).height
        let height = min(room, ceil(fit))
        return CGRect(x: (b.width - width) / 2, y: bottom - height, width: width, height: height)
    }

    /// The page keeps to the card's foot and is as wide as the card, by its own layout or by `scale`.
    private func lay(_ rect: CGRect, page size: CGSize? = nil, scale: CGFloat = 1) {
        card.bounds.size = rect.size
        card.center = CGPoint(x: rect.midX, y: rect.midY)
        card.cornerConfiguration = .uniformCorners(radius: .fixed(min(26, rect.height / 2)))
        page.bounds.size = size ?? rect.size
        page.center = CGPoint(x: 0, y: rect.height)
        page.transform = CGAffineTransform(scaleX: scale, y: scale)
        page.layoutIfNeeded()
        peek.bounds.size = CGSize(width: rect.width - 32, height: 40)
        peek.center = CGPoint(x: rect.midX, y: rect.minY + 11)
    }

    private func refit() {
        guard shown, !closing else { return }
        let rect = rest(page)
        if reduced { lay(rect) } else { Ease.run(0.36, Ease.out, { self.lay(rect) }) }
    }

    @objc private func keyboardMoves(_ note: Notification) {
        guard let end = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect, let screen = view.window?.screen else { return }
        let frame = view.convert(end, from: screen.coordinateSpace)
        let docked = frame.minY < view.bounds.maxY - 1 && frame.maxY >= view.bounds.maxY - 1
        keyboardTop = docked ? frame.minY : .infinity
        guard shown, !closing, !swapping else { return }
        let rect = rest(page)
        let time = note.userInfo?[UIResponder.keyboardAnimationDurationUserInfoKey] as? Double ?? 0.25
        let curve = note.userInfo?[UIResponder.keyboardAnimationCurveUserInfoKey] as? UInt ?? 7
        UIView.animate(withDuration: time, delay: 0, options: [UIView.AnimationOptions(rawValue: curve << 16), .allowUserInteraction, .beginFromCurrentState]) {
            self.lay(rect)
        }
    }

    private func syncPeek(after delay: TimeInterval = 0) {
        let on = asks.count > 1 && page is NeedsYouQuestion && !closing
        guard peek.alpha != (on ? 1 : 0) else { return }
        if on, !reduced { UIView.performWithoutAnimation { peek.transform = CGAffineTransform(translationX: 0, y: 26) } }
        Ease.run(reduced ? Ease.reduced : 0.2, Ease.soft, after: delay, { self.peek.alpha = on ? 1 : 0 })
        if !reduced { Ease.run(0.34, Ease.out, after: delay, { self.peek.transform = on ? .identity : CGAffineTransform(translationX: 0, y: 26) }) }
    }

    // MARK: Motion

    private var reduced: Bool { UIAccessibility.isReduceMotionEnabled }

    /// Where the card comes from; nil when that is not on screen, and it rises from the foot instead.
    private var origin: CGRect? {
        guard let source, source.window != nil, source.window === view.window, !source.isHidden, source.superview?.isHidden == false else { return nil }
        return source.convert(source.bounds, to: view)
    }

    private var below: CGAffineTransform {
        CGAffineTransform(translationX: 0, y: 60 + holder.bounds.height * 0.03).scaledBy(x: 0.94, y: 0.94)
    }

    private func grow() {
        let from = origin
        var rect = CGRect.zero
        rose = from != nil
        UIView.performWithoutAnimation {
            rect = rest(page)
            lay(rect)
            holder.alpha = 0
            guard !reduced else { return }
            guard let from else { return holder.transform = below }
            page.alpha = 0
            lay(from, page: rect.size, scale: from.width / rect.width)
        }
        Ease.run(reduced ? Ease.reduced : 0.28, Ease.soft, { self.dim.alpha = 1 })
        Ease.run(from == nil ? 0.22 : 0.12, Ease.soft, { self.holder.alpha = 1 })
        // A tap's own highlight ends after this, and would show the button again.
        DispatchQueue.main.async { [weak self] in
            guard let self, !self.closing, from != nil else { return }
            Ease.run(0.12, Ease.soft, { self.source?.alpha = 0 })
        }
        syncPeek(after: reduced ? 0 : 0.19)
        guard !reduced else { return }
        Ease.run(0.14, Ease.soft, after: 0.02, { self.page.alpha = 1 })
        Ease.run(0.36, Ease.out, {
            self.holder.transform = .identity
            self.lay(rect)
        })
    }

    /// The next page is made, coloured and laid out outside every animation: made inside one, it would
    /// grow from nothing and fade in from the other appearance's colours.
    private func show(_ make: @autoclosure () -> NeedsYouPage, from rise: CGFloat) {
        keepDraft()
        swapping = true
        view.endEditing(true)
        swapping = false
        let old = page!
        var next: NeedsYouPage!
        var rect = CGRect.zero
        old.isUserInteractionEnabled = false
        UIView.performWithoutAnimation {
            next = make()
            page = next
            rect = rest(next)
            card.contentView.addSubview(next)
            next.bounds.size = rect.size
            next.center = CGPoint(x: 0, y: card.bounds.height)
            next.layoutIfNeeded()
            next.alpha = 0
            if reduced { lay(rect) } else { next.transform = CGAffineTransform(translationX: 0, y: rise) }
        }
        Ease.run(0.09, Ease.soft, { old.alpha = 0 }) { old.removeFromSuperview() }
        Ease.run(reduced ? Ease.reduced : 0.2, Ease.soft, after: 0.04, { next.alpha = 1 })
        syncPeek()
        UIAccessibility.post(notification: .screenChanged, argument: next)
        guard !reduced else { return }
        Ease.run(0.36, Ease.out, {
            self.lay(rect)
            old.center.y = rect.height
            old.transform = CGAffineTransform(translationX: 0, y: -0.7 * rise)
        })
    }

    private func tappedOutside() {
        if keyboardTop < .infinity { view.endEditing(true) } else { close() }
    }

    /// `word` is what the button says of the last answer; `said` says it in full where there is no button.
    private func close(_ word: String? = nil, _ said: String? = nil) {
        guard !closing, !sending else { return }
        keepDraft()
        closing = true
        view.isUserInteractionEnabled = false
        view.endEditing(true)
        syncPeek()
        if let word, let confirm, rose { confirm(word) } else if let said { Toast.show(said, in: view.window, atTop: true) }
        let to = origin
        let done = { [self] in
            source?.alpha = 1
            dismiss(animated: false, completion: onClose)
        }
        Ease.run(reduced ? Ease.reduced : 0.28, Ease.soft, { self.dim.alpha = 0 })
        guard !reduced else { return Ease.run(Ease.reduced, Ease.soft, { self.holder.alpha = 0 }, completion: done) }
        guard let to else {
            Ease.run(0.2, Ease.soft, { self.holder.alpha = 0 })
            return Ease.run(0.36, Ease.out, { self.holder.transform = self.below }, completion: done)
        }
        let pulled = holder.transform.ty
        let size = page.bounds.size
        UIView.performWithoutAnimation {
            holder.transform = .identity
            lay(card.frame.offsetBy(dx: 0, dy: pulled))
        }
        Ease.run(0.14, Ease.soft, after: 0.05, { self.page.alpha = 0 })
        Ease.run(0.14, Ease.soft, after: 0.08, { self.holder.alpha = 0 })
        Ease.run(0.16, Ease.soft, after: 0.1, { self.source?.alpha = 1 })
        Ease.run(0.36, Ease.out, { self.lay(to, page: size, scale: to.width / size.width) }, completion: done)
    }

    func gestureRecognizerShouldBegin(_ gesture: UIGestureRecognizer) -> Bool {
        guard let pull = gesture as? UIPanGestureRecognizer, !sending, !closing else { return false }
        let v = pull.velocity(in: view)
        return v.y > abs(v.x) && pull.location(in: card).y < page.head.frame.maxY + 12
    }

    @objc private func pulled(_ pull: UIPanGestureRecognizer) {
        let y = max(0, pull.translation(in: view).y)
        switch pull.state {
        case .changed:
            holder.transform = CGAffineTransform(translationX: 0, y: y)
            dim.alpha = 1 - min(0.7, y / 500)
        case .ended where y > 90 || pull.velocity(in: view).y > 700:
            close()
        case .ended, .cancelled, .failed:
            Ease.run(0.3, Ease.out, {
                self.holder.transform = .identity
                self.dim.alpha = 1
            })
        default: break
        }
    }
}

private final class PassthroughView: UIView {
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        return hit === self ? nil : hit
    }
}

/// What the card shows: one question, or the list of them.
class NeedsYouPage: UIView {
    var onClose: (() -> Void)?
    let head = UIStackView()

    init() {
        super.init(frame: .zero)
        layer.anchorPoint = CGPoint(x: 0, y: 1)
        head.spacing = 10
        head.alignment = .center
        head.translatesAutoresizingMaskIntoConstraints = false
        addSubview(head)
        // Under the labels' own priority, so large text makes the head taller instead of being cut.
        let least = head.heightAnchor.constraint(equalToConstant: 42)
        least.priority = UILayoutPriority(700)
        NSLayoutConstraint.activate([
            least,
            head.topAnchor.constraint(equalTo: topAnchor, constant: 8),
            head.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 16),
            head.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func closeButton() -> UIButton {
        var c = UIButton.Configuration.filled()
        c.image = UIImage(systemName: "xmark", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11.5, weight: .bold))
        c.baseForegroundColor = Palette.secondary
        c.baseBackgroundColor = Palette.controlFill
        c.cornerStyle = .capsule
        c.contentInsets = .zero
        let b = UIButton(configuration: c, primaryAction: UIAction { [weak self] _ in self?.onClose?() })
        b.accessibilityLabel = "Close"
        b.accessibilityIdentifier = "needs-you-close"
        b.widthAnchor.constraint(equalToConstant: 34).isActive = true
        b.heightAnchor.constraint(equalToConstant: 34).isActive = true
        return b
    }

    static func glyph(_ ask: NeedsYouAsk) -> UIImageView {
        let v = UIImageView(image: UIImage(systemName: ask.symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 17, weight: .medium)))
        v.tintColor = Palette.ask
        v.setContentHuggingPriority(.required, for: .horizontal)
        v.setContentCompressionResistancePriority(.required, for: .horizontal)
        return v
    }

    static func label(_ text: String, _ role: FaceRole, _ size: CGFloat, _ color: UIColor, lines: Int = 1) -> UILabel {
        let l = UILabel()
        l.text = text
        l.font = Fonts.ui(role, TypeScale.size(size))
        l.textColor = color
        l.numberOfLines = lines
        return l
    }
}

final class NeedsYouQuestion: NeedsYouPage {
    let ask: NeedsYouAsk
    let panel = QuestionPanel(bare: true)
    var onList: (() -> Void)?
    var onOpenThread: (() -> Void)?
    private lazy var waiting = UIButton(configuration: .filled(), primaryAction: UIAction { [weak self] _ in self?.onList?() })

    init(_ ask: NeedsYouAsk, app: AppModel, draft: QuestionPanel.Draft?) {
        self.ask = ask
        super.init()
        let names = UIStackView(arrangedSubviews: [
            Self.label(ask.title(app), .sansSemibold, 16, Palette.text),
            Self.label(ask.meta(app), .sans, 12.5, Palette.secondary),
        ])
        names.axis = .vertical
        names.spacing = 1
        names.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        names.arrangedSubviews.forEach { $0.setContentCompressionResistancePriority(.defaultLow, for: .horizontal) }
        waiting.accessibilityIdentifier = "needs-you-waiting"
        waiting.setContentCompressionResistancePriority(.required, for: .horizontal)
        waiting.setContentHuggingPriority(.required, for: .horizontal)
        waiting.heightAnchor.constraint(equalToConstant: 30).isActive = true
        for v in [Self.glyph(ask), names, waiting, closeButton()] as [UIView] { head.addArrangedSubview(v) }
        head.setCustomSpacing(8, after: waiting)

        panel.quickAnswer = ask.answerable
        panel.onOpenThread = { [weak self] in self?.onOpenThread?() }
        if ask.destructive { panel.note = "This changes files or the remote. Review it in the thread." }
        panel.configure(ask.panelAsk, resuming: draft)
        panel.translatesAutoresizingMaskIntoConstraints = false
        addSubview(panel)
        NSLayoutConstraint.activate([
            panel.topAnchor.constraint(equalTo: head.bottomAnchor, constant: -3),
            panel.leadingAnchor.constraint(equalTo: leadingAnchor),
            panel.trailingAnchor.constraint(equalTo: trailingAnchor),
            panel.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }

    func setWaiting(_ count: Int) {
        waiting.isHidden = count < 2
        var c = UIButton.Configuration.filled()
        var title = AttributedString("\(count) waiting")
        title.font = Fonts.ui(.sansSemibold, TypeScale.size(13.5))
        title.foregroundColor = Palette.ask
        c.attributedTitle = title
        c.image = UIImage(systemName: "chevron.up.chevron.down", withConfiguration: UIImage.SymbolConfiguration(pointSize: 9, weight: .semibold))
        c.imagePlacement = .trailing
        c.imagePadding = 4
        c.baseForegroundColor = Palette.ask
        c.baseBackgroundColor = Palette.ask.withAlphaComponent(0.14)
        c.cornerStyle = .capsule
        c.contentInsets = NSDirectionalEdgeInsets(top: 0, leading: 11, bottom: 0, trailing: 9)
        waiting.configuration = c
        waiting.accessibilityLabel = "\(count) waiting, show the list"
    }
}

final class NeedsYouList: NeedsYouPage {
    var onPick: ((NeedsYouAsk) -> Void)?

    init(_ asks: [NeedsYouAsk], app: AppModel) {
        super.init()
        let title = Self.label("\(asks.count) waiting for you", .sansSemibold, 17, Palette.text)
        title.accessibilityTraits = .header
        title.setContentHuggingPriority(.defaultLow, for: .horizontal)
        for v in [title, closeButton()] as [UIView] { head.addArrangedSubview(v) }
        let rows = UIStackView(arrangedSubviews: asks.map { ask in
            let row = NeedsYouRow(ask, app: app)
            row.addAction(UIAction { [weak self] _ in self?.onPick?(ask) }, for: .touchUpInside)
            return row
        })
        rows.axis = .vertical
        rows.spacing = 8
        let scroll = TopFadeScrollView()
        scroll.accessibilityIdentifier = "needs-you-list"
        scroll.showsVerticalScrollIndicator = false
        scroll.contentInsetAdjustmentBehavior = .never
        scroll.addSubview(rows)
        addSubview(scroll)
        for v in [rows, scroll] as [UIView] { v.translatesAutoresizingMaskIntoConstraints = false }
        let whole = scroll.frameLayoutGuide.heightAnchor.constraint(equalTo: scroll.contentLayoutGuide.heightAnchor)
        whole.priority = UILayoutPriority(500)
        NSLayoutConstraint.activate([
            whole,
            scroll.topAnchor.constraint(equalTo: head.bottomAnchor, constant: 8),
            scroll.leadingAnchor.constraint(equalTo: leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: trailingAnchor),
            scroll.bottomAnchor.constraint(equalTo: bottomAnchor),
            rows.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor),
            rows.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -14),
            rows.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor, constant: 12),
            rows.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor, constant: -12),
        ])
    }

    required init?(coder: NSCoder) { fatalError() }
}

private final class NeedsYouRow: UIControl {
    init(_ ask: NeedsYouAsk, app: AppModel) {
        super.init(frame: .zero)
        backgroundColor = Palette.controlFill
        layer.cornerRadius = 18
        layer.cornerCurve = .continuous
        let asked = (ask.questions.first?.question ?? ask.kindLabel).replacingOccurrences(of: "`", with: "")
        let words = UIStackView(arrangedSubviews: [
            NeedsYouPage.label(ask.title(app), .sansSemibold, 15.5, Palette.text),
            NeedsYouPage.label(asked, .sans, 14, Palette.secondary, lines: 2),
        ])
        words.axis = .vertical
        words.spacing = 2
        let age = NeedsYouPage.label(ask.age, .sans, 12.5, Palette.tertiary)
        age.setContentHuggingPriority(.required, for: .horizontal)
        age.setContentCompressionResistancePriority(.required, for: .horizontal)
        let glyph = NeedsYouPage.glyph(ask)
        for v in [glyph, words, age] as [UIView] {
            v.isUserInteractionEnabled = false
            v.translatesAutoresizingMaskIntoConstraints = false
            addSubview(v)
        }
        NSLayoutConstraint.activate([
            glyph.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14),
            glyph.centerYAnchor.constraint(equalTo: centerYAnchor),
            words.leadingAnchor.constraint(equalTo: glyph.trailingAnchor, constant: 12),
            words.topAnchor.constraint(equalTo: topAnchor, constant: 11),
            words.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -11),
            age.leadingAnchor.constraint(equalTo: words.trailingAnchor, constant: 10),
            age.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14),
            age.topAnchor.constraint(equalTo: topAnchor, constant: 13),
        ])
        isAccessibilityElement = true
        accessibilityTraits = .button
        accessibilityLabel = "\(ask.title(app)), \(asked), \(ask.age)"
        accessibilityIdentifier = "needs-you-\(ask.chatId)"
    }

    required init?(coder: NSCoder) { fatalError() }

    override var isHighlighted: Bool {
        didSet { UIView.animate(withDuration: 0.12) { self.backgroundColor = self.isHighlighted ? Palette.controlFillStrong : Palette.controlFill } }
    }
}
